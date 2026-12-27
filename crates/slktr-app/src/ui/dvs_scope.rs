#![forbid(unsafe_code)]
//! Live timecode scope and calibration panel for both decks.
//!
//! Everything shown here comes from `DvsReadHandles`, so drawing never takes the engine or bus
//! locks and never waits for the audio thread.

use super::controls::wheel_notches;
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META,
    TYPE_PANEL_TITLE, divider, label, mono, palette,
};
use super::tooltip::TooltipExt;
use crate::State;
use rune::{Anim, Color, Cursor, El, ScrollSpec, Shape, Tx, WheelEvent, canvas_with, col, el, row};
use slktr_core::audio::dvs::{
    DvsCalibrationState, DvsDeckSettings, DvsMode, DvsTelemetrySnapshot, LockState, PhonoEq,
    SignalLossPolicy, TimecodeId,
};
use slktr_core::tooltips::TooltipId;
use slktr_ipc::protocol::{DeckId, DvsCalibrateAction};

const CARD_WIDTH: f32 = 660.0;
const SCOPE_SIZE: f32 = 220.0;
const SCOPE_POINTS: usize = 256;
/// Distance from the scope centre to its edge. The decoder scales a clean carrier to 1.0.
const SCOPE_RANGE: f32 = 1.6;
/// Keeps clamped dots clear of the well's border.
const SCOPE_INSET: f32 = 4.0;
/// Rings either side of the reference circle.
const TOLERANCE_RINGS: [f32; 2] = [0.75, 1.25];

const CAPTION_W: f32 = 74.0;
const READOUT_W: f32 = 62.0;
const METER_H: f32 = 10.0;
/// Bottom of the level meters. The top is 0 dBFS.
const METER_FLOOR_DB: f32 = -72.0;

/// Signal quality from which a locked trace counts as healthy.
const GOOD_QUALITY: f32 = 0.5;
/// The decoder's confidence starts to fall at this phase error (about 37 degrees).
const BAD_PHASE_ERROR: f32 = 0.64;
/// Below this the measured speed is not trustworthy.
const MIN_CONFIDENCE: f32 = 0.2;
/// Backward speed from which an unlocked record looks like swapped channels.
const REVERSED_RATE: f64 = -0.2;
const NOMINAL_RPM: f64 = 100.0 / 3.0;

/// Which deck the panel shows. Everything else lives in the settings or on the audio thread.
#[derive(Clone, Debug)]
pub(crate) struct DvsCalibrationModal {
    /// 0 for Deck A, 1 for Deck B.
    pub(crate) deck: usize,
    /// Wheel travel still short of a 0.1 dB step, in tenths of a dB. Touchpads send small moves.
    wheel_rest: f32,
    /// Result of the last Sticker Lock action, shown below its controls.
    pub(crate) sticker_note: Option<String>,
}

impl DvsCalibrationModal {
    pub(crate) fn new(deck: usize) -> Self {
        Self {
            deck: deck.min(1),
            wheel_rest: 0.0,
            sticker_note: None,
        }
    }
}

// ── Measurements ─────────────────────────────────────────────────────────────────────────────

/// What the stereo phase says about the wiring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PhaseHealth {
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
fn phase_health(snap: &DvsTelemetrySnapshot) -> PhaseHealth {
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

fn unit(value: f32) -> f32 {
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
fn threshold_radius(threshold_db: f32, level_db: [f32; 2]) -> Option<f32> {
    let level = level_db[0].max(level_db[1]);
    let radius = 10.0_f32.powf((threshold_db - level) / 20.0);
    (radius.is_finite() && radius < SCOPE_RANGE).then_some(radius)
}

fn timecode_text(seconds: Option<f64>) -> String {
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

fn format_caption(format: TimecodeId) -> &'static str {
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
fn edit_settings(state: &mut State, deck: usize, edit: impl Fn(&mut DvsDeckSettings)) {
    let mut next = state.dvs_settings(deck);
    edit(&mut next);
    state.apply_dvs_settings(deck, next);
}

fn calibrate(state: &mut State, deck: usize, action: DvsCalibrateAction) {
    let id = if deck == 0 { DeckId::A } else { DeckId::B };
    let _ = state.dvs_calibrate(id, action);
}

/// Raw absolute record position, available only while timecode is locked.
fn locked_raw_seconds(snap: &DvsTelemetrySnapshot) -> Option<f64> {
    (snap.lock == LockState::Locked)
        .then_some(snap.raw_position_seconds)
        .flatten()
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
}

/// Anchors the deck's zero timecode position at the current raw vinyl position.
fn set_sticker_lock(state: &mut State, deck: usize) {
    let snap = state.engine.dvs_telemetry_snapshot(deck);
    let note = match locked_raw_seconds(&snap) {
        Some(raw) => {
            let mut next = state.dvs_settings(deck);
            next.set_lead_in_offset_secs(raw as f32);
            let applied = next.lead_in_offset_secs();
            state.apply_dvs_settings(deck, next);
            format!("Sticker Lock set at {applied:.2} s.")
        }
        None => "No locked absolute timecode position to capture.".to_owned(),
    };
    if let Some(modal) = state.dvs_calibration_editor_mut() {
        modal.sticker_note = Some(note.clone());
    }
    state.status = format!("{} DVS: {note}", crate::deck_label(deck));
}

/// Clears the Sticker Lock offset so timecode zero returns to the record start.
fn reset_sticker_lock(state: &mut State, deck: usize) {
    let mut next = state.dvs_settings(deck);
    next.set_lead_in_offset_secs(0.0);
    state.apply_dvs_settings(deck, next);
    let note = "Sticker Lock reset to 0.00 s.".to_owned();
    if let Some(modal) = state.dvs_calibration_editor_mut() {
        modal.sticker_note = Some(note.clone());
    }
    state.status = format!("{} DVS: {note}", crate::deck_label(deck));
}

// ── Building blocks ──────────────────────────────────────────────────────────────────────────

/// A small button. `active` marks the selected choice of a group.
fn chip(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    accessible: impl Into<String>,
    active: Option<bool>,
    accent: Color,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let lit = active == Some(true);
    let face = chip_face(p, key, caption, accessible, active, accent)
        .focusable(true)
        .press_on_return()
        .hover_fill(if lit { accent } else { p.control_hover })
        .hover_border(if lit { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state));
    match active {
        Some(active) => face.checked(active),
        None => face,
    }
}

fn chip_face(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    accessible: impl Into<String>,
    active: Option<bool>,
    accent: Color,
) -> El {
    let lit = active == Some(true);
    let ink = match active {
        Some(true) => p.bg,
        Some(false) => p.muted,
        None => p.ink,
    };
    let accessible = accessible.into();
    el().key(key)
        .role("button")
        .label(accessible)
        .h(CONTROL_H_SMALL)
        .min_h(CONTROL_H_SMALL)
        .px(8.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if lit { accent } else { p.panel_hi })
        .border(1.0, if lit { accent } else { p.line })
        .child(label(caption, TYPE_META, 750.0, ink))
}

/// A button that runs an action. While `enabled` is false it is dimmed and has no handler.
fn action_chip(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    accessible: &'static str,
    enabled: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    if enabled {
        chip(p, key, caption, accessible, None, p.ink, on_press)
            .disabled(false)
            .opacity(1.0)
    } else {
        chip_face(p, key, caption, accessible, None, p.ink)
            .disabled(true)
            .opacity(0.42)
    }
}

fn badge(caption: &str, accessible: String, color: Color) -> El {
    el().role("status")
        .label(accessible)
        .h(20.0)
        .min_h(20.0)
        .px(7.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(color.alpha(0.14))
        .border(1.0, color.alpha(0.7))
        .child(label(caption, TYPE_META, 800.0, color))
}

fn caption(p: &Palette, text: &str) -> El {
    label(text, TYPE_META, 750.0, p.muted)
        .w(CAPTION_W)
        .min_w(CAPTION_W)
        .shrink_by(0.0)
}

fn setting_row(p: &Palette, text: &str) -> El {
    row()
        .w_full()
        .h(CONTROL_H_SMALL)
        .min_h(CONTROL_H_SMALL)
        .items_center()
        .gap(4.0)
        .child(caption(p, text))
}

fn spacer() -> El {
    el().grow(1.0).min_w(0.0)
}

/// Horizontal meter with an optional tick, both as fractions of the width.
fn meter_row(
    p: &Palette,
    text: &str,
    fraction: f32,
    tick: Option<f32>,
    color: Color,
    value: String,
) -> El {
    let tick_color = p.ink;
    let bar = canvas_with(move |[width, height], _scale| {
        let mut shape = Shape::new().rect([0.0, 0.0, width * fraction, height], color);
        if let Some(tick) = tick {
            let x = (width * tick).min(width - 1.0);
            shape = shape.rect([x, 0.0, 1.0, height], tick_color);
        }
        shape
    })
    .w_full()
    .h_full()
    .inert();
    row()
        .w_full()
        .h(14.0)
        .min_h(14.0)
        .items_center()
        .gap(4.0)
        .role("meter")
        .label(format!("{text}: {value}"))
        .child(caption(p, text))
        .child(
            el().grow(1.0)
                .min_w(0.0)
                .h(METER_H)
                .min_h(METER_H)
                .fill(p.well)
                .border(1.0, p.line)
                .clip_x()
                .clip_y()
                .child(bar),
        )
        .child(readout(p, value))
}

fn readout(p: &Palette, value: String) -> El {
    row()
        .w(READOUT_W)
        .min_w(READOUT_W)
        .shrink_by(0.0)
        .justify_end()
        .child(mono(value, TYPE_META, 700.0, p.ink))
}

fn level_row(p: &Palette, text: &str, db: f32, threshold_db: f32) -> El {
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
    let value = if db.is_finite() && db > -96.0 {
        format!("{db:.1} dB")
    } else {
        "-- dB".to_owned()
    };
    meter_row(
        p,
        text,
        level_fraction(db),
        Some(level_fraction(threshold_db)),
        color,
        value,
    )
}

fn stat_row(p: &Palette, text: &str, value: String) -> El {
    row()
        .w_full()
        .h(18.0)
        .min_h(18.0)
        .items_center()
        .justify_between()
        .child(label(text, TYPE_META, 750.0, p.muted))
        .child(mono(value, TYPE_BUTTON, 700.0, p.ink))
}

// ── Scope ────────────────────────────────────────────────────────────────────────────────────

struct ScopeDrawing {
    points: Vec<[f32; 2]>,
    trace: Color,
    graticule: Color,
    reference: Color,
    threshold: Option<(f32, Color)>,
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
fn draw_scope(width: f32, height: f32, drawing: &ScopeDrawing) -> Shape {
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

fn scope_column(
    p: &'static Palette,
    settings: &DvsDeckSettings,
    snap: &DvsTelemetrySnapshot,
    points: Vec<[f32; 2]>,
    trace: Color,
) -> El {
    let threshold = threshold_radius(settings.threshold_db(), snap.level_db)
        .map(|radius| (radius, p.amber.alpha(0.55)));
    let drawing = ScopeDrawing {
        points,
        trace,
        graticule: p.line,
        reference: p.dim,
        threshold,
    };
    let canvas = canvas_with(move |[width, height], _scale| draw_scope(width, height, &drawing))
        .key("dvs-scope-canvas")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .inert();
    let mut well = el()
        .key("dvs-scope-well")
        .role("img")
        .label("Timecode phase scope, left channel across and right channel up")
        .size(SCOPE_SIZE, SCOPE_SIZE)
        .min_w(SCOPE_SIZE)
        .min_h(SCOPE_SIZE)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .clip_x()
        .clip_y()
        .child(canvas);
    if settings.mode == DvsMode::Int {
        well = well.child(
            col()
                .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                .center()
                .gap(3.0)
                .fill(p.well.alpha(0.82))
                .inert()
                .child(label(
                    "DECK IS IN INT MODE",
                    TYPE_BUTTON_SMALL,
                    800.0,
                    p.ink,
                ))
                .child(label(
                    "Choose ABS or REL to read timecode",
                    TYPE_META,
                    600.0,
                    p.muted,
                )),
        );
    }

    let moving = snap.velocity.is_finite() && snap.velocity.abs() >= 0.001;
    let (rpm, pitch) = if moving {
        (
            format!("{:.2}", snap.velocity * NOMINAL_RPM),
            format!("{:+.2}%", (snap.velocity - 1.0) * 100.0),
        )
    } else {
        ("0.00".to_owned(), "--.--%".to_owned())
    };
    col()
        .w(SCOPE_SIZE)
        .min_w(SCOPE_SIZE)
        .shrink_by(0.0)
        .gap(3.0)
        .child(well)
        .child(el().h(3.0))
        .child(stat_row(p, "RPM", rpm))
        .child(stat_row(p, "PITCH", pitch))
        .child(stat_row(
            p,
            "TIMECODE",
            timecode_text(snap.position_seconds),
        ))
        .child(stat_row(
            p,
            "DROPPED FRAMES",
            snap.dropped_frames.to_string(),
        ))
        .child(stat_row(p, "RELOCKS", snap.relocks.to_string()))
}

// ── Controls ─────────────────────────────────────────────────────────────────────────────────

fn phase_rows(
    p: &Palette,
    deck: usize,
    settings: &DvsDeckSettings,
    snap: &DvsTelemetrySnapshot,
    health: PhaseHealth,
) -> [El; 2] {
    let (text, color) = match health {
        PhaseHealth::NoSignal => ("NO SIGNAL", p.dim),
        PhaseHealth::Good => ("PHASE OK", p.green),
        PhaseHealth::Reversed => ("REVERSED: TRY SWAP L/R", p.red),
        PhaseHealth::Distorted => ("CHECK NEEDLE AND CABLES", p.red),
    };
    let swap = chip(
        p,
        "dvs-swap-channels",
        "SWAP L/R",
        "Swap left and right channels",
        Some(settings.swap_channels),
        p.amber,
        move |state| {
            edit_settings(state, deck, |next| {
                next.swap_channels = !next.swap_channels;
            });
        },
    )
    .dynamic_tooltip(
        "Swap channels",
        Some("Swap the left and right timecode channels.".to_owned()),
    );
    let degrees = |radians: f32| {
        if radians.is_finite() {
            radians.to_degrees()
        } else {
            0.0
        }
    };
    let figures = format!(
        "ERROR {:.1}°   ANGLE {:+.0}°",
        degrees(snap.phase_error),
        degrees(snap.phase_radians)
    );
    [
        setting_row(p, "PHASE")
            .child(label(text, TYPE_META, 800.0, color))
            .child(spacer())
            .child(swap),
        row()
            .w_full()
            .h(12.0)
            .min_h(12.0)
            .items_center()
            .gap(4.0)
            .child(caption(p, ""))
            .child(mono(figures, TYPE_META, 650.0, p.muted)),
    ]
}

fn format_rows(p: &Palette, deck: usize, current: TimecodeId, accent: Color) -> El {
    const PER_ROW: usize = 4;
    let mut rows = col().w_full().gap(4.0);
    for formats in TimecodeId::ALL.chunks(PER_ROW) {
        let mut line = row().w_full().gap(4.0);
        for &format in formats {
            line = line.child(
                chip(
                    p,
                    format!("dvs-format-{format:?}"),
                    format_caption(format),
                    format!("Timecode format: {}", format.format().name),
                    Some(format == current),
                    accent,
                    move |state| edit_settings(state, deck, |next| next.format = format),
                )
                .tooltip_with_note(TooltipId::DvsScopeFormatSelect, format.format().name)
                .px(2.0)
                .w(0.0)
                .grow(1.0)
                .min_w(0.0),
            );
        }
        // Empty cells keep the last row's chips as wide as the others.
        for _ in formats.len()..PER_ROW {
            line = line.child(el().w(0.0).grow(1.0).min_w(0.0));
        }
        rows = rows.child(line);
    }
    rows
}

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
    let Some(modal) = state.dvs_calibration_editor_mut() else {
        return false;
    };
    let travel = modal.wheel_rest + (wheel_notches(event) * 10.0).clamp(-1000.0, 1000.0);
    // Shift's 0.1 of a notch must still count as a whole tenth after rounding errors.
    let tenths = (travel + travel.signum() * 1.0e-3).trunc();
    modal.wheel_rest = travel - tenths;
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

/// Relative steps in dB. A step of zero sets the value to 0 dB. The wheel works anywhere on the row.
fn stepper_row(
    p: &Palette,
    text: &'static str,
    key: &'static str,
    value_db: f32,
    steps: &[i16],
    deck: usize,
    value: fn(&mut DvsDeckSettings) -> &mut i16,
) -> El {
    let mut line = setting_row(p, text).key(key).on_wheel(
        move |state: &mut State, event: WheelEvent, tx: &mut Tx| {
            if event.touch {
                return false;
            }
            state.tooltip.dismiss();
            if !wheel_level(state, deck, value, &event) {
                tx.live_only();
            }
            true
        },
    );
    for &step in steps {
        let (face, accessible) = if step == 0 {
            ("0".to_owned(), format!("{text}: set to 0 dB"))
        } else {
            (format!("{step:+}"), format!("{text}: {step:+} dB"))
        };
        line = line.child(
            chip(
                p,
                format!("{key}{step}"),
                &face,
                accessible,
                None,
                p.ink,
                move |state| {
                    edit_settings(state, deck, |next| {
                        let level = value(next);
                        *level = if step == 0 { 0 } else { *level + step * 10 };
                    });
                },
            )
            .tooltip_with_note(
                if key == "dvs-gain" {
                    TooltipId::DvsScopeGainTrim
                } else {
                    TooltipId::DvsScopeNoiseThreshold
                },
                if step == 0 {
                    "Set to 0 dB.".to_owned()
                } else {
                    format!("{step:+} dB")
                },
            )
            .w(38.0)
            .min_w(38.0),
        );
    }
    line.child(spacer())
        .child(readout(p, format!("{value_db:+.1} dB")))
}

fn calibration_box(
    p: &Palette,
    deck: usize,
    settings: &DvsDeckSettings,
    calibration: DvsCalibrationState,
    accent: Color,
) -> El {
    let mut recommended = None;
    let (name, color, detail) = match calibration {
        DvsCalibrationState::Idle => (
            "IDLE",
            p.muted,
            "Play the control record at normal speed, then calibrate.".to_owned(),
        ),
        DvsCalibrationState::Measuring {
            elapsed_frames,
            target_frames,
            ..
        } => {
            let done = unit(elapsed_frames as f32 / target_frames as f32);
            (
                "MEASURING...",
                p.amber,
                format!("Keep the record playing. {:.0}% done.", done * 100.0),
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
            recommended = Some(next);
            (
                "COMPLETE",
                p.green,
                format!(
                    "Gain {:+.1} dB, threshold {:.1} dB, quality {:.0}%, error {:.0}°",
                    next.input_gain_db(),
                    next.threshold_db(),
                    unit(signal_quality) * 100.0,
                    if phase_error_deg.is_finite() {
                        phase_error_deg
                    } else {
                        0.0
                    },
                ),
            )
        }
        DvsCalibrationState::Failed => (
            "FAILED",
            p.red,
            "No steady signal. Check the needle, cables and preamp setting.".to_owned(),
        ),
    };
    let measuring = matches!(calibration, DvsCalibrationState::Measuring { .. });
    let idle = calibration == DvsCalibrationState::Idle;

    let mut buttons = row()
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            action_chip(
                p,
                "dvs-calibrate-start",
                "CALIBRATE",
                "Start calibration",
                // In INT mode no capture reaches the decoder, so a run would never finish.
                !measuring && settings.mode != DvsMode::Int,
                move |state| calibrate(state, deck, DvsCalibrateAction::Start),
            )
            .tooltip(TooltipId::DvsScopeCalibrate),
        )
        .child(
            action_chip(
                p,
                "dvs-calibrate-cancel",
                "CANCEL",
                "Cancel calibration",
                measuring,
                move |state| calibrate(state, deck, DvsCalibrateAction::Cancel),
            )
            .tooltip_with_note(TooltipId::DvsScopeCalibrate, "Cancel calibration."),
        )
        .child(
            action_chip(
                p,
                "dvs-calibrate-reset",
                "RESET",
                "Clear the calibration result",
                !idle,
                move |state| calibrate(state, deck, DvsCalibrateAction::Reset),
            )
            .tooltip_with_note(
                TooltipId::DvsScopeCalibrate,
                "Clear the calibration result.",
            ),
        )
        .child(spacer());
    if let Some(next) = recommended {
        let (gain, threshold) = (next.input_gain_tenths_db, next.threshold_tenths_db);
        buttons = buttons.child(if next == *settings {
            action_chip(
                p,
                "dvs-calibrate-applied",
                "APPLIED",
                "Recommended gain and threshold are applied",
                false,
                |_| {},
            )
            .tooltip_with_note(
                TooltipId::DvsScopeCalibrate,
                "Recommended gain and threshold are applied.",
            )
        } else {
            chip(
                p,
                "dvs-calibrate-apply",
                "APPLY RECOMMENDED",
                "Apply the recommended gain and threshold",
                None,
                p.ink,
                move |state| {
                    edit_settings(state, deck, |next| {
                        next.input_gain_tenths_db = gain;
                        next.threshold_tenths_db = threshold;
                    });
                },
            )
            .tooltip_with_note(
                TooltipId::DvsScopeCalibrate,
                "Apply the recommended gain and threshold.",
            )
            .border(1.0, accent)
        });
    }

    col()
        .key("dvs-calibration")
        .w_full()
        .px(8.0)
        .py(8.0)
        .gap(6.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(label("AUTO-CALIBRATE", TYPE_META, 750.0, p.muted))
                .child(badge(name, format!("Calibration: {name}"), color)),
        )
        .child(
            label(&detail, TYPE_META, 600.0, p.ink)
                .truncate()
                .w_full()
                .min_w(0.0)
                .dynamic_tooltip(detail.clone(), None),
        )
        .child(buttons)
}

fn sticker_lock_row(
    p: &Palette,
    deck: usize,
    settings: &DvsDeckSettings,
    snap: &DvsTelemetrySnapshot,
    note: Option<&str>,
) -> El {
    let offset = settings.lead_in_offset_secs();
    let raw = locked_raw_seconds(snap);
    let hint = match note {
        Some(note) => note.to_owned(),
        None if raw.is_some() => format!("Locked raw timecode {:.2} s.", raw.unwrap_or(0.0)),
        None => "Play timecode and wait for lock.".to_owned(),
    };
    let hint_color = if note.is_some() { p.ink } else { p.muted };
    col()
        .key("dvs-sticker-lock")
        .w_full()
        .gap(3.0)
        .child(
            setting_row(p, "STICKER LOCK")
                .child(readout(p, format!("{offset:.2}s")))
                .child(
                    action_chip(
                        p,
                        "dvs-sticker-lock-set",
                        "SET STICKER LOCK",
                        "Set Sticker Lock to the current locked timecode position",
                        true,
                        move |state| set_sticker_lock(state, deck),
                    )
                    .tooltip(TooltipId::DvsStickerLockSet),
                )
                .child(
                    action_chip(
                        p,
                        "dvs-sticker-lock-reset",
                        "RESET",
                        "Reset Sticker Lock offset to zero",
                        true,
                        move |state| reset_sticker_lock(state, deck),
                    )
                    .tooltip(TooltipId::DvsStickerLockReset),
                ),
        )
        .child(
            label(&hint, TYPE_META, 600.0, hint_color)
                .truncate()
                .w_full()
                .min_w(0.0)
                .dynamic_tooltip(hint, None),
        )
}

fn controls_column(
    p: &Palette,
    deck: usize,
    settings: &DvsDeckSettings,
    snap: &DvsTelemetrySnapshot,
    calibration: DvsCalibrationState,
    sticker_note: Option<&str>,
    trace: Color,
) -> El {
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let quality = unit(snap.signal_quality);
    let threshold_db = settings.threshold_db();
    let [phase, phase_figures] = phase_rows(p, deck, settings, snap, phase_health(snap));

    let mut preamp = setting_row(p, "PREAMP");
    for (eq, face, accessible) in [
        (PhonoEq::Line, "LINE", "Line input, no phono correction"),
        (PhonoEq::Riaa, "RIAA", "Phono input, software RIAA preamp"),
    ] {
        preamp = preamp.child(
            chip(
                p,
                format!("dvs-preamp-{face}"),
                face,
                accessible,
                Some(settings.riaa == eq),
                accent,
                move |state| edit_settings(state, deck, |next| next.riaa = eq),
            )
            .tooltip_with_note(TooltipId::DvsScopeRiaaToggle, accessible),
        );
    }
    let mut loss = setting_row(p, "SIGNAL LOSS");
    for (policy, face, accessible) in [
        (
            SignalLossPolicy::FallbackInt,
            "FALLBACK INT",
            "On signal loss, keep playing at the pitch fader's speed",
        ),
        (
            SignalLossPolicy::Hold,
            "HOLD",
            "On signal loss, hold the playhead until the signal returns",
        ),
        (
            SignalLossPolicy::Stop,
            "STOP",
            "On signal loss, pause the deck",
        ),
    ] {
        loss = loss.child(
            chip(
                p,
                format!("dvs-loss-{policy:?}"),
                face,
                accessible,
                Some(settings.on_signal_loss == policy),
                accent,
                move |state| edit_settings(state, deck, |next| next.on_signal_loss = policy),
            )
            .dynamic_tooltip(face, Some(accessible.to_owned())),
        );
    }

    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(7.0)
        .child(meter_row(
            p,
            "QUALITY",
            quality,
            None,
            trace,
            format!("{:.0}%", quality * 100.0),
        ))
        .child(level_row(p, "LEFT", snap.level_db[0], threshold_db))
        .child(level_row(p, "RIGHT", snap.level_db[1], threshold_db))
        .child(phase)
        .child(phase_figures)
        .child(format_rows(p, deck, settings.format, accent))
        .child(preamp)
        .child(stepper_row(
            p,
            "INPUT GAIN",
            "dvs-gain",
            settings.input_gain_db(),
            &[-3, -1, 0, 1, 3],
            deck,
            |next| &mut next.input_gain_tenths_db,
        ))
        .child(stepper_row(
            p,
            "THRESHOLD",
            "dvs-threshold",
            threshold_db,
            &[-3, -1, 1, 3],
            deck,
            |next| &mut next.threshold_tenths_db,
        ))
        .child(loss)
        .child(sticker_lock_row(p, deck, settings, snap, sticker_note))
        .child(calibration_box(p, deck, settings, calibration, accent))
}

// ── Modal ────────────────────────────────────────────────────────────────────────────────────

fn header(p: &Palette, deck: usize, lock: LockState, mode: DvsMode) -> El {
    let mut tabs = row()
        .items_center()
        .gap(2.0)
        .padding(2.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line);
    for (index, face, accent) in [(0, "DECK A", p.deck_a), (1, "DECK B", p.deck_b)] {
        tabs = tabs.child(
            chip(
                p,
                format!("dvs-scope-deck-{index}"),
                face,
                format!("Show {face}"),
                Some(index == deck),
                accent,
                move |state| {
                    if let Some(modal) = state.dvs_calibration_editor_mut() {
                        modal.deck = index;
                        modal.sticker_note = None;
                    }
                },
            )
            .tooltip(TooltipId::DvsScopeDeckSelect),
        );
    }
    let (lock_text, lock_color) = match lock {
        LockState::Locked => ("LOCKED", p.green),
        LockState::Acquiring => ("ACQUIRING", p.amber),
        LockState::Unlocked => ("UNLOCKED", p.dim),
    };
    let (mode_text, mode_color) = match mode {
        DvsMode::Int => ("INT", p.muted),
        DvsMode::Abs => ("ABS", p.green),
        DvsMode::Rel => ("REL", p.blue),
        DvsMode::Thru => ("THRU", p.amber),
    };
    let close = el()
        .key("dvs-scope-close")
        .role("button")
        .label("Close DVS scope and calibration")
        .tooltip(TooltipId::DvsScopeClose)
        .focusable(true)
        .press_on_return()
        .size(24.0, 24.0)
        .min_w(24.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .on_press(State::close_editor)
        .child(label("×", 15.0, 800.0, p.muted));
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(label(
            "DVS SCOPE & CALIBRATION",
            TYPE_PANEL_TITLE,
            800.0,
            p.ink,
        ))
        .child(tabs)
        .child(spacer())
        .child(badge(
            lock_text,
            format!("Timecode lock: {lock_text}"),
            lock_color,
        ))
        .child(badge(
            mode_text,
            format!("Mode in effect: {mode_text}"),
            mode_color,
        ))
        .child(close)
}

pub(crate) fn dvs_calibration_modal(state: &State, window_controls: El) -> Option<El> {
    let modal = state.dvs_calibration_editor()?;
    let p = palette(state.settings.theme);
    let deck = modal.deck.min(1);
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let settings = state.dvs_settings(deck);

    let handles = state.engine.dvs_read_handles();
    let snap = handles.telemetry[deck].snapshot();
    let points = handles.scope[deck].read_points(SCOPE_POINTS);
    let mode = handles.status[deck].effective_mode();
    let calibration = handles.status[deck].calibration();
    let sticker_note = modal.sticker_note.as_deref();

    let trace = match (snap.lock, phase_health(&snap)) {
        (_, PhaseHealth::Reversed | PhaseHealth::Distorted) => p.red,
        (LockState::Locked, _) if unit(snap.signal_quality) >= GOOD_QUALITY => accent,
        (LockState::Locked | LockState::Acquiring, _) => p.amber,
        (LockState::Unlocked, _) => p.dim,
    };

    let footer = row()
        .w_full()
        .items_center()
        .justify_between()
        .child(label(
            "Changes apply at once and are saved.",
            TYPE_META,
            550.0,
            p.dim,
        ))
        .child(
            chip(
                p,
                "dvs-scope-done",
                "DONE",
                "Done",
                None,
                p.ink,
                State::close_editor,
            )
            .px(18.0),
        );
    let card = col()
        .key("dvs-scope-card")
        .w(CARD_WIDTH)
        .min_w(CARD_WIDTH)
        .max_h(super::modal_max_height(state))
        .px(18.0)
        .py(14.0)
        .gap(10.0)
        .items_start()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel)
        .border(1.0, p.line)
        .shadow(6.0, 24.0, Color::BLACK.alpha(0.55))
        // Blank parts of the card must not count as the backdrop.
        .on_background_press(|_: &mut State| {})
        .child(header(p, deck, snap.lock, mode))
        .child(divider(p))
        .child(
            row()
                .key("dvs-scope-body")
                .w_full()
                .min_h(0.0)
                .shrink_by(1.0)
                .scroll(ScrollSpec::default())
                .items_start()
                .gap(16.0)
                .child(scope_column(p, &settings, &snap, points, trace))
                .child(controls_column(
                    p,
                    deck,
                    &settings,
                    &snap,
                    calibration,
                    sticker_note,
                    trace,
                )),
        )
        .child(divider(p))
        .child(footer);

    // The backdrop is the modal, so the window buttons can sit inside it and stay usable.
    Some(
        el().key("dvs-scope-overlay")
            .role("dialog")
            .label("DVS scope and calibration")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .w_full()
            .h_full()
            .center()
            .px(24.0)
            .py(24.0)
            .fill(Color::BLACK.alpha(0.72))
            // A fade would show the decks through the card while it opens or closes.
            .transition_motion(Anim::INSTANT, Anim::INSTANT)
            .instant_entrances()
            .modal(false, |state: &mut State| state.close_editor())
            // Changes apply at once, so a click beside the card has nothing to lose.
            .on_background_press(State::close_editor)
            .child(card)
            .child(window_controls.pin(
                None,
                Some(super::WINDOW_CONTROLS_TOP),
                Some(super::WINDOW_CONTROLS_RIGHT),
                None,
            )),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_points_stay_inside_the_well_and_bad_ones_are_dropped() {
        let place = |x, y| scope_to_canvas([x, y], 220.0, 220.0);
        assert_eq!(place(0.0, 0.0), Some([110.0, 110.0]));
        let [x, y] = place(1.0, 1.0).unwrap();
        assert!(x > 110.0 && y < 110.0, "positive Y points up");
        assert_eq!(place(50.0, -50.0), Some([216.0, 216.0]));
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(place(bad, 0.0), None);
            assert_eq!(place(0.0, bad), None);
        }
        // A well too small for its inset still gives a finite point.
        assert_eq!(scope_to_canvas([1.0, 1.0], 2.0, 2.0), Some([1.0, 1.0]));
    }

    #[test]
    fn swapped_channels_are_told_apart_from_a_backspin_and_bad_wiring() {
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

    #[test]
    fn wheel_steps_gain_and_threshold_and_keeps_small_touchpad_moves() {
        const FRAME: f64 = 1.0 / 60.0;
        let mut rt = crate::app().headless_runtime(crate::MIN_WINDOW_SIZE, rune::Env::default());
        rt.update(|state, _| {
            state.set_dvs_enabled(true);
            state.open_dvs_calibration_modal(0);
        });
        rt.frame(FRAME);
        let start = rt.state.dvs_settings(0);
        let mut wheel = |key: &str, event: WheelEvent| {
            let [x, y, w, h] = rt
                .elements()
                .iter()
                .find(|element| element.key.as_deref() == Some(key))
                .map(|element| element.rect)
                .unwrap();
            // Each call is its own gesture.
            rt.wheel_began();
            rt.wheel_event(event.at(x + w * 0.5, y + h * 0.5));
            rt.frame(FRAME);
            let now = rt.state.dvs_settings(0);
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
        assert_eq!(wheel("dvs-gain", notch(1.0)), [10, 0]);
        assert_eq!(wheel("dvs-gain", fine(-1.0)), [9, 0]);
        assert_eq!(wheel("dvs-threshold", notch(-1.0)), [9, -10]);
        // Four points are 0.4 of a 0.1 dB step.
        let small = WheelEvent::new(0.0, 4.0).precise(true);
        assert_eq!(wheel("dvs-threshold", small), [9, -10]);
        assert_eq!(wheel("dvs-threshold", small), [9, -10]);
        assert_eq!(wheel("dvs-threshold", small), [9, -9]);
    }

    #[test]
    fn sticker_lock_captures_raw_position_and_resets() {
        use slktr_core::audio::dvs::DvsBlock;

        const FRAME: f64 = 1.0 / 60.0;
        let mut rt = crate::app().headless_runtime(crate::MIN_WINDOW_SIZE, rune::Env::default());
        rt.update(|state, _| {
            state.set_dvs_enabled(true);
            let mut settings = state.dvs_settings(0);
            settings.mode = DvsMode::Abs;
            state.apply_dvs_settings(0, settings);
            state.open_dvs_calibration_modal(0);
        });
        rt.frame(FRAME);
        assert!(rt.state.dvs_calibration_editor().is_some());

        // Both buttons sit inside their compact row, side by side, without overflowing the card.
        let elements = rt.elements();
        let rect = |key: &str| {
            elements
                .iter()
                .find(|element| element.key.as_deref() == Some(key))
                .map(|element| element.rect)
                .unwrap_or_else(|| panic!("missing {key}"))
        };
        let row = rect("dvs-sticker-lock");
        let set = rect("dvs-sticker-lock-set");
        let reset = rect("dvs-sticker-lock-reset");
        let card = rect("dvs-scope-card");
        assert!(set[0] >= row[0] - 0.01 && set[0] + set[2] <= reset[0] + 0.01);
        assert!(
            reset[0] + reset[2] <= row[0] + row[2] + 0.01,
            "{row:?} {reset:?}"
        );
        assert!(set[2] > 0.0 && set[3] > 0.0 && reset[2] > 0.0);
        assert!(row[0] >= card[0] && row[0] + row[2] <= card[0] + card[2] + 0.01);
        assert!(card[0] >= 0.0 && card[1] >= 0.0);
        assert!(card[0] + card[2] <= 1360.0 + 0.01 && card[1] + card[3] <= 720.0 + 0.01);

        // Without a locked timecode position, SET gives feedback and changes nothing.
        rt.try_click("dvs-sticker-lock-set").unwrap();
        rt.frame(FRAME);
        assert_eq!(rt.state.dvs_settings(0).lead_in_offset_secs, 0.0);
        let note = rt
            .state
            .dvs_calibration_editor()
            .and_then(|modal| modal.sticker_note.clone())
            .unwrap_or_default();
        assert!(note.contains("No locked"), "{note}");

        // Capture the exact raw record position, not the offset effective position.
        // Retry briefly with yield in case the live audio thread overwrites the synthetic
        // telemetry snapshot between publish() and set_sticker_lock().
        rt.update(|state, _| {
            let handles = state.engine.dvs_read_handles();
            let captured = (0..128).any(|_| {
                handles.telemetry[0].publish(&DvsBlock {
                    lock: LockState::Locked,
                    position_seconds: Some(15.0),
                    raw_position_seconds: Some(25.25),
                    ..DvsBlock::default()
                });
                set_sticker_lock(state, 0);
                if state.dvs_settings(0).lead_in_offset_secs == 25.25 {
                    true
                } else {
                    std::thread::yield_now();
                    false
                }
            });
            assert!(captured, "expected sticker lock to capture 25.25 s");
        });
        rt.frame(FRAME);
        assert_eq!(rt.state.dvs_settings(0).lead_in_offset_secs, 25.25);
        let note = rt
            .state
            .dvs_calibration_editor()
            .and_then(|modal| modal.sticker_note.clone())
            .unwrap_or_default();
        assert!(note.contains("25.25"), "{note}");

        rt.try_click("dvs-sticker-lock-reset").unwrap();
        rt.frame(FRAME);
        assert_eq!(rt.state.dvs_settings(0).lead_in_offset_secs, 0.0);
    }

    #[test]
    fn level_meter_covers_its_range_and_reads_bad_values_as_silence() {
        assert_eq!(level_fraction(METER_FLOOR_DB), 0.0);
        assert_eq!(level_fraction(-36.0), 0.5);
        assert_eq!(level_fraction(0.0), 1.0);
        assert_eq!(level_fraction(12.0), 1.0);
        assert_eq!(level_fraction(-96.0), 0.0);
        assert_eq!(level_fraction(f32::NAN), 0.0);
        assert_eq!(level_fraction(f32::NEG_INFINITY), 0.0);
    }
}
