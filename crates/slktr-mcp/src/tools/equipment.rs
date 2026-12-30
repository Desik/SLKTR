//! Guided equipment test tools. Each call opens the store folder and the engine and drops them
//! after it, so the terminal can be used in between.

use super::{Effect, Failure, ToolError, args, object, to_value, tool};
use crate::context::Context;
use crate::protocol::ToolDefinition;
use serde::Deserialize;
use serde_json::{Value, json};
use slktr_hwtest::{
    AnsweredBy, App, AppError, Engine, Gear, Input, IpcApp, Need, Phase, Restored, Store,
    UndoEntry, UndoList, View,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(250);
const MAX_WAIT_SECONDS: u32 = 20;
const CONFIRMABLE_NEEDS: [&str; 5] = [
    "turntable",
    "line_turntable",
    "timecode_record",
    "splitter_cable",
    "old_mapping",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    #[serde(default)]
    has: Vec<Need>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartArgs {
    tests: Vec<String>,
    person_agreed: bool,
    #[serde(default)]
    during_playback_agreed: bool,
    #[serde(default)]
    has: Vec<Need>,
    turntable: Option<String>,
    needle: Option<String>,
    record: Option<String>,
    #[serde(default)]
    replace: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Next,
    Yes,
    No,
    NotSure,
    Again,
    Back,
    Skip,
    StopWaiting,
    Note,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerArgs {
    answer: Answer,
    text: Option<String>,
    #[serde(default)]
    from_person: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitArgs {
    seconds: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FinishArgs {
    #[serde(default)]
    overwrite: bool,
}

/// Where the suite keeps its files, and the library its tests use.
struct Place {
    dir: PathBuf,
    library: PathBuf,
}

fn ipc_app(ctx: &Context) -> Result<IpcApp, ToolError> {
    let target = ctx.target.as_ref().map_err(|message| {
        ToolError::Failed(Failure {
            kind: "config",
            message: message.clone(),
            rpc_code: None,
        })
    })?;
    Ok(IpcApp::new(target.clone()))
}

fn refused(message: impl Into<String>) -> ToolError {
    ToolError::Failed(Failure {
        kind: "refused",
        message: message.into(),
        rpc_code: None,
    })
}

fn app_failure(error: AppError) -> ToolError {
    match error {
        AppError::NotRunning => ToolError::Failed(Failure {
            kind: "not_running",
            message:
                "SLKTR is not running (or is still starting); start SLKTR, wait for the decks, \
                      then try again"
                    .into(),
            rpc_code: None,
        }),
        AppError::Refused(message) => refused(message),
        AppError::TooOld => ToolError::failed(
            "this SLKTR is older than the equipment tests and cannot do this; update SLKTR",
        ),
        AppError::Other(message) => ToolError::failed(message),
    }
}

fn store_error(message: String) -> ToolError {
    ToolError::failed(message)
}

fn parse_answer(args: &AnswerArgs) -> Result<Input, ToolError> {
    match args.answer {
        Answer::Note => Ok(Input::Note(args.text.clone().unwrap_or_default())),
        other => {
            if args.text.is_some() {
                return Err(ToolError::InvalidParams(
                    "`text` only applies when `answer` is `note`".into(),
                ));
            }
            Ok(match other {
                Answer::Next => Input::Next,
                Answer::Yes => Input::Yes,
                Answer::No => Input::No,
                Answer::NotSure => Input::NotSure,
                Answer::Again => Input::Again,
                Answer::Back => Input::Back,
                Answer::Skip => Input::Skip,
                Answer::StopWaiting => Input::StopWaiting,
                Answer::Note => unreachable!(),
            })
        }
    }
}

fn answered_by(from_person: bool) -> AnsweredBy {
    if from_person {
        AnsweredBy::PersonThroughAssistant
    } else {
        AnsweredBy::Assistant
    }
}

/// A yes to a change needs the person's agreement. The assistant cannot give it.
fn require_person_for_consent(
    phase: &Phase,
    input: &Input,
    by: AnsweredBy,
) -> Result<(), ToolError> {
    if matches!(phase, Phase::Consent)
        && matches!(input, Input::Yes | Input::Next)
        && by != AnsweredBy::PersonThroughAssistant
    {
        return Err(refused(
            "the person must agree to the change: ask the person first, then send yes again with \
             from_person true",
        ));
    }
    Ok(())
}

fn told(has: &[Need]) -> BTreeMap<Need, bool> {
    has.iter().map(|&need| (need, true)).collect()
}

/// `found` plus each test, its last result and whether it is ready.
fn list_at(place: &Place, app: &mut dyn App, has: &[Need]) -> Result<Value, ToolError> {
    let engine = open_engine(place)?;
    let readiness = slktr_hwtest::readiness(app, &told(has)).map_err(app_failure)?;
    let busy = slktr_hwtest::busy(app).map_err(app_failure)?;
    let results = engine.store().results().map_err(store_error)?;
    let pending = UndoList::new(engine.store())
        .pending()
        .map_err(store_error)?;

    let mut last_results: BTreeMap<String, &slktr_hwtest::ResultRecord> = BTreeMap::new();
    for result in &results {
        last_results.insert(result.id.to_ascii_lowercase(), result);
    }
    let mut tests = Vec::with_capacity(readiness.tests.len());
    for test in &readiness.tests {
        let mut item = serde_json::Map::new();
        item.insert("id".into(), json!(test.id));
        if let Some(def) = slktr_hwtest::catalog::find(test.id) {
            item.insert("title".into(), json!(def.title));
            item.insert("group".into(), to_value(&def.group)?);
            item.insert("summary".into(), json!(def.summary));
            item.insert("minutes".into(), json!(def.minutes));
        }
        item.insert("ready".into(), json!(test.ready));
        if let Some(missing) = &test.missing {
            item.insert("missing".into(), json!(missing));
        }
        item.insert(
            "last_result".into(),
            match last_results.get(&test.id.to_ascii_lowercase()) {
                Some(result) => json!({
                    "outcome": result.outcome,
                    "finished": result.finished,
                }),
                None => Value::Null,
            },
        );
        tests.push(Value::Object(item));
    }
    let mut questions = Vec::with_capacity(readiness.questions.len());
    for question in &readiness.questions {
        questions.push(json!({
            "need": to_value(&question.need)?,
            "text": question.text,
        }));
    }
    let pending_changes: Vec<String> = pending.iter().map(UndoEntry::describe).collect();
    let unfinished_session = match engine.view() {
        Some(view) => to_value(&view)?,
        None => Value::Null,
    };
    Ok(json!({
        "found": readiness.found.gear,
        "tests": tests,
        "questions": questions,
        "busy": busy,
        "pending_changes": pending_changes,
        "unfinished_session": unfinished_session,
    }))
}

fn start_at(
    place: &Place,
    config_dir: &Path,
    app: &mut dyn App,
    args: StartArgs,
) -> Result<Value, ToolError> {
    if !args.person_agreed {
        return Err(refused(
            "the person must agree to testing now and confirm the speakers are low; ask the \
             person first, then call again with person_agreed true",
        ));
    }
    if args.tests.is_empty() {
        return Err(ToolError::InvalidParams("`tests` must not be empty".into()));
    }
    let busy = slktr_hwtest::busy(app).map_err(app_failure)?;
    if !busy.is_empty() && !args.during_playback_agreed {
        return Err(ToolError::Failed(Failure {
            kind: "busy",
            message: format!(
                "do not run equipment tests during a set ({}); wait until playback stops, or \
                 call again with during_playback_agreed true only when the person agrees",
                busy.join("; ")
            ),
            rpc_code: None,
        }));
    }
    let mut engine = open_engine(place)?;
    if let Some(session) = engine.session()
        && !args.replace
    {
        let current = session
            .tests
            .get(session.current)
            .map_or("?", String::as_str);
        return Err(refused(format!(
            "an unfinished test session exists ({current}); continue it with \
                 slktr_test_view, or pass replace true only when the person agrees to start again"
        )));
    }
    let mut tests = Vec::with_capacity(args.tests.len());
    for id in &args.tests {
        let Some(def) = slktr_hwtest::catalog::find(id) else {
            return Err(ToolError::InvalidParams(format!(
                "unknown test id `{id}`; call slktr_test_list for the IDs"
            )));
        };
        tests.push(def.id.to_owned());
    }
    let readiness = slktr_hwtest::readiness(app, &told(&args.has)).map_err(app_failure)?;
    let not_ready: Vec<String> = readiness
        .tests
        .iter()
        .filter(|test| tests.iter().any(|id| id == test.id))
        .filter_map(|test| Some(format!("{} needs {}", test.id, test.missing.as_ref()?)))
        .collect();
    if !not_ready.is_empty() {
        return Err(refused(format!(
            "{}. Connect it, or confirm it with `has` after asking the person",
            not_ready.join("; ")
        )));
    }
    let mut gear = readiness.found.gear;
    for (key, value) in [
        ("turntable", &args.turntable),
        ("needle", &args.needle),
        ("record", &args.record),
    ] {
        if let Some(value) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            gear.told.insert(key.to_owned(), value.to_owned());
        }
    }
    let now = app.now_ms();
    engine
        .store()
        .safety_copy(config_dir, &place.library, now)
        .map_err(store_error)?;
    engine.start(&tests, gear).map_err(ToolError::failed)?;
    let view = engine
        .view()
        .ok_or_else(|| ToolError::failed("the test session did not start"))?;
    view_value(&view)
}

fn view_at(place: &Place) -> Result<Value, ToolError> {
    let engine = open_engine(place)?;
    match engine.view() {
        Some(view) => view_value(&view),
        None => Ok(json!({ "active": false })),
    }
}

fn answer_at(place: &Place, app: &mut dyn App, args: AnswerArgs) -> Result<Value, ToolError> {
    let input = parse_answer(&args)?;
    let by = answered_by(args.from_person);
    let mut engine = open_engine(place)?;
    let view = engine
        .view()
        .ok_or_else(|| refused("no equipment test session is open; call slktr_test_start first"))?;
    require_person_for_consent(&view.phase, &input, by)?;
    let view = engine.input(app, input, by).map_err(refused)?;
    view_value(&view)
}

fn wait_at(place: &Place, app: &mut dyn App, seconds: u32) -> Result<Value, ToolError> {
    if !(1..=MAX_WAIT_SECONDS).contains(&seconds) {
        return Err(ToolError::InvalidParams(format!(
            "`seconds` must be between 1 and {MAX_WAIT_SECONDS}"
        )));
    }
    let mut engine = open_engine(place)?;
    let mut view = engine
        .view()
        .ok_or_else(|| refused("no equipment test session is open; call slktr_test_start first"))?;
    if !matches!(view.phase, Phase::Measuring { .. }) {
        return view_value(&view);
    }
    let initial_test = view.test_id.clone();
    let initial_step = view.step;
    let deadline = Instant::now() + Duration::from_secs(u64::from(seconds));
    loop {
        view = engine.tick(app).map_err(ToolError::failed)?;
        if !matches!(view.phase, Phase::Measuring { .. })
            || view.test_id != initial_test
            || view.step != initial_step
            || Instant::now() >= deadline
        {
            return view_value(&view);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return view_value(&view);
        }
        thread::sleep(remaining.min(TICK));
    }
}

fn finish_at(place: &Place, app: &mut dyn App, overwrite: bool) -> Result<Value, ToolError> {
    let mut engine = open_engine(place)?;
    let session_gear: Option<Gear> = engine.session().map(|session| session.gear.clone());
    if engine.session().is_some() {
        engine.end().map_err(ToolError::failed)?;
    }
    let undo = UndoList::new(engine.store());
    // The report must not be lost when SLKTR is closed: the changes stay pending.
    let (outcome, restore_problem) = match undo.restore(app, overwrite) {
        Ok(outcome) => (outcome, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let mut restored = Vec::new();
    let mut changed_since = Vec::new();
    let mut failed = Vec::new();
    for item in outcome {
        match item {
            Restored::Done(entry) => restored.push(entry.describe()),
            Restored::ChangedSince { entry, now } => changed_since.push(json!({
                "change": entry.describe(),
                "now": now,
            })),
            Restored::Failed { entry, reason } => failed.push(json!({
                "change": entry.describe(),
                "reason": reason,
            })),
        }
    }
    let pending_changes: Vec<String> = undo
        .pending()
        .map_err(store_error)?
        .iter()
        .map(UndoEntry::describe)
        .collect();
    let results = engine.store().results().map_err(store_error)?;
    let gear = session_gear
        .or_else(|| results.last().map(|result| result.gear.clone()))
        .unwrap_or_default();
    let now = app.now_ms();
    let report = slktr_hwtest::build_report(&results, &gear, now);
    Ok(json!({
        "restored": restored,
        "changed_since": changed_since,
        "failed": failed,
        "restore_problem": restore_problem,
        "pending_changes": pending_changes,
        "report": {
            "file_name": report.file_name,
            "text": report.text,
        },
    }))
}

fn open_engine(place: &Place) -> Result<Engine, ToolError> {
    let store = Store::open_with_library(&place.dir, &place.library).map_err(store_error)?;
    Engine::open(store).map_err(store_error)
}

fn view_value(view: &View) -> Result<Value, ToolError> {
    let mut value = to_value(view)?;
    if let Value::Object(members) = &mut value {
        members.insert("active".into(), Value::Bool(true));
    }
    Ok(value)
}

pub(super) fn call(ctx: &Context, name: &str, arguments: Value) -> Result<Value, ToolError> {
    let place = Place {
        dir: slktr_hwtest::default_dir(),
        library: ctx.db.clone(),
    };
    match name {
        "slktr_test_list" => {
            let args: ListArgs = args::decode(arguments)?;
            let mut app = ipc_app(ctx)?;
            list_at(&place, &mut app, &args.has)
        }
        "slktr_test_start" => {
            let args: StartArgs = args::decode(arguments)?;
            let mut app = ipc_app(ctx)?;
            start_at(&place, &slktr_core::preset::config_dir(), &mut app, args)
        }
        "slktr_test_view" => {
            args::decode::<NoArgs>(arguments)?;
            let _app = ipc_app(ctx)?;
            view_at(&place)
        }
        "slktr_test_answer" => {
            let args: AnswerArgs = args::decode(arguments)?;
            parse_answer(&args)?;
            let mut app = ipc_app(ctx)?;
            answer_at(&place, &mut app, args)
        }
        "slktr_test_wait" => {
            let args: WaitArgs = args::decode(arguments)?;
            let mut app = ipc_app(ctx)?;
            wait_at(&place, &mut app, args.seconds)
        }
        "slktr_test_finish" => {
            let args: FinishArgs = args::decode(arguments)?;
            let mut app = ipc_app(ctx)?;
            finish_at(&place, &mut app, args.overwrite)
        }
        _ => Err(ToolError::UnknownTool),
    }
}

pub(super) fn definitions() -> Vec<ToolDefinition> {
    let text = |description: &str| json!({"type": "string", "description": description});
    let flag = |description: &str| json!({"type": "boolean", "description": description});
    let has = || {
        json!({
            "type": "array",
            "items": {"type": "string", "enum": CONFIRMABLE_NEEDS},
            "description": "Needs the person confirmed. Ask the person before adding any.",
        })
    };
    vec![
        tool(
            "slktr_test_list",
            "List equipment tests",
            Effect::Read,
            true,
            "Lists the guided equipment tests for this computer: each test with its last result \
             and whether it is ready or what is missing, questions the person must answer, \
             reasons not to test now (`busy`), setting changes still pending, and any unfinished \
             session. Optional `has` lists needs the person confirmed. Needs SLKTR running. Give \
             the person one step at a time in their language; never answer an eye or ear question \
             for them.",
            object(
                json!({
                    "has": has(),
                }),
                &[],
            ),
        ),
        tool(
            "slktr_test_start",
            "Start equipment tests",
            Effect::Change,
            false,
            "Starts a guided equipment test session with test IDs from slktr_test_list. Only call \
             when the person agreed to test now and the speakers are low: `person_agreed` must be \
             true. Refuses while a deck plays or a recording runs (`busy` in slktr_test_list) \
             unless `during_playback_agreed` is true, and refuses an unfinished session unless \
             `replace` is true. Makes a safety copy before the first change. Returns the first \
             step: give the person one step at a time in their language, ask before anything \
             that makes sound, and never answer an eye or ear question for them.",
            object(
                json!({
                    "tests": {
                        "type": "array",
                        "items": {"type": "string"},
                        "minItems": 1,
                        "description": "Test IDs from slktr_test_list, in the order to run.",
                    },
                    "person_agreed": flag("True only when the person agreed to test now and the speakers are low."),
                    "during_playback_agreed": flag("True only when the person agreed to test while a deck plays or a recording runs; defaults to false."),
                    "has": has(),
                    "turntable": text("Turntable the person uses, if known."),
                    "needle": text("Needle or cartridge the person uses, if known."),
                    "record": text("Control record or CD the person uses, if known."),
                    "replace": flag("Replace an unfinished test session; only when the person agrees. Defaults to false."),
                }),
                &["tests", "person_agreed"],
            ),
        ),
        tool(
            "slktr_test_view",
            "Show the current test step",
            Effect::Read,
            true,
            "Shows the current step of the equipment test session: test and step number, what the \
             person should do and expect, findings so far, phase (do, ask, consent, measuring, \
             step_failed, step_unclear, note, test_done, all_done) and the choices accepted next. \
             Give the person only this one step, in their language; ask before anything that \
             makes sound; say when a step waits for them. Never answer an eye or ear question \
             for the person.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_test_answer",
            "Answer the current test step",
            Effect::Change,
            false,
            "Sends the answer or choice for the current test step; slktr_test_view lists the \
             choices it accepts. `answer` is one of next, yes, no, not_sure, again, back, skip, \
             stop_waiting, or note with `text`. A yes to a consent phase needs `from_person` true: \
             the person must agree to the change. Set `from_person` true only when the person \
             gave the answer; false or missing records that the assistant answered. An \
             assistant's answer is saved but never passes an eye or ear question (it gives \
             not_sure). SLKTR records `from_person` but cannot prove it. Never answer an eye or \
             ear question for the person: ask them and pass their answer.",
            object(
                json!({
                    "answer": {
                        "type": "string",
                        "enum": ["next", "yes", "no", "not_sure", "again", "back", "skip", "stop_waiting", "note"],
                        "description": "The choice to send; see `choices` in slktr_test_view.",
                    },
                    "text": text("The note text; only with answer `note`."),
                    "from_person": flag("True only when the person gave this answer themselves; an assistant's answer never passes an eye or ear question. Defaults to false."),
                }),
                &["answer"],
            ),
        ),
        tool(
            "slktr_test_wait",
            "Wait for a test measurement",
            Effect::Change,
            false,
            "Waits up to `seconds` (1 to 20) while a step is measuring, ticking about four times a \
             second, and returns the current view when the phase changes or the time is up. Say \
             when a step waits for SLKTR or for the person; call again to keep waiting.",
            object(
                json!({
                    "seconds": {"type": "integer", "minimum": 1, "maximum": 20, "description": "Seconds to wait (1 to 20)."},
                }),
                &["seconds"],
            ),
        ),
        tool(
            "slktr_test_finish",
            "Finish equipment tests",
            Effect::Change,
            false,
            "Ends the test session, puts changed settings back, and returns what was put back \
             (`restored`), what someone changed since the test (`changed_since`, also left in \
             `pending_changes`), any failures, and the report with file_name and text. Only pass \
             `overwrite` true, when the person agrees, to put back settings someone changed \
             after the test. Read the report to the person before they share it; it can contain \
             their notes.",
            object(
                json!({
                    "overwrite": flag("Also put back settings someone changed after the test; only when the person agrees. Defaults to false."),
                }),
                &[],
            ),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_hwtest::{StepKind, TestDef, YesNo, catalog};
    use slktr_ipc::protocol::{
        AppStatusResult, AudioDevicesResult, DeckId, DvsStatusResult, IsolatorMode,
        MidiMonitorResult, MidiStatusResult, MidiTargetsResult,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempWorld {
        root: PathBuf,
        config: PathBuf,
        store: Place,
    }

    impl Drop for TempWorld {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl TempWorld {
        fn new(name: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!(
                "slktr-mcp-hwtest-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&root);
            let config = root.join("config");
            let library = root.join("library.db");
            let store = Place {
                dir: root.join("equipment-tests"),
                library: library.clone(),
            };
            std::fs::create_dir_all(&config).unwrap();
            drop(slktr_core::db::LibraryDb::open(&library).unwrap());
            std::fs::write(config.join("settings.json"), b"{}").unwrap();
            std::fs::write(config.join("mapping.json"), b"{}").unwrap();
            Self {
                root,
                config,
                store,
            }
        }
    }

    fn fake_deck(deck: &str, playing: bool) -> Value {
        json!({
            "deck": deck, "source": "file", "loading": false, "is_playing": playing,
            "playhead_samples": 48000u64, "playhead_seconds": 1.0, "sample_rate": 48000u32,
            "duration_seconds": 180.0, "playback_rate": 1.0, "bpm": 140.0, "key": "Am",
            "title": "Dub One", "artist": null, "path_key": "a/b.wav", "loop_active": false,
            "loop_beats": null, "sync": false, "master": false, "quantize": true
        })
    }

    fn fake_dvs(deck: &str) -> Value {
        json!({
            "deck": deck, "mode": "int", "effective_mode": "int", "format": "traktor_mk2",
            "riaa": false, "input_gain_db": 0.0, "threshold_db": -42.0, "lead_in_seconds": 0.0,
            "lead_in_offset_secs": 0.0, "swap_channels": false, "on_signal_loss": "fallback_int",
            "hold_ms": 250, "auto_relock": true, "lock": "unlocked", "signal_quality": 0.0,
            "calibration": "idle"
        })
    }

    /// Idle unless `playing`, with a clock that moves a second per call so time limits pass fast.
    struct FakeApp {
        deck_a_playing: bool,
        deck_b_playing: bool,
        recording: bool,
        isolator: IsolatorMode,
        now: u64,
    }

    impl FakeApp {
        fn new(playing: bool) -> Self {
            Self {
                deck_a_playing: playing,
                deck_b_playing: false,
                recording: false,
                isolator: IsolatorMode::SoundSystem,
                now: 1_798_502_340_000,
            }
        }
    }

    impl App for FakeApp {
        fn now_ms(&mut self) -> u64 {
            self.now = self.now.saturating_add(1_000);
            self.now
        }

        fn status(&mut self) -> Result<AppStatusResult, AppError> {
            serde_json::from_value(json!({
                "version": "9.9.9",
                "pid": 4242,
                "mode": {"console": "dj", "layout": "dual_deck"},
                "audio_running": true,
                "master_deck": null,
                "crossfader": 0.0,
                "deck_a": fake_deck("a", self.deck_a_playing),
                "deck_b": fake_deck("b", self.deck_b_playing),
                "recording": self.recording,
                "auto_dj": false,
                "enter_deck": "a",
                "cue_split": false,
                "built": "2026-12-28 12:00",
                "audio": {
                    "running": true,
                    "output": "Studio Interface",
                    "output_id": "asio:1",
                    "engine_sample_rate": 48000,
                    "device_sample_rate": 48000,
                    "buffer_frames": 256,
                    "output_latency_ms": 5.0,
                    "full_duplex": true,
                    "booth_gain_db": 0.0,
                    "routes": [{
                        "bus": "master", "device": null, "device_id": null,
                        "pair": "1/2", "active": true
                    }],
                    "inputs": [],
                    "hotplug": "ready",
                    "device_generation": 1,
                    "xruns": 0
                }
            }))
            .map_err(|error| AppError::Other(error.to_string()))
        }

        fn isolator_mode(&mut self) -> Result<IsolatorMode, AppError> {
            Ok(self.isolator)
        }

        fn audio_devices(&mut self) -> Result<AudioDevicesResult, AppError> {
            Ok(AudioDevicesResult {
                generation: 1,
                devices: vec![],
            })
        }

        fn dvs_status(&mut self) -> Result<DvsStatusResult, AppError> {
            serde_json::from_value(json!({
                "dvs_enabled": false,
                "deck_a": fake_dvs("a"),
                "deck_b": fake_dvs("b")
            }))
            .map_err(|error| AppError::Other(error.to_string()))
        }

        fn dvs_telemetry(
            &mut self,
            deck: DeckId,
        ) -> Result<slktr_ipc::protocol::DvsTelemetryResult, AppError> {
            serde_json::from_value(json!({
                "deck": deck, "sequence": 1, "effective_mode": "int", "lock": "unlocked",
                "signal_quality": 0.0, "level_left_db": -90.0, "level_right_db": -90.0,
                "rpm": 0.0, "rate": 0.0, "pitch_percent": 0.0, "timecode_seconds": null,
                "raw_timecode_seconds": null, "phase_radians": 0.0, "phase_error": 0.0,
                "dropped_frames": 0, "relocks": 0, "scope": []
            }))
            .map_err(|error| AppError::Other(error.to_string()))
        }

        fn midi_status(&mut self) -> Result<MidiStatusResult, AppError> {
            serde_json::from_value(json!({
                "input_port": null, "wanted_input_port": null, "input_status": "disconnected",
                "output_port": null, "wanted_output_port": null, "output_status": "disconnected",
                "feedback_enabled": false, "soft_takeover": false, "active_preset": "Default",
                "binding_count": 0, "led_rule_count": 0, "dropped_in": 0, "dropped_out": 0,
                "learn_active": false
            }))
            .map_err(|error| AppError::Other(error.to_string()))
        }

        fn midi_targets(&mut self) -> Result<MidiTargetsResult, AppError> {
            Ok(MidiTargetsResult { targets: vec![] })
        }

        fn midi_monitor(&mut self, _after: Option<u64>) -> Result<MidiMonitorResult, AppError> {
            Ok(MidiMonitorResult {
                latest: 0,
                missed: 0,
                events: vec![],
            })
        }

        fn set_isolator_mode(&mut self, mode: IsolatorMode) -> Result<(), AppError> {
            self.isolator = mode;
            Ok(())
        }

        fn set_pickup(&mut self, _on: bool) -> Result<(), AppError> {
            Ok(())
        }

        fn set_audio(
            &mut self,
            _params: &slktr_ipc::protocol::AudioSetParams,
        ) -> Result<(), AppError> {
            Ok(())
        }

        fn reload_library(&mut self) -> Result<(), AppError> {
            Ok(())
        }
    }

    fn start_args(tests: Vec<String>, during_playback: bool) -> StartArgs {
        StartArgs {
            tests,
            person_agreed: true,
            during_playback_agreed: during_playback,
            has: vec![],
            turntable: None,
            needle: None,
            record: None,
            replace: false,
        }
    }

    fn phase(view: &Value) -> &str {
        view["phase"].as_str().unwrap_or("")
    }

    fn answer_ok(
        world: &TempWorld,
        app: &mut FakeApp,
        answer: Answer,
        text: Option<String>,
        from_person: bool,
    ) -> Value {
        answer_at(
            &world.store,
            app,
            AnswerArgs {
                answer,
                text,
                from_person,
            },
        )
        .unwrap()
    }

    fn first_change_test() -> &'static TestDef {
        let tests = catalog::TESTS;
        tests
            .iter()
            .find(|test| {
                test.steps.iter().any(|step| {
                    matches!(
                        step.kind,
                        StepKind::Change(
                            slktr_hwtest::Action::IsolatorSweep
                                | slktr_hwtest::Action::SetIsolator(_)
                        )
                    )
                })
            })
            .or_else(|| {
                tests.iter().find(|test| {
                    test.steps
                        .iter()
                        .any(|step| matches!(step.kind, StepKind::Change(_)))
                })
            })
            .expect("the catalog has a test that changes the isolator mode")
    }

    fn advance_to_consent(world: &TempWorld, app: &mut FakeApp, test: &'static TestDef) -> Value {
        let mut view = start_at(
            &world.store,
            &world.config,
            app,
            start_args(vec![test.id.to_owned()], true),
        )
        .unwrap();
        for _ in 0..40 {
            match phase(&view) {
                "consent" => return view,
                "do" => view = answer_ok(world, app, Answer::Next, None, true),
                "ask" => {
                    let index = view["step"].as_u64().unwrap_or(1) as usize - 1;
                    let answer = match test.steps.get(index).map(|step| step.kind) {
                        Some(StepKind::Ask {
                            good: YesNo::Yes, ..
                        }) => Answer::Yes,
                        _ => Answer::No,
                    };
                    view = answer_ok(world, app, answer, None, true);
                }
                "measuring" => view = wait_at(&world.store, app, 5).unwrap(),
                "step_failed" | "step_unclear" => {
                    let choice = view["choices"]
                        .as_array()
                        .and_then(|choices| {
                            choices
                                .iter()
                                .find(|choice| choice["input"]["input"] == "next")
                                .or_else(|| {
                                    choices
                                        .iter()
                                        .find(|choice| choice["input"]["input"] == "skip")
                                })
                                .or_else(|| choices.first())
                        })
                        .and_then(|choice| choice["input"]["input"].as_str())
                        .unwrap_or("skip");
                    let answer = match choice {
                        "next" => Answer::Next,
                        "yes" => Answer::Yes,
                        "again" => Answer::Again,
                        "back" => Answer::Back,
                        _ => Answer::Skip,
                    };
                    view = answer_ok(world, app, answer, None, true);
                }
                "note" => view = answer_ok(world, app, Answer::Note, Some(String::new()), true),
                other => panic!("unexpected phase {other}: {view}"),
            }
        }
        panic!("did not reach a consent step: {view}");
    }

    #[test]
    fn consent_hearing_and_playback_need_the_person() {
        // Consent without from person is refused.
        {
            let phase = Phase::Consent;
            for input in [Input::Yes, Input::Next] {
                let error =
                    require_person_for_consent(&phase, &input, AnsweredBy::Assistant).unwrap_err();
                match error {
                    ToolError::Failed(Failure { kind, message, .. }) => {
                        assert_eq!(kind, "refused");
                        assert!(message.contains("person must agree"), "{message}");
                    }
                    other => panic!("{other:?}"),
                }
                assert!(
                    require_person_for_consent(&phase, &input, AnsweredBy::PersonThroughAssistant)
                        .is_ok()
                );
                assert!(
                    require_person_for_consent(&phase, &Input::No, AnsweredBy::Assistant).is_ok()
                );
            }

            let world = TempWorld::new("consent");
            let mut app = FakeApp::new(true);
            let test = first_change_test();
            advance_to_consent(&world, &mut app, test);
            let before = view_at(&world.store).unwrap();
            let refused = answer_at(
                &world.store,
                &mut app,
                AnswerArgs {
                    answer: Answer::Yes,
                    text: None,
                    from_person: false,
                },
            )
            .unwrap_err();
            assert!(
                matches!(
                    refused,
                    ToolError::Failed(Failure {
                        kind: "refused",
                        ..
                    })
                ),
                "{refused:?}"
            );
            assert_eq!(view_at(&world.store).unwrap()["phase"], before["phase"]);
            let _ = finish_at(&world.store, &mut app, false);
        }
        // Assistant answer to an eye or ear question does not pass.
        {
            let world = TempWorld::new("assistant");
            let mut app = FakeApp::new(true);
            let test = catalog::TESTS
            .iter()
            .find(|test| {
                test.steps.iter().any(|step| {
                    matches!(step.kind, StepKind::Ask { question, good: YesNo::No } if question.to_lowercase().contains("click"))
                })
            })
            .expect("the catalog has the isolator click question");
            let mut view = start_at(
                &world.store,
                &world.config,
                &mut app,
                start_args(vec![test.id.to_owned()], true),
            )
            .unwrap();
            let mut answered_by_assistant = false;
            let mut outcome = None;
            for _ in 0..60 {
                match phase(&view) {
                    "do" => view = answer_ok(&world, &mut app, Answer::Next, None, true),
                    "consent" => view = answer_ok(&world, &mut app, Answer::Yes, None, true),
                    "measuring" => view = wait_at(&world.store, &mut app, 5).unwrap(),
                    "ask" => {
                        let question = view["question"].as_str().unwrap_or("").to_lowercase();
                        let index = view["step"].as_u64().unwrap_or(1) as usize - 1;
                        let good = match test.steps.get(index).map(|step| step.kind) {
                            Some(StepKind::Ask { good, .. }) => good,
                            _ => YesNo::No,
                        };
                        let answer = if good == YesNo::Yes {
                            Answer::Yes
                        } else {
                            Answer::No
                        };
                        let from_person = !(question.contains("click") && !answered_by_assistant);
                        if !from_person {
                            answered_by_assistant = true;
                        }
                        view = answer_ok(&world, &mut app, answer, None, from_person);
                    }
                    "step_failed" | "step_unclear" => {
                        let choice = view["choices"]
                            .as_array()
                            .and_then(|choices| {
                                choices
                                    .iter()
                                    .find(|choice| choice["input"]["input"] == "next")
                                    .or_else(|| {
                                        choices
                                            .iter()
                                            .find(|choice| choice["input"]["input"] == "skip")
                                    })
                                    .or_else(|| choices.first())
                            })
                            .and_then(|choice| choice["input"]["input"].as_str())
                            .unwrap_or("skip");
                        let answer = match choice {
                            "next" => Answer::Next,
                            "yes" => Answer::Yes,
                            "again" => Answer::Again,
                            "back" => Answer::Back,
                            _ => Answer::Skip,
                        };
                        view = answer_ok(&world, &mut app, answer, None, true);
                    }
                    "note" => {
                        view = answer_ok(&world, &mut app, Answer::Note, Some(String::new()), true)
                    }
                    "test_done" => {
                        outcome = view["result"]["outcome"].as_str().map(str::to_owned);
                        break;
                    }
                    "all_done" => break,
                    other => panic!("unexpected phase {other}: {view}"),
                }
            }
            assert!(answered_by_assistant, "the click question was not asked");
            let outcome = outcome.expect("the test finished with a result");
            assert_ne!(
                outcome, "passed",
                "an assistant's answer must never pass an eye or ear question"
            );
            assert_eq!(outcome, "not_sure");
            let _ = finish_at(&world.store, &mut app, false);
        }
        // Start is refused while a deck plays.
        {
            let world = TempWorld::new("busy");
            let mut app = FakeApp::new(true);
            let test = catalog::find("A3").expect("A3 needs no equipment");
            let error = start_at(
                &world.store,
                &world.config,
                &mut app,
                start_args(vec![test.id.to_owned()], false),
            )
            .unwrap_err();
            match error {
                ToolError::Failed(Failure { kind, message, .. }) => {
                    assert_eq!(kind, "busy");
                    assert!(message.contains("do not run equipment tests"), "{message}");
                }
                other => panic!("{other:?}"),
            }
            assert!(
                !world.store.dir.exists(),
                "a refused start must not create a session"
            );
            assert_eq!(view_at(&world.store).unwrap(), json!({ "active": false }));

            let started = start_at(
                &world.store,
                &world.config,
                &mut app,
                start_args(vec![test.id.to_owned()], true),
            )
            .unwrap();
            assert_eq!(started["active"], true);
            let _ = finish_at(&world.store, &mut app, false);
        }
    }

    #[test]
    fn calls_share_one_session_and_finish_asks_before_overwriting() {
        // Wait returns when the phase changes.
        {
            let world = TempWorld::new("wait");
            let mut app = FakeApp::new(true);
            let test = first_change_test();
            advance_to_consent(&world, &mut app, test);
            let after = answer_ok(&world, &mut app, Answer::Yes, None, true);
            if phase(&after) == "measuring" {
                let started = Instant::now();
                let waited = wait_at(&world.store, &mut app, 5).unwrap();
                assert_ne!(phase(&waited), "measuring", "{waited}");
                assert!(started.elapsed() < Duration::from_secs(5));
            } else {
                let waited = wait_at(&world.store, &mut app, 1).unwrap();
                assert_eq!(waited["phase"], after["phase"]);
            }
            let _ = finish_at(&world.store, &mut app, false);
        }
        // Finish returns pending changes and needs overwrite.
        {
            let world = TempWorld::new("finish");
            let mut app = FakeApp::new(true);
            let test = first_change_test();
            advance_to_consent(&world, &mut app, test);
            let after = answer_ok(&world, &mut app, Answer::Yes, None, true);
            if phase(&after) == "measuring" {
                let _ = wait_at(&world.store, &mut app, 5).unwrap();
            }
            // Simulate someone changing the isolator mode after the test changed it.
            let someone_else = if app.isolator == IsolatorMode::Club {
                IsolatorMode::Standard
            } else {
                IsolatorMode::Club
            };
            app.isolator = someone_else;
            let first = finish_at(&world.store, &mut app, false).unwrap();
            assert_eq!(first["restored"], json!([]), "{first}");
            assert!(
                !first["changed_since"].as_array().unwrap().is_empty(),
                "{first}"
            );
            assert!(
                !first["pending_changes"].as_array().unwrap().is_empty(),
                "{first}"
            );
            assert_eq!(app.isolator, someone_else);
            assert!(first["report"]["text"].is_string(), "{first}");

            let second = finish_at(&world.store, &mut app, true).unwrap();
            assert!(
                !second["restored"].as_array().unwrap().is_empty(),
                "{second}"
            );
            assert_eq!(second["pending_changes"], json!([]), "{second}");
            assert_eq!(app.isolator, IsolatorMode::SoundSystem);
        }
        // The store folder is not locked between calls.
        {
            let world = TempWorld::new("lock");
            let mut app = FakeApp::new(false);
            let first = list_at(&world.store, &mut app, &[]).unwrap();
            assert!(first["tests"].is_array(), "{first}");
            // The lock was released when the call returned.
            let held = Store::open(&world.store.dir).unwrap();
            drop(held);
            let second = list_at(&world.store, &mut app, &[]).unwrap();
            assert_eq!(first, second);
            // And a session call can follow another call.
            let test = catalog::find("A3").expect("A3 needs no equipment");
            let started = start_at(
                &world.store,
                &world.config,
                &mut app,
                start_args(vec![test.id.to_owned()], false),
            )
            .unwrap();
            assert_eq!(started["active"], true);
            assert_eq!(view_at(&world.store).unwrap()["active"], true);
            let _ = finish_at(&world.store, &mut app, false);
        }
    }
}
