//! Walks through the chosen tests one step at a time.

use crate::catalog;
use crate::checks::{CheckMemory, CheckState};
use crate::live::{App, AppError};
use crate::model::{
    Action, AnsweredBy, Gear, Outcome, ResultRecord, StepKind, StepRecord, TestDef, YesNo, utc_text,
};
use crate::store::Store;
use crate::undo::{UndoEntry, UndoList};
use serde::{Deserialize, Serialize};
use slktr_ipc::protocol::{AudioSetParams, IsolatorMode};
use std::collections::BTreeMap;

pub(crate) const SKIPPED_FINDING: &str = "Skipped.";

/// What the person or assistant chose. Each view lists the ones it accepts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "input", content = "text", rename_all = "snake_case")]
pub enum Input {
    /// Go on, or agree to a change.
    Next,
    Yes,
    No,
    NotSure,
    /// Do the step again.
    Again,
    Back,
    /// Skip this step. The test can no longer pass.
    Skip,
    /// Stop waiting for a measurement.
    StopWaiting,
    /// Free text for the report, or empty for none.
    Note(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    /// One plain letter, or `?`. Empty means just Enter.
    pub key: &'static str,
    pub input: Input,
    pub label: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Phase {
    /// Do something, then go on.
    Do,
    Ask {
        question: String,
    },
    /// SLKTR wants to change something.
    Consent,
    /// Call [`Engine::tick`] until the phase changes.
    Measuring {
        message: String,
        seconds_left: Option<u32>,
    },
    /// The step did not work.
    StepFailed {
        reason: String,
        help: Vec<String>,
    },
    /// The step could not tell, e.g. it ran out of time.
    StepUnclear {
        reason: String,
        help: Vec<String>,
    },
    /// The test failed or is unclear, and the person may add a note.
    Note,
    TestDone {
        result: Box<ResultRecord>,
    },
    /// No test is left.
    AllDone,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub test_id: String,
    pub title: String,
    pub summary: String,
    /// Test `number` of `of`, from 1.
    pub number: usize,
    pub of: usize,
    /// Step `step` of `steps`, from 1.
    pub step: usize,
    pub steps: usize,
    pub text: String,
    /// Something only this computer needs, such as the folder to choose. It can hold a path, so it
    /// never goes into a result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    pub expected: String,
    /// Findings of the steps so far, one sentence each, oldest first.
    pub findings: Vec<String>,
    #[serde(flatten)]
    pub phase: Phase,
    pub choices: Vec<Choice>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum ActionState {
    IsolatorSweep {
        original: IsolatorMode,
        current: IsolatorMode,
        next_index: usize,
        next_ms: u64,
        changes: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
#[derive(Default)]
pub(crate) enum Stage {
    #[default]
    Ready,
    Acting {
        action: Action,
        state: ActionState,
    },
    Measuring,
    Failed {
        reason: String,
        measured: BTreeMap<String, f64>,
        unclear: bool,
        answered_by: AnsweredBy,
    },
    Note,
    TestDone {
        result: Box<ResultRecord>,
    },
    AllDone,
}

/// Saved after every change, so a closed window loses nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub tests: Vec<String>,
    /// Index into `tests`.
    pub current: usize,
    pub step: usize,
    pub gear: Gear,
    pub records: Vec<StepRecord>,
    pub finished: Vec<(String, Outcome)>,
    #[serde(default)]
    pub(crate) stage: Stage,
    #[serde(default)]
    pub(crate) check: Option<CheckState>,
    #[serde(default)]
    pub(crate) action: Option<ActionState>,
    #[serde(default)]
    pub(crate) memory: CheckMemory,
    #[serde(default)]
    pub(crate) note: Option<String>,
    #[serde(default)]
    pub(crate) attempts: Vec<u32>,
    #[serde(default)]
    pub(crate) now_ms: u64,
    /// Set when Ask `Again` repeats an earlier Change or Check, to return to that Ask.
    #[serde(default)]
    pub(crate) return_to_ask: Option<usize>,
}

pub struct Engine {
    store: Store,
    session: Option<Session>,
}

enum ActionOutcome {
    Done {
        finding: String,
        measured: BTreeMap<String, f64>,
    },
    Acting(ActionState),
    Failed {
        reason: String,
        unclear: bool,
        measured: BTreeMap<String, f64>,
    },
}

impl ActionOutcome {
    fn failed(reason: impl Into<String>, unclear: bool) -> Self {
        Self::Failed {
            reason: reason.into(),
            unclear,
            measured: BTreeMap::new(),
        }
    }

    fn from_app(error: AppError) -> Self {
        let (reason, unclear, _) = map_app_error(error);
        Self::Failed {
            reason,
            unclear,
            measured: BTreeMap::new(),
        }
    }
}

impl Engine {
    /// Loads an unfinished session, if there is one.
    pub fn open(store: Store) -> Result<Self, String> {
        let loaded = store.session()?;
        let session = match loaded {
            Some(session) => {
                let valid = !matches!(session.stage, Stage::AllDone)
                    && !session.tests.is_empty()
                    && session.current < session.tests.len()
                    && catalog::find(&session.tests[session.current]).is_some();
                if valid {
                    Some(session)
                } else {
                    store.save_session(None)?;
                    None
                }
            }
            None => None,
        };
        Ok(Self { store, session })
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// Replaces any session. `tests` are IDs from the catalog, in the order to run.
    pub fn start(&mut self, tests: &[String], gear: Gear) -> Result<(), String> {
        let mut ids = Vec::with_capacity(tests.len());
        for id in tests {
            let def = catalog::find(id).ok_or_else(|| format!("Unknown test: {id}"))?;
            ids.push(def.id.to_string());
        }
        let session = if ids.is_empty() {
            Session {
                tests: ids,
                current: 0,
                step: 0,
                gear,
                records: Vec::new(),
                finished: Vec::new(),
                stage: Stage::AllDone,
                check: None,
                action: None,
                memory: CheckMemory::default(),
                note: None,
                attempts: Vec::new(),
                now_ms: 0,
                return_to_ask: None,
            }
        } else {
            let steps_len = catalog::find(&ids[0])
                .map(|def| def.steps.len())
                .unwrap_or(0);
            let mut attempts = vec![0u32; steps_len];
            if let Some(first) = attempts.first_mut() {
                *first = 1;
            }
            Session {
                tests: ids,
                current: 0,
                step: 0,
                gear,
                records: Vec::new(),
                finished: Vec::new(),
                stage: Stage::Ready,
                check: None,
                action: None,
                memory: CheckMemory::default(),
                note: None,
                attempts,
                now_ms: 0,
                return_to_ask: None,
            }
        };
        self.store.save_session(Some(&session))?;
        self.session = Some(session);
        Ok(())
    }

    /// `None` without a session.
    pub fn view(&self) -> Option<View> {
        let session = self.session.as_ref()?;
        let of = session.tests.len();
        if matches!(session.stage, Stage::AllDone)
            || session.current >= of
            || session.tests.is_empty()
        {
            return Some(View {
                test_id: String::new(),
                title: String::new(),
                summary: String::new(),
                number: of,
                of,
                step: 0,
                steps: 0,
                text: String::new(),
                hint: None,
                expected: String::new(),
                findings: Vec::new(),
                phase: Phase::AllDone,
                choices: Vec::new(),
            });
        }
        let def = catalog::find(&session.tests[session.current])?;
        let step_index = session.step.min(def.steps.len().saturating_sub(1));
        let step = def.steps.get(step_index)?;
        let findings = session
            .records
            .iter()
            .map(|record| record.finding.clone())
            .collect();
        let (phase, choices) = match &session.stage {
            Stage::Ready => match step.kind {
                StepKind::Do => {
                    let mut choices = vec![Choice {
                        key: "",
                        input: Input::Next,
                        label: "done",
                    }];
                    if step_index > 0 {
                        choices.push(Choice {
                            key: "b",
                            input: Input::Back,
                            label: "back",
                        });
                    }
                    choices.push(Choice {
                        key: "s",
                        input: Input::Skip,
                        label: "skip",
                    });
                    (Phase::Do, choices)
                }
                StepKind::Ask { question, .. } => (
                    Phase::Ask {
                        question: question.en().to_string(),
                    },
                    ask_choices(step_index),
                ),
                StepKind::Change(_) => (
                    Phase::Consent,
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
                    ],
                ),
                StepKind::Check(_) => (
                    Phase::Measuring {
                        message: "SLKTR is getting ready.".into(),
                        seconds_left: None,
                    },
                    measuring_choices(),
                ),
            },
            Stage::Measuring => {
                if let Some(check) = &session.check {
                    (
                        Phase::Measuring {
                            message: check.message(),
                            seconds_left: check.seconds_left(),
                        },
                        measuring_choices(),
                    )
                } else {
                    (
                        Phase::Measuring {
                            message: "Changing the isolator mode.".into(),
                            seconds_left: None,
                        },
                        Vec::new(),
                    )
                }
            }
            Stage::Acting { .. } => (
                Phase::Measuring {
                    message: "Changing the isolator mode.".into(),
                    seconds_left: None,
                },
                Vec::new(),
            ),
            Stage::Failed {
                reason,
                unclear,
                answered_by: _,
                measured: _,
            } => {
                let help = step_help(step);
                if *unclear {
                    (
                        Phase::StepUnclear {
                            reason: reason.clone(),
                            help,
                        },
                        retry_choices(),
                    )
                } else {
                    (
                        Phase::StepFailed {
                            reason: reason.clone(),
                            help,
                        },
                        retry_choices(),
                    )
                }
            }
            Stage::Note => (
                Phase::Note,
                vec![Choice {
                    key: "",
                    input: Input::Note(String::new()),
                    label: "skip the note",
                }],
            ),
            Stage::TestDone { result } => (
                Phase::TestDone {
                    result: result.clone(),
                },
                vec![Choice {
                    key: "c",
                    input: Input::Next,
                    label: if session.current + 1 < of {
                        "next test"
                    } else {
                        "finish"
                    },
                }],
            ),
            Stage::AllDone => (Phase::AllDone, Vec::new()),
        };
        Some(View {
            test_id: def.id.to_string(),
            title: def.title.en().to_string(),
            summary: def.summary.en().to_string(),
            number: session.current + 1,
            of,
            step: step_index + 1,
            steps: def.steps.len(),
            text: step.text.en().to_string(),
            hint: self.hint(&def.steps[..=step_index]),
            expected: step.expected.en().to_string(),
            findings,
            phase,
            choices,
        })
    }

    /// Takes a choice of the current view. Anything else is an error and changes nothing.
    pub fn input(
        &mut self,
        app: &mut dyn App,
        input: Input,
        by: AnsweredBy,
    ) -> Result<View, String> {
        let view = self
            .view()
            .ok_or_else(|| "No test session is open.".to_string())?;
        let now = app.now_ms();
        let store = &self.store;
        let session = self
            .session
            .as_mut()
            .ok_or_else(|| "No test session is open.".to_string())?;
        session.now_ms = now;
        let phase = view.phase.clone();
        let def = current_def(session)?;
        let step_index = session.step;
        let step = def
            .steps
            .get(step_index)
            .cloned()
            .ok_or_else(|| "The step is out of range.".to_string())?;

        match phase {
            Phase::Do => match input {
                Input::Next => {
                    finalize_current_step(
                        session,
                        Outcome::Passed,
                        "Done.".into(),
                        by,
                        BTreeMap::new(),
                    );
                    advance(session, store, app, now)?;
                }
                Input::Back => {
                    if step_index == 0 {
                        return Err("There is no earlier step.".into());
                    }
                    go_to_step(session, store, step_index - 1, &def, app, now)?;
                }
                Input::Skip => {
                    finalize_current_step(
                        session,
                        Outcome::NotSure,
                        SKIPPED_FINDING.into(),
                        by,
                        BTreeMap::new(),
                    );
                    advance(session, store, app, now)?;
                }
                other => return Err(format!("That input is not accepted here: {other:?}")),
            },
            Phase::Ask { .. } => match step.kind {
                StepKind::Ask { good, question } => match input {
                    Input::Yes | Input::No => {
                        let yes = matches!(input, Input::Yes);
                        let finding = answered(question.en(), if yes { "Yes" } else { "No" });
                        if by == AnsweredBy::Assistant {
                            finalize_current_step(
                                session,
                                Outcome::NotSure,
                                finding,
                                by,
                                BTreeMap::new(),
                            );
                            advance(session, store, app, now)?;
                        } else {
                            let passed = (good == YesNo::Yes) == yes;
                            if passed {
                                finalize_current_step(
                                    session,
                                    Outcome::Passed,
                                    finding,
                                    by,
                                    BTreeMap::new(),
                                );
                                advance(session, store, app, now)?;
                            } else {
                                fail_session(session, finding, BTreeMap::new(), false, by);
                            }
                        }
                    }
                    Input::NotSure => {
                        finalize_current_step(
                            session,
                            Outcome::NotSure,
                            answered(question.en(), "Not sure"),
                            by,
                            BTreeMap::new(),
                        );
                        advance(session, store, app, now)?;
                    }
                    Input::Again => {
                        if let Some(previous) = last_change_or_check(&def, step_index) {
                            session.step = previous;
                            session.stage = Stage::Ready;
                            session.check = None;
                            session.action = None;
                            session.return_to_ask = Some(step_index);
                            begin_attempt(session, def.steps.len());
                            start_pending_check(session, store, app, now);
                        }
                    }
                    Input::Back => {
                        if step_index == 0 {
                            return Err("There is no earlier step.".into());
                        }
                        go_to_step(session, store, step_index - 1, &def, app, now)?;
                    }
                    Input::Skip => {
                        finalize_current_step(
                            session,
                            Outcome::NotSure,
                            SKIPPED_FINDING.into(),
                            by,
                            BTreeMap::new(),
                        );
                        advance(session, store, app, now)?;
                    }
                    other => {
                        return Err(format!("That input is not accepted here: {other:?}"));
                    }
                },
                _ => return Err("That input is not accepted here.".into()),
            },
            Phase::Consent => match input {
                Input::Yes => {
                    let action = match step.kind {
                        StepKind::Change(action) => action,
                        _ => return Err("That input is not accepted here.".into()),
                    };
                    match run_action_start(session, store, app, action, now) {
                        ActionOutcome::Done { finding, measured } => {
                            finalize_current_step(
                                session,
                                Outcome::Passed,
                                finding,
                                AnsweredBy::Slktr,
                                measured,
                            );
                            advance(session, store, app, now)?;
                        }
                        ActionOutcome::Acting(state) => {
                            session.action = Some(state.clone());
                            session.stage = Stage::Acting { action, state };
                        }
                        ActionOutcome::Failed {
                            reason,
                            unclear,
                            measured,
                        } => {
                            fail_session(session, reason, measured, unclear, AnsweredBy::Slktr);
                        }
                    }
                }
                Input::No => {
                    finalize_current_step(
                        session,
                        Outcome::NotSure,
                        SKIPPED_FINDING.into(),
                        by,
                        BTreeMap::new(),
                    );
                    advance(session, store, app, now)?;
                }
                other => return Err(format!("That input is not accepted here: {other:?}")),
            },
            Phase::Measuring { .. } => match input {
                Input::StopWaiting => {
                    if session.check.is_none() {
                        return Err("The action cannot be stopped.".into());
                    }
                    session.check = None;
                    fail_session(
                        session,
                        "You stopped waiting.".into(),
                        BTreeMap::new(),
                        true,
                        AnsweredBy::Slktr,
                    );
                }
                other => return Err(format!("That input is not accepted here: {other:?}")),
            },
            Phase::StepFailed { .. } | Phase::StepUnclear { .. } => match input {
                Input::Again => {
                    session.stage = Stage::Ready;
                    session.check = None;
                    session.action = None;
                    begin_attempt(session, def.steps.len());
                    start_pending_check(session, store, app, now);
                }
                Input::Next => {
                    let (reason, measured, unclear, answered_by) = match &session.stage {
                        Stage::Failed {
                            reason,
                            measured,
                            unclear,
                            answered_by,
                        } => (reason.clone(), measured.clone(), *unclear, *answered_by),
                        _ => return Err("The step is not failed.".into()),
                    };
                    finalize_current_step(
                        session,
                        if unclear {
                            Outcome::NotSure
                        } else {
                            Outcome::Failed
                        },
                        reason,
                        answered_by,
                        measured,
                    );
                    advance(session, store, app, now)?;
                }
                other => return Err(format!("That input is not accepted here: {other:?}")),
            },
            Phase::Note => match input {
                Input::Note(text) => {
                    let trimmed = text.trim();
                    session.note = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    };
                    finish_from_note(session, store, now)?;
                }
                Input::Next => {
                    session.note = None;
                    finish_from_note(session, store, now)?;
                }
                other => return Err(format!("That input is not accepted here: {other:?}")),
            },
            Phase::TestDone { .. } => match input {
                Input::Next => {
                    next_test(session, store, app, now)?;
                }
                other => return Err(format!("That input is not accepted here: {other:?}")),
            },
            Phase::AllDone => return Err("All tests are finished.".into()),
        }
        store.save_session(Some(session))?;
        self.view()
            .ok_or_else(|| "No test session is open.".to_string())
    }

    /// Takes one measurement. Quick; call it about four times a second while measuring.
    pub fn tick(&mut self, app: &mut dyn App) -> Result<View, String> {
        let now = app.now_ms();
        let store = &self.store;
        let session = self
            .session
            .as_mut()
            .ok_or_else(|| "No test session is open.".to_string())?;
        // The window was closed or the computer slept during a measurement. Its time limit says
        // nothing now, so measure again.
        let paused = now.saturating_sub(session.now_ms) > LONG_PAUSE_MS;
        if paused && session.now_ms > 0 && matches!(session.stage, Stage::Measuring) {
            session.check = None;
            session.stage = Stage::Ready;
        }
        session.now_ms = now;
        let mut dirty = false;
        match session.stage.clone() {
            Stage::Ready => {
                if let Ok(def) = current_def(session)
                    && let Some(step) = def.steps.get(session.step)
                    && matches!(step.kind, StepKind::Check(_))
                {
                    start_pending_check(session, store, app, now);
                    dirty = true;
                }
                if matches!(session.stage, Stage::Measuring) {
                    tick_check(session, store, app, now)?;
                    dirty = true;
                }
            }
            Stage::Measuring => {
                tick_check(session, store, app, now)?;
                dirty = true;
            }
            Stage::Acting { .. } => {
                tick_acting(session, store, app, now)?;
                dirty = true;
            }
            _ => {}
        }
        if dirty {
            store.save_session(Some(session))?;
        }
        self.view()
            .ok_or_else(|| "No test session is open.".to_string())
    }

    fn hint(&self, steps: &[crate::model::Step]) -> Option<String> {
        let (last, earlier) = steps.split_last()?;
        let moved = |step: &crate::model::Step| {
            matches!(step.kind, StepKind::Change(Action::MoveTestTracks))
        };
        (matches!(last.kind, StepKind::Do) && earlier.iter().any(moved)).then(|| {
            format!(
                "Choose this folder: {}",
                crate::sandbox::moved_folder(&self.store).display()
            )
        })
    }

    /// Call after changes were put back in the middle of a test. A test that already changed
    /// something starts again from its first step; its later steps would measure the wrong thing.
    pub fn restart_if_changed(&mut self) -> Result<bool, String> {
        let Some(session) = self.session.as_mut() else {
            return Ok(false);
        };
        let def = current_def(session)?;
        let open = !matches!(
            session.stage,
            Stage::Note | Stage::TestDone { .. } | Stage::AllDone
        );
        let reached = &def.steps[..(session.step + 1).min(def.steps.len())];
        let changed = |step: &crate::model::Step| matches!(step.kind, StepKind::Change(_));
        if !open || !reached.iter().any(changed) {
            return Ok(false);
        }
        reset_test(session, def.steps.len());
        self.store.save_session(Some(session))?;
        Ok(true)
    }

    /// Ends the session. Finished tests keep their results, the current one stays unfinished.
    pub fn end(&mut self) -> Result<(), String> {
        self.session = None;
        self.store.save_session(None)
    }
}

/// How long a measurement may go without a look before it starts again.
const LONG_PAUSE_MS: u64 = 180_000;

fn answered(question: &str, answer: &str) -> String {
    format!("{question} {answer}.")
}

/// `after 0 seconds` says nothing, and `1 seconds` reads badly.
fn tidy(finding: &str) -> String {
    finding
        .replace(" after 0 seconds", "")
        .replace(" 1 seconds", " 1 second")
}

fn reset_test(session: &mut Session, steps: usize) {
    session.step = 0;
    session.records.clear();
    session.check = None;
    session.action = None;
    session.memory = CheckMemory::default();
    session.note = None;
    session.stage = Stage::Ready;
    session.return_to_ask = None;
    session.attempts = vec![0u32; steps];
    if let Some(first) = session.attempts.first_mut() {
        *first = 1;
    }
}

fn current_def(session: &Session) -> Result<TestDef, String> {
    let id = session
        .tests
        .get(session.current)
        .ok_or_else(|| "No test is current.".to_string())?;
    catalog::find(id)
        .copied()
        .ok_or_else(|| "The test session has an unknown test.".to_string())
}

fn ask_choices(step_index: usize) -> Vec<Choice> {
    let mut choices = vec![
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
            label: "again",
        },
    ];
    if step_index > 0 {
        choices.push(Choice {
            key: "b",
            input: Input::Back,
            label: "back",
        });
    }
    choices.push(Choice {
        key: "s",
        input: Input::Skip,
        label: "skip",
    });
    choices
}

fn retry_choices() -> Vec<Choice> {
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

fn measuring_choices() -> Vec<Choice> {
    vec![Choice {
        key: "",
        input: Input::StopWaiting,
        label: "stop waiting",
    }]
}

fn step_help(step: &crate::model::Step) -> Vec<String> {
    step.help.iter().map(|line| line.en().to_string()).collect()
}

fn map_app_error(error: AppError) -> (String, bool, AnsweredBy) {
    match error {
        AppError::Refused(reason) => (reason, false, AnsweredBy::Slktr),
        AppError::NotRunning => (
            "SLKTR closed or stopped answering.".into(),
            true,
            AnsweredBy::Slktr,
        ),
        AppError::TooOld => (
            "This SLKTR is too old for the test suite.".into(),
            true,
            AnsweredBy::Slktr,
        ),
        AppError::Other(_) => (
            "SLKTR could not answer this check.".into(),
            true,
            AnsweredBy::Slktr,
        ),
    }
}

fn fail_session(
    session: &mut Session,
    reason: String,
    measured: BTreeMap<String, f64>,
    unclear: bool,
    answered_by: AnsweredBy,
) {
    session.check = None;
    session.action = None;
    session.stage = Stage::Failed {
        reason,
        measured,
        unclear,
        answered_by,
    };
}

fn begin_attempt(session: &mut Session, steps_len: usize) {
    if session.attempts.len() < steps_len {
        session.attempts.resize(steps_len, 0);
    }
    if let Some(count) = session.attempts.get_mut(session.step) {
        *count = count.saturating_add(1);
    }
}

fn finalize_current_step(
    session: &mut Session,
    outcome: Outcome,
    finding: String,
    by: AnsweredBy,
    measured: BTreeMap<String, f64>,
) {
    let index = session.step;
    let attempts = session.attempts.get(index).copied().unwrap_or(1).max(1);
    let record = StepRecord {
        step: index,
        outcome,
        finding,
        answered_by: by,
        attempts,
        measured,
    };
    if index < session.records.len() {
        session.records[index] = record;
    } else {
        while session.records.len() < index {
            session.records.push(empty_record(session.records.len()));
        }
        session.records.push(record);
    }
    session.check = None;
    session.action = None;
    session.stage = Stage::Ready;
}

fn empty_record(step: usize) -> StepRecord {
    StepRecord {
        step,
        outcome: Outcome::NotSure,
        finding: "Not done.".into(),
        answered_by: AnsweredBy::Slktr,
        attempts: 1,
        measured: BTreeMap::new(),
    }
}

fn outcome_for(records: &[StepRecord], step_count: usize) -> Outcome {
    if records.len() < step_count || step_count == 0 {
        return Outcome::NotSure;
    }
    let steps = &records[..step_count];
    if steps.iter().any(|record| record.outcome == Outcome::Failed) {
        return Outcome::Failed;
    }
    if steps.iter().all(|record| record.finding == SKIPPED_FINDING) {
        return Outcome::NotTested;
    }
    if steps.iter().any(|record| record.outcome != Outcome::Passed) {
        return Outcome::NotSure;
    }
    Outcome::Passed
}

fn last_change_or_check(def: &TestDef, step_index: usize) -> Option<usize> {
    (0..step_index).rev().find(|&index| {
        matches!(
            def.steps[index].kind,
            StepKind::Change(_) | StepKind::Check(_)
        )
    })
}

fn go_to_step(
    session: &mut Session,
    store: &Store,
    index: usize,
    def: &TestDef,
    app: &mut dyn App,
    now: u64,
) -> Result<(), String> {
    session.records.truncate(index);
    session.step = index;
    session.stage = Stage::Ready;
    session.check = None;
    session.action = None;
    session.return_to_ask = None;
    begin_attempt(session, def.steps.len());
    start_pending_check(session, store, app, now);
    Ok(())
}

fn start_pending_check(session: &mut Session, store: &Store, app: &mut dyn App, now: u64) {
    let Ok(def) = current_def(session) else {
        return;
    };
    let Some(step) = def.steps.get(session.step) else {
        return;
    };
    let StepKind::Check(check) = step.kind else {
        return;
    };
    let mut memory = std::mem::take(&mut session.memory);
    let result = CheckState::start(check, app, &mut memory, now, store);
    session.memory = memory;
    match result {
        Ok(state) => {
            session.check = Some(state);
            session.stage = Stage::Measuring;
        }
        Err(error) => {
            let (reason, unclear, by) = map_app_error(error);
            fail_session(session, reason, BTreeMap::new(), unclear, by);
        }
    }
}

fn advance(
    session: &mut Session,
    store: &Store,
    app: &mut dyn App,
    now: u64,
) -> Result<(), String> {
    let def = current_def(session)?;
    if let Some(target) = session.return_to_ask.take()
        && target < def.steps.len()
        && session.step < target
    {
        session.step = target;
        session.stage = Stage::Ready;
        session.check = None;
        session.action = None;
        begin_attempt(session, def.steps.len());
        return Ok(());
    }
    if session.step + 1 < def.steps.len() {
        session.step += 1;
        session.stage = Stage::Ready;
        session.check = None;
        session.action = None;
        begin_attempt(session, def.steps.len());
        start_pending_check(session, store, app, now);
    } else {
        finish_test(session, store, now)?;
    }
    Ok(())
}

fn finish_test(session: &mut Session, store: &Store, now: u64) -> Result<(), String> {
    let def = current_def(session)?;
    let outcome = outcome_for(&session.records, def.steps.len());
    let result = ResultRecord {
        id: def.id.to_string(),
        outcome,
        finished: utc_text(now / 1000),
        gear: session.gear.clone(),
        steps: session.records.clone(),
        note: session.note.clone(),
    };
    if matches!(outcome, Outcome::Failed | Outcome::NotSure) {
        session.stage = Stage::Note;
        session.note = None;
    } else {
        complete_result(session, store, result)?;
    }
    Ok(())
}

fn complete_result(
    session: &mut Session,
    store: &Store,
    result: ResultRecord,
) -> Result<(), String> {
    store.add_result(&result)?;
    session.finished.push((result.id.clone(), result.outcome));
    session.stage = Stage::TestDone {
        result: Box::new(result),
    };
    Ok(())
}

fn finish_from_note(session: &mut Session, store: &Store, now: u64) -> Result<(), String> {
    let def = current_def(session)?;
    let outcome = outcome_for(&session.records, def.steps.len());
    let result = ResultRecord {
        id: def.id.to_string(),
        outcome,
        finished: utc_text(now / 1000),
        gear: session.gear.clone(),
        steps: session.records.clone(),
        note: session.note.clone(),
    };
    complete_result(session, store, result)
}

fn next_test(
    session: &mut Session,
    store: &Store,
    app: &mut dyn App,
    now: u64,
) -> Result<(), String> {
    let next = session.current + 1;
    if next >= session.tests.len() {
        session.stage = Stage::AllDone;
        session.check = None;
        session.action = None;
        session.note = None;
        return Ok(());
    }
    let def = catalog::find(&session.tests[next])
        .copied()
        .ok_or_else(|| "The test session has an unknown test.".to_string())?;
    session.current = next;
    reset_test(session, def.steps.len());
    start_pending_check(session, store, app, now);
    Ok(())
}

fn tick_check(
    session: &mut Session,
    store: &Store,
    app: &mut dyn App,
    now: u64,
) -> Result<(), String> {
    let Some(mut state) = session.check.take() else {
        return Ok(());
    };
    let mut memory = std::mem::take(&mut session.memory);
    let result = state.tick(app, now, &mut memory, store);
    session.memory = memory;
    match result {
        Err(error) => {
            let (reason, unclear, by) = map_app_error(error);
            fail_session(session, reason, BTreeMap::new(), unclear, by);
        }
        Ok(None) => {
            session.check = Some(state);
        }
        Ok(Some(mut result)) => {
            result.finding = tidy(&result.finding);
            session.check = None;
            session.action = None;
            if result.outcome == Outcome::Passed {
                finalize_current_step(
                    session,
                    Outcome::Passed,
                    result.finding,
                    AnsweredBy::Slktr,
                    result.measured,
                );
                advance(session, store, app, now)?;
            } else {
                let unclear = result.outcome == Outcome::NotSure;
                session.stage = Stage::Failed {
                    reason: result.finding,
                    measured: result.measured,
                    unclear,
                    answered_by: AnsweredBy::Slktr,
                };
            }
        }
    }
    Ok(())
}

fn tick_acting(
    session: &mut Session,
    store: &Store,
    app: &mut dyn App,
    now: u64,
) -> Result<(), String> {
    let Some(state) = session.action.take() else {
        return Ok(());
    };
    match state {
        ActionState::IsolatorSweep {
            original,
            current,
            next_index,
            next_ms,
            changes,
        } => {
            if now < next_ms {
                session.action = Some(ActionState::IsolatorSweep {
                    original,
                    current,
                    next_index,
                    next_ms,
                    changes,
                });
                return Ok(());
            }
            let sequence = [
                IsolatorMode::Club,
                IsolatorMode::Standard,
                IsolatorMode::SoundSystem,
            ];
            let restore = next_index >= sequence.len();
            let target = if restore {
                original
            } else {
                sequence[next_index]
            };
            let undo = UndoList::new(store);
            if undo
                .record(UndoEntry::IsolatorMode {
                    before: current,
                    after: target,
                })
                .is_err()
            {
                fail_session(
                    session,
                    "The change could not be saved first, so it was not made.".into(),
                    BTreeMap::new(),
                    false,
                    AnsweredBy::Slktr,
                );
                return Ok(());
            }
            if let Err(error) = app.set_isolator_mode(target) {
                let _ = undo.record(UndoEntry::IsolatorMode {
                    before: current,
                    after: current,
                });
                let (reason, unclear, by) = map_app_error(error);
                fail_session(session, reason, BTreeMap::new(), unclear, by);
                return Ok(());
            }
            if restore {
                let mut measured = BTreeMap::new();
                measured.insert("changes".into(), f64::from(changes));
                finalize_current_step(
                    session,
                    Outcome::Passed,
                    "The isolator mode was changed and put back.".into(),
                    AnsweredBy::Slktr,
                    measured,
                );
                advance(session, store, app, now)?;
            } else {
                let next = ActionState::IsolatorSweep {
                    original,
                    current: target,
                    next_index: next_index + 1,
                    next_ms: now.saturating_add(2000),
                    changes: changes + 1,
                };
                session.action = Some(next.clone());
                session.stage = Stage::Acting {
                    action: Action::IsolatorSweep,
                    state: next,
                };
            }
        }
    }
    Ok(())
}

fn run_action_start(
    session: &mut Session,
    store: &Store,
    app: &mut dyn App,
    action: Action,
    now: u64,
) -> ActionOutcome {
    let _ = session;
    let undo = UndoList::new(store);
    match action {
        Action::IsolatorSweep => {
            let original = match app.isolator_mode() {
                Ok(mode) => mode,
                Err(error) => return ActionOutcome::from_app(error),
            };
            if undo
                .record(UndoEntry::IsolatorMode {
                    before: original,
                    after: IsolatorMode::Club,
                })
                .is_err()
            {
                return ActionOutcome::failed(
                    "The change could not be saved first, so it was not made.",
                    false,
                );
            }
            if let Err(error) = app.set_isolator_mode(IsolatorMode::Club) {
                let _ = undo.record(UndoEntry::IsolatorMode {
                    before: original,
                    after: original,
                });
                return ActionOutcome::from_app(error);
            }
            ActionOutcome::Acting(ActionState::IsolatorSweep {
                original,
                current: IsolatorMode::Club,
                next_index: 1,
                next_ms: now.saturating_add(2000),
                changes: 1,
            })
        }
        Action::SetIsolator(mode) => {
            let current = match app.isolator_mode() {
                Ok(value) => value,
                Err(error) => return ActionOutcome::from_app(error),
            };
            if current == mode {
                let mut measured = BTreeMap::new();
                measured.insert("changes".into(), 0.0);
                return ActionOutcome::Done {
                    finding: format!("The isolator mode is already {}.", mode_name(mode)),
                    measured,
                };
            }
            if undo
                .record(UndoEntry::IsolatorMode {
                    before: current,
                    after: mode,
                })
                .is_err()
            {
                return ActionOutcome::failed(
                    "The change could not be saved first, so it was not made.",
                    false,
                );
            }
            if let Err(error) = app.set_isolator_mode(mode) {
                let _ = undo.record(UndoEntry::IsolatorMode {
                    before: current,
                    after: current,
                });
                return ActionOutcome::from_app(error);
            }
            let mut measured = BTreeMap::new();
            measured.insert("changes".into(), 1.0);
            ActionOutcome::Done {
                finding: format!("The isolator mode is now {}.", mode_name(mode)),
                measured,
            }
        }
        Action::SmallBuffer => {
            let status = match app.status() {
                Ok(value) => value,
                Err(error) => return ActionOutcome::from_app(error),
            };
            let Some(audio) = &status.audio else {
                return ActionOutcome::failed(
                    "This SLKTR is too old and does not report the sound buffer.",
                    true,
                );
            };
            if audio.output_id.is_none() && audio.output.is_none() {
                return ActionOutcome::failed("SLKTR did not report a sound output.", true);
            }
            let devices = match app.audio_devices() {
                Ok(value) => value,
                Err(error) => return ActionOutcome::from_app(error),
            };
            let device = devices.devices.iter().find(|device| {
                if let Some(id) = &audio.output_id {
                    device.id == *id
                } else if let Some(name) = &audio.output {
                    device.name == *name
                } else {
                    device.default_output
                }
            });
            let Some(device) = device else {
                return ActionOutcome::failed(
                    "The sound output device was not found in the device list.",
                    true,
                );
            };
            let max = device.buffer_frames_max;
            let mut smallest = device.buffer_frames_min.unwrap_or(64).max(64);
            if let Some(max) = max
                && smallest > max
            {
                if max >= 64 {
                    smallest = max;
                } else {
                    return ActionOutcome::failed(
                        "The sound output does not support a buffer of 64 frames or more.",
                        true,
                    );
                }
            }
            let Some(before) = audio.buffer_frames else {
                return ActionOutcome::failed(
                    "SLKTR did not report the current sound buffer, so it cannot be put back.",
                    true,
                );
            };
            if before == smallest {
                let mut measured = BTreeMap::new();
                measured.insert("buffer_frames".into(), f64::from(smallest));
                return ActionOutcome::Done {
                    finding: format!("The sound buffer is already {smallest} frames."),
                    measured,
                };
            }
            if undo
                .record(UndoEntry::Buffer {
                    before,
                    after: smallest,
                    device: audio.output.clone(),
                })
                .is_err()
            {
                return ActionOutcome::failed(
                    "The change could not be saved first, so it was not made.",
                    false,
                );
            }
            let params = AudioSetParams {
                buffer_frames: Some(smallest),
                ..Default::default()
            };
            if let Err(error) = app.set_audio(&params) {
                let _ = undo.record(UndoEntry::Buffer {
                    before,
                    after: before,
                    device: audio.output.clone(),
                });
                return ActionOutcome::from_app(error);
            }
            let mut measured = BTreeMap::new();
            measured.insert("buffer_frames".into(), f64::from(smallest));
            ActionOutcome::Done {
                finding: format!("The sound buffer was set to {smallest} frames."),
                measured,
            }
        }
        Action::NormalBuffer => {
            let pending = match undo.pending() {
                Ok(entries) => entries,
                Err(_) => {
                    return ActionOutcome::failed("The saved changes could not be read.", true);
                }
            };
            let target = pending.iter().find_map(|entry| match entry {
                UndoEntry::Buffer { before, .. } => Some(*before),
                _ => None,
            });
            let Some(target) = target else {
                return ActionOutcome::failed(
                    "There is no earlier sound buffer to put back.",
                    true,
                );
            };
            let status = match app.status() {
                Ok(value) => value,
                Err(error) => return ActionOutcome::from_app(error),
            };
            let Some(audio) = &status.audio else {
                return ActionOutcome::failed(
                    "This SLKTR is too old and does not report the sound buffer.",
                    true,
                );
            };
            let Some(current) = audio.buffer_frames else {
                return ActionOutcome::failed(
                    "This SLKTR is too old and does not report the sound buffer.",
                    true,
                );
            };
            if current == target {
                let mut measured = BTreeMap::new();
                measured.insert("buffer_frames".into(), f64::from(target));
                return ActionOutcome::Done {
                    finding: format!("The sound buffer is already {target} frames."),
                    measured,
                };
            }
            if undo
                .record(UndoEntry::Buffer {
                    before: current,
                    after: target,
                    device: audio.output.clone(),
                })
                .is_err()
            {
                return ActionOutcome::failed(
                    "The change could not be saved first, so it was not made.",
                    false,
                );
            }
            let params = AudioSetParams {
                buffer_frames: Some(target),
                ..Default::default()
            };
            if let Err(error) = app.set_audio(&params) {
                let _ = undo.record(UndoEntry::Buffer {
                    before: current,
                    after: current,
                    device: audio.output.clone(),
                });
                return ActionOutcome::from_app(error);
            }
            let mut measured = BTreeMap::new();
            measured.insert("buffer_frames".into(), f64::from(target));
            ActionOutcome::Done {
                finding: format!("The sound buffer was put back to {target} frames."),
                measured,
            }
        }
        Action::PickupOn | Action::PickupOff => {
            let status = match app.midi_status() {
                Ok(value) => value,
                Err(error) => return ActionOutcome::from_app(error),
            };
            let before = status.soft_takeover;
            let after = matches!(action, Action::PickupOn);
            if before == after {
                let mut measured = BTreeMap::new();
                measured.insert("changes".into(), 0.0);
                return ActionOutcome::Done {
                    finding: if after {
                        "PICKUP was already on.".to_string()
                    } else {
                        "PICKUP was already off.".to_string()
                    },
                    measured,
                };
            }
            if undo.record(UndoEntry::Pickup { before, after }).is_err() {
                return ActionOutcome::failed(
                    "The change could not be saved first, so it was not made.",
                    false,
                );
            }
            if let Err(error) = app.set_pickup(after) {
                let _ = undo.record(UndoEntry::Pickup {
                    before,
                    after: before,
                });
                return ActionOutcome::from_app(error);
            }
            let mut measured = BTreeMap::new();
            measured.insert("changes".into(), 1.0);
            ActionOutcome::Done {
                finding: if after {
                    "PICKUP was turned on.".to_string()
                } else {
                    "PICKUP was turned off.".to_string()
                },
                measured,
            }
        }
        Action::AddTestTracks | Action::MoveTestTracks | Action::RemoveTestTracks => {
            // The sandbox records its own undo entry before it changes anything.
            let result = match action {
                Action::AddTestTracks => crate::sandbox::add(store, app),
                Action::MoveTestTracks => crate::sandbox::move_folder(store, app),
                Action::RemoveTestTracks => crate::sandbox::remove(store, app),
                _ => unreachable!(),
            };
            match result {
                Ok(()) => {
                    let mut measured = BTreeMap::new();
                    measured.insert("changes".into(), 1.0);
                    let finding = match action {
                        Action::AddTestTracks => "The test tracks were added.",
                        Action::MoveTestTracks => "The test folder was moved.",
                        Action::RemoveTestTracks => "The test tracks were removed.",
                        _ => "",
                    };
                    ActionOutcome::Done {
                        finding: finding.to_string(),
                        measured,
                    }
                }
                Err(_) => ActionOutcome::failed("SLKTR could not change its test folder.", false),
            }
        }
    }
}

fn mode_name(mode: IsolatorMode) -> &'static str {
    match mode {
        IsolatorMode::SoundSystem => "Sound System",
        IsolatorMode::Club => "Club",
        IsolatorMode::Standard => "Standard",
    }
}

#[cfg(test)]
pub(crate) mod sim {
    use crate::live::{App, AppError};
    use slktr_ipc::protocol::{
        AppMode, AppStatusResult, AudioDevice, AudioDevicesResult, AudioSetParams,
        AudioStatusResult, BandStatus, ConsoleKind, DeckId, DeckMixerStatus, DeckSource,
        DeckStatusResult, DvsCalibrationState, DvsDeckStatus, DvsLockState, DvsMode,
        DvsSignalLossPolicy, DvsStatusResult, DvsTelemetryResult, DvsTimecodeFormat, HotplugState,
        InputRoute, IsolatorMode, LayoutKind, LiveInputStatus, MidiMonitorEvent, MidiMonitorResult,
        MidiStatusResult, MidiTarget, MidiTargetsResult,
    };
    use std::collections::VecDeque;
    use std::path::PathBuf;

    /// A scripted [`App`] with a fake clock. Nothing here touches a real device or SLKTR.
    pub(crate) struct SimApp {
        pub now_ms: u64,
        pub refuse: bool,
        pub status: Result<AppStatusResult, AppError>,
        pub status_queue: VecDeque<Result<AppStatusResult, AppError>>,
        pub isolator_mode: IsolatorMode,
        pub isolator_read_error: Option<AppError>,
        pub isolator_write_error: Option<AppError>,
        pub audio_devices: Result<AudioDevicesResult, AppError>,
        pub dvs_status: Result<DvsStatusResult, AppError>,
        pub dvs_queue: VecDeque<Result<DvsTelemetryResult, AppError>>,
        pub dvs_default: Option<Result<DvsTelemetryResult, AppError>>,
        pub midi_status: Result<MidiStatusResult, AppError>,
        pub midi_status_error: Option<AppError>,
        pub midi_targets: Result<MidiTargetsResult, AppError>,
        pub midi_batches: VecDeque<Vec<MidiMonitorEvent>>,
        pub midi_latest: u64,
        pub midi_error: Option<AppError>,
        pub pickup_write_error: Option<AppError>,
        pub audio_write_error: Option<AppError>,
        pub reload_error: Option<AppError>,
        pub set_isolator_calls: Vec<IsolatorMode>,
        pub set_pickup_calls: Vec<bool>,
        pub set_audio_calls: Vec<AudioSetParams>,
        pub reload_calls: u32,
        pub status_calls: u32,
        pub undo_dir: Option<PathBuf>,
        pub undo_before_write: bool,
    }

    impl SimApp {
        pub(crate) fn good() -> Self {
            Self {
                now_ms: 1_798_502_340_000,
                refuse: false,
                status: Ok(sim_status()),
                status_queue: VecDeque::new(),
                isolator_mode: IsolatorMode::SoundSystem,
                isolator_read_error: None,
                isolator_write_error: None,
                audio_devices: Ok(sim_devices()),
                dvs_status: Ok(sim_dvs_status()),
                dvs_queue: VecDeque::new(),
                dvs_default: None,
                midi_status: Ok(sim_midi_status()),
                midi_status_error: None,
                midi_targets: Ok(sim_midi_targets()),
                midi_batches: VecDeque::new(),
                midi_latest: 0,
                midi_error: None,
                pickup_write_error: None,
                audio_write_error: None,
                reload_error: None,
                set_isolator_calls: Vec::new(),
                set_pickup_calls: Vec::new(),
                set_audio_calls: Vec::new(),
                reload_calls: 0,
                status_calls: 0,
                undo_dir: None,
                undo_before_write: false,
            }
        }

        pub(crate) fn observe_undo_dir(&mut self, dir: PathBuf) {
            self.undo_dir = Some(dir);
        }

        fn note_undo_seen(&mut self, kind: &str) {
            if let Some(dir) = &self.undo_dir
                && let Ok(text) = std::fs::read_to_string(dir.join("undo.json"))
                && text.contains(kind)
            {
                self.undo_before_write = true;
            }
        }

        pub(crate) fn refusing() -> Self {
            let mut app = Self::good();
            app.refuse = true;
            app
        }

        pub(crate) fn push_status(&mut self, status: Result<AppStatusResult, AppError>) {
            self.status_queue.push_back(status);
        }

        pub(crate) fn push_events(&mut self, events: Vec<MidiMonitorEvent>) {
            self.midi_batches.push_back(events);
        }

        fn refused(&self) -> Option<AppError> {
            self.refuse
                .then(|| AppError::Refused("SLKTR said no.".into()))
        }
    }

    impl App for SimApp {
        fn now_ms(&mut self) -> u64 {
            self.now_ms
        }

        fn status(&mut self) -> Result<AppStatusResult, AppError> {
            self.status_calls += 1;
            if let Some(error) = self.refused() {
                return Err(error);
            }
            if let Some(next) = self.status_queue.pop_front() {
                return next;
            }
            self.status.clone()
        }

        fn isolator_mode(&mut self) -> Result<IsolatorMode, AppError> {
            if let Some(error) = self.refused() {
                return Err(error);
            }
            if let Some(error) = &self.isolator_read_error {
                return Err(error.clone());
            }
            Ok(self.isolator_mode)
        }

        fn audio_devices(&mut self) -> Result<AudioDevicesResult, AppError> {
            if let Some(error) = self.refused() {
                return Err(error);
            }
            self.audio_devices.clone()
        }

        fn dvs_status(&mut self) -> Result<DvsStatusResult, AppError> {
            if let Some(error) = self.refused() {
                return Err(error);
            }
            self.dvs_status.clone()
        }

        fn dvs_telemetry(&mut self, deck: DeckId) -> Result<DvsTelemetryResult, AppError> {
            if let Some(error) = self.refused() {
                return Err(error);
            }
            if let Some(next) = self.dvs_queue.pop_front() {
                return next;
            }
            if let Some(default) = &self.dvs_default {
                return default.clone();
            }
            Ok(sim_telemetry(deck))
        }

        fn midi_status(&mut self) -> Result<MidiStatusResult, AppError> {
            if let Some(error) = self.refused() {
                return Err(error);
            }
            if let Some(error) = &self.midi_status_error {
                return Err(error.clone());
            }
            self.midi_status.clone()
        }

        fn midi_targets(&mut self) -> Result<MidiTargetsResult, AppError> {
            if let Some(error) = self.refused() {
                return Err(error);
            }
            self.midi_targets.clone()
        }

        fn midi_monitor(&mut self, after: Option<u64>) -> Result<MidiMonitorResult, AppError> {
            if let Some(error) = self.refused() {
                return Err(error);
            }
            if let Some(error) = &self.midi_error {
                return Err(error.clone());
            }
            match after {
                None => Ok(MidiMonitorResult {
                    latest: self.midi_latest,
                    missed: 0,
                    events: Vec::new(),
                }),
                Some(cursor) => {
                    let batch = self.midi_batches.pop_front().unwrap_or_default();
                    for event in &batch {
                        if event.number > self.midi_latest {
                            self.midi_latest = event.number;
                        }
                    }
                    let events = batch
                        .into_iter()
                        .filter(|event| event.number > cursor)
                        .collect();
                    Ok(MidiMonitorResult {
                        latest: self.midi_latest,
                        missed: 0,
                        events,
                    })
                }
            }
        }

        fn set_isolator_mode(&mut self, mode: IsolatorMode) -> Result<(), AppError> {
            self.note_undo_seen("isolator_mode");
            if let Some(error) = self.refused() {
                return Err(error);
            }
            if let Some(error) = &self.isolator_write_error {
                return Err(error.clone());
            }
            self.set_isolator_calls.push(mode);
            self.isolator_mode = mode;
            Ok(())
        }

        fn set_pickup(&mut self, on: bool) -> Result<(), AppError> {
            self.note_undo_seen("pickup");
            if let Some(error) = self.refused() {
                return Err(error);
            }
            if let Some(error) = &self.pickup_write_error {
                return Err(error.clone());
            }
            self.set_pickup_calls.push(on);
            if let Ok(status) = &mut self.midi_status {
                status.soft_takeover = on;
            }
            Ok(())
        }

        fn set_audio(&mut self, params: &AudioSetParams) -> Result<(), AppError> {
            self.note_undo_seen("buffer");
            if let Some(error) = self.refused() {
                return Err(error);
            }
            if let Some(error) = &self.audio_write_error {
                return Err(error.clone());
            }
            self.set_audio_calls.push(params.clone());
            if let (Some(frames), Ok(status)) = (params.buffer_frames, &mut self.status)
                && let Some(audio) = &mut status.audio
            {
                audio.buffer_frames = Some(frames);
            }
            Ok(())
        }

        fn reload_library(&mut self) -> Result<(), AppError> {
            if let Some(error) = self.refused() {
                return Err(error);
            }
            if let Some(error) = &self.reload_error {
                return Err(error.clone());
            }
            self.reload_calls += 1;
            Ok(())
        }
    }

    pub(crate) fn sim_band(name: &str, db: f32) -> BandStatus {
        BandStatus {
            name: name.to_string(),
            stored_db: db,
            playing_db: db,
            killed: false,
        }
    }

    pub(crate) fn sim_mixer() -> DeckMixerStatus {
        DeckMixerStatus {
            gain_db: 0.0,
            volume_db: 0.0,
            bands: vec![
                sim_band("SUB", 0.0),
                sim_band("BASS", 0.0),
                sim_band("MIDS", 0.0),
                sim_band("TOPS", 0.0),
            ],
            headphone_cue: false,
            live: LiveInputStatus {
                riaa: false,
                hpf_hz: 0.0,
                width_percent: 100.0,
                buffer_ms: 0.0,
            },
        }
    }

    pub(crate) fn sim_deck(deck: DeckId) -> DeckStatusResult {
        DeckStatusResult {
            deck,
            source: DeckSource::File,
            loading: false,
            is_playing: false,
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
            mixer: Some(sim_mixer()),
        }
    }

    pub(crate) fn sim_track(deck: &mut DeckStatusResult, key: &str, playing: bool) {
        deck.path_key = Some(key.to_string());
        deck.title = Some("Test track".into());
        deck.duration_seconds = 180.0;
        deck.is_playing = playing;
    }

    pub(crate) fn sim_audio() -> AudioStatusResult {
        let input = |slot: &str, device_id: &str, pair: &str| InputRoute {
            slot: slot.into(),
            device: Some("Input".into()),
            device_id: Some(device_id.into()),
            pair: pair.into(),
            mode: "live".into(),
            sample_rate: Some(48_000),
            active: true,
        };
        let value = serde_json::json!({
            "running": true,
            "output": "Studio Interface",
            "output_id": "out-1",
            "engine_sample_rate": 48_000,
            "device_sample_rate": 48_000,
            "buffer_frames": 256,
            "output_latency_ms": 5.0,
            "full_duplex": false,
            "booth_gain_db": 0.0,
            "routes": [],
            "inputs": [
                input("deck_a", "in-a", "1/2"),
                input("deck_b", "in-b", "3/4"),
            ],
            "hotplug": HotplugState::Ready,
            "device_generation": 1,
            "xruns": 0,
            "last_error": null,
            "system_default": null
        });
        serde_json::from_value(value).expect("sim audio status")
    }

    pub(crate) fn sim_status() -> AppStatusResult {
        AppStatusResult {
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
            deck_a: sim_deck(DeckId::A),
            deck_b: sim_deck(DeckId::B),
            mic: None,
            fx: None,
            audio: Some(sim_audio()),
            update: None,
            built: Some("2026-12-28 12:00".into()),
            recording: Some(false),
            auto_dj: Some(false),
            enter_deck: Some(DeckId::B),
            cue_split: Some(false),
        }
    }

    pub(crate) fn sim_devices() -> AudioDevicesResult {
        AudioDevicesResult {
            generation: 1,
            devices: vec![AudioDevice {
                id: "out-1".into(),
                name: "Studio Interface".into(),
                host: "WASAPI".into(),
                input_channels: 2,
                output_channels: 2,
                default_input: false,
                default_output: true,
                sample_rates: vec![48_000],
                buffer_frames_min: Some(64),
                buffer_frames_max: Some(1024),
            }],
        }
    }

    pub(crate) fn sim_dvs_deck(deck: DeckId) -> DvsDeckStatus {
        DvsDeckStatus {
            deck,
            mode: DvsMode::Int,
            effective_mode: DvsMode::Int,
            format: DvsTimecodeFormat::SeratoVinylA,
            riaa: false,
            input_gain_db: 0.0,
            threshold_db: -40.0,
            lead_in_seconds: 0.0,
            lead_in_offset_secs: 0.0,
            swap_channels: false,
            on_signal_loss: DvsSignalLossPolicy::FallbackInt,
            hold_ms: 100,
            auto_relock: true,
            lock: DvsLockState::Unlocked,
            signal_quality: 0.0,
            calibration: DvsCalibrationState::Idle,
        }
    }

    pub(crate) fn sim_dvs_status() -> DvsStatusResult {
        DvsStatusResult {
            dvs_enabled: true,
            deck_a: sim_dvs_deck(DeckId::A),
            deck_b: sim_dvs_deck(DeckId::B),
        }
    }

    pub(crate) fn sim_telemetry(deck: DeckId) -> DvsTelemetryResult {
        DvsTelemetryResult {
            deck,
            sequence: 1,
            effective_mode: DvsMode::Abs,
            lock: DvsLockState::Unlocked,
            signal_quality: 0.0,
            level_left_db: -60.0,
            level_right_db: -60.0,
            rpm: 0.0,
            rate: 0.0,
            pitch_percent: 0.0,
            timecode_seconds: None,
            raw_timecode_seconds: None,
            phase_radians: 0.0,
            phase_error: 0.0,
            dropped_frames: 0,
            relocks: 0,
            scope: Vec::new(),
        }
    }

    pub(crate) fn sim_midi_status() -> MidiStatusResult {
        MidiStatusResult {
            input_port: Some("Controller".into()),
            wanted_input_port: None,
            input_status: "ok".into(),
            output_port: None,
            wanted_output_port: None,
            output_status: "ok".into(),
            feedback_enabled: false,
            soft_takeover: false,
            active_preset: "Test".into(),
            binding_count: 0,
            led_rule_count: 0,
            dropped_in: 0,
            dropped_out: 0,
            learn_active: false,
        }
    }

    pub(crate) fn sim_target(source: &str, target: &str) -> MidiTarget {
        MidiTarget {
            source: source.into(),
            target: target.into(),
            relative: false,
        }
    }

    pub(crate) fn sim_midi_targets() -> MidiTargetsResult {
        MidiTargetsResult {
            targets: vec![
                sim_target("ch1:cc1", "param:deck_a_fader"),
                sim_target("ch1:cc2", "param:deck_b_fader"),
                sim_target("ch1:cc3", "param:crossfader"),
                sim_target("ch1:cc4", "param:crossfader"),
                sim_target("ch1:cc5", "param:sub_gain"),
            ],
        }
    }

    pub(crate) fn event(
        number: u64,
        source: &str,
        target: &str,
        value: u16,
        before: Option<f32>,
        after: Option<f32>,
        waiting: bool,
    ) -> MidiMonitorEvent {
        MidiMonitorEvent {
            number,
            source: source.into(),
            value,
            target: Some(target.into()),
            before,
            after,
            waiting,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sim::{SimApp, sim_status, sim_track};
    use super::*;
    use crate::live::AppError;
    use crate::model::{AnsweredBy, Gear, Outcome};
    use crate::undo::{UndoEntry, UndoList};
    use slktr_ipc::protocol::AppStatusResult;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "slktr-hwtest-engine-{tag}-{}-{id}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open_engine(dir: &TempDir) -> Engine {
        let store = Store::open(dir.path()).expect("open store");
        Engine::open(store).expect("open engine")
    }

    fn start(engine: &mut Engine, ids: &[&str]) {
        let ids: Vec<String> = ids.iter().map(|id| (*id).to_string()).collect();
        engine.start(&ids, Gear::default()).expect("start session");
    }

    fn playing_a() -> AppStatusResult {
        let mut status = sim_status();
        sim_track(&mut status.deck_a, "track-a", true);
        status
    }

    fn phase(engine: &Engine) -> Phase {
        engine.view().expect("view").phase
    }

    fn ten_minutes(engine: &mut Engine, app: &mut SimApp) {
        for _ in 0..10 {
            app.now_ms += 60_000;
            engine.tick(app).unwrap();
        }
    }

    #[test]
    fn answers_decide_the_outcome_and_who_answered_is_kept() {
        // P1 pass and person through assistant stays marked.
        {
            let dir = TempDir::new("p1-pass");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            start(&mut engine, &["P1"]);
            assert_eq!(phase(&engine), Phase::Do);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            assert!(matches!(phase(&engine), Phase::Ask { .. }));
            let view = engine
                .input(&mut app, Input::Yes, AnsweredBy::PersonThroughAssistant)
                .unwrap();
            assert_eq!(view.step, 3);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            let view = engine
                .input(&mut app, Input::Yes, AnsweredBy::PersonThroughAssistant)
                .unwrap();
            match &view.phase {
                Phase::TestDone { result } => {
                    assert_eq!(result.outcome, Outcome::Passed);
                    assert_eq!(
                        result.steps[1].answered_by,
                        AnsweredBy::PersonThroughAssistant
                    );
                    assert_eq!(
                        result.steps[3].answered_by,
                        AnsweredBy::PersonThroughAssistant
                    );
                }
                other => panic!("expected TestDone, got {other:?}"),
            }
            let results = engine.store().results().unwrap();
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].outcome, Outcome::Passed);
            let view = engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            assert_eq!(view.phase, Phase::AllDone);
        }
        // Assistant answers never pass and are recorded as not sure.
        {
            let dir = TempDir::new("assistant");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            start(&mut engine, &["P1"]);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            engine
                .input(&mut app, Input::Yes, AnsweredBy::Assistant)
                .unwrap();
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            let view = engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            assert_eq!(view.phase, Phase::Note);
            let view = engine
                .input(
                    &mut app,
                    Input::Note("the assistant answered".into()),
                    AnsweredBy::Person,
                )
                .unwrap();
            match &view.phase {
                Phase::TestDone { result } => {
                    assert_eq!(result.outcome, Outcome::NotSure);
                    assert_eq!(result.steps[1].outcome, Outcome::NotSure);
                    assert_eq!(result.steps[1].answered_by, AnsweredBy::Assistant);
                    assert_eq!(result.steps[3].outcome, Outcome::Passed);
                    assert_eq!(result.note.as_deref(), Some("the assistant answered"));
                }
                other => panic!("expected TestDone, got {other:?}"),
            }
        }
        // Skip never passes and all skipped is not tested.
        {
            let dir = TempDir::new("skip");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            start(&mut engine, &["P1"]);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            engine
                .input(&mut app, Input::Skip, AnsweredBy::Person)
                .unwrap();
            let view = engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            assert!(matches!(view.phase, Phase::Ask { .. }));
            let view = engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            match &view.phase {
                Phase::Note => {}
                other => panic!("expected Note for NotSure, got {other:?}"),
            }
            let view = engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            match &view.phase {
                Phase::TestDone { result } => {
                    assert_eq!(result.outcome, Outcome::NotSure);
                }
                other => panic!("expected TestDone, got {other:?}"),
            }

            let dir = TempDir::new("skip-all");
            let mut engine = open_engine(&dir);
            start(&mut engine, &["P1"]);
            for _ in 0..4 {
                engine
                    .input(&mut app, Input::Skip, AnsweredBy::Person)
                    .unwrap();
            }
            let view = engine.view().unwrap();
            match &view.phase {
                Phase::TestDone { result } => {
                    assert_eq!(result.outcome, Outcome::NotTested);
                    assert!(
                        result
                            .steps
                            .iter()
                            .all(|step| step.finding == SKIPPED_FINDING)
                    );
                }
                other => panic!("expected TestDone, got {other:?}"),
            }
        }
        // Failed ask shows step failed and the note is saved.
        {
            let dir = TempDir::new("note");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            start(&mut engine, &["P1"]);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            let view = engine
                .input(&mut app, Input::No, AnsweredBy::Person)
                .unwrap();
            match &view.phase {
                Phase::StepFailed { reason, help } => {
                    assert!(reason.ends_with("? No."), "{reason}");
                    assert!(!help.is_empty());
                }
                other => panic!("expected StepFailed, got {other:?}"),
            }
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            assert_eq!(phase(&engine), Phase::Note);
            let view = engine
                .input(
                    &mut app,
                    Input::Note("  microphone question missing  ".into()),
                    AnsweredBy::Person,
                )
                .unwrap();
            match &view.phase {
                Phase::TestDone { result } => {
                    assert_eq!(result.outcome, Outcome::Failed);
                    assert_eq!(result.note.as_deref(), Some("microphone question missing"));
                }
                other => panic!("expected TestDone, got {other:?}"),
            }
            let results = engine.store().results().unwrap();
            assert_eq!(results.len(), 1);
            assert_eq!(
                results[0].note.as_deref(),
                Some("microphone question missing")
            );
        }
        // Back and ask again repeat steps and raise attempts.
        {
            let dir = TempDir::new("back");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            start(&mut engine, &["P1"]);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            let view = engine
                .input(&mut app, Input::Back, AnsweredBy::Person)
                .unwrap();
            assert!(matches!(view.phase, Phase::Ask { .. }));
            assert_eq!(view.step, 2);
            engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            let view = engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            match &view.phase {
                Phase::TestDone { result } => {
                    assert_eq!(result.outcome, Outcome::Passed);
                    assert_eq!(result.steps[1].attempts, 2);
                    assert_eq!(result.steps[2].attempts, 2);
                }
                other => panic!("expected TestDone, got {other:?}"),
            }

            let dir = TempDir::new("again");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            app.status = Ok(playing_a());
            start(&mut engine, &["A3"]);
            let view = engine.tick(&mut app).unwrap();
            assert_eq!(view.phase, Phase::Consent);
            app.now_ms += 10;
            engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            for _ in 0..3 {
                app.now_ms += 2000;
                engine.tick(&mut app).unwrap();
            }
            assert!(matches!(phase(&engine), Phase::Ask { .. }));
            let view = engine
                .input(&mut app, Input::Again, AnsweredBy::Person)
                .unwrap();
            assert_eq!(view.phase, Phase::Consent);
            assert_eq!(view.step, 2);
            app.now_ms += 10;
            engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            for _ in 0..3 {
                app.now_ms += 2000;
                engine.tick(&mut app).unwrap();
            }
            let view = engine
                .input(&mut app, Input::No, AnsweredBy::Person)
                .unwrap();
            match &view.phase {
                Phase::TestDone { result } => {
                    assert_eq!(result.outcome, Outcome::Passed);
                    assert_eq!(result.steps[1].attempts, 2);
                    assert_eq!(result.steps[2].attempts, 2);
                }
                other => panic!("expected TestDone, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_session_resumes_restarts_and_ends() {
        // Resume from saved session matches an uninterrupted run.
        {
            let dir_one = TempDir::new("resume-one");
            let mut engine = open_engine(&dir_one);
            let mut app = SimApp::good();
            start(&mut engine, &["P1"]);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();

            let dir_two = TempDir::new("resume-two");
            let mut uninterrupted = open_engine(&dir_two);
            start(&mut uninterrupted, &["P1"]);
            for input in [Input::Next, Input::Yes, Input::Next, Input::Yes] {
                uninterrupted
                    .input(&mut app, input, AnsweredBy::Person)
                    .unwrap();
            }
            let expected = match uninterrupted.view().unwrap().phase {
                Phase::TestDone { result } => result,
                other => panic!("expected TestDone, got {other:?}"),
            };

            drop(engine);
            let mut resumed = open_engine(&dir_one);
            let view = resumed.view().expect("resumed session");
            assert_eq!(view.step, 3);
            for input in [Input::Next, Input::Yes] {
                resumed.input(&mut app, input, AnsweredBy::Person).unwrap();
            }
            let actual = match resumed.view().unwrap().phase {
                Phase::TestDone { result } => result,
                other => panic!("expected TestDone, got {other:?}"),
            };
            assert_eq!(actual.outcome, expected.outcome);
            assert_eq!(actual.steps, expected.steps);
            assert_eq!(actual.finished, expected.finished);
        }
        // A test stopped after a change starts again from its first step.
        {
            let dir = TempDir::new("restart");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            app.status = Ok(playing_a());
            start(&mut engine, &["A3"]);
            assert!(!engine.restart_if_changed().unwrap());
            engine.tick(&mut app).unwrap();
            engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            assert!(engine.restart_if_changed().unwrap());
            drop(engine);
            let view = open_engine(&dir).view().unwrap();
            assert_eq!(view.test_id, "A3");
            assert_eq!(view.step, 1);
        }
        // A measurement left alone for long starts again.
        {
            let dir = TempDir::new("long-pause");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            start(&mut engine, &["A3"]);
            let view = engine.tick(&mut app).unwrap();
            assert!(matches!(view.phase, Phase::Measuring { .. }));
            app.now_ms += LONG_PAUSE_MS + 1;
            let view = engine.tick(&mut app).unwrap();
            assert!(
                matches!(view.phase, Phase::Measuring { .. }),
                "{:?}",
                view.phase
            );
        }
        // End clears the unfinished session but keeps finished results.
        {
            let dir = TempDir::new("end");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            start(&mut engine, &["P1", "P2"]);
            for input in [
                Input::Next,
                Input::Yes,
                Input::Next,
                Input::Yes,
                Input::Next,
            ] {
                engine.input(&mut app, input, AnsweredBy::Person).unwrap();
            }
            assert_eq!(engine.view().unwrap().test_id, "P2");
            engine.end().unwrap();
            assert!(engine.session().is_none());
            assert!(engine.view().is_none());
            let results = engine.store().results().unwrap();
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].id, "P1");
            drop(engine);
            let reopened = open_engine(&dir);
            assert!(reopened.session().is_none());
        }
    }

    #[test]
    fn undo_is_recorded_before_a_refused_change_and_sweep_puts_the_mode_back() {
        let dir = TempDir::new("undo-order");
        let mut engine = open_engine(&dir);
        let mut app = SimApp::good();
        app.observe_undo_dir(dir.path().to_path_buf());
        app.status = Ok(playing_a());
        start(&mut engine, &["A3"]);
        engine.tick(&mut app).unwrap();
        app.isolator_write_error = Some(AppError::Refused("the decks are busy".into()));
        let view = engine
            .input(&mut app, Input::Yes, AnsweredBy::Person)
            .unwrap();
        match &view.phase {
            Phase::StepFailed { reason, .. } => assert_eq!(reason, "the decks are busy"),
            other => panic!("expected StepFailed, got {other:?}"),
        }
        assert!(
            app.undo_before_write,
            "undo must be saved before the change call"
        );
        let pending = UndoList::new(engine.store()).pending().unwrap();
        assert!(pending.iter().any(|entry| matches!(
            entry,
            UndoEntry::IsolatorMode {
                before: IsolatorMode::SoundSystem,
                ..
            }
        )));

        app.isolator_write_error = None;
        engine
            .input(&mut app, Input::Again, AnsweredBy::Person)
            .unwrap();
        app.now_ms += 10;
        engine
            .input(&mut app, Input::Yes, AnsweredBy::Person)
            .unwrap();
        assert_eq!(app.set_isolator_calls, vec![IsolatorMode::Club]);
        app.now_ms += 1000;
        engine.tick(&mut app).unwrap();
        assert_eq!(app.set_isolator_calls.len(), 1);
        app.now_ms += 1000;
        engine.tick(&mut app).unwrap();
        app.now_ms += 2000;
        engine.tick(&mut app).unwrap();
        app.now_ms += 2000;
        let view = engine.tick(&mut app).unwrap();
        assert!(matches!(view.phase, Phase::Ask { .. }));
        assert_eq!(
            app.set_isolator_calls,
            vec![
                IsolatorMode::Club,
                IsolatorMode::Standard,
                IsolatorMode::SoundSystem,
                IsolatorMode::SoundSystem
            ]
        );
        let view = engine
            .input(&mut app, Input::No, AnsweredBy::Person)
            .unwrap();
        assert!(matches!(view.phase, Phase::TestDone { .. }));
    }

    #[test]
    fn small_buffer_is_put_back_and_never_changed_without_a_known_old_value() {
        // Small buffer picks the smallest size from the device and normal buffer puts it back.
        {
            let dir = TempDir::new("buffer");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            let mut status = playing_a();
            status.audio.as_mut().unwrap().buffer_frames = Some(256);
            app.status = Ok(status);
            let mut devices = crate::engine::sim::sim_devices();
            devices.devices[0].buffer_frames_min = Some(32);
            app.audio_devices = Ok(devices);
            start(&mut engine, &["A1"]);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            engine.tick(&mut app).unwrap();
            engine.tick(&mut app).unwrap();
            ten_minutes(&mut engine, &mut app);
            assert_eq!(phase(&engine), Phase::Do);
            let view = engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            assert_eq!(view.phase, Phase::Consent);
            assert_eq!(view.test_id, "A1");
            let view = engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            assert!(matches!(view.phase, Phase::Measuring { .. }));
            assert_eq!(app.set_audio_calls.len(), 1);
            let call = &app.set_audio_calls[0];
            assert_eq!(call.buffer_frames, Some(64));
            assert_eq!(call.force, None);
            assert!(call.output_device.is_none() && call.sample_rate.is_none());
            let pending = UndoList::new(engine.store()).pending().unwrap();
            assert!(pending.iter().any(|entry| matches!(
                entry,
                UndoEntry::Buffer {
                    before: 256,
                    after: 64,
                    device: Some(device)
                } if device == "Studio Interface"
            )));
            app.status.as_mut().unwrap().audio.as_mut().unwrap().xruns = 1;
            let view = engine.tick(&mut app).unwrap();
            assert!(matches!(view.phase, Phase::Ask { .. }));
            let view = engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            assert_eq!(view.phase, Phase::Do);
            let view = engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            assert_eq!(view.phase, Phase::Consent);
            let view = engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            match &view.phase {
                Phase::TestDone { result } => assert_eq!(result.outcome, Outcome::Passed),
                other => panic!("expected TestDone, got {other:?}"),
            }
            assert_eq!(app.set_audio_calls.len(), 2);
            assert_eq!(app.set_audio_calls[1].buffer_frames, Some(256));
            assert_eq!(app.set_audio_calls[1].force, None);
        }
        // Small buffer changes nothing when the old buffer is unknown.
        {
            let dir = TempDir::new("buffer-unknown");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            let mut status = playing_a();
            status.audio.as_mut().unwrap().buffer_frames = Some(256);
            app.status = Ok(status);
            start(&mut engine, &["A1"]);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            engine.tick(&mut app).unwrap();
            engine.tick(&mut app).unwrap();
            ten_minutes(&mut engine, &mut app);
            assert_eq!(phase(&engine), Phase::Do);
            let view = engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            assert_eq!(view.phase, Phase::Consent);
            app.status
                .as_mut()
                .unwrap()
                .audio
                .as_mut()
                .unwrap()
                .buffer_frames = None;
            let view = engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            match &view.phase {
                Phase::StepUnclear { reason, .. } => {
                    assert!(reason.contains("cannot be put back"), "{reason}");
                }
                other => panic!("expected StepUnclear, got {other:?}"),
            }
            assert!(app.set_audio_calls.is_empty());
            let pending = UndoList::new(engine.store()).pending().unwrap();
            assert!(
                !pending
                    .iter()
                    .any(|entry| matches!(entry, UndoEntry::Buffer { .. }))
            );
        }
    }

    #[test]
    fn a_lost_app_or_timeout_is_unclear_not_a_failure() {
        // Slktr closing mid measurement is unclear not a crash.
        {
            let dir = TempDir::new("closed");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            app.status = Ok(playing_a());
            start(&mut engine, &["A1"]);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            let view = engine.tick(&mut app).unwrap();
            assert!(matches!(view.phase, Phase::Measuring { .. }));
            assert_eq!(view.step, 3);
            app.status = Err(AppError::NotRunning);
            let view = engine.tick(&mut app).unwrap();
            match &view.phase {
                Phase::StepUnclear { reason, help } => {
                    assert!(reason.starts_with("SLKTR closed"), "{reason}");
                    assert!(!help.is_empty());
                }
                other => panic!("expected StepUnclear, got {other:?}"),
            }
            let view = engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            assert_eq!(view.phase, Phase::Do);
            let session = engine.session().unwrap();
            assert_eq!(session.records[2].outcome, Outcome::NotSure);
        }
        // Timeout gives step unclear with help and next records not sure.
        {
            let dir = TempDir::new("timeout");
            let mut engine = open_engine(&dir);
            let mut app = SimApp::good();
            app.status
                .as_mut()
                .unwrap()
                .deck_a
                .mixer
                .as_mut()
                .unwrap()
                .volume_db = -60.0;
            start(&mut engine, &["M1"]);
            engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            assert!(matches!(phase(&engine), Phase::Measuring { .. }));
            app.now_ms += 121_000;
            let view = engine.tick(&mut app).unwrap();
            match &view.phase {
                Phase::StepUnclear { reason, help } => {
                    assert!(reason.contains("controller did not move"), "{reason}");
                    assert_eq!(help.len(), 3);
                }
                other => panic!("expected StepUnclear, got {other:?}"),
            }
            let view = engine
                .input(&mut app, Input::Next, AnsweredBy::Person)
                .unwrap();
            assert!(matches!(view.phase, Phase::Measuring { .. }));
            assert_eq!(
                engine.session().unwrap().records[1].outcome,
                Outcome::NotSure
            );
            assert!(
                engine.session().unwrap().records[1]
                    .measured
                    .contains_key("volume_db")
            );
        }
    }
}
