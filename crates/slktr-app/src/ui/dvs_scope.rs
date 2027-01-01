#![forbid(unsafe_code)]
//! Timecode scope drawing, calibration and the advanced controls behind the DVS settings tab.
//!
//! Everything shown here comes from `DvsReadHandles`, so drawing never takes the engine or bus
//! locks and never waits for the audio thread.

use super::controls::wheel_notches;
use super::theme::{HARDWARE_RADIUS, Palette, TYPE_META, label, mono};
use super::tooltip::TooltipExt;
use crate::State;
use rune::{Color, Cursor, Drag, El, Phase, Shape, Tx, WheelEvent, canvas_with, col, el, row};
use slktr_core::audio::dvs::{
    DvsCalibrationState, DvsDeckSettings, DvsMode, DvsTelemetrySnapshot, LockState, TimecodeId,
};
use slktr_core::i18n::Text;
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::Locale;
use slktr_core::tooltips::TooltipId;
use slktr_ipc::protocol::{DeckId, DvsCalibrateAction};

pub(super) const SCOPE_POINTS: usize = 256;
/// Distance from the scope centre to its edge. The decoder scales a clean carrier to 1.0.
const SCOPE_RANGE: f32 = 1.6;
/// Keeps clamped dots clear of the well's border.
const SCOPE_INSET: f32 = 4.0;
/// Rings either side of the reference circle.
const TOLERANCE_RINGS: [f32; 2] = [0.75, 1.25];

const METER_H: f32 = 8.0;
/// Width of a stepper's value, which also takes the wheel and drag.
const STEP_VALUE_W: f32 = 48.0;
const STEP_BUTTON: f32 = 20.0;
/// Vertical drag travel for one 1 dB step.
const DRAG_POINTS_PER_DB: f32 = 4.0;
/// Bottom of the level meters. The top is 0 dBFS.
const METER_FLOOR_DB: f32 = -72.0;

/// Signal quality from which a locked trace counts as healthy.
pub(super) const GOOD_QUALITY: f32 = 0.5;
/// The decoder's confidence starts to fall at this phase error (about 37 degrees).
const BAD_PHASE_ERROR: f32 = 0.64;
/// Below this the measured speed is not trustworthy.
const MIN_CONFIDENCE: f32 = 0.2;
/// Backward speed from which an unlocked record looks like swapped channels.
const REVERSED_RATE: f64 = -0.2;
pub(super) const NOMINAL_RPM: f64 = 100.0 / 3.0;

// ── Measurements ─────────────────────────────────────────────────────────────────────────────

/// What the stereo phase says about the wiring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PhaseHealth {
    NoSignal,
    Good,
    /// The carrier turns backwards and never locks: left and right are probably swapped.
    Reversed,
    /// Not a circle: one channel is dead, both carry the same signal, or the needle mistracks.
    Distorted,
}

/// `phase_error` runs from zero to a quarter turn and cannot show inversion. Inverted or swapped
/// channels show up as a backward speed instead. A record pulled backwards by hand stays locked,
/// so it does not count.
pub(super) fn phase_health(snap: &DvsTelemetrySnapshot) -> PhaseHealth {
    if snap.phase_error.is_finite() && snap.phase_error.abs() >= BAD_PHASE_ERROR {
        PhaseHealth::Distorted
    } else if !snap.confidence.is_finite() || snap.confidence < MIN_CONFIDENCE {
        PhaseHealth::NoSignal
    } else if snap.lock != LockState::Locked && snap.velocity < REVERSED_RATE {
        PhaseHealth::Reversed
    } else {
        PhaseHealth::Good
    }
}

pub(super) fn unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Maps a level to a meter fraction. Non-finite levels read as silence.
fn level_fraction(db: f32) -> f32 {
    unit((db - METER_FLOOR_DB) / -METER_FLOOR_DB)
}

/// Places a scope point on a `width` by `height` canvas with positive Y upwards. Points outside
/// the well move to its edge; non-finite points are dropped.
fn scope_to_canvas([x, y]: [f32; 2], width: f32, height: f32) -> Option<[f32; 2]> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let half = scope_half(width, height);
    let place = |value: f32| (value / SCOPE_RANGE).clamp(-1.0, 1.0) * half;
    Some([width * 0.5 + place(x), height * 0.5 - place(y)])
}

fn scope_half(width: f32, height: f32) -> f32 {
    (width.min(height) * 0.5 - SCOPE_INSET).max(0.0)
}

/// Radius of the detection threshold on the scope, where the live carrier is always 1.0.
pub(super) fn threshold_radius(threshold_db: f32, level_db: [f32; 2]) -> Option<f32> {
    let level = level_db[0].max(level_db[1]);
    let radius = 10.0_f32.powf((threshold_db - level) / 20.0);
    (radius.is_finite() && radius < SCOPE_RANGE).then_some(radius)
}

pub(super) fn timecode_text(seconds: Option<f64>) -> String {
    match seconds.filter(|seconds| seconds.is_finite() && *seconds >= 0.0) {
        Some(seconds) => {
            let tenths = (seconds * 10.0) as u64;
            format!(
                "{:02}:{:02}.{}",
                tenths / 600,
                tenths / 10 % 60,
                tenths % 10
            )
        }
        None => "--:--.-".to_owned(),
    }
}

pub(super) fn format_caption(format: TimecodeId) -> &'static str {
    match format {
        TimecodeId::SeratoVinylA => "SERATO A",
        TimecodeId::SeratoVinylB => "SERATO B",
        TimecodeId::SeratoCd => "SERATO CD",
        TimecodeId::TraktorVinylA => "TRAKTOR A",
        TimecodeId::TraktorVinylB => "TRAKTOR B",
        TimecodeId::TraktorMk2 => "TRAKTOR MK2",
        TimecodeId::MixvibesVinyl => "MIXVIBES",
    }
}

// ── Actions ──────────────────────────────────────────────────────────────────────────────────

/// Changes one deck's settings and applies them at once.
pub(super) fn edit_settings(state: &mut State, deck: usize, edit: impl Fn(&mut DvsDeckSettings)) {
    let mut next = state.dvs_settings(deck);
    edit(&mut next);
    state.apply_dvs_settings(deck, next);
}

fn calibrate(state: &mut State, deck: usize, action: DvsCalibrateAction) {
    let id = if deck == 0 { DeckId::A } else { DeckId::B };
    let _ = state.dvs_calibrate(id, action);
}

/// Raw absolute record position, available only while timecode is locked.
pub(super) fn locked_raw_seconds(snap: &DvsTelemetrySnapshot) -> Option<f64> {
    (snap.lock == LockState::Locked)
        .then_some(snap.raw_position_seconds)
        .flatten()
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
}

/// Anchors the deck's zero timecode position at the current raw vinyl position. The offset counts
/// from the end of the lead-in, which the decoder machine already takes off.
pub(super) fn set_sticker_lock(state: &mut State, deck: usize) {
    let snap = state.engine.dvs_telemetry_snapshot(deck);
    let note: Text = match locked_raw_seconds(&snap) {
        Some(raw) => {
            let mut next = state.dvs_settings(deck);
            next.set_lead_in_offset_secs((raw - f64::from(next.lead_in_seconds())) as f32);
            let applied = next.lead_in_offset_secs();
            state.apply_dvs_settings(deck, next);
            say::MessageStickerLockSetAtS {
                seconds: format!("{:.2}", applied),
            }
            .say()
        }
        None => TextKey::MessageNoLockedAbsoluteTimecodePositionTo.into(),
    };
    state.settings_ui.sticker_note[deck.min(1)] = Some(note.clone());
    state.status = say::StatusDeckDvs {
        deck: crate::deck_text(deck),
        note,
    }
    .say();
}

/// Clears the Sticker Lock offset so timecode zero returns to the record start.
pub(super) fn reset_sticker_lock(state: &mut State, deck: usize) {
    let mut next = state.dvs_settings(deck);
    next.set_lead_in_offset_secs(0.0);
    state.apply_dvs_settings(deck, next);
    let note = Text::from(TextKey::MessageStickerLockResetTo000);
    state.settings_ui.sticker_note[deck.min(1)] = Some(note.clone());
    state.status = say::StatusDeckDvs {
        deck: crate::deck_text(deck),
        note,
    }
    .say();
}

// ── Building blocks ──────────────────────────────────────────────────────────────────────────

/// A small button. `active` marks the selected choice of a group.
pub(super) fn chip(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    accessible: impl Into<String>,
    active: Option<bool>,
    accent: Color,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    slktr_ui::toggle::chip(p, key, caption, accessible, active, accent)
        .on_press(move |state: &mut State| on_press(state))
}

/// A button that runs an action. While `enabled` is false it is dimmed and has no handler.
pub(super) fn action_chip(
    p: &Palette,
    key: String,
    caption: &'static str,
    accessible: &'static str,
    enabled: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let face = slktr_ui::toggle::action_chip(p, key, caption, accessible, enabled);
    if enabled {
        face.on_press(move |state: &mut State| on_press(state))
    } else {
        face
    }
}

/// Compact level meter with a threshold tick: `L [====|   ]`.
pub(super) fn level_bar(locale: Locale, p: &Palette, text: &str, db: f32, threshold_db: f32) -> El {
    // RMS levels: a full-scale sine reads -3 dB.
    let color = if db >= -3.0 {
        p.red
    } else if db >= -6.0 {
        p.amber
    } else if db >= threshold_db {
        p.green
    } else {
        p.dim
    };
    let (fraction, tick, tick_color) = (level_fraction(db), level_fraction(threshold_db), p.ink);
    let bar = canvas_with(move |[width, height], _scale| {
        let x = (width * tick).min(width - 1.0);
        Shape::new()
            .rect([0.0, 0.0, width * fraction, height], color)
            .rect([x, 0.0, 1.0, height], tick_color)
    })
    .w_full()
    .h_full()
    .inert();
    row()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .items_center()
        .gap(4.0)
        .role("meter")
        .label(
            say::DvsChannelLevel {
                channel: text,
                db: level_text(db),
            }
            .with(locale),
        )
        .child(mono(text.to_owned(), TYPE_META, 700.0, p.muted))
        .child(
            el().grow(1.0)
                .min_w(0.0)
                .h(METER_H)
                .min_h(METER_H)
                .fill(p.panel)
                .border(1.0, p.line)
                .clip_x()
                .clip_y()
                .child(bar),
        )
}

/// A level in dB without its unit; silence and bad values read as `--`.
pub(super) fn level_text(db: f32) -> String {
    if db.is_finite() && db > -96.0 {
        format!("{db:.1}")
    } else {
        "--".to_owned()
    }
}

// ── Scope ────────────────────────────────────────────────────────────────────────────────────

pub(super) struct ScopeDrawing {
    pub(super) points: Vec<[f32; 2]>,
    pub(super) trace: Color,
    pub(super) graticule: Color,
    pub(super) reference: Color,
    pub(super) threshold: Option<(f32, Color)>,
}

fn ring(shape: Shape, center: [f32; 2], radius: f32, width: f32, color: Color) -> Shape {
    const SEGMENTS: usize = 72;
    let points: Vec<[f32; 2]> = (0..=SEGMENTS)
        .map(|index| {
            let (sin, cos) = (index as f32 / SEGMENTS as f32 * std::f32::consts::TAU).sin_cos();
            [center[0] + cos * radius, center[1] + sin * radius]
        })
        .collect();
    shape.stroke(points, width, color)
}

/// The trace is dots, not a line: with only a few points per carrier cycle, a line would cut
/// across the circle.
pub(super) fn draw_scope(width: f32, height: f32, drawing: &ScopeDrawing) -> Shape {
    let mut shape = Shape::new();
    let half = scope_half(width, height);
    if !half.is_finite() || half <= 0.0 {
        return shape;
    }
    let center = [width * 0.5, height * 0.5];
    let scale = half / SCOPE_RANGE;
    shape = shape
        .rect(
            [center[0] - half, center[1] - 0.5, half * 2.0, 1.0],
            drawing.graticule,
        )
        .rect(
            [center[0] - 0.5, center[1] - half, 1.0, half * 2.0],
            drawing.graticule,
        );
    for radius in TOLERANCE_RINGS {
        shape = ring(shape, center, radius * scale, 1.0, drawing.graticule);
    }
    shape = ring(shape, center, scale, 1.0, drawing.reference);
    if let Some((radius, color)) = drawing.threshold {
        shape = ring(shape, center, radius * scale, 1.0, color);
    }

    let count = drawing.points.len().max(1) as f32;
    for (index, point) in drawing.points.iter().enumerate() {
        if let Some([x, y]) = scope_to_canvas(*point, width, height) {
            // Points arrive oldest first, so the trace fades like phosphor.
            let age = (index + 1) as f32 / count;
            let color = drawing.trace.alpha(0.12 + 0.80 * age * age);
            shape = shape.rounded_rect([x - 1.0, y - 1.0, 2.0, 2.0], 1.0, color);
        }
    }
    shape
}

// ── Controls ─────────────────────────────────────────────────────────────────────────────────

/// Turns `value` by 1 dB per wheel notch, or 0.1 dB with Shift.
fn wheel_level(
    state: &mut State,
    deck: usize,
    value: fn(&mut DvsDeckSettings) -> &mut i16,
    event: &WheelEvent,
) -> bool {
    // Coasting after the fingers lift must not keep turning the value.
    if event.momentum {
        return false;
    }
    let ui = &mut state.settings_ui;
    let travel = ui.wheel_rest + (wheel_notches(event) * 10.0).clamp(-1000.0, 1000.0);
    // Shift's 0.1 of a notch must still count as a whole tenth after rounding errors.
    let tenths = (travel + travel.signum() * 1.0e-3).trunc();
    ui.wheel_rest = travel - tenths;
    if tenths == 0.0 {
        return false;
    }
    let old = state.dvs_settings(deck);
    let mut next = old;
    *value(&mut next) += tenths as i16;
    let next = next.sanitized();
    if next == old {
        return false;
    }
    state.apply_dvs_settings(deck, next);
    true
}

/// A square stepper button such as `−`, `+` or `×`.
pub(super) fn small_chip(
    p: &Palette,
    key: String,
    face: &str,
    accessible: String,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    chip(p, key, face, accessible, None, p.ink, on_press)
        .w(STEP_BUTTON)
        .min_w(STEP_BUTTON)
        .h(STEP_BUTTON)
        .min_h(STEP_BUTTON)
        .px(0.0)
}

/// Sets `value` to `tenths` of a dB, if that changes anything.
fn set_level(
    state: &mut State,
    deck: usize,
    value: fn(&mut DvsDeckSettings) -> &mut i16,
    change: impl Fn(i16) -> i16,
) {
    edit_settings(state, deck, |next| {
        let level = value(next);
        *level = change(*level);
    });
}

/// `[−] value [+]` in 1 dB steps. The wheel works on the whole group (Shift: 0.1 dB), and
/// dragging the value up or down turns it. A double click sets `reset` when there is one.
#[allow(clippy::too_many_arguments)]
pub(super) fn level_stepper(
    locale: Locale,
    p: &Palette,
    text: &'static str,
    key: &'static str,
    face: String,
    tooltip: TooltipId,
    reset: Option<i16>,
    deck: usize,
    value: fn(&mut DvsDeckSettings) -> &mut i16,
) -> El {
    let button = |step: i16, caption: &str| {
        small_chip(
            p,
            format!("{key}{step}-{deck}"),
            caption,
            format!("{text}: {step:+} dB"),
            move |state| set_level(state, deck, value, |level| level.saturating_add(step * 10)),
        )
        .tooltip_with_note(tooltip, format!("{step:+} dB"))
    };
    let readout = el()
        .key(format!("{key}-value-{deck}"))
        .label(format!("{text}: {face}"))
        .w(STEP_VALUE_W)
        .min_w(STEP_VALUE_W)
        .h(STEP_BUTTON)
        .shrink_by(0.0)
        .center()
        .cursor(Cursor::ResizeNs)
        .on_drag(
            move |state: &mut State, drag: &mut Drag, _| match drag.phase {
                Phase::Down => {
                    state.tooltip.dismiss();
                    drag.data = 0.0;
                    if drag.clicks == 2
                        && let Some(tenths) = reset
                    {
                        set_level(state, deck, value, |_| tenths);
                    }
                }
                Phase::Move | Phase::Up => {
                    if !drag.cancelled() {
                        let steps = (-drag.dy / DRAG_POINTS_PER_DB).trunc();
                        let delta = (steps - drag.data) as i16;
                        if delta != 0 {
                            drag.data = steps;
                            set_level(state, deck, value, |level| {
                                level.saturating_add(delta.saturating_mul(10))
                            });
                        }
                    }
                }
            },
        )
        .tooltip_with_note(
            tooltip,
            TextKey::DvsDragOrScrollToAdjust.text(locale).to_owned(),
        )
        .child(mono(face, TYPE_META, 700.0, p.ink));
    row()
        .key(format!("{key}-{deck}"))
        .shrink_by(0.0)
        .items_center()
        .gap(3.0)
        .on_wheel(move |state: &mut State, event: WheelEvent, tx: &mut Tx| {
            if event.touch {
                return false;
            }
            state.tooltip.dismiss();
            if !wheel_level(state, deck, value, &event) {
                tx.live_only();
            }
            true
        })
        .child(button(-1, "−"))
        .child(readout)
        .child(button(1, "+"))
}

/// The one calibration button, which starts, cancels or applies as the run goes, with the state
/// of the run above it.
pub(super) fn calibration_control(
    locale: Locale,
    p: &Palette,
    deck: usize,
    settings: &DvsDeckSettings,
    calibration: DvsCalibrationState,
    accent: Color,
) -> El {
    let full = |face: El| face.w_full().h(26.0).min_h(26.0);
    let lit = |face: El| {
        full(face)
            .fill(accent.alpha(0.14))
            .border(1.0, accent)
            .hover_fill(accent.alpha(0.24))
            .hover_border(accent)
    };
    let start = || {
        // In INT mode no capture reaches the decoder, so a run would never finish.
        let enabled = settings.mode != DvsMode::Int;
        let face = action_chip(
            p,
            format!("dvs-calibrate-start-{deck}"),
            TextKey::DvsAutoCalibrateInput.text(locale),
            TextKey::DvsStartCalibration.text(locale),
            enabled,
            move |state| calibrate(state, deck, DvsCalibrateAction::Start),
        )
        .tooltip(TooltipId::DvsScopeCalibrate);
        if enabled { lit(face) } else { full(face) }
    };
    let (note, button) = match calibration {
        DvsCalibrationState::Idle => (None, start()),
        DvsCalibrationState::Measuring {
            elapsed_frames,
            target_frames,
            ..
        } => {
            let done = unit(elapsed_frames as f32 / target_frames as f32) * 100.0;
            let cancel = chip(
                p,
                format!("dvs-calibrate-cancel-{deck}"),
                TextKey::DvsCancelCalibration.text(locale),
                TextKey::DvsCancelCalibration2.text(locale),
                None,
                accent,
                move |state| calibrate(state, deck, DvsCalibrateAction::Cancel),
            )
            .tooltip_with_note(
                TooltipId::DvsScopeCalibrate,
                TextKey::DvsCancelCalibration3.text(locale),
            );
            (
                Some((
                    say::DvsKeepTheRecordPlaying {
                        percent: format!("{:.0}", done),
                    }
                    .with(locale),
                    p.amber,
                )),
                lit(cancel),
            )
        }
        DvsCalibrationState::Complete {
            recommended_gain_db,
            recommended_threshold_db,
            phase_error_deg,
            signal_quality,
        } => {
            let mut next = *settings;
            next.set_input_gain_db(recommended_gain_db);
            next.set_threshold_db(recommended_threshold_db);
            let error = if phase_error_deg.is_finite() {
                phase_error_deg
            } else {
                0.0
            };
            let figures = say::DvsGainDBThresholdDBQualityError {
                gain: format!("{:+.1}", next.input_gain_db()),
                threshold: format!("{:.1}", next.threshold_db()),
                quality: format!("{:.0}", unit(signal_quality) * 100.0),
                error: format!("{:.0}", error),
            }
            .with(locale);
            if next == *settings {
                (
                    Some((say::DvsApplied { values: figures }.with(locale), p.green)),
                    start(),
                )
            } else {
                let (gain, threshold) = (next.input_gain_tenths_db, next.threshold_tenths_db);
                let apply = chip(
                    p,
                    format!("dvs-calibrate-apply-{deck}"),
                    TextKey::DvsApplyRecommended.text(locale),
                    TextKey::DvsApplyTheRecommendedGainAndThreshold.text(locale),
                    None,
                    accent,
                    move |state| {
                        edit_settings(state, deck, |next| {
                            next.input_gain_tenths_db = gain;
                            next.threshold_tenths_db = threshold;
                        });
                    },
                )
                .tooltip_with_note(
                    TooltipId::DvsScopeCalibrate,
                    TextKey::DvsApplyTheRecommendedGainAndThreshold2.text(locale),
                );
                (Some((figures, p.green)), lit(apply))
            }
        }
        DvsCalibrationState::Failed => (
            Some((
                TextKey::DvsNoSteadySignalCheckNeedleCables
                    .text(locale)
                    .to_owned(),
                p.red,
            )),
            start(),
        ),
    };
    let clearable = matches!(
        calibration,
        DvsCalibrationState::Complete { .. } | DvsCalibrationState::Failed
    );
    let note = note.map(|(text, color)| {
        let reset = clearable.then(|| {
            small_chip(
                p,
                format!("dvs-calibrate-reset-{deck}"),
                "×",
                TextKey::DvsClearTheCalibrationResult
                    .text(locale)
                    .to_owned(),
                move |state| calibrate(state, deck, DvsCalibrateAction::Reset),
            )
            .tooltip_with_note(
                TooltipId::DvsScopeCalibrate,
                TextKey::DvsClearTheCalibrationResult2.text(locale),
            )
        });
        row()
            .w_full()
            .items_center()
            .gap(4.0)
            .child(
                label(&text, TYPE_META, 600.0, color)
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .children(reset)
    });
    col()
        .key(format!("dvs-calibration-{deck}"))
        .w_full()
        .shrink_by(0.0)
        .gap(4.0)
        .radius(HARDWARE_RADIUS)
        .children(note)
        .child(button)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_diagnoses_wiring_and_keeps_adjustments() {
        // Swapped channels are told apart from a backspin and bad wiring.
        {
            let forward = DvsTelemetrySnapshot {
                lock: LockState::Locked,
                velocity: 1.0,
                confidence: 1.0,
                ..DvsTelemetrySnapshot::default()
            };
            assert_eq!(phase_health(&forward), PhaseHealth::Good);
            let backspin = DvsTelemetrySnapshot {
                velocity: -1.0,
                ..forward
            };
            assert_eq!(phase_health(&backspin), PhaseHealth::Good);
            let swapped = DvsTelemetrySnapshot {
                lock: LockState::Unlocked,
                ..backspin
            };
            assert_eq!(phase_health(&swapped), PhaseHealth::Reversed);
            // A dead channel also takes confidence to zero, which must not read as "no signal".
            let dead_channel = DvsTelemetrySnapshot {
                phase_error: std::f32::consts::FRAC_PI_2,
                confidence: 0.0,
                ..swapped
            };
            assert_eq!(phase_health(&dead_channel), PhaseHealth::Distorted);
            assert_eq!(
                phase_health(&DvsTelemetrySnapshot::default()),
                PhaseHealth::NoSignal
            );
        }

        // Wheel steps gain and threshold and keeps small touchpad moves.
        {
            let mut state = State::new();
            state.set_dvs_enabled(true);
            let start = state.dvs_settings(0);
            let gain: fn(&mut DvsDeckSettings) -> &mut i16 = |next| &mut next.input_gain_tenths_db;
            let threshold: fn(&mut DvsDeckSettings) -> &mut i16 =
                |next| &mut next.threshold_tenths_db;
            let mut wheel = |value, event: WheelEvent| {
                wheel_level(&mut state, 0, value, &event);
                let now = state.dvs_settings(0);
                [
                    now.input_gain_tenths_db - start.input_gain_tenths_db,
                    now.threshold_tenths_db - start.threshold_tenths_db,
                ]
            };
            let notch = |up: f32| WheelEvent::new(0.0, up * 100.0).ticks(Some(up));
            let fine = |up: f32| {
                notch(up).mods(rune::Mods {
                    shift: true,
                    ..Default::default()
                })
            };
            assert_eq!(wheel(gain, notch(1.0)), [10, 0]);
            assert_eq!(wheel(gain, fine(-1.0)), [9, 0]);
            assert_eq!(wheel(threshold, notch(-1.0)), [9, -10]);
            // Four points are 0.4 of a 0.1 dB step.
            let small = WheelEvent::new(0.0, 4.0).precise(true);
            assert_eq!(wheel(threshold, small), [9, -10]);
            assert_eq!(wheel(threshold, small), [9, -10]);
            assert_eq!(wheel(threshold, small), [9, -9]);
        }

        // Sticker lock captures raw position and resets.
        {
            use slktr_core::audio::dvs::DvsBlock;

            let mut state = State::new();
            state.set_dvs_enabled(true);
            let mut settings = state.dvs_settings(0);
            settings.mode = DvsMode::Abs;
            state.apply_dvs_settings(0, settings);
            let note = |state: &State| {
                state.settings_ui.sticker_note[0]
                    .clone()
                    .unwrap_or_default()
            };

            // Without a locked timecode position, SET gives feedback and changes nothing.
            set_sticker_lock(&mut state, 0);
            assert_eq!(state.dvs_settings(0).lead_in_offset_secs, 0.0);
            assert!(
                note(&state).en().contains("No locked"),
                "{}",
                note(&state).en()
            );

            // Capture the exact raw record position, not the offset effective position.
            // Retry briefly with yield in case the live audio thread overwrites the synthetic
            // telemetry snapshot between publish() and set_sticker_lock().
            let handles = state.engine.dvs_read_handles();
            let captured = (0..128).any(|_| {
                handles.telemetry[0].publish(&DvsBlock {
                    lock: LockState::Locked,
                    position_seconds: Some(15.0),
                    raw_position_seconds: Some(25.25),
                    ..DvsBlock::default()
                });
                set_sticker_lock(&mut state, 0);
                if state.dvs_settings(0).lead_in_offset_secs == 25.25 {
                    true
                } else {
                    std::thread::yield_now();
                    false
                }
            });
            assert!(captured, "expected sticker lock to capture 25.25 s");
            assert!(note(&state).en().contains("25.25"), "{}", note(&state).en());

            reset_sticker_lock(&mut state, 0);
            assert_eq!(state.dvs_settings(0).lead_in_offset_secs, 0.0);

            // The lead-in is taken off once: the offset holds only what lies beyond it.
            edit_settings(&mut state, 0, |next| next.set_lead_in_seconds(5.0));
            assert!((0..128).any(|_| {
                handles.telemetry[0].publish(&DvsBlock {
                    lock: LockState::Locked,
                    raw_position_seconds: Some(25.25),
                    ..DvsBlock::default()
                });
                set_sticker_lock(&mut state, 0);
                state.dvs_settings(0).lead_in_offset_secs == 20.25
            }));
        }
    }
}
