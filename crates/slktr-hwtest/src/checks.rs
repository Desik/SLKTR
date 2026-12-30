//! The measurements behind [`crate::Check`].
//!
//! Every check is a small state machine. [`CheckState`] holds only plain data and is saved in the
//! session, so the terminal, `--json` and MCP may each call [`CheckState::tick`] in a new process.
//! Nothing here sleeps, blocks or reads the keyboard.

use crate::live::{App, AppError};
use crate::model::{Check, Outcome};
use crate::store::Store;
use serde::{Deserialize, Serialize};
use slktr_ipc::protocol::{
    AppStatusResult, DeckId, DeckMixerStatus, DeckSource, DeckStatusResult, DvsLockState, DvsMode,
    HotplugState, IsolatorMode, MidiMonitorEvent, MidiTarget,
};
use std::collections::BTreeMap;

pub(crate) const DB_TOLERANCE: f32 = 0.05;
pub(crate) const SILENT_DB: f32 = -59.95;

const LIMIT_30: u64 = 30_000;
const LIMIT_45: u64 = 45_000;
const LIMIT_60: u64 = 60_000;
const LIMIT_90: u64 = 90_000;
const LIMIT_120: u64 = 120_000;
const LIMIT_180: u64 = 180_000;
const LIMIT_300: u64 = 300_000;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CheckResult {
    pub outcome: Outcome,
    pub finding: String,
    pub measured: BTreeMap<String, f64>,
}

impl CheckResult {
    fn passed(finding: String, measured: &[(&str, f64)]) -> Self {
        Self {
            outcome: Outcome::Passed,
            finding,
            measured: measured_map(measured),
        }
    }

    fn failed(finding: String, measured: &[(&str, f64)]) -> Self {
        Self {
            outcome: Outcome::Failed,
            finding,
            measured: measured_map(measured),
        }
    }

    fn unclear(finding: String, measured: &[(&str, f64)]) -> Self {
        Self {
            outcome: Outcome::NotSure,
            finding,
            measured: measured_map(measured),
        }
    }

    fn old(field: &str) -> Self {
        Self::unclear(
            format!("This SLKTR is too old and does not report {field}."),
            &[],
        )
    }
}

fn measured_map(pairs: &[(&str, f64)]) -> BTreeMap<String, f64> {
    pairs
        .iter()
        .filter(|(_, value)| value.is_finite())
        .map(|(key, value)| ((*key).to_string(), *value))
        .collect()
}

/// Numbers a check keeps for a later check in the same test.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct CheckMemory {
    pub band: Option<BandRef>,
    pub interface_gone: Option<DeckId>,
    pub interface_hash: Option<u64>,
    pub interface_returned: Option<DeckId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BandRef {
    pub deck: u8,
    pub band: u8,
}

impl BandRef {
    fn new(deck: DeckId, band: usize) -> Self {
        Self {
            deck: if deck == DeckId::A { 0 } else { 1 },
            band: band as u8,
        }
    }

    fn deck(self) -> DeckId {
        if self.deck == 0 { DeckId::A } else { DeckId::B }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct CheckState {
    pub check: Check,
    pub started_ms: u64,
    pub deadline_ms: u64,
    last_now_ms: u64,
    inner: Inner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum SettingRef {
    DeckVolume(DeckId),
    Crossfader,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Inner {
    Old(String),
    NoInput,
    NoBandMap,
    NoPair,
    NoBandFirst,
    DeckPlaying {
        deck: DeckId,
    },
    NoNewDropouts {
        minutes: u16,
        xruns: u64,
        output_hash: u64,
        duration_ms: u64,
        deck: Option<DeckId>,
        waits: u32,
        had_play: bool,
    },
    NewDropouts {
        xruns: u64,
        output_hash: u64,
        duration_ms: u64,
        deck: Option<DeckId>,
        had_play: bool,
    },
    HeadphoneCue {
        deck: DeckId,
    },
    SplitOn,
    VolumeSilent {
        deck: DeckId,
        last: f32,
    },
    GainMoves {
        deck: DeckId,
        gain_start: Option<f32>,
        last_gain: f32,
        last_volume: f32,
    },
    VolumeBackToNormal {
        deck: DeckId,
        saw_silent: bool,
        last: f32,
    },
    VolumeFaderRange {
        deck: DeckId,
        cursor: u64,
        mapped: bool,
        gain_start: Option<f32>,
        saw_silent: bool,
        reached_zero: bool,
        controller_events: u32,
        last_volume: f32,
    },
    BandKnobRange {
        mode: IsolatorMode,
        cursor: u64,
        has_band_map: bool,
        mapped: Option<BandRef>,
        saw_silent: bool,
        saw_middle: bool,
        saw_top: bool,
        min_db: Option<f32>,
        mid_db: Option<f32>,
        top_db: Option<f32>,
        fourteen_bit: bool,
    },
    BandAt3Db {
        cursor: u64,
        has_band_map: bool,
        last: Option<f32>,
        controller_events: u32,
    },
    BandWaitsForPickup {
        cursor: u64,
        band: BandRef,
        saw_waiting: bool,
        waiting_events: u32,
        wait_db: Option<f32>,
        last_db: Option<f32>,
    },
    AutoDjOn,
    BumpKeepsAutoDj {
        cursor: u64,
        auto_on: bool,
        saw_waiting: bool,
        waiting_since_ms: Option<u64>,
        waiting_events: u32,
        target: Option<SettingRef>,
        setting_start: Option<f32>,
    },
    TakeoverStopsAutoDj {
        cursor: u64,
        auto_on: bool,
        takeover: bool,
        takeover_ms: Option<u64>,
    },
    TwoControlsNoJump {
        cursor: u64,
        target: String,
        sources: Vec<String>,
        range: f64,
        first_source: Option<String>,
    },
    LoadButtonWaits {
        enter: DeckId,
        before_a: Option<u64>,
        before_b: Option<u64>,
    },
    FollowsRecord {
        deck: DeckId,
        mode: DvsMode,
    },
    InterfaceGone {
        deck: DeckId,
        input_hash: Option<u64>,
    },
    InterfaceBack {
        deck: DeckId,
        input_hash: Option<u64>,
    },
    LiveWithRiaa {
        deck: DeckId,
        riaa: bool,
    },
    LiveRunning {
        deck: DeckId,
    },
    LiveFellToFile {
        deck: DeckId,
        file_since_ms: Option<u64>,
    },
    StickerDrops {
        deck: DeckId,
        drops: u8,
        last_lock: DvsLockState,
        positions: Vec<f64>,
        pending: bool,
    },
    LoadedAndWaiting {
        before_a: Option<u64>,
        before_b: Option<u64>,
    },
    TestTracksMissing,
    TestTracksRelinked,
}

impl CheckState {
    pub(crate) fn start(
        check: Check,
        app: &mut dyn App,
        memory: &mut CheckMemory,
        now_ms: u64,
        _store: &Store,
    ) -> Result<Self, AppError> {
        let (limit_ms, inner) = match check {
            Check::DeckPlaying(deck) => (LIMIT_60, Inner::DeckPlaying { deck }),
            Check::NoNewDropouts { minutes } => {
                let duration_ms = u64::from(minutes) * 60_000;
                let status = app.status()?;
                match &status.audio {
                    Some(audio) => (
                        duration_ms,
                        Inner::NoNewDropouts {
                            minutes,
                            xruns: audio.xruns,
                            output_hash: output_hash(audio),
                            duration_ms,
                            deck: None,
                            waits: 0,
                            had_play: false,
                        },
                    ),
                    None => (LIMIT_60, Inner::Old("the dropout count".into())),
                }
            }
            Check::NewDropouts => {
                let status = app.status()?;
                match &status.audio {
                    Some(audio) => (
                        LIMIT_300,
                        Inner::NewDropouts {
                            xruns: audio.xruns,
                            output_hash: output_hash(audio),
                            duration_ms: LIMIT_300,
                            deck: None,
                            had_play: false,
                        },
                    ),
                    None => (LIMIT_60, Inner::Old("the dropout count".into())),
                }
            }
            Check::HeadphoneCueOn(deck) => (LIMIT_60, Inner::HeadphoneCue { deck }),
            Check::SplitOn => (LIMIT_60, Inner::SplitOn),
            Check::VolumeSilent(deck) => (LIMIT_60, Inner::VolumeSilent { deck, last: 0.0 }),
            Check::GainMoves(deck) => (
                LIMIT_60,
                Inner::GainMoves {
                    deck,
                    gain_start: None,
                    last_gain: 0.0,
                    last_volume: 0.0,
                },
            ),
            Check::VolumeBackToNormal(deck) => (
                LIMIT_60,
                Inner::VolumeBackToNormal {
                    deck,
                    saw_silent: false,
                    last: 0.0,
                },
            ),
            Check::VolumeFaderRange(deck) => {
                let cursor = app.midi_monitor(None)?.latest;
                let targets = app.midi_targets()?;
                let wanted = fader_target(deck);
                let mapped = targets.targets.iter().any(|t| t.target == wanted);
                (
                    LIMIT_120,
                    Inner::VolumeFaderRange {
                        deck,
                        cursor,
                        mapped,
                        gain_start: None,
                        saw_silent: false,
                        reached_zero: false,
                        controller_events: 0,
                        last_volume: 0.0,
                    },
                )
            }
            Check::BandKnobRange(mode) => {
                let cursor = app.midi_monitor(None)?.latest;
                let targets = app.midi_targets()?;
                let has_band_map = targets
                    .targets
                    .iter()
                    .any(|t| band_target(&t.target).is_some());
                (
                    LIMIT_180,
                    Inner::BandKnobRange {
                        mode,
                        cursor,
                        has_band_map,
                        mapped: None,
                        saw_silent: false,
                        saw_middle: false,
                        saw_top: false,
                        min_db: None,
                        mid_db: None,
                        top_db: None,
                        fourteen_bit: false,
                    },
                )
            }
            Check::BandAt3Db => {
                let cursor = app.midi_monitor(None)?.latest;
                let targets = app.midi_targets()?;
                let has_band_map = targets
                    .targets
                    .iter()
                    .any(|t| band_target(&t.target).is_some());
                (
                    LIMIT_90,
                    Inner::BandAt3Db {
                        cursor,
                        has_band_map,
                        last: None,
                        controller_events: 0,
                    },
                )
            }
            Check::BandWaitsForPickup => match memory.band {
                Some(band) => {
                    let cursor = app.midi_monitor(None)?.latest;
                    (
                        LIMIT_90,
                        Inner::BandWaitsForPickup {
                            cursor,
                            band,
                            saw_waiting: false,
                            waiting_events: 0,
                            wait_db: None,
                            last_db: None,
                        },
                    )
                }
                None => (LIMIT_60, Inner::NoBandFirst),
            },
            Check::AutoDjOn => (LIMIT_60, Inner::AutoDjOn),
            Check::BumpKeepsAutoDj => {
                let cursor = app.midi_monitor(None)?.latest;
                (
                    LIMIT_60,
                    Inner::BumpKeepsAutoDj {
                        cursor,
                        auto_on: false,
                        saw_waiting: false,
                        waiting_since_ms: None,
                        waiting_events: 0,
                        target: None,
                        setting_start: None,
                    },
                )
            }
            Check::TakeoverStopsAutoDj => {
                let cursor = app.midi_monitor(None)?.latest;
                (
                    LIMIT_60,
                    Inner::TakeoverStopsAutoDj {
                        cursor,
                        auto_on: false,
                        takeover: false,
                        takeover_ms: None,
                    },
                )
            }
            Check::TwoControlsNoJump => {
                let cursor = app.midi_monitor(None)?.latest;
                let targets = app.midi_targets()?;
                match choose_two_controls(&targets.targets) {
                    Some((target, sources, range)) => (
                        LIMIT_120,
                        Inner::TwoControlsNoJump {
                            cursor,
                            target,
                            sources,
                            range,
                            first_source: None,
                        },
                    ),
                    None => (LIMIT_60, Inner::NoPair),
                }
            }
            Check::LoadButtonWaits => {
                let status = app.status()?;
                match status.enter_deck {
                    Some(enter) => (
                        LIMIT_60,
                        Inner::LoadButtonWaits {
                            enter,
                            before_a: track_fingerprint(&status.deck_a),
                            before_b: track_fingerprint(&status.deck_b),
                        },
                    ),
                    None => (LIMIT_60, Inner::Old("the ENTER deck".into())),
                }
            }
            Check::FollowsRecord { deck, mode } => (LIMIT_45, Inner::FollowsRecord { deck, mode }),
            Check::InterfaceGone(deck) => {
                let status = app.status()?;
                let Some(audio) = &status.audio else {
                    return Ok(Self::with_inner(
                        check,
                        now_ms,
                        LIMIT_60,
                        Inner::Old("the audio inputs".into()),
                    ));
                };
                let Some(route) = input_route(audio, deck) else {
                    return Ok(Self::with_inner(check, now_ms, LIMIT_60, Inner::NoInput));
                };
                let input_hash = input_device_hash(route);
                let inner = Inner::InterfaceGone { deck, input_hash };
                return Ok(Self::with_inner(check, now_ms, LIMIT_60, inner));
            }
            Check::InterfaceBack(deck) => {
                let input_hash = if memory.interface_gone == Some(deck) {
                    memory.interface_hash
                } else {
                    None
                };
                (LIMIT_30, Inner::InterfaceBack { deck, input_hash })
            }
            Check::LiveWithRiaa { deck, riaa } => (LIMIT_60, Inner::LiveWithRiaa { deck, riaa }),
            Check::LiveRunning(deck) => (LIMIT_60, Inner::LiveRunning { deck }),
            Check::LiveFellToFile(deck) => (
                LIMIT_60,
                Inner::LiveFellToFile {
                    deck,
                    file_since_ms: None,
                },
            ),
            Check::StickerDrops { deck, drops } => {
                let telemetry = app.dvs_telemetry(deck)?;
                (
                    LIMIT_180,
                    Inner::StickerDrops {
                        deck,
                        drops,
                        last_lock: telemetry.lock,
                        positions: Vec::new(),
                        pending: false,
                    },
                )
            }
            Check::LoadedAndWaiting => {
                let status = app.status()?;
                (
                    LIMIT_60,
                    Inner::LoadedAndWaiting {
                        before_a: track_fingerprint(&status.deck_a),
                        before_b: track_fingerprint(&status.deck_b),
                    },
                )
            }
            Check::TestTracksMissing => (LIMIT_60, Inner::TestTracksMissing),
            Check::TestTracksRelinked => (LIMIT_120, Inner::TestTracksRelinked),
        };
        Ok(Self::with_inner(check, now_ms, limit_ms, inner))
    }

    fn with_inner(check: Check, now_ms: u64, limit_ms: u64, inner: Inner) -> Self {
        Self {
            check,
            started_ms: now_ms,
            deadline_ms: now_ms.saturating_add(limit_ms),
            last_now_ms: now_ms,
            inner,
        }
    }

    pub(crate) fn seconds_left(&self) -> Option<u32> {
        let remaining = self.deadline_ms.saturating_sub(self.last_now_ms);
        Some(remaining.div_ceil(1000) as u32)
    }

    pub(crate) fn message(&self) -> String {
        match &self.inner {
            Inner::DeckPlaying { deck } => {
                format!("Waiting for {} to play.", deck_label(*deck))
            }
            Inner::NoNewDropouts { deck, waits, .. } => match (deck, waits) {
                (Some(deck), _) => format!(
                    "Listening for dropouts while {} plays. Keep it playing.",
                    deck_label(*deck)
                ),
                (None, 0) => "Waiting for a deck to play.".into(),
                (None, _) => {
                    "The deck stopped playing. The time starts again from the start.".into()
                }
            },
            Inner::NewDropouts { deck, .. } => match deck {
                Some(deck) => format!(
                    "Waiting for a dropout while {} plays. Keep it playing.",
                    deck_label(*deck)
                ),
                None => "Waiting for a deck to play.".into(),
            },
            Inner::InterfaceGone { deck, .. } => {
                format!(
                    "Waiting for the interface of {} to disappear.",
                    deck_label(*deck)
                )
            }
            Inner::InterfaceBack { .. } => "Waiting for the interface to come back.".into(),
            Inner::FollowsRecord { deck, mode } => {
                format!(
                    "Waiting for {} to follow the record in {}.",
                    deck_label(*deck),
                    timecode_label(*mode)
                )
            }
            Inner::StickerDrops { deck, .. } => {
                format!("Waiting for needle drops on {}.", deck_label(*deck))
            }
            Inner::LiveFellToFile { deck, .. } => {
                format!(
                    "Waiting for {} to go to FILE and stay silent.",
                    deck_label(*deck)
                )
            }
            Inner::TestTracksMissing => "Checking the library.".into(),
            Inner::TestTracksRelinked => "Waiting for the test tracks to be found again.".into(),
            Inner::NoBandFirst => "Waiting for the band setup step.".into(),
            Inner::Old(_) => "SLKTR is checking.".into(),
            _ => "Waiting until SLKTR sees that you did it.".into(),
        }
    }

    pub(crate) fn tick(
        &mut self,
        app: &mut dyn App,
        now_ms: u64,
        memory: &mut CheckMemory,
        store: &Store,
    ) -> Result<Option<CheckResult>, AppError> {
        self.last_now_ms = now_ms;
        let elapsed = seconds_between(self.started_ms, now_ms);
        let deadline = now_ms >= self.deadline_ms;
        let result = match &mut self.inner {
            Inner::Old(field) => Some(CheckResult::old(field)),
            Inner::NoInput => Some(CheckResult::failed(
                "The deck has no input set.".into(),
                &[("input", 0.0)],
            )),
            Inner::NoBandMap => Some(CheckResult::unclear(
                "No sound band knob is mapped to a controller.".into(),
                &[("mapped", 0.0)],
            )),
            Inner::NoPair => Some(CheckResult::unclear(
                "No setting has two controls mapped.".into(),
                &[("sources", 0.0)],
            )),
            Inner::NoBandFirst => Some(CheckResult::unclear(
                "Run the band setup step first.".into(),
                &[("setup", 0.0)],
            )),
            Inner::DeckPlaying { deck } => {
                let status = app.status()?;
                let deck_status = deck_status(&status, *deck);
                if !deck_status.is_playing && deck_status.load_error.is_some() {
                    Some(CheckResult::failed(
                        format!("{} reported a load error.", deck_label(*deck)),
                        &[("load_error", 1.0)],
                    ))
                } else if file_playing(deck_status) {
                    Some(CheckResult::passed(
                        format!(
                            "{} is playing after {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed)],
                    ))
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "{} was not playing within {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed)],
                    ))
                } else {
                    None
                }
            }
            Inner::NoNewDropouts {
                minutes,
                xruns,
                output_hash: baseline_hash,
                duration_ms,
                deck,
                waits,
                had_play,
            } => {
                let status = app.status()?;
                let Some(audio) = &status.audio else {
                    return Ok(Some(CheckResult::old("the dropout count")));
                };
                if output_hash(audio) != *baseline_hash {
                    return Ok(Some(CheckResult::unclear(
                        "The sound output changed during the check.".into(),
                        &[("output_changed", 1.0)],
                    )));
                }
                if audio.xruns < *xruns {
                    return Ok(Some(CheckResult::unclear(
                        "The dropout count went down during the check.".into(),
                        &[("dropouts", audio.xruns as f64)],
                    )));
                }
                let playing = match *deck {
                    Some(current) => file_playing(deck_status(&status, current)).then_some(current),
                    None => {
                        if file_playing(&status.deck_a) {
                            Some(DeckId::A)
                        } else if file_playing(&status.deck_b) {
                            Some(DeckId::B)
                        } else {
                            None
                        }
                    }
                };
                match (*deck, playing) {
                    (Some(current), None) => {
                        *deck = None;
                        *waits += 1;
                        *had_play = true;
                        *xruns = audio.xruns;
                        self.deadline_ms = now_ms.saturating_add(*duration_ms);
                        let _ = current;
                        None
                    }
                    (None, Some(found)) => {
                        *deck = Some(found);
                        *had_play = true;
                        self.deadline_ms = now_ms.saturating_add(*duration_ms);
                        let diff = audio.xruns - *xruns;
                        if diff > 0 {
                            Some(CheckResult::failed(
                                format!("A dropout was counted after {} seconds.", whole(elapsed)),
                                &[("dropouts", diff as f64), ("seconds", elapsed)],
                            ))
                        } else {
                            None
                        }
                    }
                    (Some(_), Some(_)) => {
                        let diff = audio.xruns - *xruns;
                        if diff > 0 {
                            Some(CheckResult::failed(
                                format!("A dropout was counted after {} seconds.", whole(elapsed)),
                                &[("dropouts", diff as f64), ("seconds", elapsed)],
                            ))
                        } else if deadline {
                            Some(CheckResult::passed(
                                format!("No dropouts were counted in {} minutes.", minutes),
                                &[("dropouts", 0.0), ("minutes", f64::from(*minutes))],
                            ))
                        } else {
                            None
                        }
                    }
                    (None, None) => {
                        *xruns = audio.xruns;
                        if deadline {
                            let (finding, key) = if *had_play {
                                (
                                    "The deck stopped playing, so the time could not be counted."
                                        .to_string(),
                                    "minutes",
                                )
                            } else {
                                ("No deck played during the check.".to_string(), "minutes")
                            };
                            Some(CheckResult::unclear(finding, &[(key, f64::from(*minutes))]))
                        } else {
                            None
                        }
                    }
                }
            }
            Inner::NewDropouts {
                xruns,
                output_hash: baseline_hash,
                duration_ms,
                deck,
                had_play,
            } => {
                let status = app.status()?;
                let Some(audio) = &status.audio else {
                    return Ok(Some(CheckResult::old("the dropout count")));
                };
                if output_hash(audio) != *baseline_hash {
                    return Ok(Some(CheckResult::unclear(
                        "The sound output changed during the check.".into(),
                        &[("output_changed", 1.0)],
                    )));
                }
                if audio.xruns < *xruns {
                    return Ok(Some(CheckResult::unclear(
                        "The dropout count went down during the check.".into(),
                        &[("dropouts", audio.xruns as f64)],
                    )));
                }
                let playing = match *deck {
                    Some(current) => file_playing(deck_status(&status, current)).then_some(current),
                    None => {
                        if file_playing(&status.deck_a) {
                            Some(DeckId::A)
                        } else if file_playing(&status.deck_b) {
                            Some(DeckId::B)
                        } else {
                            None
                        }
                    }
                };
                match (*deck, playing) {
                    (Some(_), None) => {
                        *deck = None;
                        *had_play = true;
                        *xruns = audio.xruns;
                        self.deadline_ms = now_ms.saturating_add(*duration_ms);
                        None
                    }
                    (None, Some(found)) => {
                        *deck = Some(found);
                        *had_play = true;
                        self.deadline_ms = now_ms.saturating_add(*duration_ms);
                        let diff = audio.xruns - *xruns;
                        if diff > 0 {
                            Some(CheckResult::passed(
                                format!("The dropout count rose by {}.", diff),
                                &[("dropouts", diff as f64), ("seconds", elapsed)],
                            ))
                        } else {
                            None
                        }
                    }
                    (Some(_), Some(_)) => {
                        let diff = audio.xruns - *xruns;
                        if diff > 0 {
                            Some(CheckResult::passed(
                                format!("The dropout count rose by {}.", diff),
                                &[("dropouts", diff as f64), ("seconds", elapsed)],
                            ))
                        } else if deadline {
                            Some(CheckResult::failed(
                                format!(
                                    "The dropout count did not rise within {} seconds.",
                                    whole(elapsed)
                                ),
                                &[("dropouts", 0.0), ("seconds", elapsed)],
                            ))
                        } else {
                            None
                        }
                    }
                    (None, None) => {
                        if deadline {
                            if *had_play {
                                Some(CheckResult::unclear(
                                    "The deck stopped playing, so the check could not finish."
                                        .into(),
                                    &[("seconds", elapsed)],
                                ))
                            } else {
                                Some(CheckResult::unclear(
                                    "No deck played during the check.".into(),
                                    &[("seconds", elapsed)],
                                ))
                            }
                        } else {
                            None
                        }
                    }
                }
            }
            Inner::HeadphoneCue { deck } => {
                let status = app.status()?;
                let Some(mixer) = deck_mixer(&status, *deck) else {
                    return Ok(Some(CheckResult::old("the mixer values")));
                };
                if mixer.headphone_cue {
                    Some(CheckResult::passed(
                        format!(
                            "{} is in the headphones after {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed), ("headphone_cue", 1.0)],
                    ))
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "The headphone cue for {} did not turn on within {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed), ("headphone_cue", 0.0)],
                    ))
                } else {
                    None
                }
            }
            Inner::SplitOn => {
                let status = app.status()?;
                match status.cue_split {
                    None => return Ok(Some(CheckResult::old("SPLIT"))),
                    Some(true) => Some(CheckResult::passed(
                        format!("SPLIT was on after {} seconds.", whole(elapsed)),
                        &[("seconds", elapsed), ("split", 1.0)],
                    )),
                    Some(false) if deadline => Some(CheckResult::unclear(
                        format!("SPLIT did not turn on within {} seconds.", whole(elapsed)),
                        &[("seconds", elapsed), ("split", 0.0)],
                    )),
                    Some(false) => None,
                }
            }
            Inner::VolumeSilent { deck, last } => {
                let status = app.status()?;
                let Some(mixer) = deck_mixer(&status, *deck) else {
                    return Ok(Some(CheckResult::old("the mixer values")));
                };
                *last = mixer.volume_db;
                if is_silent(mixer.volume_db) {
                    Some(CheckResult::passed(
                        format!(
                            "The volume of {} is silent after {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[("volume_db", mixer.volume_db as f64), ("seconds", elapsed)],
                    ))
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "The volume of {} did not go silent within {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[("volume_db", mixer.volume_db as f64), ("seconds", elapsed)],
                    ))
                } else {
                    None
                }
            }
            Inner::GainMoves {
                deck,
                gain_start,
                last_gain,
                last_volume,
            } => {
                let status = app.status()?;
                let Some(mixer) = deck_mixer(&status, *deck) else {
                    return Ok(Some(CheckResult::old("the mixer values")));
                };
                *last_gain = mixer.gain_db;
                *last_volume = mixer.volume_db;
                if !is_silent(mixer.volume_db) {
                    return Ok(Some(CheckResult::failed(
                        format!(
                            "The volume of {} moved away from silent to {} dB.",
                            deck_label(*deck),
                            fmt_num(mixer.volume_db as f64)
                        ),
                        &[("volume_db", mixer.volume_db as f64)],
                    )));
                }
                let start_gain = *gain_start.get_or_insert(mixer.gain_db);
                let change = (mixer.gain_db - start_gain).abs();
                if change >= 3.0 - 1e-4 {
                    Some(CheckResult::passed(
                        format!(
                            "GAIN moved by {} dB while the volume stayed silent.",
                            fmt_num(change as f64)
                        ),
                        &[
                            ("gain_change_db", change as f64),
                            ("volume_db", mixer.volume_db as f64),
                            ("seconds", elapsed),
                        ],
                    ))
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "GAIN did not move by 3 dB within {} seconds.",
                            whole(elapsed)
                        ),
                        &[("gain_change_db", change as f64), ("seconds", elapsed)],
                    ))
                } else {
                    None
                }
            }
            Inner::VolumeBackToNormal {
                deck,
                saw_silent,
                last,
            } => {
                let status = app.status()?;
                let Some(mixer) = deck_mixer(&status, *deck) else {
                    return Ok(Some(CheckResult::old("the mixer values")));
                };
                let volume = mixer.volume_db;
                *last = volume;
                if is_silent(volume) {
                    *saw_silent = true;
                }
                if near_zero(volume) {
                    if *saw_silent {
                        Some(CheckResult::passed(
                            format!(
                                "The volume went from silent to 0 dB after {} seconds.",
                                whole(elapsed)
                            ),
                            &[("volume_db", volume as f64), ("seconds", elapsed)],
                        ))
                    } else {
                        Some(CheckResult::failed(
                            "The volume was not silent when the step started.".into(),
                            &[("volume_db", volume as f64)],
                        ))
                    }
                } else if deadline {
                    if *saw_silent && !is_silent(volume) {
                        Some(CheckResult::failed(
                            format!(
                                "The volume stopped at {} dB instead of 0 dB.",
                                fmt_num(volume as f64)
                            ),
                            &[("volume_db", volume as f64)],
                        ))
                    } else {
                        Some(CheckResult::unclear(
                            format!(
                                "The volume did not return to 0 dB within {} seconds.",
                                whole(elapsed)
                            ),
                            &[("volume_db", volume as f64), ("seconds", elapsed)],
                        ))
                    }
                } else {
                    None
                }
            }
            Inner::VolumeFaderRange {
                deck,
                cursor,
                mapped,
                gain_start,
                saw_silent,
                reached_zero,
                controller_events,
                last_volume,
            } => {
                if !*mapped {
                    return Ok(Some(CheckResult::unclear(
                        format!(
                            "The volume fader for {} is not mapped to a controller.",
                            deck_label(*deck)
                        ),
                        &[("mapped", 0.0)],
                    )));
                }
                let status = app.status()?;
                let Some(mixer) = deck_mixer(&status, *deck) else {
                    return Ok(Some(CheckResult::old("the mixer values")));
                };
                let gain = mixer.gain_db;
                let volume = mixer.volume_db;
                *last_volume = volume;
                let start_gain = *gain_start.get_or_insert(gain);
                let target = fader_target(*deck);
                let events = monitor_new(app, cursor)?;
                for event in events {
                    if event.target.as_deref() == Some(target.as_str())
                        && !event.waiting
                        && let (Some(before), Some(after)) = (event.before, event.after)
                        && (after - before).abs() > 1e-4
                    {
                        *controller_events += 1;
                        if is_silent(before) || is_silent(after) {
                            *saw_silent = true;
                        }
                        if near_zero(after) {
                            *reached_zero = true;
                        }
                    }
                }
                if is_silent(volume) {
                    *saw_silent = true;
                }
                let gain_change = (gain - start_gain).abs();
                if gain_change > DB_TOLERANCE {
                    return Ok(Some(CheckResult::failed(
                        format!(
                            "GAIN moved by {} dB during the check.",
                            fmt_num(gain_change as f64)
                        ),
                        &[("gain_change_db", gain_change as f64), ("limit_db", 0.05)],
                    )));
                }
                if *reached_zero && near_zero(volume) && *saw_silent && *controller_events > 0 {
                    Some(CheckResult::passed(
                        format!(
                            "The controller moved {} volume from silent to 0 dB after {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[
                            ("volume_db", volume as f64),
                            ("seconds", elapsed),
                            ("controller_events", f64::from(*controller_events)),
                        ],
                    ))
                } else if deadline {
                    if near_zero(volume) {
                        Some(CheckResult::failed(
                            format!(
                                "The volume of {} reached 0 dB, but not from the controller.",
                                deck_label(*deck)
                            ),
                            &[
                                ("volume_db", volume as f64),
                                ("controller_events", f64::from(*controller_events)),
                            ],
                        ))
                    } else {
                        Some(CheckResult::unclear(
                            format!(
                                "The controller did not move {} volume from silent to 0 dB within {} seconds.",
                                deck_label(*deck),
                                whole(elapsed)
                            ),
                            &[
                                ("volume_db", volume as f64),
                                ("controller_events", f64::from(*controller_events)),
                            ],
                        ))
                    }
                } else {
                    None
                }
            }
            Inner::BandKnobRange {
                mode,
                cursor,
                has_band_map,
                mapped,
                saw_silent,
                saw_middle,
                saw_top,
                min_db,
                mid_db,
                top_db,
                fourteen_bit,
            } => {
                if !*has_band_map {
                    return Ok(Some(CheckResult::unclear(
                        "No sound band knob is mapped to a controller.".into(),
                        &[("mapped", 0.0)],
                    )));
                }
                let current_mode = app.isolator_mode()?;
                if current_mode != *mode {
                    return Ok(Some(CheckResult::unclear(
                        format!("The isolator mode is not {} now.", mode_label(*mode)),
                        &[("seconds", elapsed)],
                    )));
                }
                let status = app.status()?;
                let deck_to_check = mapped.map(|b| b.deck()).unwrap_or(DeckId::A);
                if deck_mixer(&status, deck_to_check).is_none() {
                    return Ok(Some(CheckResult::old("the mixer values")));
                }
                let cap = cap_db(*mode);
                let events = monitor_new(app, cursor)?;
                for event in events {
                    let Some(target) = event.target.as_deref() else {
                        continue;
                    };
                    let Some((deck, band)) = band_target(target) else {
                        continue;
                    };
                    if event.waiting {
                        continue;
                    }
                    let Some(after) = event.after else {
                        continue;
                    };
                    let band_ref = BandRef::new(deck, band);
                    if mapped.is_none() {
                        *mapped = Some(band_ref);
                    }
                    if *mapped != Some(band_ref) {
                        continue;
                    }
                    if event.value > 127 {
                        *fourteen_bit = true;
                    }
                    let max_value = if *fourteen_bit { 16383u16 } else { 127u16 };
                    let mid_range = if *fourteen_bit {
                        [8191u16, 8192]
                    } else {
                        [63, 64]
                    };
                    if is_silent(after) {
                        *saw_silent = true;
                        *min_db = Some(after);
                    }
                    if near_zero(after) {
                        *saw_middle = true;
                        *mid_db = Some(after);
                    }
                    if (after - cap).abs() <= DB_TOLERANCE {
                        *saw_top = true;
                        *top_db = Some(after);
                    }
                    if event.value == 0 {
                        if !is_silent(after) {
                            return Ok(Some(CheckResult::failed(
                                format!(
                                    "The lowest position of the band knob is {} dB instead of silent.",
                                    fmt_num(after as f64)
                                ),
                                &[("min_db", after as f64)],
                            )));
                        }
                    } else if mid_range.contains(&event.value) {
                        if !near_zero(after) {
                            return Ok(Some(CheckResult::failed(
                                format!(
                                    "The middle of the band knob is {} dB instead of 0 dB.",
                                    fmt_num(after as f64)
                                ),
                                &[("middle_db", after as f64)],
                            )));
                        }
                    } else if event.value == max_value && (after - cap).abs() > DB_TOLERANCE {
                        return Ok(Some(CheckResult::failed(
                            format!(
                                "The top of the band knob is {} dB instead of {} dB.",
                                fmt_num(after as f64),
                                fmt_num(cap as f64)
                            ),
                            &[("top_db", after as f64), ("expected_db", cap as f64)],
                        )));
                    }
                }
                if *saw_silent && *saw_middle && *saw_top {
                    let low = min_db.unwrap_or(-60.0);
                    let middle = mid_db.unwrap_or(0.0);
                    let top = top_db.unwrap_or(cap);
                    Some(CheckResult::passed(
                        format!(
                            "The band knob reached silent, 0 dB and {} dB.",
                            fmt_num(top as f64)
                        ),
                        &[
                            ("min_db", low as f64),
                            ("middle_db", middle as f64),
                            ("top_db", top as f64),
                        ],
                    ))
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "The band knob did not reach silent, 0 dB and {} dB within {} seconds.",
                            fmt_num(cap as f64),
                            whole(elapsed)
                        ),
                        &[
                            ("top_db", top_db.unwrap_or(0.0) as f64),
                            ("seconds", elapsed),
                        ],
                    ))
                } else {
                    None
                }
            }
            Inner::BandAt3Db {
                cursor,
                has_band_map,
                last,
                controller_events,
            } => {
                if !*has_band_map {
                    return Ok(Some(CheckResult::unclear(
                        "No sound band knob is mapped to a controller.".into(),
                        &[("mapped", 0.0)],
                    )));
                }
                let status = app.status()?;
                if status.deck_a.mixer.is_none() && status.deck_b.mixer.is_none() {
                    return Ok(Some(CheckResult::old("the mixer values")));
                }
                let events = monitor_new(app, cursor)?;
                for event in events {
                    let Some(target) = event.target.as_deref() else {
                        continue;
                    };
                    let Some((deck, band)) = band_target(target) else {
                        continue;
                    };
                    if event.waiting {
                        continue;
                    }
                    let Some(after) = event.after else {
                        continue;
                    };
                    *controller_events += 1;
                    *last = Some(after);
                    if (after - 3.0).abs() <= 0.5 {
                        memory.band = Some(BandRef::new(deck, band));
                        return Ok(Some(CheckResult::passed(
                            format!("The band is set to {} dB.", fmt_num(after as f64)),
                            &[("gain_db", after as f64), ("band", band as f64)],
                        )));
                    }
                }
                if deadline {
                    if *controller_events == 0 {
                        for deck in [DeckId::A, DeckId::B] {
                            if let Some(mixer) = deck_mixer(&status, deck) {
                                for band in &mixer.bands {
                                    if (band.playing_db - 3.0).abs() <= 0.5 {
                                        return Ok(Some(CheckResult::failed(
                                            format!(
                                                "A band is at {} dB, but it was set from the screen, not from the controller.",
                                                fmt_num(band.playing_db as f64)
                                            ),
                                            &[
                                                ("gain_db", band.playing_db as f64),
                                                (
                                                    "controller_events",
                                                    f64::from(*controller_events),
                                                ),
                                            ],
                                        )));
                                    }
                                }
                            }
                        }
                    }
                    return Ok(Some(CheckResult::unclear(
                        format!(
                            "The band did not reach about 3 dB within {} seconds.",
                            whole(elapsed)
                        ),
                        &[
                            ("gain_db", last.unwrap_or(0.0) as f64),
                            ("seconds", elapsed),
                        ],
                    )));
                }
                None
            }
            Inner::BandWaitsForPickup {
                cursor,
                band,
                saw_waiting,
                waiting_events,
                wait_db,
                last_db,
            } => {
                let status = app.status()?;
                let deck = band.deck();
                let Some(mixer) = deck_mixer(&status, deck) else {
                    return Ok(Some(CheckResult::old("the mixer values")));
                };
                let current_db = band_db(mixer, band.band as usize);
                *last_db = Some(current_db);
                let band_slot = (band.deck(), band.band as usize);
                let events = monitor_new(app, cursor)?;
                for event in events {
                    let Some(target) = event.target.as_deref() else {
                        continue;
                    };
                    let Some((event_deck, event_band)) = band_target(target) else {
                        continue;
                    };
                    if (event_deck, event_band) != band_slot {
                        continue;
                    }
                    if event.waiting {
                        *saw_waiting = true;
                        *waiting_events += 1;
                        if wait_db.is_none() {
                            *wait_db = Some(current_db);
                        }
                    } else {
                        let (Some(before), Some(after)) = (event.before, event.after) else {
                            continue;
                        };
                        let jump = (after - before).abs();
                        if *saw_waiting {
                            if jump > 1.5 + 1e-4 {
                                return Ok(Some(CheckResult::failed(
                                    format!(
                                        "The band jumped by {} dB when PICKUP let go.",
                                        fmt_num(jump as f64)
                                    ),
                                    &[
                                        ("jump_db", jump as f64),
                                        ("waiting_events", f64::from(*waiting_events)),
                                    ],
                                )));
                            }
                            return Ok(Some(CheckResult::passed(
                                format!(
                                    "The band waited for PICKUP and then moved by {} dB.",
                                    fmt_num(jump as f64)
                                ),
                                &[
                                    ("jump_db", jump as f64),
                                    ("waiting_events", f64::from(*waiting_events)),
                                ],
                            )));
                        } else if jump > 1.5 + 1e-4 {
                            return Ok(Some(CheckResult::failed(
                                format!(
                                    "The band jumped by {} dB without waiting for PICKUP.",
                                    fmt_num(jump as f64)
                                ),
                                &[("jump_db", jump as f64), ("waiting_events", 0.0)],
                            )));
                        }
                    }
                }
                if *saw_waiting && let Some(start_db) = *wait_db {
                    let change = (current_db - start_db).abs();
                    if change > DB_TOLERANCE {
                        return Ok(Some(CheckResult::failed(
                            format!(
                                "The band changed by {} dB while PICKUP was waiting.",
                                fmt_num(change as f64)
                            ),
                            &[
                                ("change_db", change as f64),
                                ("waiting_events", f64::from(*waiting_events)),
                            ],
                        )));
                    }
                }
                if deadline {
                    let _ = last_db;
                    Some(CheckResult::unclear(
                        format!(
                            "The band did not wait for PICKUP and move within {} seconds.",
                            whole(elapsed)
                        ),
                        &[
                            ("waiting_events", f64::from(*waiting_events)),
                            ("seconds", elapsed),
                        ],
                    ))
                } else {
                    None
                }
            }
            Inner::AutoDjOn => {
                let status = app.status()?;
                match status.auto_dj {
                    None => return Ok(Some(CheckResult::old("the AutoDJ state"))),
                    Some(true) => Some(CheckResult::passed(
                        format!("AutoDJ was on after {} seconds.", whole(elapsed)),
                        &[("seconds", elapsed), ("auto_dj", 1.0)],
                    )),
                    Some(false) if deadline => Some(CheckResult::unclear(
                        format!("AutoDJ did not turn on within {} seconds.", whole(elapsed)),
                        &[("seconds", elapsed), ("auto_dj", 0.0)],
                    )),
                    Some(false) => None,
                }
            }
            Inner::BumpKeepsAutoDj {
                cursor,
                auto_on,
                saw_waiting,
                waiting_since_ms,
                waiting_events,
                target,
                setting_start,
            } => {
                let status = app.status()?;
                let Some(auto) = status.auto_dj else {
                    return Ok(Some(CheckResult::old("the AutoDJ state")));
                };
                if !auto {
                    if *saw_waiting {
                        return Ok(Some(CheckResult::failed(
                            "AutoDJ stopped when the held-back fader moved.".into(),
                            &[
                                ("auto_dj", 0.0),
                                ("waiting_events", f64::from(*waiting_events)),
                            ],
                        )));
                    }
                    if !*auto_on {
                        return Ok(Some(CheckResult::unclear(
                            "AutoDJ was not on when the check started.".into(),
                            &[("auto_dj", 0.0)],
                        )));
                    }
                } else {
                    *auto_on = true;
                }
                let events = monitor_new(app, cursor)?;
                for event in events {
                    let Some(setting) = event_target_setting(event.target.as_deref()) else {
                        continue;
                    };
                    if event.waiting {
                        *saw_waiting = true;
                        *waiting_events += 1;
                        if target.is_none() {
                            *target = Some(setting);
                            *setting_start = setting_value(&status, setting);
                            *waiting_since_ms = Some(now_ms);
                        }
                    } else if matches!(setting, SettingRef::DeckVolume(_))
                        && let (Some(before), Some(after)) = (event.before, event.after)
                        && (after - before).abs() > DB_TOLERANCE
                    {
                        return Ok(Some(CheckResult::failed(
                            format!(
                                "The fader moved the setting by {} while AutoDJ was on.",
                                fmt_num((after - before).abs() as f64)
                            ),
                            &[("change", (after - before).abs() as f64)],
                        )));
                    }
                }
                if let (Some(setting), Some(start)) = (*target, *setting_start)
                    && matches!(setting, SettingRef::DeckVolume(_))
                    && let Some(now_value) = setting_value(&status, setting)
                {
                    let change = (now_value - start).abs();
                    if *saw_waiting && change > DB_TOLERANCE {
                        return Ok(Some(CheckResult::failed(
                            format!(
                                "The fader moved the setting by {} while PICKUP was waiting.",
                                fmt_num(change as f64)
                            ),
                            &[
                                ("change", change as f64),
                                ("waiting_events", f64::from(*waiting_events)),
                            ],
                        )));
                    }
                }
                if *saw_waiting
                    && auto
                    && waiting_since_ms
                        .map(|started| now_ms >= started.saturating_add(1000))
                        .unwrap_or(false)
                {
                    Some(CheckResult::passed(
                        "AutoDJ stayed on for 1 second while PICKUP held the fader back.".into(),
                        &[
                            ("seconds", 1.0),
                            ("waiting_events", f64::from(*waiting_events)),
                        ],
                    ))
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "No held-back fader movement was seen within {} seconds.",
                            whole(elapsed)
                        ),
                        &[
                            ("waiting_events", f64::from(*waiting_events)),
                            ("seconds", elapsed),
                        ],
                    ))
                } else {
                    None
                }
            }
            Inner::TakeoverStopsAutoDj {
                cursor,
                auto_on,
                takeover,
                takeover_ms,
            } => {
                let status = app.status()?;
                let Some(auto) = status.auto_dj else {
                    return Ok(Some(CheckResult::old("the AutoDJ state")));
                };
                if !auto && !*auto_on && !*takeover {
                    return Ok(Some(CheckResult::unclear(
                        "AutoDJ was not on when the check started.".into(),
                        &[("auto_dj", 0.0)],
                    )));
                }
                if auto {
                    *auto_on = true;
                }
                let events = monitor_new(app, cursor)?;
                for event in events {
                    if event_target_setting(event.target.as_deref()).is_none() || event.waiting {
                        continue;
                    }
                    if let (Some(before), Some(after)) = (event.before, event.after)
                        && (after - before).abs() > DB_TOLERANCE
                        && !*takeover
                    {
                        *takeover = true;
                        *takeover_ms = Some(now_ms);
                    }
                }
                if *takeover {
                    if !auto {
                        let took = takeover_ms
                            .map(|started| seconds_between(started, now_ms))
                            .unwrap_or(0.0);
                        return Ok(Some(CheckResult::passed(
                            format!(
                                "AutoDJ stopped after the fader took over in {} seconds.",
                                fmt_num(took)
                            ),
                            &[("seconds", took), ("auto_dj", 0.0)],
                        )));
                    }
                    if let Some(started) = *takeover_ms
                        && now_ms >= started.saturating_add(3000)
                    {
                        return Ok(Some(CheckResult::failed(
                            "AutoDJ stayed on after the fader took over.".into(),
                            &[("auto_dj", 1.0), ("seconds", 3.0)],
                        )));
                    }
                }
                if deadline {
                    Some(CheckResult::unclear(
                        format!("No fader took over within {} seconds.", whole(elapsed)),
                        &[("seconds", elapsed)],
                    ))
                } else {
                    None
                }
            }
            Inner::TwoControlsNoJump {
                cursor,
                target,
                sources,
                range,
                first_source,
            } => {
                let events = monitor_new(app, cursor)?;
                for event in events {
                    if event.target.as_deref() != Some(target.as_str())
                        || !sources.iter().any(|s| s == &event.source)
                        || event.waiting
                    {
                        continue;
                    }
                    let (Some(before), Some(after)) = (event.before, event.after) else {
                        continue;
                    };
                    let change = (after - before).abs();
                    if first_source.is_none() {
                        if change <= 1e-6 {
                            continue;
                        }
                        *first_source = Some(event.source.clone());
                        continue;
                    }
                    if first_source.as_deref() == Some(event.source.as_str()) {
                        continue;
                    }
                    let jump = change as f64;
                    let percent = jump / *range * 100.0;
                    let allowed = 0.05 * *range + 1e-4;
                    if jump <= allowed {
                        return Ok(Some(CheckResult::passed(
                            format!(
                                "The second control moved the setting by {} percent of its range.",
                                fmt_num(percent)
                            ),
                            &[("jump_percent", percent), ("range", *range)],
                        )));
                    }
                    return Ok(Some(CheckResult::failed(
                        format!(
                            "The second control jumped by {} percent of its range.",
                            fmt_num(percent)
                        ),
                        &[("jump_percent", percent), ("range", *range)],
                    )));
                }
                if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "The two controls did not both move the setting within {} seconds.",
                            whole(elapsed)
                        ),
                        &[
                            (
                                "sources_seen",
                                if first_source.is_some() { 1.0 } else { 0.0 },
                            ),
                            ("seconds", elapsed),
                        ],
                    ))
                } else {
                    None
                }
            }
            Inner::LoadButtonWaits {
                enter,
                before_a,
                before_b,
            } => {
                let status = app.status()?;
                if status.enter_deck.is_none() {
                    return Ok(Some(CheckResult::old("the ENTER deck")));
                }
                let target = deck_status(&status, *enter);
                let other = enter.other();
                let other_status = deck_status(&status, other);
                let before_target = if *enter == DeckId::A {
                    *before_a
                } else {
                    *before_b
                };
                let before_other = if *enter == DeckId::A {
                    *before_b
                } else {
                    *before_a
                };
                let new_target = track_fingerprint(target);
                let new_other = track_fingerprint(other_status);
                let target_changed = new_target.is_some() && new_target != before_target;
                let other_changed = new_other.is_some() && new_other != before_other;
                if target_changed {
                    if target.is_playing {
                        Some(CheckResult::failed(
                            "The new track started playing.".into(),
                            &[("playing", 1.0)],
                        ))
                    } else if !target.loading && target.load_error.is_some() {
                        Some(CheckResult::failed(
                            "The new track did not load.".into(),
                            &[("load_error", 1.0)],
                        ))
                    } else if !target.loading && target.source == DeckSource::File {
                        Some(CheckResult::passed(
                            format!(
                                "The track loaded on {} and did not play after {} seconds.",
                                deck_label(*enter),
                                whole(elapsed)
                            ),
                            &[("seconds", elapsed), ("playing", 0.0)],
                        ))
                    } else {
                        None
                    }
                } else if other_changed {
                    Some(CheckResult::failed(
                        format!(
                            "The track loaded on {} instead of {}.",
                            deck_label(other),
                            deck_label(*enter)
                        ),
                        &[("wrong_deck", 1.0)],
                    ))
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "No new track arrived on {} within {} seconds.",
                            deck_label(*enter),
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed)],
                    ))
                } else {
                    None
                }
            }
            Inner::FollowsRecord { deck, mode } => {
                let dvs = app.dvs_status()?;
                let deck_status = if *deck == DeckId::A {
                    &dvs.deck_a
                } else {
                    &dvs.deck_b
                };
                let follows = dvs.dvs_enabled
                    && deck_status.lock == DvsLockState::Locked
                    && deck_status.mode == *mode
                    && deck_status.effective_mode != DvsMode::Int;
                if follows {
                    memory.interface_returned =
                        memory.interface_returned.filter(|value| value != deck);
                    Some(CheckResult::passed(
                        format!(
                            "{} follows the record in {} after {} seconds.",
                            deck_label(*deck),
                            timecode_label(*mode),
                            whole(elapsed)
                        ),
                        &[
                            ("seconds", elapsed),
                            ("signal_quality", f64::from(deck_status.signal_quality)),
                        ],
                    ))
                } else if deadline {
                    if memory.interface_returned == Some(*deck) {
                        Some(CheckResult::failed(
                            format!(
                                "{} did not follow the record again within {} seconds.",
                                deck_label(*deck),
                                whole(elapsed)
                            ),
                            &[("seconds", elapsed)],
                        ))
                    } else {
                        Some(CheckResult::unclear(
                            format!(
                                "{} did not follow the record in {} within {} seconds.",
                                deck_label(*deck),
                                timecode_label(*mode),
                                whole(elapsed)
                            ),
                            &[("seconds", elapsed)],
                        ))
                    }
                } else {
                    None
                }
            }
            Inner::InterfaceGone { deck, input_hash } => {
                let status = app.status()?;
                let Some(audio) = &status.audio else {
                    return Ok(Some(CheckResult::old("the audio inputs")));
                };
                let Some(route) = input_route(audio, *deck) else {
                    return Ok(Some(CheckResult::failed(
                        "The deck has no input set.".into(),
                        &[("input", 0.0)],
                    )));
                };
                let now_hash = input_device_hash(route);
                let gone = audio.hotplug == HotplugState::Lost
                    || !route.active
                    || (input_hash.is_some() && now_hash != *input_hash);
                if gone {
                    memory.interface_gone = Some(*deck);
                    memory.interface_hash = *input_hash;
                    Some(CheckResult::passed(
                        format!(
                            "The interface for {} went away after {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed), ("active", 0.0)],
                    ))
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "The interface for {} did not go away within {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed), ("active", 1.0)],
                    ))
                } else {
                    None
                }
            }
            Inner::InterfaceBack { deck, input_hash } => {
                let status = app.status()?;
                let Some(audio) = &status.audio else {
                    return Ok(Some(CheckResult::old("the audio inputs")));
                };
                let Some(route) = input_route(audio, *deck) else {
                    if deadline {
                        return Ok(Some(CheckResult::unclear(
                            format!(
                                "The interface did not come back within {} seconds.",
                                whole(elapsed)
                            ),
                            &[("seconds", elapsed)],
                        )));
                    }
                    return Ok(None);
                };
                let now_hash = input_device_hash(route);
                if route.active && audio.hotplug != HotplugState::Lost {
                    if input_hash.is_some() && now_hash != *input_hash {
                        return Ok(Some(CheckResult::failed(
                            "A different sound device came back.".into(),
                            &[("same_device", 0.0), ("seconds", elapsed)],
                        )));
                    }
                    memory.interface_returned = Some(*deck);
                    memory.interface_gone = None;
                    Some(CheckResult::passed(
                        format!("The interface came back after {} seconds.", whole(elapsed)),
                        &[("seconds", elapsed)],
                    ))
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "The interface did not come back within {} seconds.",
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed)],
                    ))
                } else {
                    None
                }
            }
            Inner::LiveWithRiaa { deck, riaa } => {
                let status = app.status()?;
                let deck_status = deck_status(&status, *deck);
                let Some(mixer) = &deck_status.mixer else {
                    return Ok(Some(CheckResult::old("the mixer values")));
                };
                let is_live = deck_status.source == DeckSource::Live;
                if is_live && mixer.live.riaa == *riaa {
                    Some(CheckResult::passed(
                        format!(
                            "{} is on LIVE with RIAA {} after {} seconds.",
                            deck_label(*deck),
                            if *riaa { "on" } else { "off" },
                            whole(elapsed)
                        ),
                        &[
                            ("seconds", elapsed),
                            ("riaa", if *riaa { 1.0 } else { 0.0 }),
                        ],
                    ))
                } else if deadline {
                    if is_live {
                        Some(CheckResult::failed(
                            format!(
                                "{} is on LIVE, but RIAA is {}.",
                                deck_label(*deck),
                                if mixer.live.riaa { "on" } else { "off" }
                            ),
                            &[("riaa", if mixer.live.riaa { 1.0 } else { 0.0 })],
                        ))
                    } else {
                        Some(CheckResult::unclear(
                            format!(
                                "{} was not switched to LIVE within {} seconds.",
                                deck_label(*deck),
                                whole(elapsed)
                            ),
                            &[("seconds", elapsed)],
                        ))
                    }
                } else {
                    None
                }
            }
            Inner::LiveRunning { deck } => {
                let status = app.status()?;
                let Some(audio) = &status.audio else {
                    return Ok(Some(CheckResult::old("the audio inputs")));
                };
                let Some(route) = input_route(audio, *deck) else {
                    return Ok(Some(CheckResult::failed(
                        "The deck has no input set.".into(),
                        &[("input", 0.0)],
                    )));
                };
                let deck_status = deck_status(&status, *deck);
                let running = deck_status.source == DeckSource::Live && route.active;
                if running {
                    Some(CheckResult::passed(
                        format!(
                            "{} is running on LIVE after {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed), ("active", 1.0)],
                    ))
                } else if deadline {
                    if deck_status.source == DeckSource::Live {
                        Some(CheckResult::failed(
                            format!(
                                "{} is on LIVE but its input is not running.",
                                deck_label(*deck)
                            ),
                            &[("active", 0.0)],
                        ))
                    } else {
                        Some(CheckResult::unclear(
                            format!(
                                "{} was not switched to LIVE within {} seconds.",
                                deck_label(*deck),
                                whole(elapsed)
                            ),
                            &[("seconds", elapsed)],
                        ))
                    }
                } else {
                    None
                }
            }
            Inner::LiveFellToFile {
                deck,
                file_since_ms,
            } => {
                let status = app.status()?;
                let deck_status = deck_status(&status, *deck);
                let file_silent = deck_status.source == DeckSource::File
                    && !deck_status.is_playing
                    && !deck_status.loading;
                if file_silent {
                    if file_since_ms.is_none() {
                        *file_since_ms = Some(now_ms);
                        if self.deadline_ms < now_ms.saturating_add(3000) {
                            self.deadline_ms = now_ms.saturating_add(3000);
                        }
                    }
                    if now_ms >= file_since_ms.unwrap().saturating_add(3000) {
                        Some(CheckResult::passed(
                            format!(
                                "{} went to FILE and stayed silent for 3 seconds.",
                                deck_label(*deck)
                            ),
                            &[("seconds", 3.0)],
                        ))
                    } else {
                        None
                    }
                } else if let Some(since) = *file_since_ms {
                    Some(CheckResult::failed(
                        format!("{} left FILE or started playing again.", deck_label(*deck)),
                        &[("file_seconds", seconds_between(since, now_ms))],
                    ))
                } else if deadline {
                    Some(CheckResult::failed(
                        format!(
                            "{} did not go to FILE within {} seconds.",
                            deck_label(*deck),
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed)],
                    ))
                } else {
                    None
                }
            }
            Inner::StickerDrops {
                deck,
                drops,
                last_lock,
                positions,
                pending,
            } => {
                let telemetry = app.dvs_telemetry(*deck)?;
                let lock = telemetry.lock;
                if *last_lock != DvsLockState::Locked && lock == DvsLockState::Locked {
                    if let Some(raw) = telemetry.raw_timecode_seconds {
                        if raw.is_finite() {
                            positions.push(raw);
                        }
                    } else {
                        *pending = true;
                    }
                } else if *pending && lock == DvsLockState::Locked {
                    if let Some(raw) = telemetry.raw_timecode_seconds
                        && raw.is_finite()
                    {
                        positions.push(raw);
                        *pending = false;
                    }
                } else if lock != DvsLockState::Locked {
                    *pending = false;
                }
                *last_lock = lock;
                if positions.len() >= 2 {
                    let spread = spread_of(positions);
                    if spread > 0.1 + 1e-9 {
                        return Ok(Some(CheckResult::failed(
                            format!("The drops differed by {} seconds.", fmt_num(spread)),
                            &[("drops", positions.len() as f64), ("spread", spread)],
                        )));
                    }
                }
                if *drops == 0 {
                    Some(CheckResult::passed(
                        "No drops were needed.".into(),
                        &[("drops", 0.0), ("spread", 0.0)],
                    ))
                } else if positions.len() >= usize::from(*drops) {
                    let spread = spread_of(positions);
                    if spread <= 0.1 + 1e-9 {
                        Some(CheckResult::passed(
                            format!(
                                "The {} drops were within {} seconds of each other.",
                                drops,
                                fmt_num(spread)
                            ),
                            &[("drops", f64::from(*drops)), ("spread", spread)],
                        ))
                    } else {
                        Some(CheckResult::failed(
                            format!("The drops differed by {} seconds.", fmt_num(spread)),
                            &[("drops", positions.len() as f64), ("spread", spread)],
                        ))
                    }
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "Only {} of {} drops were seen within {} seconds.",
                            positions.len(),
                            drops,
                            whole(elapsed)
                        ),
                        &[
                            ("drops", positions.len() as f64),
                            ("needed", f64::from(*drops)),
                            ("seconds", elapsed),
                        ],
                    ))
                } else {
                    None
                }
            }
            Inner::LoadedAndWaiting { before_a, before_b } => {
                let status = app.status()?;
                let fp_a = track_fingerprint(&status.deck_a);
                let fp_b = track_fingerprint(&status.deck_b);
                let new_a = fp_a.is_some() && fp_a != *before_a;
                let new_b = fp_b.is_some() && fp_b != *before_b;
                if new_a || new_b {
                    let new_deck = if new_a && !new_b {
                        DeckId::A
                    } else if new_b && !new_a {
                        DeckId::B
                    } else if new_a {
                        DeckId::A
                    } else {
                        DeckId::B
                    };
                    let deck_status = deck_status(&status, new_deck);
                    if status.deck_a.is_playing || status.deck_b.is_playing {
                        Some(CheckResult::failed(
                            "A deck started playing after the load.".into(),
                            &[("playing", 1.0)],
                        ))
                    } else if !deck_status.loading && deck_status.load_error.is_some() {
                        Some(CheckResult::failed(
                            "The deck reported a load error.".into(),
                            &[("load_error", 1.0)],
                        ))
                    } else if !deck_status.loading && deck_status.source == DeckSource::File {
                        Some(CheckResult::passed(
                            format!(
                                "The track loaded on {} and nothing plays after {} seconds.",
                                deck_label(new_deck),
                                whole(elapsed)
                            ),
                            &[("seconds", elapsed), ("playing", 0.0)],
                        ))
                    } else {
                        None
                    }
                } else if deadline {
                    Some(CheckResult::unclear(
                        format!(
                            "No new track was loaded on either deck within {} seconds.",
                            whole(elapsed)
                        ),
                        &[("seconds", elapsed)],
                    ))
                } else {
                    None
                }
            }
            Inner::TestTracksMissing => match crate::sandbox::missing(store) {
                Ok(true) => Some(CheckResult::passed(
                    format!(
                        "The test tracks show as MISSING after {} seconds.",
                        whole(elapsed)
                    ),
                    &[("missing", 1.0), ("seconds", elapsed)],
                )),
                Ok(false) if deadline => Some(CheckResult::failed(
                    format!(
                        "The test tracks still show as found after {} seconds.",
                        whole(elapsed)
                    ),
                    &[("missing", 0.0), ("seconds", elapsed)],
                )),
                Ok(false) => None,
                Err(_) => Some(CheckResult::unclear(
                    "The test library could not be read.".into(),
                    &[("library", 0.0)],
                )),
            },
            Inner::TestTracksRelinked => match crate::sandbox::relinked(store) {
                Ok(true) => Some(CheckResult::passed(
                    format!(
                        "The test tracks are found again with their hot cue after {} seconds.",
                        whole(elapsed)
                    ),
                    &[("relinked", 1.0), ("seconds", elapsed)],
                )),
                Ok(false) if deadline => {
                    let still_missing = crate::sandbox::missing(store).unwrap_or(true);
                    if !still_missing {
                        Some(CheckResult::failed(
                            "The test tracks were found, but their hot cue was not kept.".into(),
                            &[("cue", 0.0), ("seconds", elapsed)],
                        ))
                    } else {
                        Some(CheckResult::unclear(
                            format!(
                                "The test tracks were not found again within {} seconds.",
                                whole(elapsed)
                            ),
                            &[("seconds", elapsed)],
                        ))
                    }
                }
                Ok(false) => None,
                Err(_) => Some(CheckResult::unclear(
                    "The test library could not be read.".into(),
                    &[("library", 0.0)],
                )),
            },
        };
        Ok(result)
    }
}

fn seconds_between(start_ms: u64, now_ms: u64) -> f64 {
    now_ms.saturating_sub(start_ms) as f64 / 1000.0
}

/// Whole seconds: nobody needs `4.25 seconds`.
fn whole(seconds: f64) -> String {
    format!("{:.0}", seconds.max(0.0))
}

fn fmt_num(value: f64) -> String {
    if !value.is_finite() {
        return "0".into();
    }
    if (value - value.round()).abs() < 0.005 {
        return format!("{:.0}", value.round());
    }
    let mut text = format!("{value:.2}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn timecode_label(mode: DvsMode) -> &'static str {
    match mode {
        DvsMode::Int => "INT",
        DvsMode::Abs => "ABS",
        DvsMode::Rel => "REL",
        DvsMode::Thru => "THRU",
    }
}

fn deck_label(deck: DeckId) -> &'static str {
    match deck {
        DeckId::A => "Deck A",
        DeckId::B => "Deck B",
    }
}

fn mode_label(mode: IsolatorMode) -> &'static str {
    match mode {
        IsolatorMode::SoundSystem => "Sound System",
        IsolatorMode::Club => "Club",
        IsolatorMode::Standard => "Standard",
    }
}

fn cap_db(mode: IsolatorMode) -> f32 {
    match mode {
        IsolatorMode::SoundSystem => 12.0,
        IsolatorMode::Club | IsolatorMode::Standard => 6.0,
    }
}

fn near_zero(db: f32) -> bool {
    db.abs() <= DB_TOLERANCE
}

fn is_silent(db: f32) -> bool {
    db <= SILENT_DB
}

fn deck_status(status: &AppStatusResult, deck: DeckId) -> &DeckStatusResult {
    match deck {
        DeckId::A => &status.deck_a,
        DeckId::B => &status.deck_b,
    }
}

fn deck_mixer(status: &AppStatusResult, deck: DeckId) -> Option<&DeckMixerStatus> {
    deck_status(status, deck).mixer.as_ref()
}

fn file_playing(deck: &DeckStatusResult) -> bool {
    deck.source == DeckSource::File && deck.is_playing && !deck.loading
}

fn fader_target(deck: DeckId) -> String {
    match deck {
        DeckId::A => "param:deck_a_fader".into(),
        DeckId::B => "param:deck_b_fader".into(),
    }
}

fn band_target(target: &str) -> Option<(DeckId, usize)> {
    let key = target.strip_prefix("param:")?;
    let id = slktr_core::params::ParamId::from_key(key)?;
    let (deck, band) = id.band_gain_slot()?;
    Some((if deck == 0 { DeckId::A } else { DeckId::B }, band))
}

fn event_target_setting(target: Option<&str>) -> Option<SettingRef> {
    match target? {
        "param:deck_a_fader" => Some(SettingRef::DeckVolume(DeckId::A)),
        "param:deck_b_fader" => Some(SettingRef::DeckVolume(DeckId::B)),
        "param:crossfader" => Some(SettingRef::Crossfader),
        _ => None,
    }
}

fn setting_value(status: &AppStatusResult, setting: SettingRef) -> Option<f32> {
    match setting {
        SettingRef::Crossfader => Some(status.crossfader),
        SettingRef::DeckVolume(deck) => deck_mixer(status, deck).map(|m| m.volume_db),
    }
}

fn band_db(mixer: &DeckMixerStatus, band: usize) -> f32 {
    let index = if mixer.bands.len() >= 4 {
        band
    } else if band == 0 {
        0
    } else {
        band - 1
    };
    mixer
        .bands
        .get(index)
        .map(|status| status.playing_db)
        .unwrap_or(-60.0)
}

fn output_hash(audio: &slktr_ipc::protocol::AudioStatusResult) -> u64 {
    let key = audio.output_id.as_deref().or(audio.output.as_deref());
    key.map(hash_str).unwrap_or(0)
}

fn input_route(
    audio: &slktr_ipc::protocol::AudioStatusResult,
    deck: DeckId,
) -> Option<&slktr_ipc::protocol::InputRoute> {
    let slot = match deck {
        DeckId::A => "deck_a",
        DeckId::B => "deck_b",
    };
    audio.inputs.iter().find(|route| route.slot == slot)
}

fn input_device_hash(route: &slktr_ipc::protocol::InputRoute) -> Option<u64> {
    route
        .device_id
        .as_deref()
        .or(route.device.as_deref())
        .map(hash_str)
}

fn hash_str(text: &str) -> u64 {
    let mut hash = 1_469_598_103_934_665_603u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    hash
}

fn track_fingerprint(deck: &DeckStatusResult) -> Option<u64> {
    if deck.source != DeckSource::File
        || (deck.duration_seconds <= 0.0 && deck.path_key.is_none() && deck.title.is_none())
    {
        return None;
    }
    let mut hash = 1_469_598_103_934_665_603u64;
    if let Some(path) = &deck.path_key {
        hash ^= hash_str(path);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    if let Some(title) = &deck.title {
        hash ^= hash_str(title);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    hash ^= deck.duration_seconds.to_bits();
    hash = hash.wrapping_mul(1_099_511_628_211);
    hash ^= u64::from(deck.sample_rate);
    hash = hash.wrapping_mul(1_099_511_628_211);
    Some(hash)
}

fn spread_of(positions: &[f64]) -> f64 {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for value in positions {
        if *value < min {
            min = *value;
        }
        if *value > max {
            max = *value;
        }
    }
    if positions.is_empty() || !min.is_finite() || !max.is_finite() {
        0.0
    } else {
        max - min
    }
}

fn monitor_new(app: &mut dyn App, cursor: &mut u64) -> Result<Vec<MidiMonitorEvent>, AppError> {
    let result = app.midi_monitor(Some(*cursor))?;
    *cursor = result.latest;
    Ok(result.events)
}

fn choose_two_controls(targets: &[MidiTarget]) -> Option<(String, Vec<String>, f64)> {
    let mut names: Vec<String> = Vec::new();
    for target in targets {
        if !names.iter().any(|name| name == &target.target) {
            names.push(target.target.clone());
        }
    }
    for name in names {
        let key = name.strip_prefix("param:")?;
        let id = slktr_core::params::ParamId::from_key(key)?;
        let range = f64::from(id.spec().max - id.spec().min);
        if range <= 0.0 {
            continue;
        }
        let mut sources: Vec<String> = Vec::new();
        for target in targets.iter().filter(|t| t.target == name) {
            if !sources.iter().any(|source| source == &target.source) {
                sources.push(target.source.clone());
            }
        }
        if sources.len() >= 2 {
            return Some((name, sources, range));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::sim::{
        SimApp, event, sim_dvs_status, sim_status, sim_target, sim_telemetry, sim_track,
    };
    use crate::model::Outcome;
    use crate::store::Store;
    use slktr_core::db::LibraryDb;
    use slktr_core::importers::TrackMove;
    use slktr_core::track_meta::{FileFingerprint, HotCue, TrackAnalysis};
    use slktr_ipc::protocol::{
        DeckId, DeckSource, DvsLockState, DvsMode, DvsTelemetryResult, IsolatorMode,
        MidiTargetsResult,
    };
    use std::path::PathBuf;

    const TEST_TRACKS: [&str; 3] = [
        "SLKTR Test Track 1.wav",
        "SLKTR Test Track 2.wav",
        "SLKTR Test Track 3.wav",
    ];

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(tag: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "slktr-hwtest-checks-{tag}-{}-{id}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn test_store(tag: &str) -> (TempRoot, Store) {
        let root = TempRoot::new(tag);
        let store_dir = root.path().join("equipment-tests");
        let library = root.path().join("library.db");
        let _ = LibraryDb::open(&library).unwrap();
        let store = Store::open_with_library(&store_dir, &library).unwrap();
        (root, store)
    }

    fn status_mut(app: &mut SimApp) -> &mut AppStatusResult {
        app.status.as_mut().expect("status is Ok")
    }

    fn deck_status_for(status: &mut AppStatusResult, deck: DeckId) -> &mut DeckStatusResult {
        if deck == DeckId::A {
            &mut status.deck_a
        } else {
            &mut status.deck_b
        }
    }

    fn telemetry_locked(deck: DeckId, raw: Option<f64>) -> DvsTelemetryResult {
        let mut telemetry = sim_telemetry(deck);
        telemetry.lock = DvsLockState::Locked;
        telemetry.raw_timecode_seconds = raw;
        telemetry
    }

    fn run_until_result(
        check: Check,
        app: &mut SimApp,
        memory: &mut CheckMemory,
        store: &Store,
    ) -> Option<CheckResult> {
        let start_ms = app.now_ms;
        let mut state = CheckState::start(check, app, memory, start_ms, store).expect("start");
        for _ in 0..14 {
            let now = app.now_ms;
            if let Some(result) = state.tick(app, now, memory, store).expect("tick") {
                return Some(result);
            }
            app.now_ms += if matches!(check, Check::NoNewDropouts { .. }) {
                600_001
            } else {
                1000
            };
        }
        None
    }

    fn timeout_result(
        check: Check,
        app: &mut SimApp,
        memory: &mut CheckMemory,
        store: &Store,
    ) -> CheckResult {
        let start_ms = app.now_ms;
        let mut state = CheckState::start(check, app, memory, start_ms, store).expect("start");
        let deadline = state.deadline_ms;
        let now = deadline.saturating_add(1000);
        app.now_ms = now;
        state
            .tick(app, now, memory, store)
            .expect("tick")
            .expect("result at deadline")
    }

    fn start_state(
        check: Check,
        app: &mut SimApp,
        memory: &mut CheckMemory,
        store: &Store,
    ) -> CheckState {
        let now = app.now_ms;
        CheckState::start(check, app, memory, now, store).unwrap()
    }

    fn tick_s(
        state: &mut CheckState,
        app: &mut SimApp,
        memory: &mut CheckMemory,
        store: &Store,
    ) -> Option<CheckResult> {
        let now = app.now_ms;
        state.tick(app, now, memory, store).unwrap()
    }

    fn tick_at(
        state: &mut CheckState,
        app: &mut SimApp,
        now: u64,
        memory: &mut CheckMemory,
        store: &Store,
    ) -> Option<CheckResult> {
        state.tick(app, now, memory, store).unwrap()
    }

    fn pass_app(check: Check) -> (SimApp, CheckMemory) {
        let mut app = SimApp::good();
        let mut memory = CheckMemory::default();
        match check {
            Check::DeckPlaying(deck) => {
                let status = status_mut(&mut app);
                let deck = deck_status_for(status, deck);
                sim_track(deck, "track-a", true);
            }
            Check::NoNewDropouts { .. } => {
                let status = status_mut(&mut app);
                sim_track(&mut status.deck_a, "track-a", true);
                status.audio.as_mut().unwrap().xruns = 2;
            }
            Check::NewDropouts => {
                let mut first = sim_status();
                sim_track(&mut first.deck_a, "track-a", true);
                first.audio.as_mut().unwrap().xruns = 3;
                let mut second = first.clone();
                second.audio.as_mut().unwrap().xruns = 5;
                app.status = Ok(second.clone());
                app.status_queue.push_back(Ok(first));
                app.status_queue.push_back(Ok(second));
            }
            Check::HeadphoneCueOn(deck) => {
                let status = status_mut(&mut app);
                deck_status_for(status, deck)
                    .mixer
                    .as_mut()
                    .unwrap()
                    .headphone_cue = true;
            }
            Check::SplitOn => {
                status_mut(&mut app).cue_split = Some(true);
            }
            Check::VolumeSilent(deck) => {
                let status = status_mut(&mut app);
                deck_status_for(status, deck)
                    .mixer
                    .as_mut()
                    .unwrap()
                    .volume_db = -60.0;
            }
            Check::GainMoves(deck) => {
                let mut first = sim_status();
                deck_status_for(&mut first, deck)
                    .mixer
                    .as_mut()
                    .unwrap()
                    .volume_db = -60.0;
                deck_status_for(&mut first, deck)
                    .mixer
                    .as_mut()
                    .unwrap()
                    .gain_db = -6.0;
                let mut second = first.clone();
                deck_status_for(&mut second, deck)
                    .mixer
                    .as_mut()
                    .unwrap()
                    .gain_db = -2.0;
                app.status_queue.push_back(Ok(first));
                app.status_queue.push_back(Ok(second));
            }
            Check::VolumeBackToNormal(deck) => {
                let mut first = sim_status();
                deck_status_for(&mut first, deck)
                    .mixer
                    .as_mut()
                    .unwrap()
                    .volume_db = -60.0;
                let mut second = first.clone();
                deck_status_for(&mut second, deck)
                    .mixer
                    .as_mut()
                    .unwrap()
                    .volume_db = 0.0;
                app.status_queue.push_back(Ok(first));
                app.status_queue.push_back(Ok(second));
            }
            Check::VolumeFaderRange(deck) => {
                let status = status_mut(&mut app);
                let target = fader_target(deck);
                let mixer = deck_status_for(status, deck).mixer.as_mut().unwrap();
                mixer.volume_db = 0.0;
                mixer.gain_db = 0.0;
                app.push_events(vec![event(
                    1,
                    "ch1:cc1",
                    &target,
                    127,
                    Some(-60.0),
                    Some(0.0),
                    false,
                )]);
            }
            Check::BandKnobRange(mode) => {
                app.isolator_mode = mode;
                let cap = cap_db(mode);
                app.push_events(vec![event(
                    1,
                    "ch1:cc5",
                    "param:sub_gain",
                    0,
                    Some(-60.0),
                    Some(-60.0),
                    false,
                )]);
                app.push_events(vec![event(
                    2,
                    "ch1:cc5",
                    "param:sub_gain",
                    64,
                    Some(0.0),
                    Some(0.0),
                    false,
                )]);
                app.push_events(vec![event(
                    3,
                    "ch1:cc5",
                    "param:sub_gain",
                    127,
                    Some(cap),
                    Some(cap),
                    false,
                )]);
            }
            Check::BandAt3Db => {
                app.push_events(vec![event(
                    1,
                    "ch1:cc5",
                    "param:sub_gain",
                    64,
                    Some(0.0),
                    Some(3.0),
                    false,
                )]);
            }
            Check::BandWaitsForPickup => {
                memory.band = Some(BandRef { deck: 0, band: 0 });
                let status = status_mut(&mut app);
                status.deck_a.mixer.as_mut().unwrap().bands[0].playing_db = 3.0;
                status.deck_a.mixer.as_mut().unwrap().bands[0].stored_db = 3.0;
                app.push_events(vec![event(
                    1,
                    "ch1:cc5",
                    "param:sub_gain",
                    64,
                    Some(3.0),
                    Some(3.0),
                    true,
                )]);
                app.push_events(vec![event(
                    2,
                    "ch1:cc5",
                    "param:sub_gain",
                    70,
                    Some(3.0),
                    Some(4.0),
                    false,
                )]);
            }
            Check::AutoDjOn => {
                status_mut(&mut app).auto_dj = Some(true);
            }
            Check::BumpKeepsAutoDj => {
                let mut status = sim_status();
                status.auto_dj = Some(true);
                status.deck_b.mixer.as_mut().unwrap().volume_db = 0.0;
                app.status = Ok(status);
                app.push_events(vec![event(
                    1,
                    "ch1:cc2",
                    "param:deck_b_fader",
                    64,
                    Some(0.0),
                    Some(0.0),
                    true,
                )]);
            }
            Check::TakeoverStopsAutoDj => {
                let mut first = sim_status();
                first.auto_dj = Some(true);
                let mut second = first.clone();
                second.auto_dj = Some(false);
                app.status_queue.push_back(Ok(first));
                app.status_queue.push_back(Ok(second));
                app.push_events(vec![event(
                    1,
                    "ch1:cc2",
                    "param:deck_b_fader",
                    0,
                    Some(0.0),
                    Some(-5.0),
                    false,
                )]);
            }
            Check::TwoControlsNoJump => {
                app.push_events(vec![event(
                    1,
                    "ch1:cc3",
                    "param:crossfader",
                    64,
                    Some(0.0),
                    Some(0.5),
                    false,
                )]);
                app.push_events(vec![event(
                    2,
                    "ch1:cc4",
                    "param:crossfader",
                    70,
                    Some(0.5),
                    Some(0.55),
                    false,
                )]);
            }
            Check::LoadButtonWaits => {
                let baseline = sim_status();
                let mut loaded = sim_status();
                sim_track(&mut loaded.deck_b, "new-track", false);
                app.status_queue.push_back(Ok(baseline));
                app.status_queue.push_back(Ok(loaded));
            }
            Check::FollowsRecord { .. } => {
                let mut dvs = sim_dvs_status();
                dvs.deck_a.mode = DvsMode::Abs;
                dvs.deck_a.effective_mode = DvsMode::Abs;
                dvs.deck_a.lock = DvsLockState::Locked;
                dvs.deck_a.signal_quality = 0.9;
                app.dvs_status = Ok(dvs);
            }
            Check::InterfaceGone(deck) => {
                let baseline = sim_status();
                let mut gone = sim_status();
                gone.audio_running = false;
                let route = gone
                    .audio
                    .as_mut()
                    .unwrap()
                    .inputs
                    .iter_mut()
                    .find(|route| {
                        route.slot
                            == if deck == DeckId::A {
                                "deck_a"
                            } else {
                                "deck_b"
                            }
                    })
                    .unwrap();
                route.active = false;
                gone.audio.as_mut().unwrap().hotplug = HotplugState::Lost;
                app.status_queue.push_back(Ok(baseline));
                app.status_queue.push_back(Ok(gone));
            }
            Check::InterfaceBack(_) => {}
            Check::LiveWithRiaa { deck, riaa } => {
                let status = status_mut(&mut app);
                let deck = deck_status_for(status, deck);
                deck.source = DeckSource::Live;
                deck.mixer.as_mut().unwrap().live.riaa = riaa;
            }
            Check::LiveRunning(deck) => {
                let status = status_mut(&mut app);
                let deck = deck_status_for(status, deck);
                deck.source = DeckSource::Live;
                deck.is_playing = true;
            }
            Check::LiveFellToFile(_) => {}
            Check::StickerDrops { deck, .. } => {
                app.dvs_queue
                    .push_back(Ok(telemetry_locked(deck, Some(10.0))));
                app.dvs_queue.push_back(Ok(sim_telemetry(deck)));
                app.dvs_queue
                    .push_back(Ok(telemetry_locked(deck, Some(10.02))));
                app.dvs_queue.push_back(Ok(sim_telemetry(deck)));
                app.dvs_queue
                    .push_back(Ok(telemetry_locked(deck, Some(10.04))));
            }
            Check::LoadedAndWaiting => {
                let baseline = sim_status();
                let mut loaded = sim_status();
                sim_track(&mut loaded.deck_a, "new-track", false);
                app.status_queue.push_back(Ok(baseline));
                app.status_queue.push_back(Ok(loaded));
            }
            Check::TestTracksMissing | Check::TestTracksRelinked => {}
        }
        (app, memory)
    }

    fn timeout_app(check: Check) -> (SimApp, CheckMemory) {
        let mut app = SimApp::good();
        let mut memory = CheckMemory::default();
        match check {
            Check::GainMoves(_) => {
                let mixer = status_mut(&mut app).deck_a.mixer.as_mut().unwrap();
                mixer.volume_db = -60.0;
                mixer.gain_db = 0.0;
            }
            Check::VolumeBackToNormal(_) => {
                status_mut(&mut app)
                    .deck_a
                    .mixer
                    .as_mut()
                    .unwrap()
                    .volume_db = -60.0;
            }
            Check::VolumeFaderRange(_) => {
                status_mut(&mut app)
                    .deck_a
                    .mixer
                    .as_mut()
                    .unwrap()
                    .volume_db = -60.0;
            }
            Check::BandKnobRange(mode) => {
                app.isolator_mode = mode;
            }
            Check::BandWaitsForPickup => {
                memory.band = Some(BandRef { deck: 0, band: 0 });
            }
            Check::BumpKeepsAutoDj | Check::TakeoverStopsAutoDj => {
                status_mut(&mut app).auto_dj = Some(true);
            }
            Check::InterfaceBack(deck) => {
                let route = status_mut(&mut app)
                    .audio
                    .as_mut()
                    .unwrap()
                    .inputs
                    .iter_mut()
                    .find(|route| {
                        route.slot
                            == if deck == DeckId::A {
                                "deck_a"
                            } else {
                                "deck_b"
                            }
                    })
                    .unwrap();
                route.active = false;
            }
            Check::LiveFellToFile(deck) => {
                let status = status_mut(&mut app);
                let deck = deck_status_for(status, deck);
                deck.source = DeckSource::Live;
                deck.is_playing = true;
            }
            _ => {}
        }
        (app, memory)
    }

    fn all_checks() -> Vec<Check> {
        vec![
            Check::DeckPlaying(DeckId::A),
            Check::NoNewDropouts { minutes: 10 },
            Check::NewDropouts,
            Check::HeadphoneCueOn(DeckId::A),
            Check::SplitOn,
            Check::VolumeSilent(DeckId::A),
            Check::GainMoves(DeckId::A),
            Check::VolumeBackToNormal(DeckId::A),
            Check::VolumeFaderRange(DeckId::A),
            Check::BandKnobRange(IsolatorMode::Club),
            Check::BandAt3Db,
            Check::BandWaitsForPickup,
            Check::AutoDjOn,
            Check::BumpKeepsAutoDj,
            Check::TakeoverStopsAutoDj,
            Check::TwoControlsNoJump,
            Check::LoadButtonWaits,
            Check::FollowsRecord {
                deck: DeckId::A,
                mode: DvsMode::Abs,
            },
            Check::InterfaceGone(DeckId::A),
            Check::InterfaceBack(DeckId::A),
            Check::LiveWithRiaa {
                deck: DeckId::A,
                riaa: true,
            },
            Check::LiveRunning(DeckId::A),
            Check::LiveFellToFile(DeckId::A),
            Check::StickerDrops {
                deck: DeckId::A,
                drops: 2,
            },
            Check::LoadedAndWaiting,
            Check::TestTracksMissing,
            Check::TestTracksRelinked,
        ]
    }

    #[test]
    fn every_app_check_passes_times_out_and_passes_refusals_on() {
        // Every app check passes with good input.
        {
            let (_root, store) = test_store("pass-all");
            for check in all_checks() {
                if matches!(check, Check::TestTracksMissing | Check::TestTracksRelinked) {
                    continue;
                }
                let (mut app, mut memory) = pass_app(check);
                let result = run_until_result(check, &mut app, &mut memory, &store)
                    .unwrap_or_else(|| panic!("{check:?} did not finish"));
                assert_eq!(
                    result.outcome,
                    Outcome::Passed,
                    "{check:?}: {}",
                    result.finding
                );
                assert!(!result.finding.is_empty());
                assert!(result.finding.is_ascii());
            }
        }
        // Every app check fails when slkr refuses.
        {
            let (_root, store) = test_store("fail-all");
            for check in all_checks() {
                if matches!(check, Check::TestTracksMissing | Check::TestTracksRelinked) {
                    continue;
                }
                let mut app = SimApp::refusing();
                let mut memory = CheckMemory::default();
                if check == Check::BandWaitsForPickup {
                    memory.band = Some(BandRef { deck: 0, band: 0 });
                }
                let now = app.now_ms;
                let started = CheckState::start(check, &mut app, &mut memory, now, &store);
                let result = match started {
                    Err(error) => Err(error),
                    Ok(mut state) => state.tick(&mut app, now, &mut memory, &store),
                };
                assert!(
                    matches!(result, Err(AppError::Refused(_))),
                    "{check:?} should pass the refusal on"
                );
            }
        }
        // Every app check times out without passing.
        {
            let (_root, store) = test_store("timeout-all");
            for check in all_checks() {
                if matches!(check, Check::TestTracksMissing | Check::TestTracksRelinked) {
                    continue;
                }
                let (mut app, mut memory) = timeout_app(check);
                let result = timeout_result(check, &mut app, &mut memory, &store);
                assert_ne!(
                    result.outcome,
                    Outcome::Passed,
                    "{check:?} should not pass on timeout: {}",
                    result.finding
                );
                assert!(!result.finding.is_empty());
            }
        }
    }

    #[test]
    fn dvs_and_live_checks_judge_what_the_deck_did() {
        // A deck still in abs does not pass the rel step.
        {
            let (_root, store) = test_store("rel");
            let mut app = SimApp::good();
            let mut memory = CheckMemory::default();
            let rel = Check::FollowsRecord {
                deck: DeckId::A,
                mode: DvsMode::Rel,
            };
            let mut dvs = sim_dvs_status();
            dvs.deck_a.mode = DvsMode::Abs;
            dvs.deck_a.effective_mode = DvsMode::Abs;
            dvs.deck_a.lock = DvsLockState::Locked;
            app.dvs_status = Ok(dvs.clone());
            let mut state = start_state(rel, &mut app, &mut memory, &store);
            assert!(tick_s(&mut state, &mut app, &mut memory, &store).is_none());
            dvs.deck_a.mode = DvsMode::Rel;
            dvs.deck_a.effective_mode = DvsMode::Rel;
            app.dvs_status = Ok(dvs);
            let result = tick_s(&mut state, &mut app, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::Passed, "{}", result.finding);
        }
        // Designated timeouts fail the test about that thing.
        {
            let (_root, store) = test_store("timeout-fail");
            // NewDropouts while the deck plays and no dropout arrives.
            let mut app = SimApp::good();
            sim_track(&mut status_mut(&mut app).deck_a, "track-a", true);
            let mut memory = CheckMemory::default();
            let mut state = start_state(Check::NewDropouts, &mut app, &mut memory, &store);
            assert!(tick_s(&mut state, &mut app, &mut memory, &store).is_none());
            app.now_ms += 301_000;
            let result = tick_s(&mut state, &mut app, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
            assert!(result.finding.contains("did not rise"));

            // FollowsRecord after InterfaceBack came back.
            let mut app = SimApp::good();
            let mut dvs = sim_dvs_status();
            dvs.deck_a.mode = DvsMode::Abs;
            dvs.deck_a.effective_mode = DvsMode::Abs;
            app.dvs_status = Ok(dvs);
            let mut memory = CheckMemory {
                interface_returned: Some(DeckId::A),
                ..CheckMemory::default()
            };
            let result = timeout_result(
                Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                },
                &mut app,
                &mut memory,
                &store,
            );
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
            assert!(result.finding.contains("did not follow"));

            // FollowsRecord before any interface was lost only could not tell.
            let mut memory = CheckMemory::default();
            let result = timeout_result(
                Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                },
                &mut app,
                &mut memory,
                &store,
            );
            assert_eq!(result.outcome, Outcome::NotSure, "{}", result.finding);

            // LiveFellToFile never fell to FILE.
            let mut app = SimApp::good();
            let status = status_mut(&mut app);
            status.deck_a.source = DeckSource::Live;
            status.deck_a.is_playing = true;
            let mut memory = CheckMemory::default();
            let result = timeout_result(
                Check::LiveFellToFile(DeckId::A),
                &mut app,
                &mut memory,
                &store,
            );
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
        }
        // Sticker drops reports the spread and fails over the limit.
        {
            let (_root, store) = test_store("sticker");
            let mut app = SimApp::good();
            app.dvs_queue
                .push_back(Ok(telemetry_locked(DeckId::A, Some(10.0))));
            app.dvs_queue.push_back(Ok(sim_telemetry(DeckId::A)));
            app.dvs_queue
                .push_back(Ok(telemetry_locked(DeckId::A, Some(10.0))));
            app.dvs_queue.push_back(Ok(sim_telemetry(DeckId::A)));
            app.dvs_queue
                .push_back(Ok(telemetry_locked(DeckId::A, Some(10.2))));
            let mut memory = CheckMemory::default();
            let result = run_until_result(
                Check::StickerDrops {
                    deck: DeckId::A,
                    drops: 2,
                },
                &mut app,
                &mut memory,
                &store,
            )
            .unwrap();
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
            assert!((result.measured.get("spread").copied().unwrap() - 0.2).abs() < 1e-6);

            // Timeout with only one drop.
            let mut app = SimApp::good();
            app.dvs_queue
                .push_back(Ok(telemetry_locked(DeckId::A, Some(10.0))));
            let mut memory = CheckMemory::default();
            let result = timeout_result(
                Check::StickerDrops {
                    deck: DeckId::A,
                    drops: 2,
                },
                &mut app,
                &mut memory,
                &store,
            );
            assert_eq!(result.outcome, Outcome::NotSure);
            assert!(result.finding.contains("Only 0 of 2"));
        }
        // Live fell to file needs three silent seconds and fails if it comes back.
        {
            let (_root, store) = test_store("live-file");
            let mut app = SimApp::good();
            let mut memory = CheckMemory::default();
            let mut state = start_state(
                Check::LiveFellToFile(DeckId::A),
                &mut app,
                &mut memory,
                &store,
            );
            assert!(tick_s(&mut state, &mut app, &mut memory, &store).is_none());
            app.now_ms += 2000;
            assert!(tick_s(&mut state, &mut app, &mut memory, &store).is_none());
            app.now_ms += 1000;
            let result = tick_s(&mut state, &mut app, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::Passed, "{}", result.finding);

            let mut app = SimApp::good();
            let mut memory = CheckMemory::default();
            let mut state = start_state(
                Check::LiveFellToFile(DeckId::A),
                &mut app,
                &mut memory,
                &store,
            );
            assert!(tick_s(&mut state, &mut app, &mut memory, &store).is_none());
            status_mut(&mut app).deck_a.source = DeckSource::Live;
            app.now_ms += 1000;
            let result = tick_s(&mut state, &mut app, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
        }
    }

    #[test]
    fn controller_checks_reject_wrong_movement() {
        // Volume fader range needs the controller and keeps gain still.
        {
            let (_root, store) = test_store("fader");
            // Mouse only: the value reached 0 dB without a controller event.
            let mut app = SimApp::good();
            status_mut(&mut app)
                .deck_a
                .mixer
                .as_mut()
                .unwrap()
                .volume_db = 0.0;
            let mut memory = CheckMemory::default();
            let result = timeout_result(
                Check::VolumeFaderRange(DeckId::A),
                &mut app,
                &mut memory,
                &store,
            );
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
            assert!(result.finding.contains("not from the controller"));

            // GAIN moved during the sweep.
            let mut app = SimApp::good();
            let mut first = sim_status();
            first.deck_a.mixer.as_mut().unwrap().gain_db = 0.0;
            first.deck_a.mixer.as_mut().unwrap().volume_db = -60.0;
            let mut second = first.clone();
            second.deck_a.mixer.as_mut().unwrap().gain_db = 0.2;
            app.status_queue.push_back(Ok(first));
            app.status_queue.push_back(Ok(second));
            let mut memory = CheckMemory::default();
            let result = run_until_result(
                Check::VolumeFaderRange(DeckId::A),
                &mut app,
                &mut memory,
                &store,
            )
            .unwrap();
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
            assert!(result.finding.contains("GAIN moved"));

            // Not mapped.
            let mut app = SimApp::good();
            app.midi_targets = Ok(MidiTargetsResult {
                targets: Vec::new(),
            });
            let mut memory = CheckMemory::default();
            let result = run_until_result(
                Check::VolumeFaderRange(DeckId::A),
                &mut app,
                &mut memory,
                &store,
            )
            .unwrap();
            assert_eq!(result.outcome, Outcome::NotSure);
            assert!(result.finding.contains("not mapped"));
        }
        // Band knob range rejects wrong middle and wrong top.
        {
            let (_root, store) = test_store("band-range");
            let mut app = SimApp::good();
            app.isolator_mode = IsolatorMode::Club;
            app.push_events(vec![event(
                1,
                "ch1:cc5",
                "param:sub_gain",
                64,
                Some(-3.0),
                Some(-3.0),
                false,
            )]);
            let mut memory = CheckMemory::default();
            let result = run_until_result(
                Check::BandKnobRange(IsolatorMode::Club),
                &mut app,
                &mut memory,
                &store,
            )
            .unwrap();
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
            assert!(result.finding.contains("middle"));

            let mut app = SimApp::good();
            app.isolator_mode = IsolatorMode::Club;
            app.push_events(vec![event(
                1,
                "ch1:cc5",
                "param:sub_gain",
                127,
                Some(10.0),
                Some(10.0),
                false,
            )]);
            let mut memory = CheckMemory::default();
            let result = run_until_result(
                Check::BandKnobRange(IsolatorMode::Club),
                &mut app,
                &mut memory,
                &store,
            )
            .unwrap();
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
            assert!(result.finding.contains("top"));

            // Wrong isolator mode is only could not tell.
            let mut app = SimApp::good();
            app.isolator_mode = IsolatorMode::SoundSystem;
            let mut memory = CheckMemory::default();
            let result = run_until_result(
                Check::BandKnobRange(IsolatorMode::Club),
                &mut app,
                &mut memory,
                &store,
            )
            .unwrap();
            assert_eq!(result.outcome, Outcome::NotSure);
        }
        // Band waits for pickup checks waiting no change and small step.
        {
            let (_root, store) = test_store("pickup");
            let mut app = SimApp::good();
            let mut memory = CheckMemory {
                band: Some(BandRef { deck: 0, band: 0 }),
                ..CheckMemory::default()
            };
            let mut state = start_state(Check::BandWaitsForPickup, &mut app, &mut memory, &store);
            let mut first = sim_status();
            first.deck_a.mixer.as_mut().unwrap().bands[0].playing_db = 3.0;
            status_mut(&mut app).deck_a = first.deck_a.clone();
            app.push_events(vec![event(
                1,
                "ch1:cc5",
                "param:sub_gain",
                64,
                Some(3.0),
                Some(3.0),
                true,
            )]);
            assert!(tick_s(&mut state, &mut app, &mut memory, &store).is_none());
            // The band changes while waiting.
            status_mut(&mut app).deck_a.mixer.as_mut().unwrap().bands[0].playing_db = 2.0;
            let now = app.now_ms + 1000;
            let result = tick_at(&mut state, &mut app, now, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
            assert!(result.finding.contains("while PICKUP was waiting"));

            // Too big a step when PICKUP lets go.
            let mut app = SimApp::good();
            let mut memory = CheckMemory {
                band: Some(BandRef { deck: 0, band: 0 }),
                ..CheckMemory::default()
            };
            status_mut(&mut app).deck_a.mixer.as_mut().unwrap().bands[0].playing_db = 3.0;
            app.push_events(vec![event(
                1,
                "ch1:cc5",
                "param:sub_gain",
                64,
                Some(3.0),
                Some(3.0),
                true,
            )]);
            app.push_events(vec![event(
                2,
                "ch1:cc5",
                "param:sub_gain",
                70,
                Some(3.0),
                Some(5.0),
                false,
            )]);
            let result =
                run_until_result(Check::BandWaitsForPickup, &mut app, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
            assert!(result.finding.contains("jumped"));

            // No remembered band.
            let mut memory = CheckMemory::default();
            let result =
                run_until_result(Check::BandWaitsForPickup, &mut app, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::NotSure);
        }
        // Two controls no jump uses five percent of the range.
        {
            let (_root, store) = test_store("two-controls");
            // Crossfader range is 2.0 (-1 to 1), so 5% is 0.1.
            let mut app = SimApp::good();
            app.push_events(vec![event(
                1,
                "ch1:cc3",
                "param:crossfader",
                64,
                Some(0.0),
                Some(0.5),
                false,
            )]);
            app.push_events(vec![event(
                2,
                "ch1:cc4",
                "param:crossfader",
                100,
                Some(0.5),
                Some(0.9),
                false,
            )]);
            let mut memory = CheckMemory::default();
            let result =
                run_until_result(Check::TwoControlsNoJump, &mut app, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
            assert!(result.finding.contains("20"));

            let mut app = SimApp::good();
            app.midi_targets = Ok(MidiTargetsResult {
                targets: vec![sim_target("ch1:cc1", "param:deck_a_fader")],
            });
            let mut memory = CheckMemory::default();
            let mut state = start_state(Check::TwoControlsNoJump, &mut app, &mut memory, &store);
            let result = tick_s(&mut state, &mut app, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::NotSure);
            assert!(result.finding.contains("two controls"));
        }
    }

    #[test]
    fn dropout_checks_restart_fail_and_stop_on_changed_output() {
        // No new dropouts restarts when the deck stops and rejects changed output.
        {
            let (_root, store) = test_store("dropouts");
            let mut app = SimApp::good();
            let status = status_mut(&mut app);
            sim_track(&mut status.deck_a, "track-a", true);
            status.audio.as_mut().unwrap().xruns = 1;
            let mut memory = CheckMemory::default();
            let mut state = start_state(
                Check::NoNewDropouts { minutes: 10 },
                &mut app,
                &mut memory,
                &store,
            );
            // Play for two minutes, then the deck stops.
            app.now_ms += 120_000;
            assert!(tick_s(&mut state, &mut app, &mut memory, &store).is_none());
            status_mut(&mut app).deck_a.is_playing = false;
            app.now_ms += 1000;
            assert!(tick_s(&mut state, &mut app, &mut memory, &store).is_none());
            assert_eq!(state.seconds_left(), Some(600));
            // Play again: the deck must play for the whole ten minutes from here.
            status_mut(&mut app).deck_a.is_playing = true;
            app.now_ms += 1000;
            assert!(tick_s(&mut state, &mut app, &mut memory, &store).is_none());
            app.now_ms += 599_000;
            assert!(tick_s(&mut state, &mut app, &mut memory, &store).is_none());
            app.now_ms += 1000;
            let result = tick_s(&mut state, &mut app, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::Passed, "{}", result.finding);

            // Output device changed.
            let mut app = SimApp::good();
            {
                let status = status_mut(&mut app);
                sim_track(&mut status.deck_a, "track-a", true);
            }
            let first = app.status.clone().unwrap();
            app.push_status(Ok(first.clone()));
            let mut queue_status = first;
            queue_status.audio.as_mut().unwrap().output_id = Some("out-other".into());
            app.push_status(Ok(queue_status));
            let mut memory = CheckMemory::default();
            let mut state = start_state(
                Check::NoNewDropouts { minutes: 10 },
                &mut app,
                &mut memory,
                &store,
            );
            let now = app.now_ms + 1000;
            let result = tick_at(&mut state, &mut app, now, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::NotSure);
            assert!(result.finding.contains("output changed"));

            // Count rises.
            let mut app = SimApp::good();
            let mut first = sim_status();
            sim_track(&mut first.deck_a, "track-a", true);
            let mut second = first.clone();
            second.audio.as_mut().unwrap().xruns = 1;
            app.push_status(Ok(first));
            app.push_status(Ok(second));
            let mut memory = CheckMemory::default();
            let mut state = start_state(
                Check::NoNewDropouts { minutes: 10 },
                &mut app,
                &mut memory,
                &store,
            );
            let now = app.now_ms + 1000;
            let result = tick_at(&mut state, &mut app, now, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);

            // Count goes down.
            let mut app = SimApp::good();
            let mut first = sim_status();
            sim_track(&mut first.deck_a, "track-a", true);
            first.audio.as_mut().unwrap().xruns = 5;
            let mut second = first.clone();
            second.audio.as_mut().unwrap().xruns = 4;
            app.push_status(Ok(first));
            app.push_status(Ok(second));
            let mut memory = CheckMemory::default();
            let mut state = start_state(
                Check::NoNewDropouts { minutes: 10 },
                &mut app,
                &mut memory,
                &store,
            );
            let now = app.now_ms + 1000;
            let result = tick_at(&mut state, &mut app, now, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::NotSure);
            assert!(result.finding.contains("went down"));
        }
        // New dropouts stops on changed output.
        {
            let (_root, store) = test_store("new-dropouts");
            let mut app = SimApp::good();
            let mut first = sim_status();
            sim_track(&mut first.deck_a, "track-a", true);
            let mut second = first.clone();
            second.audio.as_mut().unwrap().output_id = Some("out-other".into());
            second.audio.as_mut().unwrap().xruns = 2;
            app.push_status(Ok(first));
            app.push_status(Ok(second));
            let mut memory = CheckMemory::default();
            let mut state = start_state(Check::NewDropouts, &mut app, &mut memory, &store);
            let now = app.now_ms + 1000;
            let result = tick_at(&mut state, &mut app, now, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::NotSure);
            assert!(result.finding.contains("output changed"));
        }
    }

    #[test]
    fn older_slkt_and_missing_device_are_could_not_tell() {
        let (_root, store) = test_store("old-missing");
        // Old SLKTR without mixer fields.
        let mut app = SimApp::good();
        status_mut(&mut app).deck_a.mixer = None;
        let mut memory = CheckMemory::default();
        let result = run_until_result(
            Check::HeadphoneCueOn(DeckId::A),
            &mut app,
            &mut memory,
            &store,
        )
        .unwrap();
        assert_eq!(result.outcome, Outcome::NotSure);
        assert!(result.finding.contains("too old"), "{}", result.finding);

        // Old SLKTR without AutoDJ or split fields.
        let mut app = SimApp::good();
        status_mut(&mut app).auto_dj = None;
        status_mut(&mut app).cue_split = None;
        for check in [Check::AutoDjOn, Check::SplitOn] {
            let mut memory = CheckMemory::default();
            let result = run_until_result(check, &mut app, &mut memory, &store).unwrap();
            assert_eq!(result.outcome, Outcome::NotSure);
            assert!(result.finding.contains("too old"));
        }

        // Device never comes back.
        let mut app = SimApp::good();
        let route = app
            .status
            .as_mut()
            .unwrap()
            .audio
            .as_mut()
            .unwrap()
            .inputs
            .iter_mut()
            .find(|route| route.slot == "deck_a")
            .unwrap();
        route.active = false;
        let mut memory = CheckMemory {
            interface_gone: Some(DeckId::A),
            interface_hash: None,
            ..CheckMemory::default()
        };
        let result = timeout_result(
            Check::InterfaceBack(DeckId::A),
            &mut app,
            &mut memory,
            &store,
        );
        assert_eq!(result.outcome, Outcome::NotSure);
        assert!(result.finding.contains("did not come back"));

        // A different device comes back.
        let mut app = SimApp::good();
        let mut memory = CheckMemory {
            interface_gone: Some(DeckId::A),
            interface_hash: Some(hash_str("in-old")),
            ..CheckMemory::default()
        };
        let result = run_until_result(
            Check::InterfaceBack(DeckId::A),
            &mut app,
            &mut memory,
            &store,
        )
        .unwrap();
        assert_eq!(result.outcome, Outcome::Failed);
        assert!(result.finding.contains("different"));
    }

    fn prepare_library(store: &Store, app: &mut SimApp, with_hot_cue: bool) {
        crate::sandbox::add(store, app).unwrap();
        let old = store.dir().join(crate::sandbox::FOLDER);
        if with_hot_cue {
            let cued = old.join(TEST_TRACKS[0]);
            let mut db = LibraryDb::open(store.library_path()).unwrap();
            let fingerprint = FileFingerprint::from_path(&cued).unwrap();
            let mut analysis = TrackAnalysis::new(fingerprint);
            analysis.hot_cues = vec![HotCue {
                index: 0,
                position_seconds: 1.5,
                label: None,
                color: None,
            }];
            db.merge_analysis(&cued, fingerprint, &analysis).unwrap();
        }
    }

    fn relink_library(store: &Store) {
        let old = store.dir().join(crate::sandbox::FOLDER);
        let moved = store.dir().join("test-music-moved");
        let mut db = LibraryDb::open(store.library_path()).unwrap();
        let moves: Vec<TrackMove> = TEST_TRACKS
            .iter()
            .map(|name| {
                let new = moved.join(name);
                TrackMove {
                    old: old.join(name),
                    new: new.clone(),
                    fingerprint: FileFingerprint::from_path(&new).unwrap(),
                }
            })
            .collect();
        db.move_tracks(&moves).unwrap();
    }

    #[test]
    fn library_checks_pass_fail_and_time_out() {
        // Missing passes after move_folder, fails at timeout if not moved.
        let (_root1, store) = test_store("lib-missing");
        let mut app = SimApp::good();
        prepare_library(&store, &mut app, false);
        let mut memory = CheckMemory::default();
        let result = timeout_result(Check::TestTracksMissing, &mut app, &mut memory, &store);
        assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
        assert!(result.finding.contains("still show as found"));
        crate::sandbox::move_folder(&store, &mut app).unwrap();
        let result =
            run_until_result(Check::TestTracksMissing, &mut app, &mut memory, &store).unwrap();
        assert_eq!(result.outcome, Outcome::Passed, "{}", result.finding);

        // Relinked times out while still missing.
        let mut memory = CheckMemory::default();
        let result = timeout_result(Check::TestTracksRelinked, &mut app, &mut memory, &store);
        assert_eq!(result.outcome, Outcome::NotSure, "{}", result.finding);
        assert!(result.finding.contains("not found again"));

        // Relinked fails when found but the hot cue is gone.
        relink_library(&store);
        let mut memory = CheckMemory::default();
        let result = timeout_result(Check::TestTracksRelinked, &mut app, &mut memory, &store);
        assert_eq!(result.outcome, Outcome::Failed, "{}", result.finding);
        assert!(result.finding.contains("cue"));

        // Relinked passes when a hot cue was kept.
        let (_root2, store) = test_store("lib-relinked");
        let mut app = SimApp::good();
        prepare_library(&store, &mut app, true);
        crate::sandbox::move_folder(&store, &mut app).unwrap();
        relink_library(&store);
        let mut memory = CheckMemory::default();
        let result =
            run_until_result(Check::TestTracksRelinked, &mut app, &mut memory, &store).unwrap();
        assert_eq!(result.outcome, Outcome::Passed, "{}", result.finding);
    }
}
