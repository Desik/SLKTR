//! Deck transport strips and shared deck widgets.

use super::controls::{
    WheelControl, deck_button_colors, dense_chip, dropdown_trigger, labeled_icon_button,
    labeled_icon_button_trailing, segmented_horizontal_flex, tiny_button,
};
use super::icons::{CUE, LOOP, NEXT_TRACK, PAUSE, PLAY, PREVIOUS_TRACK, REWIND};
use super::learn::LearnControl;
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, ICON_SM, Palette, TYPE_BUTTON_SMALL, TYPE_META, label,
    palette,
};
use super::tooltip::TooltipExt;
use crate::audio::input::{
    INPUT_WAVEFORM_BINS, MAX_LIVE_BUFFER_MS, MAX_LIVE_HPF_HZ, MIN_LIVE_BUFFER_MS, MIN_LIVE_HPF_HZ,
};
use crate::autodj::AutoCueBounds;
use crate::midi::mapping::MidiAction;
use crate::params::ParamId;
use crate::track_meta::{HOT_CUE_SLOTS, TrackAnalysis};
use crate::{DropdownId, LayoutMode, State};
use rune::{
    Color, Cursor, Drag, El, Icon, Phase, Shape, TextStyle, canvas_with, canvas_with_live, col, el,
    icon, row, text,
};
use slktr_core::audio::dvs::{DvsMachineState, DvsMode, LockState};
use slktr_core::tooltips::TooltipId;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Readability thresholds for beat-grid overlay density. Beats step out earlier and very long
/// mixes keep every fourth bar as a phrase tick.
const BEAT_TICK_MIN_PX: f32 = 8.0;
const BAR_PHRASE_MIN_PX: f32 = 10.0;
/// Beat/bar grid markers are edge-anchored ticks so the waveform itself stays dominant.
const GRID_BEAT_TICK_H: f32 = 4.0;
const GRID_BAR_TICK_H: f32 = 7.0;
const MAX_GRID_MARKERS: usize = 20_000;
pub(super) const HOT_CUE_FLAG_SIZE: f32 = 12.0;
/// Dim level for file-only controls while a deck is playing its LIVE input.
pub(super) const LIVE_DISABLED_OPACITY: f32 = 0.38;
const HOT_CUE_DIGITS: [[&str; 5]; 4] = [
    ["010", "110", "010", "010", "111"],
    ["111", "001", "111", "100", "111"],
    ["111", "001", "111", "001", "111"],
    ["101", "101", "111", "001", "001"],
];
/// Shared height of the FILE hot-cue strip and the LIVE quick-preset strip so toggling
/// modes never shifts the deck layout. Two text lines fit comfortably at 30 pt.
pub(super) const HOT_CUE_STRIP_H: f32 = 30.0;
/// Deck transport row height: the 24 pt controls sit centered with extra vertical breathing room.
pub(super) const DECK_TRANSPORT_ROW_H: f32 = 28.0;
/// LED bar height inside the LIVE meter dock (slim, fine-cell understated companion meters).
const LIVE_METER_BAR_H: f32 = 6.5;
/// UI range for the LIVE GAIN knob; the parameter itself still spans -60..=+12 dB.
const LIVE_GAIN_MIN_DB: f32 = -12.0;
const LIVE_GAIN_MAX_DB: f32 = 12.0;
/// Lowest 5% of the HPF knob sweep is OFF; the rest covers 20..=150 Hz.
const LIVE_HPF_OFF_FRACTION: f32 = 0.05;
const LIVE_KNOB_TRAVEL: f32 = 150.0;
/// Shared fixed width of both three-part right-hand deck clusters so their right-hand spines lock
/// together from the transport row down through the hot-cue row:
/// Auto-Loop `26 + 2 + 44 + 2 + 26 = 100`, Beat Jump `30 + 2 + 36 + 2 + 30 = 100`.
const DECK_RIGHT_CLUSTER_W: f32 = 100.0;
const DECK_CLUSTER_GAP: f32 = 2.0;
/// Compact square rewind button width matching the 24 pt control row height.
const REWIND_COMPACT_W: f32 = 24.0;
/// Cap for the wide-window five-button transport cluster (~60% of the deck row width), so the
/// transport controls stay crisp and proportional beside the flexible spacer before Auto-Loop.
const TRANSPORT_CLUSTER_MAX_W: f32 = 345.0;
const LOOP_STEP_W: f32 = 26.0;
const LOOP_CENTER_W: f32 = 44.0;
const JUMP_STEP_W: f32 = 30.0;
const JUMP_SIZE_W: f32 = 36.0;

static LIVE_KNOB_SCALE: Icon = Icon {
    name: "slktr-live-knob-scale",
    view: 32.0,
    body: r#"<path d="M5.7 26.3 A14.6 14.6 0 1 1 26.3 26.3 M16 0.9V3.1" fill="none" stroke="currentColor" stroke-width="1.55" stroke-linecap="round"/>"#,
};
static LIVE_KNOB_FACE: Icon = Icon {
    name: "slktr-live-knob-face",
    view: 32.0,
    body: r#"<circle cx="16" cy="16" r="11.4" fill="currentColor"/>"#,
};
static LIVE_KNOB_POINTER: Icon = Icon {
    name: "slktr-live-knob-pointer",
    view: 32.0,
    body: r#"<path d="M16 7.5V15" fill="none" stroke="currentColor" stroke-width="3.3" stroke-linecap="round"/>"#,
};

pub(super) fn deck_accent(p: &Palette, deck: usize) -> Color {
    if deck == 0 { p.deck_a } else { p.deck_b }
}

pub(super) fn deck_name(state: &State, deck: usize) -> &str {
    let name = state.deck_names[deck].as_str();
    if name.is_empty() || name == "No track loaded" {
        "NO TRACK"
    } else {
        name
    }
}

pub(super) fn badge(caption: &'static str, fill: Color, color: Color) -> El {
    el().px(5.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(fill)
        .border(1.0, color.alpha(0.6))
        .child(label(caption, TYPE_META, 800.0, color))
}

/// What the DVS decoder is doing for a deck whose chosen mode is ABS or REL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DvsSignal {
    /// Following the record, or the chosen mode does not use timecode.
    Good,
    /// Held at zero speed: the record is at rest, or the loss policy stopped the deck.
    Stopped,
    /// No usable timecode yet.
    Acquiring,
    /// Signal lost while moving; still running at the last speed.
    Coasting,
    /// Signal lost; the deck runs on its own pitch fader.
    Fallback,
}

impl DvsSignal {
    /// REL needs only the platter speed, so a missing position lock matters in ABS alone.
    pub(super) fn classify(
        wanted: DvsMode,
        effective: DvsMode,
        machine: DvsMachineState,
        lock: LockState,
    ) -> Self {
        if !wanted.is_timecode() {
            return Self::Good;
        }
        if !effective.is_timecode() {
            return Self::Acquiring;
        }
        match machine {
            DvsMachineState::Coasting => Self::Coasting,
            DvsMachineState::FallbackInt => Self::Fallback,
            DvsMachineState::Stopped => Self::Stopped,
            DvsMachineState::Locked if effective == DvsMode::Rel || lock != LockState::Unlocked => {
                Self::Good
            }
            _ => Self::Acquiring,
        }
    }

    pub(super) fn of(state: &State, deck: usize) -> Self {
        let deck = deck.min(1);
        if let Some(preview) = state.dvs_preview[deck] {
            return match preview {
                crate::dvs::DvsPreviewSignal::Locked => Self::Good,
                crate::dvs::DvsPreviewSignal::Stopped => Self::Stopped,
                crate::dvs::DvsPreviewSignal::SignalLost => Self::Coasting,
                crate::dvs::DvsPreviewSignal::FallbackInt => Self::Fallback,
            };
        }
        let handles = state.engine.dvs_read_handles();
        Self::classify(
            state.dvs_settings(deck).mode,
            state.dvs_effective_mode(deck),
            handles.status[deck].machine_state(),
            handles.telemetry[deck].snapshot().lock,
        )
    }

    /// Extra tooltip note for a platter whose timecode is not currently locked.
    fn platter_note(self) -> Option<&'static str> {
        match self {
            Self::Good => None,
            Self::Acquiring => Some("Acquiring timecode..."),
            Self::Stopped => Some("Record stopped, or no signal"),
            Self::Coasting => Some("Signal lost · running at the last speed"),
            Self::Fallback => Some("Signal lost · fallback to INT"),
        }
    }

    fn platter_status(self) -> &'static str {
        match self {
            Self::Good => "timecode locked",
            Self::Acquiring => "acquiring timecode",
            Self::Stopped => "stopped or no signal",
            Self::Coasting => "signal lost, holding last speed",
            Self::Fallback => "signal lost, fallback to INT",
        }
    }
}

/// Effective DVS decoder state for UI controls, honoring any headless staging preview override.
pub(super) fn dvs_machine_state_for_ui(state: &State, deck: usize) -> DvsMachineState {
    let deck = deck.min(1);
    if let Some(preview) = state.dvs_preview[deck] {
        return match preview {
            crate::dvs::DvsPreviewSignal::Locked => DvsMachineState::Locked,
            crate::dvs::DvsPreviewSignal::Stopped => DvsMachineState::Stopped,
            crate::dvs::DvsPreviewSignal::SignalLost => DvsMachineState::Coasting,
            crate::dvs::DvsPreviewSignal::FallbackInt => DvsMachineState::FallbackInt,
        };
    }
    state.engine.dvs_read_handles().status[deck].machine_state()
}

/// Builds the shared pure DVS presentation inputs for one deck.
pub(super) fn dvs_deck_inputs(state: &State, deck: usize) -> super::dvs_transport::DvsDeckInputs {
    let deck = deck.min(1);
    let is_live = state.deck_source_live(deck);
    let signal = DvsSignal::of(state, deck);
    super::dvs_transport::DvsDeckInputs {
        has_track: state.deck_durations[deck] > 0.0,
        is_live,
        is_playing: state.deck_playing[deck] && !is_live,
        dvs_enabled: state.settings.dvs_enabled,
        dvs_mode: state.dvs_settings(deck).mode,
        effective_mode: state.dvs_effective_mode(deck),
        machine: dvs_machine_state_for_ui(state, deck),
        signal_present: !matches!(
            signal,
            DvsSignal::Acquiring | DvsSignal::Coasting | DvsSignal::Fallback
        ),
        rpm_zero: signal == DvsSignal::Stopped,
    }
}

/// Classifies the non-redundant five-element DVS presentation for one deck.
pub(super) fn dvs_presentation(
    state: &State,
    deck: usize,
) -> super::dvs_transport::DeckDvsPresentation {
    super::dvs_transport::DeckDvsPresentation::classify(dvs_deck_inputs(state, deck))
}

/// Flat matte-black vinyl disc interior (`#0C0E0E`).
const PLATTER_DISC: Color = Color {
    r: 0.003_677,
    g: 0.004_391,
    b: 0.004_391,
    a: 1.0,
};

/// Classic solid-accent platter opacity while stopped or empty.
const CLASSIC_PLATTER_IDLE_OPACITY: f32 = 0.52;

#[derive(Clone, Copy)]
struct PlatterMetrics {
    size: f32,
    center: [f32; 2],
    outer: f32,
    inner: f32,
}

fn platter_circle_points(center: [f32; 2], radius: f32, segments: usize) -> Vec<[f32; 2]> {
    (0..=segments)
        .map(|index| {
            let (sin, cos) = (index as f32 / segments as f32 * std::f32::consts::TAU).sin_cos();
            [center[0] + cos * radius, center[1] + sin * radius]
        })
        .collect()
}

fn platter_metrics(width: f32, height: f32) -> Option<PlatterMetrics> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let size = width.min(height);
    let outer = (size * 0.5 - 0.5).max(1.0);
    let ring_w = platter_ring_width(size);
    Some(PlatterMetrics {
        size,
        center: [width * 0.5, height * 0.5],
        outer,
        inner: (outer - ring_w).max(1.0),
    })
}

fn fill_platter_disc(shape: Shape, center: [f32; 2], radius: f32, color: Color) -> Shape {
    let radius = radius.max(0.5);
    shape.rounded_rect(
        [
            center[0] - radius,
            center[1] - radius,
            radius * 2.0,
            radius * 2.0,
        ],
        radius,
        color,
    )
}

/// Draws one radial cue tick starting at `inner` and ending at `outer` radius around `center`.
fn draw_radial_cue(
    shape: Shape,
    center: [f32; 2],
    angle: f32,
    inner: f32,
    outer: f32,
    width: f32,
    color: Color,
) -> Shape {
    let raw = if angle.is_finite() { angle } else { 0.0 };
    let (sin, cos) = (raw - std::f32::consts::FRAC_PI_2).sin_cos();
    shape.stroke(
        vec![
            [center[0] + cos * inner, center[1] + sin * inner],
            [center[0] + cos * outer, center[1] + sin * outer],
        ],
        width,
        color,
    )
}

/// Draws the DVS-off classic platter: solid deck-accent disc, thick black rotating radial cue
/// and a small black center spindle dot. Zero grooves.
fn draw_classic_platter_face(
    mut shape: Shape,
    width: f32,
    height: f32,
    angle: f32,
    accent: Color,
    dimmed: bool,
) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    let disc = accent.alpha(if dimmed {
        CLASSIC_PLATTER_IDLE_OPACITY
    } else {
        1.0
    });
    shape = fill_platter_disc(shape, metrics.center, metrics.outer, disc);
    let cue_width = (metrics.size * 0.09).clamp(1.8, 3.2);
    shape = draw_radial_cue(
        shape,
        metrics.center,
        angle,
        metrics.outer * 0.36,
        metrics.outer * 0.84,
        cue_width,
        PLATTER_DISC,
    );
    fill_platter_disc(
        shape,
        metrics.center,
        platter_spindle_radius(metrics.size),
        PLATTER_DISC,
    )
}

/// Draws the DVS-on matte-black platter interior: flat matte-black disc, single rotating
/// deck-accent radial cue and small deck-accent center spindle dot. Zero grooves and no letter.
fn draw_dvs_platter_face(
    mut shape: Shape,
    width: f32,
    height: f32,
    angle: f32,
    cue_color: Color,
    accent: Color,
) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    shape = fill_platter_disc(shape, metrics.center, metrics.inner, PLATTER_DISC);
    let cue_width = (metrics.size * 0.085).clamp(1.6, 2.8);
    shape = draw_radial_cue(
        shape,
        metrics.center,
        angle,
        metrics.inner * 0.38,
        metrics.inner * 0.88,
        cue_width,
        cue_color,
    );
    fill_platter_disc(
        shape,
        metrics.center,
        platter_spindle_radius(metrics.size),
        accent,
    )
}

/// Draws the solid outer hardware ring. Always a closed solid stroke, never dashed.
fn draw_platter_ring(
    shape: Shape,
    width: f32,
    height: f32,
    color: Color,
    ring_width: f32,
) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    let ring_w = ring_width.clamp(1.0, metrics.outer);
    let ring_radius = (metrics.outer - ring_w * 0.5).max(0.5);
    shape.stroke(
        platter_circle_points(metrics.center, ring_radius, 36),
        ring_w,
        color,
    )
}

/// Outer ring thickness: ~2.0 pt on the wide 52 pt platter, ~1.5 pt on the narrow 24 pt platter.
fn platter_ring_width(size: f32) -> f32 {
    (size * 0.04).clamp(1.5, 2.0)
}

/// Center spindle dot radius (~19% of the platter diameter: ~10 pt wide, ~4.6 pt narrow).
fn platter_spindle_radius(size: f32) -> f32 {
    ((size * 0.19).clamp(4.0, 10.0) * 0.5).max(0.75)
}

/// Sonar center dot radius: ~8 pt diameter on the wide platter, ~4 pt on the narrow platter.
fn sonar_dot_radius(size: f32) -> f32 {
    ((size * 0.155).clamp(4.0, 8.0) * 0.5).max(0.75)
}

fn sonar_ripple_width(size: f32) -> f32 {
    (size * 0.03).clamp(1.0, 1.6)
}

fn draw_sonar_disc(mut shape: Shape, width: f32, height: f32) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    shape = fill_platter_disc(shape, metrics.center, metrics.outer, PLATTER_DISC);
    shape
}

fn draw_sonar_ripple_ring(
    shape: Shape,
    width: f32,
    height: f32,
    radius_fraction: f32,
    color: Color,
) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    let fraction = if radius_fraction.is_finite() {
        radius_fraction.clamp(0.0, super::dvs_transport::SONAR_RIPPLE_MAX_FRACTION)
    } else {
        0.0
    };
    if fraction <= 0.0 {
        return shape;
    }
    shape.stroke(
        platter_circle_points(metrics.center, fraction * metrics.inner, 32),
        sonar_ripple_width(metrics.size),
        color,
    )
}

fn draw_sonar_ripples(
    mut shape: Shape,
    width: f32,
    height: f32,
    color: Color,
    ripples: &[super::dvs_transport::SonarRipple],
) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    let ripple_width = sonar_ripple_width(metrics.size);
    for ripple in ripples {
        let fraction = if ripple.radius_fraction.is_finite() {
            ripple
                .radius_fraction
                .clamp(0.0, super::dvs_transport::SONAR_RIPPLE_MAX_FRACTION)
        } else {
            0.0
        };
        let alpha = if ripple.alpha.is_finite() {
            ripple.alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if fraction <= 0.0 || alpha <= 0.0 {
            continue;
        }
        shape = shape.stroke(
            platter_circle_points(metrics.center, fraction * metrics.inner, 32),
            ripple_width,
            color.alpha(alpha),
        );
    }
    shape
}

fn draw_sonar_core(mut shape: Shape, width: f32, height: f32, color: Color) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    shape = fill_platter_disc(shape, metrics.center, sonar_dot_radius(metrics.size), color);
    draw_platter_ring(
        shape,
        width,
        height,
        color,
        platter_ring_width(metrics.size),
    )
}

/// Deterministic headless sonar snapshot: matte-black disc, two static ripples (phases 0.32
/// and 0.72), solid center dot and static outer ring.
fn draw_sonar_snapshot(mut shape: Shape, width: f32, height: f32, color: Color) -> Shape {
    let ripples = super::dvs_transport::sonar_headless_ripples();
    shape = draw_sonar_disc(shape, width, height);
    shape = draw_sonar_ripples(shape, width, height, color, &ripples);
    draw_sonar_core(shape, width, height, color)
}

/// Classifies one deck's platter ring from its source, DVS mode and signal state.
pub(super) fn platter_ring(state: &State, deck: usize) -> super::dvs_transport::PlatterRingState {
    let deck = deck.min(1);
    let mut ring = dvs_presentation(state, deck).platter_ring;
    if !state.dvs_platter_visible(deck)
        && !state.deck_ui_live(deck)
        && state.deck_backspinning[deck]
    {
        ring = super::dvs_transport::PlatterRingState::SolidDeck;
    }
    ring
}

/// Contextual waveform alert for an ABS/REL deck: static `SIGNAL LOST` or `FALLBACK INT`.
/// Returns `None` for FILE/INT decks, LIVE/THRU, stopped (`0 RPM`) and healthy locked decks.
pub(super) fn wave_alert(state: &State, deck: usize) -> super::dvs_transport::WaveformAlertState {
    dvs_presentation(state, deck).waveform_alert
}

/// Flat borderless action chip used inside the bottom-edge waveform alert strip.
fn wave_alert_chip(
    key: String,
    caption: &'static str,
    color: Color,
    accessible: &'static str,
    tooltip: TooltipId,
    note: &'static str,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .press_on_return()
        .h(16.0)
        .min_h(16.0)
        .px(6.0)
        .shrink_by(0.0)
        .center()
        .radius(3.0)
        .fill(color.alpha(0.20))
        .hover_fill(color.alpha(0.36))
        .cursor(Cursor::Pointer)
        .tooltip_with_note(tooltip, note)
        .on_press(move |state: &mut State| on_press(state))
        .child(label(caption, 8.5, 850.0, color).nowrap().shrink_by(0.0))
}

/// Contextual static flat borderless strip docked along the bottom edge of an ABS/REL deck's
/// waveform between the elapsed and remaining timestamps: `SIGNAL LOST | CAL` on fault, or
/// `FALLBACK INT | RE-LOCK | INT` on rescue. Never pulses.
pub(super) fn dvs_wave_alert(state: &State, p: &Palette, deck: usize) -> Option<El> {
    use super::dvs_transport::WaveformAlertState;
    let alert = wave_alert(state, deck);
    let (caption, color) = match alert {
        WaveformAlertState::None => return None,
        WaveformAlertState::SignalLost => ("SIGNAL LOST", p.red),
        WaveformAlertState::FallbackInt => ("FALLBACK INT", p.amber),
    };
    let strip_fill = PLATTER_DISC.mix(color, 0.16).alpha(0.94);
    let mut strip = row()
        .h(20.0)
        .min_h(20.0)
        .items_center()
        .gap(8.0)
        .px(8.0)
        .shrink_by(0.0)
        .radius(3.0)
        .fill(strip_fill)
        .child(label(caption, 8.5, 850.0, color).nowrap().shrink_by(0.0));
    match alert {
        WaveformAlertState::None => return None,
        WaveformAlertState::SignalLost => {
            strip = strip.child(wave_alert_chip(
                format!("dj-deck-{deck}-wave-alert-cal"),
                "CAL",
                color,
                "Open DVS scope and calibration",
                TooltipId::DeckDvsCalibrate,
                "Open the DVS scope and calibration for this deck.",
                move |state: &mut State| state.open_dvs_calibration_modal(deck),
            ));
        }
        WaveformAlertState::FallbackInt => {
            strip = strip
                .child(wave_alert_chip(
                    format!("dj-deck-{deck}-wave-alert-relock"),
                    "RE-LOCK",
                    color,
                    "Re-lock timecode",
                    TooltipId::DeckDvsRelock,
                    "Leave FALLBACK INT and wait for timecode again.",
                    move |state: &mut State| state.dvs_relock(deck),
                ))
                .child(wave_alert_chip(
                    format!("dj-deck-{deck}-wave-alert-int"),
                    "INT",
                    color,
                    "Switch deck to INT",
                    TooltipId::DeckDvsInt,
                    "Use SLKTR's internal transport on this deck.",
                    move |state: &mut State| state.dvs_force_int(deck),
                ));
        }
    }
    let letter = if deck == 0 { "A" } else { "B" };
    Some(
        row()
            .key(format!("dj-deck-{deck}-wave-alert"))
            .role("status")
            .label(format!("Deck {letter} waveform alert: {caption}"))
            .pin(Some(60.0), None, Some(60.0), Some(4.0))
            .justify_center()
            .items_center()
            .child(strip),
    )
}

/// Subtle muted monospace `0 RPM` readout docked along the bottom-center of an ABS/REL deck's
/// waveform between the elapsed and remaining timestamps while healthy/locked and stopped.
/// Always blank while spinning normally and mutually exclusive with [`dvs_wave_alert`].
pub(super) fn dvs_wave_zero_rpm(state: &State, p: &Palette, deck: usize) -> Option<El> {
    let presentation = dvs_presentation(state, deck);
    if !presentation.waveform_zero_rpm || presentation.waveform_alert.is_visible() {
        return None;
    }
    let letter = if deck == 0 { "A" } else { "B" };
    Some(
        row()
            .key(format!("dj-deck-{deck}-wave-zero-rpm"))
            .role("status")
            .label(format!("Deck {letter} platter stopped at 0 RPM"))
            .pin(Some(60.0), None, Some(60.0), Some(4.0))
            .justify_center()
            .items_center()
            .inert()
            .child(
                el().px(5.0)
                    .py(1.5)
                    .radius(3.0)
                    .fill(p.bg.alpha(0.82))
                    .child(
                        text("0 RPM")
                            .font(TextStyle::new(9.0, 650.0).mono().features("'tnum' 1"))
                            .color(p.muted)
                            .nowrap(),
                    ),
            ),
    )
}

/// The single unified deck platter marker beside the deck header rows.
///
/// DVS off draws the classic solid deck-accent platter; DVS on draws the flat matte-black
/// platter with its solid state ring, rotating accent cue and accent spindle dot. LIVE input
/// and vinyl THRU replace the rotating platter, in the same circular footprint, with a
/// static-ring sonar passthrough marker.
pub(super) fn record_marker(state: &State, deck: usize, accent: Color, size: f32) -> El {
    use super::dvs_transport::{
        PlatterRingState, PlatterVisualMode, SONAR_LIVE_RINGS, classify_platter_visual,
        resolve_platter_ring_visual,
    };
    let deck = deck.min(1);
    let p = palette(state.settings.theme);
    let live = state.deck_source_live(deck);
    let thru = state.dvs_thru_selected(deck);
    let dvs_timecode = state.dvs_platter_visible(deck);
    let ring = platter_ring(state, deck);
    let signal = DvsSignal::of(state, deck);
    let visual = classify_platter_visual(dvs_deck_inputs(state, deck));
    let ring_visual = resolve_platter_ring_visual(p, accent, ring);
    let ring_width = platter_ring_width(size);
    let stopped = ring == PlatterRingState::DimmedDeck;
    let angle = state.live_dvs_platter_angle[deck].clone();
    let mut children: Vec<El> = Vec::with_capacity(4);
    match visual {
        PlatterVisualMode::ClassicAccent => {
            let dimmed = ring != PlatterRingState::SolidDeck;
            children.push(
                canvas_with_live(
                    &state.live_dvs_platter_rev[deck],
                    move |[width, height], _scale, shape| {
                        draw_classic_platter_face(shape, width, height, angle.get(), accent, dimmed)
                    },
                )
                .key(format!("deck-{deck}-record-face"))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .inert(),
            );
        }
        PlatterVisualMode::MatteBlack => {
            let cue_color = accent.alpha(if stopped { 0.55 } else { 0.95 });
            children.push(
                canvas_with_live(
                    &state.live_dvs_platter_rev[deck],
                    move |[width, height], _scale, shape| {
                        draw_dvs_platter_face(shape, width, height, angle.get(), cue_color, accent)
                    },
                )
                .key(format!("deck-{deck}-record-face"))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .inert(),
            );
            let ring_color = ring_visual.color;
            let ring_canvas = canvas_with(move |[width, height], _scale| {
                draw_platter_ring(Shape::new(), width, height, ring_color, ring_width)
            })
            .key(format!("deck-{deck}-record-ring"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .inert();
            let ring_canvas = if ring_visual.should_pulse {
                ring_canvas.live_opacity(&state.live_pulse)
            } else {
                ring_canvas.opacity(ring_visual.opacity)
            };
            children.push(ring_canvas);
        }
        PlatterVisualMode::SonarLive | PlatterVisualMode::SonarThru => {
            let color = match visual {
                PlatterVisualMode::SonarLive => accent,
                _ => p.amber,
            };
            if rune::is_headless() {
                children.push(
                    canvas_with(move |[width, height], _scale| {
                        draw_sonar_snapshot(Shape::new(), width, height, color)
                    })
                    .key(format!("deck-{deck}-record-sonar"))
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .inert(),
                );
            } else {
                children.push(
                    canvas_with(move |[width, height], _scale| {
                        draw_sonar_disc(Shape::new(), width, height)
                    })
                    .key(format!("deck-{deck}-record-sonar-disc"))
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .inert(),
                );
                for (index, (fraction, alpha)) in SONAR_LIVE_RINGS.iter().enumerate() {
                    let fraction = *fraction;
                    let ripple_color = color.alpha(*alpha);
                    children.push(
                        canvas_with(move |[width, height], _scale| {
                            draw_sonar_ripple_ring(
                                Shape::new(),
                                width,
                                height,
                                fraction,
                                ripple_color,
                            )
                        })
                        .key(format!("deck-{deck}-record-sonar-ripple-{index}"))
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .inert()
                        .live_scale(&state.live_pulse),
                    );
                }
                children.push(
                    canvas_with(move |[width, height], _scale| {
                        draw_sonar_core(Shape::new(), width, height, color)
                    })
                    .key(format!("deck-{deck}-record-sonar-core"))
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .inert(),
                );
            }
        }
    }
    let label_text = if thru {
        "Deck platter, vinyl THRU".to_owned()
    } else if live {
        "Deck platter, LIVE input".to_owned()
    } else if dvs_timecode {
        let mode_label = if state.dvs_settings(deck).mode == DvsMode::Rel {
            "REL"
        } else {
            "ABS"
        };
        format!("{mode_label} timecode platter: {}", signal.platter_status())
    } else if state.deck_backspinning[deck] {
        "Deck platter, backspin".to_owned()
    } else if state.deck_playing[deck] {
        "Deck platter, playing".to_owned()
    } else {
        "Deck platter".to_owned()
    };
    let interactive = !state.deck_ui_live(deck);
    let mut marker = el()
        .key(format!("deck-{deck}-record-marker"))
        .role("img")
        .label(label_text)
        .size(size, size)
        .min_w(size)
        .min_h(size)
        .shrink_by(0.0)
        .opacity(1.0)
        .disabled(!interactive);
    for child in children {
        marker = marker.child(child);
    }
    if interactive {
        marker = marker
            .cursor(Cursor::Pointer)
            .on_press(move |state: &mut State| state.trigger_backspin(deck));
    }
    if dvs_timecode {
        let tip = if state.dvs_settings(deck).mode == DvsMode::Rel {
            TooltipId::DeckDvsRel
        } else {
            TooltipId::DeckDvsAbs
        };
        match signal.platter_note() {
            Some(note) => marker.tooltip_with_note(tip, note),
            None => marker.tooltip(tip),
        }
    } else if thru {
        marker.tooltip(TooltipId::DeckDvsThru)
    } else {
        marker
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GridMarker {
    pub(super) seconds: f64,
    pub(super) downbeat: bool,
    pub(super) sequence: usize,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ResolvedGrid {
    pub(super) markers: Vec<GridMarker>,
    pub(super) beat_interval: Option<f64>,
    pub(super) bar_interval: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GridCacheKey {
    deck: usize,
    duration_bits: u64,
    analysis_fingerprint: u64,
}

struct GridCacheEntry {
    key: GridCacheKey,
    grid: Arc<ResolvedGrid>,
}

thread_local! {
    static GRID_CACHE: RefCell<[Option<GridCacheEntry>; 2]> =
        const { RefCell::new([None, None]) };
}

/// Hashes only the grid fields that affect resolved markers so manual downbeat nudges and grid
/// edits invalidate the per-deck cache immediately without scanning every beat each frame.
fn grid_analysis_fingerprint(analysis: &TrackAnalysis) -> u64 {
    let mut hasher = DefaultHasher::new();
    analysis.downbeat_offset.to_bits().hash(&mut hasher);
    if let Some(grid) = analysis.beat_grid.as_ref() {
        1u8.hash(&mut hasher);
        grid.bpm.to_bits().hash(&mut hasher);
        grid.first_beat_seconds.to_bits().hash(&mut hasher);
        grid.is_constant().hash(&mut hasher);
        grid.beats.len().hash(&mut hasher);
        grid.downbeats.len().hash(&mut hasher);
        grid.bars.len().hash(&mut hasher);
        for bound in [
            grid.beats.first(),
            grid.beats.last(),
            grid.downbeats.first(),
            grid.downbeats.get(1),
            grid.downbeats.last(),
            grid.bars.first(),
            grid.bars.last(),
        ] {
            bound
                .copied()
                .map_or(u64::MAX, f64::to_bits)
                .hash(&mut hasher);
        }
    } else {
        0u8.hash(&mut hasher);
    }
    hasher.finish()
}

fn cached_grid(deck: usize, duration: f64, analysis: &TrackAnalysis) -> Arc<ResolvedGrid> {
    let deck = deck.min(1);
    let key = GridCacheKey {
        deck,
        duration_bits: duration.to_bits(),
        analysis_fingerprint: grid_analysis_fingerprint(analysis),
    };
    GRID_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let slot = &mut cache[deck];
        if let Some(entry) = slot.as_ref()
            && entry.key == key
        {
            return Arc::clone(&entry.grid);
        }
        let grid = Arc::new(resolve_grid_markers(analysis, duration));
        *slot = Some(GridCacheEntry {
            key,
            grid: Arc::clone(&grid),
        });
        grid
    })
}

#[derive(Clone, Copy)]
pub(super) struct CueOverlay {
    pub(super) fraction: f32,
    pub(super) color: Color,
    pub(super) slot: usize,
}

#[derive(Clone)]
pub(super) struct WaveOverlay {
    pub(super) duration: f64,
    pub(super) grid: Arc<ResolvedGrid>,
    pub(super) cues: Vec<CueOverlay>,
    pub(super) beat_color: Color,
    pub(super) bar_color: Color,
    pub(super) badge_text_color: Color,
}

fn periodic_times(anchor: f64, interval: f64, duration: f64, cap: usize) -> Vec<f64> {
    if !anchor.is_finite()
        || !interval.is_finite()
        || interval <= 0.0
        || !duration.is_finite()
        || duration <= 0.0
    {
        return Vec::new();
    }
    let first = (-anchor / interval).ceil();
    let last = ((duration - anchor) / interval).floor();
    if !first.is_finite() || !last.is_finite() || last < first {
        return Vec::new();
    }
    let count = (last - first + 1.0).max(0.0) as usize;
    let stride = if count > cap { count / cap + 1 } else { 1 };
    let mut times = Vec::with_capacity(count.min(cap));
    let mut index = first;
    while index <= last {
        times.push(anchor + index * interval);
        index += stride as f64;
    }
    times
}

fn average_interval(times: &[f64]) -> Option<f64> {
    let mut intervals: Vec<f64> = times
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|interval| interval.is_finite() && *interval > 0.0)
        .collect();
    if intervals.is_empty() {
        return None;
    }
    intervals.sort_by(f64::total_cmp);
    Some(intervals[intervals.len() / 2])
}

/// Resolves beat and bar/downbeat markers across `[0, duration]`.
///
/// Constant grids extrapolate both backward toward 0 s and forward to the track end, so `SET 1`
/// placed mid-track still paints the intro. Variable grids use their explicit beat times and
/// anchor their bar phase to `downbeat_offset`.
pub(super) fn resolve_grid_markers(analysis: &TrackAnalysis, duration: f64) -> ResolvedGrid {
    let mut resolved = ResolvedGrid::default();
    if !duration.is_finite() || duration <= 0.0 {
        return resolved;
    }
    let Some(grid) = analysis.beat_grid.as_ref().filter(|grid| !grid.is_empty()) else {
        return resolved;
    };
    let beats_per_bar = grid.beats_per_bar().clamp(1.0, 32.0);
    let beat_interval = grid
        .beat_interval_seconds()
        .filter(|interval| interval.is_finite() && *interval > 0.0);
    let constant_lattice = grid.is_constant() || grid.beats.is_empty();
    let fallback_anchor = if grid.first_beat_seconds.is_finite() {
        grid.first_beat_seconds
    } else if analysis.downbeat_offset.is_finite() {
        analysis.downbeat_offset
    } else {
        0.0
    };
    let bar_anchor = if analysis.downbeat_offset.is_finite() {
        analysis.downbeat_offset
    } else {
        fallback_anchor
    };

    let mut beats: Vec<f64>;
    let mut bars: Vec<f64>;
    let mut beat_interval = beat_interval;
    let mut bar_interval = None;

    if constant_lattice {
        let Some(interval) = beat_interval else {
            return resolved;
        };
        beats = periodic_times(fallback_anchor, interval, duration, MAX_GRID_MARKERS);
        let bar_span = interval * beats_per_bar;
        bars = periodic_times(bar_anchor, bar_span, duration, MAX_GRID_MARKERS / 4);
        bar_interval = Some(bar_span);
    } else {
        beats = grid
            .beats
            .iter()
            .copied()
            .filter(|time| time.is_finite() && *time >= 0.0 && *time <= duration)
            .collect();
        beats.sort_by(f64::total_cmp);
        beats.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
        if beat_interval.is_none() {
            beat_interval = average_interval(&beats);
        }
        let explicit_bars = if !grid.downbeats.is_empty() {
            &grid.downbeats
        } else {
            &grid.bars
        };
        bars = Vec::new();
        let explicit_first = explicit_bars.iter().copied().find(|time| time.is_finite());
        if let Some(first_explicit) = explicit_first {
            let shift = bar_anchor - first_explicit;
            bars = explicit_bars
                .iter()
                .copied()
                .filter(|time| time.is_finite())
                .map(|time| time + shift)
                .filter(|time| *time >= 0.0 && *time <= duration)
                .collect();
            bars.sort_by(f64::total_cmp);
            bars.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
            bar_interval = average_interval(&bars)
                .or_else(|| beat_interval.map(|interval| interval * beats_per_bar));
        } else if let Some(interval) = beat_interval {
            let bar_span = interval * beats_per_bar;
            bars = periodic_times(bar_anchor, bar_span, duration, MAX_GRID_MARKERS / 4);
            bar_interval = Some(bar_span);
        } else if !beats.is_empty() {
            let step = beats_per_bar.round().max(1.0) as usize;
            let start = beats
                .iter()
                .position(|time| *time >= bar_anchor - 1.0e-6)
                .unwrap_or(0);
            for (offset, time) in beats.iter().skip(start).enumerate() {
                if offset.is_multiple_of(step) {
                    bars.push(*time);
                }
            }
        }
    }

    let match_epsilon = beat_interval
        .map(|interval| interval.max(0.001) * 1.0e-3)
        .unwrap_or(1.0e-4);
    bars.sort_by(f64::total_cmp);
    for (sequence, time) in bars.into_iter().enumerate() {
        resolved.markers.push(GridMarker {
            seconds: time,
            downbeat: true,
            sequence,
        });
    }
    let bar_times = resolved
        .markers
        .iter()
        .map(|marker| marker.seconds)
        .collect::<Vec<_>>();
    let mut beat_sequence = 0;
    for time in beats {
        // Bar times are sorted: binary-search the first bar at/after `time - epsilon` and
        // check it and its predecessor instead of scanning every bar for each beat.
        let next = bar_times.partition_point(|bar| *bar < time - match_epsilon);
        let overlaps_bar = bar_times
            .get(next)
            .is_some_and(|bar| (*bar - time).abs() <= match_epsilon)
            || next
                .checked_sub(1)
                .and_then(|previous| bar_times.get(previous))
                .is_some_and(|bar| (*bar - time).abs() <= match_epsilon);
        if overlaps_bar {
            continue;
        }
        resolved.markers.push(GridMarker {
            seconds: time,
            downbeat: false,
            sequence: beat_sequence,
        });
        beat_sequence += 1;
    }
    resolved
        .markers
        .sort_by(|left, right| left.seconds.total_cmp(&right.seconds));
    resolved.beat_interval = beat_interval;
    resolved.bar_interval = bar_interval;
    resolved
}

/// Applies pixel-density thinning: sub-bar beats step out when they fall below
/// `BEAT_TICK_MIN_PX`, and long mixes whose bars fall below `BAR_PHRASE_MIN_PX` keep every
/// fourth bar as a phrase mark. Bar downbeats remain visible on normal-length tracks.
pub(super) fn visible_grid_markers(
    grid: &ResolvedGrid,
    duration: f64,
    width: f32,
) -> Vec<GridMarker> {
    if duration <= 0.0 || width <= 0.0 || !duration.is_finite() || !width.is_finite() {
        return Vec::new();
    }
    let beat_px = grid
        .beat_interval
        .map(|interval| (interval / duration * f64::from(width)) as f32)
        .unwrap_or(f32::INFINITY);
    let bar_px = grid
        .bar_interval
        .map(|interval| (interval / duration * f64::from(width)) as f32)
        .unwrap_or(f32::INFINITY);
    let beat_stride = if beat_px >= BEAT_TICK_MIN_PX {
        1
    } else {
        (BEAT_TICK_MIN_PX / beat_px.max(0.001)).ceil() as usize
    };
    let phrase_bars = bar_px < BAR_PHRASE_MIN_PX;
    grid.markers
        .iter()
        .copied()
        .filter(|marker| {
            if marker.downbeat {
                !phrase_bars || marker.sequence.is_multiple_of(4)
            } else {
                beat_stride <= 1 || marker.sequence.is_multiple_of(beat_stride)
            }
        })
        .collect()
}

pub(super) fn draw_slot_digit(
    mut shape: Shape,
    slot: usize,
    x: f32,
    y: f32,
    color: Color,
) -> Shape {
    let Some(glyph) = HOT_CUE_DIGITS.get(slot) else {
        return shape;
    };
    let cell = 1.35;
    for (row, line) in glyph.iter().enumerate() {
        for (column, pixel) in line.bytes().enumerate() {
            if pixel == b'1' {
                shape = shape.rect(
                    [x + column as f32 * cell, y + row as f32 * cell, cell, cell],
                    color,
                );
            }
        }
    }
    shape
}

pub(super) fn draw_wave_overlay(overlay: &WaveOverlay, width: f32, height: f32) -> Shape {
    let mut shape = Shape::new();
    if width <= 0.0 || height <= 0.0 {
        return shape;
    }
    let markers = visible_grid_markers(&overlay.grid, overlay.duration, width);
    let half_h = height * 0.5;
    let beat_tick_h = GRID_BEAT_TICK_H.min(half_h);
    let bar_tick_h = GRID_BAR_TICK_H.min(half_h);
    for marker in markers {
        let fraction = (marker.seconds / overlay.duration).clamp(0.0, 1.0) as f32;
        let x = fraction * width;
        // Subtle edge-anchored ticks: full-height columns turn dense grids into visual bars.
        let (half_w, tick_h, color) = if marker.downbeat {
            (0.8, bar_tick_h, overlay.bar_color)
        } else {
            (0.45, beat_tick_h, overlay.beat_color)
        };
        let left = (x - half_w).clamp(0.0, (width - 2.0 * half_w).max(0.0));
        shape = shape.rect([left, 0.0, 2.0 * half_w, tick_h], color);
        shape = shape.rect([left, height - tick_h, 2.0 * half_w, tick_h], color);
    }
    for cue in &overlay.cues {
        let x = cue.fraction.clamp(0.0, 1.0) * width;
        shape = shape.rect(
            [(x - 1.0).max(0.0), 0.0, 2.0, height],
            cue.color.alpha(0.88),
        );
        let badge = HOT_CUE_FLAG_SIZE;
        let badge_x = if x + 3.0 + badge <= width {
            x + 3.0
        } else {
            (x - badge - 3.0).max(0.0)
        };
        let badge_y = 2.0;
        shape = shape.rounded_rect([badge_x, badge_y, badge, badge], 2.0, cue.color);
        let digit_x = badge_x + (badge - 3.0 * 1.35) * 0.5;
        let digit_y = badge_y + (badge - 5.0 * 1.35) * 0.5;
        shape = draw_slot_digit(shape, cue.slot, digit_x, digit_y, overlay.badge_text_color);
    }
    shape
}

pub(super) fn cue_overlays(
    analysis: &TrackAnalysis,
    duration: f64,
    p: &Palette,
) -> Vec<CueOverlay> {
    if !duration.is_finite() || duration <= 0.0 {
        return Vec::new();
    }
    let mut cues = Vec::new();
    for slot in 0..HOT_CUE_SLOTS as usize {
        let Some(cue) = analysis.hot_cue_for_slot(slot as u8) else {
            continue;
        };
        if !cue.position_seconds.is_finite() {
            continue;
        }
        let color = cue
            .color
            .and_then(packed_cue_color)
            .unwrap_or(p.slot_accents[slot]);
        cues.push(CueOverlay {
            fraction: (cue.position_seconds / duration).clamp(0.0, 1.0) as f32,
            color,
            slot,
        });
    }
    cues
}

pub(super) fn wave_overlay(state: &State, deck: usize, duration: f64) -> Option<WaveOverlay> {
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let analysis = state.deck_analysis(deck)?;
    let p = palette(state.settings.theme);
    let grid = cached_grid(deck, duration, analysis);
    let cues = cue_overlays(analysis, duration, p);
    if grid.markers.is_empty() && cues.is_empty() {
        return None;
    }
    Some(WaveOverlay {
        duration,
        grid,
        cues,
        beat_color: p.ink.alpha(0.13),
        bar_color: p.ink.alpha(0.34),
        badge_text_color: p.bg,
    })
}

/// Paints AutoDJ's virtual trim/skip overlay over the visible zoomed waveform window `[t0, t1]`.
///
/// Skipped leading silence / intro (`0.0..cue_in`) and trailing silence / outro
/// (`mix_out..duration`) are dimmed; visible `IN` and `OUT` boundaries get crisp vertical marker
/// lines with a small top flag tick. Zero allocations.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_auto_cue_zoom_overlay(
    mut shape: Shape,
    width: f32,
    height: f32,
    t0: f64,
    t1: f64,
    duration: f64,
    bounds: AutoCueBounds,
    p: &Palette,
) -> Shape {
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || !duration.is_finite()
        || duration <= 0.0
        || !t0.is_finite()
        || !t1.is_finite()
        || t1 <= t0
    {
        return shape;
    }
    let span = t1 - t0;
    if !span.is_finite() || span <= 0.0 {
        return shape;
    }
    let to_x = |seconds: f64| -> f32 { (((seconds - t0) / span) as f32) * width };
    let skip_fill = p.bg.alpha(0.52);

    if let Some(cue_in) = bounds.cue_in_sec
        && cue_in.is_finite()
    {
        let start = t0.max(0.0);
        let end = t1.min(cue_in).min(duration);
        if end > start {
            let x0 = to_x(start).clamp(0.0, width);
            let x1 = to_x(end).clamp(0.0, width);
            if x1 > x0 {
                shape = shape.rect([x0, 0.0, x1 - x0, height], skip_fill);
            }
        }
    }
    if let Some(mix_out) = bounds.mix_out_sec
        && mix_out.is_finite()
    {
        let start = t0.max(mix_out).max(0.0);
        let end = t1.min(duration);
        if end > start {
            let x0 = to_x(start).clamp(0.0, width);
            let x1 = to_x(end).clamp(0.0, width);
            if x1 > x0 {
                shape = shape.rect([x0, 0.0, x1 - x0, height], skip_fill);
            }
        }
    }
    if let Some(cue_in) = bounds.cue_in_sec
        && cue_in.is_finite()
        && cue_in > 0.0
        && cue_in <= duration
        && (t0..=t1).contains(&cue_in)
    {
        shape = draw_auto_cue_zoom_marker(shape, width, height, to_x(cue_in), p.green.alpha(0.9));
    }
    if let Some(mix_out) = bounds.mix_out_sec
        && mix_out.is_finite()
        && mix_out > 0.0
        && mix_out < duration
        && (t0..=t1).contains(&mix_out)
    {
        shape = draw_auto_cue_zoom_marker(shape, width, height, to_x(mix_out), p.amber.alpha(0.9));
    }
    shape
}

/// One crisp trim marker line with a small top flag tick pointing into the visible window.
fn draw_auto_cue_zoom_marker(
    mut shape: Shape,
    width: f32,
    height: f32,
    x: f32,
    color: Color,
) -> Shape {
    if !x.is_finite() || x < 0.0 || x > width {
        return shape;
    }
    let line_w = 2.0_f32.min(width);
    if line_w <= 0.0 {
        return shape;
    }
    let line_left = (x - line_w * 0.5).clamp(0.0, (width - line_w).max(0.0));
    shape = shape.rect([line_left, 0.0, line_w, height], color);
    let flag_w = 7.0_f32.min(width);
    let flag_h = 6.0_f32.min(height * 0.5);
    if flag_w > 0.0 && flag_h > 0.0 {
        let x = x.clamp(0.0, width);
        if x + flag_w <= width {
            shape = shape.fill([[x, 0.0], [x + flag_w, 0.0], [x, flag_h]], color);
        } else if x - flag_w >= 0.0 {
            shape = shape.fill([[x, 0.0], [x - flag_w, 0.0], [x, flag_h]], color);
        }
    }
    shape
}

/// Paints AutoDJ's virtual trim/skip shading and crisp `IN` / `OUT` markers over the full track
/// overview. Zero allocations.
pub(super) fn draw_auto_cue_overview_overlay(
    width: f32,
    height: f32,
    duration: f64,
    bounds: AutoCueBounds,
    p: &Palette,
) -> Shape {
    let mut shape = Shape::new();
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || !duration.is_finite()
        || duration <= 0.0
    {
        return shape;
    }
    let skip_fill = p.bg.alpha(0.55);
    if let Some(cue_in) = bounds.cue_in_sec
        && cue_in.is_finite()
        && cue_in > 0.0
    {
        let fraction = (cue_in / duration).clamp(0.0, 1.0) as f32;
        let x = fraction * width;
        if x > 0.0 {
            shape = shape.rect([0.0, 0.0, x, height], skip_fill);
        }
    }
    if let Some(mix_out) = bounds.mix_out_sec
        && mix_out.is_finite()
        && mix_out < duration
    {
        let fraction = (mix_out / duration).clamp(0.0, 1.0) as f32;
        let x = fraction * width;
        if x < width {
            shape = shape.rect([x, 0.0, width - x, height], skip_fill);
        }
    }
    for (marker, color) in [
        (bounds.cue_in_sec, p.green.alpha(0.9)),
        (bounds.mix_out_sec, p.amber.alpha(0.9)),
    ] {
        if let Some(seconds) = marker
            && seconds.is_finite()
            && seconds > 0.0
            && seconds < duration
        {
            let fraction = (seconds / duration).clamp(0.0, 1.0) as f32;
            let x = fraction * width;
            let line_w = 2.0_f32.min(width);
            let line_left = (x - line_w * 0.5).clamp(0.0, (width - line_w).max(0.0));
            shape = shape.rect([line_left, 0.0, line_w, height], color);
        }
    }
    shape
}

/// Positions one compact `IN` / `OUT` micro-tag at a fractional overview edge. With
/// `place_right` the marker sits at the tag's left edge; otherwise at its right edge.
fn auto_cue_tag_row(
    key: String,
    caption: &'static str,
    fraction: f32,
    place_right: bool,
    color: Color,
    p: &Palette,
) -> El {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let pill = el()
        .h(13.0)
        .px(3.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.bg.alpha(0.84))
        .border(1.0, color.alpha(0.85))
        .center()
        .child(label(caption, 8.0, 850.0, color));
    let mut tags = row()
        .key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .w_full()
        .h_full()
        .items_start()
        .pt(2.0);
    if place_right {
        if fraction > 0.0 {
            tags = tags.child(el().w_frac(fraction).h(0.0).shrink_by(0.0));
        }
        tags.child(pill)
    } else {
        let tail = 1.0 - fraction;
        tags = tags.justify_end().child(pill);
        if tail > 0.0 {
            tags = tags.child(el().w_frac(tail).h(0.0).shrink_by(0.0));
        }
        tags
    }
}

/// Overview overlay layer for AutoDJ trim/skip bounds: dimmed skipped regions, crisp `IN` /
/// `OUT` marker lines and compact `IN` / `OUT` micro-tag pills beside each visible marker.
/// Returns `None` when AUTO is off or no trim bound is active for the deck.
pub(super) fn auto_cue_overview_layer(
    state: &State,
    p: &Palette,
    deck: usize,
    duration: f64,
) -> Option<El> {
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let bounds = state.cached_autodj_visual().cue_bounds[deck.min(1)]?;
    let overlay_palette = palette(state.settings.theme);
    let canvas = canvas_with(move |[width, height], _scale| {
        draw_auto_cue_overview_overlay(width, height, duration, bounds, overlay_palette)
    })
    .key(format!("deck-{deck}-auto-cue-overview"))
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
    .inert();
    let mut layer = el()
        .key(format!("deck-{deck}-auto-cue-overview-layer"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .inert()
        .child(canvas);
    let in_color = p.green.alpha(0.9);
    let out_color = p.amber.alpha(0.9);
    if let Some(cue_in) = bounds.cue_in_sec
        && cue_in.is_finite()
    {
        let fraction = (cue_in / duration).clamp(0.0, 1.0) as f32;
        layer = layer.child(auto_cue_tag_row(
            format!("deck-{deck}-auto-cue-in-tag"),
            "IN",
            fraction,
            fraction <= 0.82,
            in_color,
            p,
        ));
    }
    if let Some(mix_out) = bounds.mix_out_sec
        && mix_out.is_finite()
    {
        let fraction = (mix_out / duration).clamp(0.0, 1.0) as f32;
        layer = layer.child(auto_cue_tag_row(
            format!("deck-{deck}-auto-cue-out-tag"),
            "OUT",
            fraction,
            fraction < 0.18,
            out_color,
            p,
        ));
    }
    Some(layer)
}

pub(super) fn transport_buttons(state: &State, deck: usize, accent: Color) -> El {
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let p = palette(state.settings.theme);
    let live = state.deck_ui_live(deck);
    // Narrow windows keep every transport/loop control on a fixed 24 pt row with the compact
    // square rewind button; wide windows use the labeled REW button and the full-size row.
    let compact = state.window_size()[0] < 1480.0;
    let button_px = if compact { 4.0 } else { 7.0 };
    let control_gap = if compact { 1.0 } else { 2.0 };
    let row_gap = if compact { 3.0 } else { 5.0 };
    let transport_cap = match state.settings.layout {
        LayoutMode::DualDeck => TRANSPORT_CLUSTER_MAX_W,
        LayoutMode::SingleDeck => {
            (state.window_size()[0] * 0.42).clamp(TRANSPORT_CLUSTER_MAX_W, 700.0)
        }
    };
    // File-only controls stay live in FILE mode and are only dimmed/disabled while the deck is
    // sourcing LIVE. Always write disabled(live) and opacity explicitly so a node that was
    // disabled in LIVE mode is re-enabled when the deck returns to FILE.
    let playing = state.deck_playing[deck] && !live;
    let play_state = dvs_presentation(state, deck).play;
    let play_visual = super::dvs_transport::resolve_play_visual(p, accent, play_state);
    let looping = !live && state.params.get_bool(ParamId::DECK_LOOPS[deck]);
    let ab = !live && state.params.get_bool(ParamId::DECK_LOOP_ABS[deck]);
    let file_only = |button: El| {
        button
            .disabled(live)
            .opacity(if live { LIVE_DISABLED_OPACITY } else { 1.0 })
    };

    let play_caption = if playing { "PAUSE" } else { "PLAY" };
    let play_glyph = if playing { &PAUSE } else { &PLAY };
    let mut play = el()
        .key(format!("deck-{deck}-play"))
        .role("button")
        .label(play_caption)
        .focusable(!play_visual.disabled)
        .radius(HARDWARE_RADIUS)
        .fill(play_visual.fill)
        .border(1.0, play_visual.border)
        .hover_fill(play_visual.hover_fill)
        .hover_border(play_visual.hover_border)
        .px(button_px)
        .min_h(CONTROL_H_SMALL)
        .center()
        .disabled(play_visual.disabled)
        .cursor(if play_visual.disabled {
            Cursor::Default
        } else {
            Cursor::Pointer
        })
        .child(
            row()
                .items_center()
                .gap(4.0)
                .shrink_by(0.0)
                .child(
                    icon(play_glyph, ICON_SM)
                        .color(play_visual.ink)
                        .shrink_by(0.0),
                )
                .child(label(
                    play_caption,
                    super::theme::TYPE_BUTTON,
                    750.0,
                    play_visual.ink,
                )),
        )
        .on_press(move |state: &mut State| {
            if !state.deck_ui_live(deck) {
                state.toggle_play(deck);
            }
        });
    if play_visual.should_pulse {
        play = play.live_opacity(&state.live_pulse);
    } else {
        play = play.opacity(play_visual.opacity);
    }
    if !live {
        play = play.learn_press(state, MidiAction::DeckPlayPause(deck));
    }
    play = play.tooltip(TooltipId::DeckPlay);

    let mut cue = file_only(
        labeled_icon_button(
            p,
            format!("deck-{deck}-cue-jump"),
            "CUE",
            &CUE,
            false,
            p.amber,
        )
        .px(button_px)
        .on_press(move |state: &mut State| {
            if !state.deck_ui_live(deck) {
                if state.shift_held {
                    state.set_cue(deck);
                } else {
                    state.jump_to_cue(deck);
                }
            }
        }),
    );
    if !live {
        cue = cue.learn_press(state, MidiAction::DeckCue(deck));
    }
    cue = cue.tooltip(TooltipId::DeckCue);

    let rewind = if compact {
        file_only(
            el().key(format!("deck-{deck}-backspin"))
                .role("button")
                .label("Return to track start")
                .focusable(true)
                .size(REWIND_COMPACT_W, CONTROL_H_SMALL)
                .px(0.0)
                .py(0.0)
                .shrink_by(0.0)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.line)
                .hover_fill(p.control_hover)
                .hover_border(p.control_hover_line)
                .cursor(Cursor::Pointer)
                .on_press(move |state: &mut State| {
                    if !state.deck_ui_live(deck) {
                        state.seek_fraction(deck, 0.0);
                    }
                })
                .child(icon(&REWIND, ICON_SM).color(p.muted)),
        )
    } else {
        file_only(
            labeled_icon_button(
                p,
                format!("deck-{deck}-backspin"),
                "REW",
                &REWIND,
                false,
                accent,
            )
            .px(button_px)
            .label("Return to track start")
            .grow(1.0)
            .min_w(0.0)
            .on_press(move |state: &mut State| {
                if !state.deck_ui_live(deck) {
                    state.seek_fraction(deck, 0.0);
                }
            }),
        )
    };
    let rewind = rewind.dynamic_tooltip(
        "Return to start",
        Some("Jump back to the start of the track.".to_owned()),
    );
    let previous = file_only(
        labeled_icon_button(
            p,
            format!("deck-{deck}-previous"),
            if single { "PREVIOUS" } else { "PREV" },
            &PREVIOUS_TRACK,
            false,
            accent,
        )
        .px(button_px)
        .label("Play previous crate track")
        .on_press(move |state: &mut State| {
            if !state.deck_ui_live(deck) {
                state.step_crate_playback(deck, -1);
            }
        }),
    );

    let previous = previous.dynamic_tooltip("Previous crate track", None);

    let next = file_only(
        labeled_icon_button_trailing(
            p,
            format!("deck-{deck}-next"),
            if single { "NEXT TRACK" } else { "NEXT" },
            &NEXT_TRACK,
            false,
            accent,
        )
        .px(button_px)
        .label("Play next crate track")
        .on_press(move |state: &mut State| {
            if !state.deck_ui_live(deck) {
                state.step_crate_playback(deck, 1);
            }
        }),
    );

    let next = next.dynamic_tooltip("Next crate track", None);

    // The primary transport group is capped at ~60% of the deck row width on wide windows and
    // shrinks cleanly on narrow ones; PLAY takes a slightly larger share while CUE / PREV / NEXT
    // stay proportional. A flexible spacer absorbs the remaining space before the fixed Auto-Loop
    // cluster so it never stretches the transport buttons or disturbs the right-hand spine.
    let playback = row()
        .w(transport_cap)
        .max_w(transport_cap)
        .shrink()
        .min_w(0.0)
        .gap(control_gap)
        .items_center()
        .child(rewind)
        .child(play.grow(1.35).min_w(0.0))
        .child(cue.grow(1.0).min_w(0.0))
        .child(previous.grow(1.0).min_w(0.0))
        .child(next.grow(1.0).min_w(0.0));

    let count = match state.loop_beats[deck] {
        1 => "1",
        2 => "2",
        4 => "4",
        8 => "8",
        16 => "16",
        _ => "32",
    };
    let active_loop = looping || ab;
    let loop_colors = deck_button_colors(p, accent, active_loop, live);
    let mut loop_button = el()
        .key(format!("deck-{deck}-loop"))
        .role("button")
        .label(format!("Auto-loop {count} beats"))
        .tooltip_with_note(TooltipId::DeckAutoLoop, "Shift: toggle latch.")
        .focusable(true)
        .size(LOOP_CENTER_W, CONTROL_H_SMALL)
        .px(0.0)
        .py(0.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(loop_colors.fill)
        .border(1.0, loop_colors.border)
        .hover_fill(loop_colors.hover_fill)
        .hover_border(loop_colors.hover_border)
        .disabled(live)
        .center()
        .child(
            row()
                .items_center()
                .gap(3.0)
                .child(icon(&LOOP, ICON_SM).color(loop_colors.ink).shrink_by(0.0))
                .child(label(count, TYPE_BUTTON_SMALL, 750.0, loop_colors.ink)),
        );
    if !live {
        loop_button = loop_button
            .cursor(Cursor::Pointer)
            .on_press(move |state: &mut State| {
                if state.shift_held {
                    state.toggle_deck_loop(deck);
                } else {
                    state.beat_loop(deck, 0);
                }
            })
            .learn_press(state, ParamId::DECK_LOOPS[deck]);
    }
    // Fixed-width Auto-Loop cluster: `26 + 2 + 44 + 2 + 26 = 100`, matching the Beat Jump
    // cluster's width so both rows share one crisp right-hand spine.
    let loop_controls = row()
        .key(format!("deck-{deck}-loop-cluster"))
        .w(DECK_RIGHT_CLUSTER_W)
        .shrink_by(0.0)
        .gap(DECK_CLUSTER_GAP)
        .items_center()
        .child(file_only(
            dense_chip(
                p,
                format!("deck-{deck}-loop-half"),
                "1/2",
                false,
                accent,
                move |state| {
                    if state.shift_held {
                        state.set_loop_a(deck);
                    } else {
                        state.beat_loop(deck, -1);
                    }
                },
            )
            .size(LOOP_STEP_W, CONTROL_H_SMALL)
            .px(0.0)
            .py(0.0)
            .shrink_by(0.0)
            .center()
            .tooltip(TooltipId::DeckLoopHalve),
        ))
        .child(loop_button)
        .child(file_only(
            dense_chip(
                p,
                format!("deck-{deck}-loop-double"),
                "2x",
                false,
                accent,
                move |state| {
                    if state.shift_held {
                        state.set_loop_b(deck);
                    } else {
                        state.beat_loop(deck, 1);
                    }
                },
            )
            .size(LOOP_STEP_W, CONTROL_H_SMALL)
            .px(0.0)
            .py(0.0)
            .shrink_by(0.0)
            .center()
            .tooltip(TooltipId::DeckLoopDouble),
        ));
    row()
        .w_full()
        .h(CONTROL_H_SMALL)
        .gap(row_gap)
        .items_center()
        .child(playback)
        .child(el().grow(1.0).min_w(0.0))
        .child(loop_controls)
}

pub(super) fn packed_cue_color(value: u32) -> Option<Color> {
    rune::color::hex(&format!("#{:06x}", value & 0x00FF_FFFF))
}

/// Four hot-cue pads plus compact downbeat and ±10 ms beat-grid controls. Every handler calls a
/// `State` action; no cache mutation or file I/O happens in the view.
pub(super) fn hot_cue_grid_strip(
    state: &State,
    deck: usize,
    accent: Color,
    max_width: Option<f32>,
) -> El {
    let p = palette(state.settings.theme);
    let live = state.deck_ui_live(deck);
    // Hot cues are file actions. They are disabled in LIVE/THRU mode or when the FILE deck has no
    // editable, file-backed track loaded; in ordinary FILE playback they stay interactive.
    let enabled = !live && state.deck_controls_available(deck);

    let deck_tag = if deck == 0 { "A" } else { "B" };
    let mut strip = row()
        .key(format!("deck-{deck}-cue-grid"))
        .h(HOT_CUE_STRIP_H)
        .min_h(HOT_CUE_STRIP_H)
        .gap(3.0)
        .items_center();
    strip = if let Some(width) = max_width {
        strip.w(width).shrink_by(0.0)
    } else {
        strip.w_full()
    };

    for slot in 0..HOT_CUE_SLOTS as usize {
        let cue = state.deck_hot_cue(deck, slot);
        let populated = cue.is_some();
        let cue_color = cue
            .and_then(|cue| cue.color)
            .and_then(packed_cue_color)
            .unwrap_or(p.slot_accents[slot]);
        let caption = match cue {
            Some(cue) => cue
                .label
                .as_deref()
                .filter(|label| !label.trim().is_empty())
                .map_or_else(
                    || crate::format_time(cue.position_seconds),
                    ToOwned::to_owned,
                ),
            None => "+".to_owned(),
        };
        let accessible = match cue {
            Some(cue) => format!(
                "Deck {deck_tag} hot cue {}: {} at {}",
                slot + 1,
                cue.label.as_deref().unwrap_or("cue"),
                crate::format_time(cue.position_seconds)
            ),
            None => format!("Deck {deck_tag} hot cue {}: empty", slot + 1),
        };
        let mut pad = el()
            .key(format!("deck-{deck}-hot-cue-{slot}"))
            .role("button")
            .label(accessible)
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .h(HOT_CUE_STRIP_H)
            .px(4.0)
            .radius(HARDWARE_RADIUS)
            .fill(if populated {
                cue_color.alpha(0.18)
            } else {
                p.well
            })
            .border(
                1.0,
                if populated {
                    cue_color.alpha(0.85)
                } else {
                    cue_color.alpha(0.45)
                },
            )
            .child(
                row()
                    .w_full()
                    .h(HOT_CUE_STRIP_H - 2.0)
                    .items_center()
                    .gap(4.0)
                    .child(
                        el().w(17.0)
                            .h(16.0)
                            .shrink_by(0.0)
                            .radius(2.0)
                            .fill(if populated { cue_color } else { p.panel_hi })
                            .center()
                            .child(label(
                                &format!("{}", slot + 1),
                                TYPE_META,
                                800.0,
                                if populated { p.bg } else { cue_color },
                            )),
                    )
                    .child(
                        label(
                            &caption,
                            TYPE_META,
                            700.0,
                            if populated { p.ink } else { p.dim },
                        )
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                    ),
            );
        pad = pad
            .disabled(!enabled)
            .opacity(if enabled { 1.0 } else { 0.48 })
            .cursor(Cursor::Pointer)
            .hover_fill(if populated {
                cue_color.alpha(0.28)
            } else {
                p.control_hover
            })
            .hover_border(cue_color)
            .on_press(move |state: &mut State| {
                if !state.deck_controls_available(deck) {
                    return;
                }
                if state.shift_held {
                    state.clear_hot_cue(deck, slot);
                } else {
                    state.press_hot_cue(deck, slot);
                }
            });
        if !state.learn.active() {
            pad = pad.on_secondary_press(
                move |state: &mut State, _: rune::PointerPress, _: &mut rune::Tx| {
                    if state.deck_controls_available(deck) {
                        state.clear_hot_cue(deck, slot);
                    }
                },
            );
        } else if enabled {
            pad = pad.learn_press(state, MidiAction::HotCue { deck, slot });
        }
        pad = pad.tooltip_with_note(
            TooltipId::DeckHotCue,
            match cue {
                Some(cue) => format!(
                    "{} · Shift or right-click: clear",
                    cue.label.as_deref().unwrap_or("cue")
                ),
                None => "Empty: click to save a cue here.".to_owned(),
            },
        );
        strip = strip.child(pad);
    }

    let jump_enabled = enabled && state.deck_can_beat_jump(deck);
    let jump_size = state.beat_jump_size[deck];
    let jump_size_text = jump_size.to_string();
    let jump_opacity = if jump_enabled { 1.0 } else { 0.48 };
    // Fixed-width Beat Jump cluster: `30 + 2 + 36 + 2 + 30 = 100`, matching the Auto-Loop
    // cluster's width and right edge on the transport row above.
    let jump_cluster = row()
        .key(format!("deck-{deck}-jump-cluster"))
        .w(DECK_RIGHT_CLUSTER_W)
        .shrink_by(0.0)
        .gap(DECK_CLUSTER_GAP)
        .items_center()
        .child(
            tiny_button(
                p,
                format!("deck-{deck}-jump-back"),
                "◀",
                false,
                accent,
                move |state| {
                    let beats = state.beat_jump_size[deck];
                    state.beat_jump(deck, -beats);
                },
            )
            .tooltip(TooltipId::DeckBeatJumpBack)
            .size(JUMP_STEP_W, HOT_CUE_STRIP_H)
            .shrink_by(0.0)
            .px(0.0)
            .py(0.0)
            .center()
            .disabled(!jump_enabled)
            .opacity(jump_opacity),
        )
        .child(
            el().key(format!("deck-{deck}-jump-size"))
                .role("button")
                .label(format!("Beat jump size {jump_size} beats"))
                .focusable(true)
                .size(JUMP_SIZE_W, HOT_CUE_STRIP_H)
                .shrink_by(0.0)
                .px(0.0)
                .py(0.0)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.line)
                .hover_fill(p.control_hover)
                .hover_border(accent)
                .cursor(Cursor::Pointer)
                .disabled(!jump_enabled)
                .opacity(jump_opacity)
                .tooltip_with_note(
                    TooltipId::DeckBeatJumpSize,
                    "Click: 4→8→16 · Right-click: back",
                )
                .child(label(
                    &jump_size_text,
                    TYPE_BUTTON_SMALL,
                    750.0,
                    if jump_enabled { p.muted } else { p.dim },
                ))
                .on_press(move |state: &mut State| state.cycle_beat_jump_size(deck, true))
                .on_secondary_press(
                    move |state: &mut State, _: rune::PointerPress, _: &mut rune::Tx| {
                        state.cycle_beat_jump_size(deck, false);
                    },
                ),
        )
        .child(
            tiny_button(
                p,
                format!("deck-{deck}-jump-fwd"),
                "▶",
                false,
                accent,
                move |state| {
                    let beats = state.beat_jump_size[deck];
                    state.beat_jump(deck, beats);
                },
            )
            .tooltip(TooltipId::DeckBeatJumpForward)
            .size(JUMP_STEP_W, HOT_CUE_STRIP_H)
            .shrink_by(0.0)
            .px(0.0)
            .py(0.0)
            .center()
            .disabled(!jump_enabled)
            .opacity(jump_opacity),
        );
    strip = strip.child(jump_cluster);
    super::probe(
        strip,
        if deck == 0 {
            "cue-grid-a"
        } else {
            "cue-grid-b"
        },
    )
}

/// Horizontal segmented LED meter: reuses the shared three-zone green/amber/red LED helper
/// (dim unlit backing, 1 px seams, live peak cap) with stacked compact L/R labels.
fn live_meter_bar(state: &State, deck: usize, channel: usize) -> El {
    let p = palette(state.settings.theme);
    row()
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            label(if channel == 0 { "L" } else { "R" }, 8.0, 700.0, p.dim)
                .w(7.0)
                .shrink_by(0.0),
        )
        .child(
            segmented_horizontal_flex(
                p,
                &state.live_input_segments[deck][channel],
                LIVE_METER_BAR_H,
            )
            .key(format!(
                "deck-{deck}-input-meter-{}",
                if channel == 0 { "l" } else { "r" }
            )),
        )
}

/// Compact latched CLIP pill docked at the right end of the live meter dock.
fn live_clip_pill(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let clip = state.live_input_clip[deck];
    el().key(format!("deck-{deck}-input-clip"))
        .h(14.0)
        .px(4.0)
        .shrink_by(0.0)
        .radius(1.5)
        .fill(if clip { p.red } else { p.well })
        .border(1.0, if clip { p.red } else { p.line })
        .center()
        .dynamic_tooltip(
            "Live input clip",
            Some("Stays lit after a clip. Click the OK/DROPS badge to reset.".to_owned()),
        )
        .child(label(
            "CLIP",
            8.0,
            800.0,
            if clip { p.panel } else { p.dim },
        ))
}

/// Clickable live-input health badge: green OK, red DROPS. Activating it resets the raw underrun
/// and overrun counters and the latched clip flag. Shows a muted STANDBY pill while the LIVE
/// input power switch is OFF.
fn live_health_badge(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let underruns = state.deck_input_underruns[deck];
    let overruns = state.deck_input_overruns[deck];
    if !state.deck_live_is_on(deck) {
        return el()
            .key(format!("deck-{deck}-input-health"))
            .role("status")
            .label("Live input standby")
            .h(CONTROL_H_SMALL)
            .px(6.0)
            .shrink_by(0.0)
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, p.line)
            .center()
            .child(label("STANDBY", TYPE_META, 800.0, p.dim));
    }
    if state.deck_input_status[deck].device().is_none() {
        return el().key(format!("deck-{deck}-input-health")).inert();
    }
    let healthy = underruns == 0 && overruns == 0;
    let color = if healthy { p.green } else { p.red };
    let caption = if healthy { "OK" } else { "DROPS" };
    el().key(format!("deck-{deck}-input-health"))
        .role("button")
        .label(format!(
            "Live input health {caption}: {underruns} underruns, {overruns} overruns. Activate to reset."
        ))
        .dynamic_tooltip(
            "Live input health",
            Some(format!(
                "{underruns} underruns, {overruns} overruns. Click to reset counters and clip latch."
            )),
        )
        .focusable(true)
        .h(CONTROL_H_SMALL)
        .px(6.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(if healthy { p.well } else { p.red.alpha(0.16) })
        .border(1.0, color.alpha(if healthy { 0.6 } else { 0.95 }))
        .hover_fill(if healthy {
            p.control_hover
        } else {
            p.red.alpha(0.24)
        })
        .hover_border(color)
        .cursor(Cursor::Pointer)
        .center()
        .on_press(move |state: &mut State| state.reset_live_input_stats(deck))
        .child(label(caption, TYPE_META, 800.0, color))
}

/// Appends the scrolling LIVE input waveform bars into a prepared canvas shape: thin mirrored
/// bars centred vertically, oldest at the left and newest at the right so fresh peaks enter on
/// the right and scroll left.
fn draw_live_waveform_into(
    mut shape: Shape,
    samples: &[f32; INPUT_WAVEFORM_BINS],
    width: f32,
    height: f32,
    color: Color,
) -> Shape {
    if width <= 0.0 || height <= 0.0 {
        return shape;
    }
    let pitch = width / INPUT_WAVEFORM_BINS as f32;
    let bar_width = (pitch * 0.58).clamp(0.75, 3.0);
    let center = height * 0.5;
    let max_half = (height * 0.5 - 2.5).max(1.0);
    for (index, sample) in samples.iter().enumerate() {
        let peak = live_wave_peak(*sample);
        if peak <= 0.0005 {
            continue;
        }
        let half = live_wave_bar_half(peak, max_half);
        let x = index as f32 * pitch + (pitch - bar_width) * 0.5;
        shape = shape.rect([x, center - half, bar_width, half * 2.0], color);
    }
    shape
}

/// Sanitizes one live waveform bin to a finite 0..=1 peak; invalid samples draw nothing.
fn live_wave_peak(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.abs().clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Mirrored half-height for one waveform bar: a gentle curve keeps quiet signals readable while
/// loud peaks still nearly fill the well.
fn live_wave_bar_half(peak: f32, max_half: f32) -> f32 {
    let max_half = max_half.max(0.0);
    (peak.clamp(0.0, 1.0).sqrt() * max_half).clamp(0.6, max_half.max(0.6))
}

/// Main LIVE visual slot: a full-width waveform well (same size as the FILE progress well) with
/// the stereo L/R meters and CLIP pill docked along its bottom edge.
fn live_canvas(state: &State, deck: usize, accent: Color) -> El {
    let live_on = state.deck_live_is_on(deck);
    let muted = state.deck_live_is_muted(deck);
    let wave_color = if !live_on {
        accent.alpha(0.18)
    } else if muted {
        accent.alpha(0.35)
    } else {
        accent.alpha(0.92)
    };
    // Paint-time reads come from the shared sample ring gated by the per-deck live revision, so
    // incoming LIVE waveform updates repaint the canvas without rebuilding the view tree.
    let samples_arc = Arc::clone(&state.live_input_waveform_shared[deck]);
    canvas_with_live(
        &state.live_input_wave_rev[deck],
        move |[width, height], _scale, shape| {
            let samples = samples_arc
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            draw_live_waveform_into(shape, &samples, width, height, wave_color)
        },
    )
    .key(format!("deck-{deck}-live-wave-canvas"))
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.))
    .inert()
}

pub(super) fn live_wave_canvas(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    el().key(format!("deck-{deck}-live-wave"))
        .w_full()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1., p.line)
        .clip_y()
        .child(live_canvas(state, deck, accent))
}

pub(super) fn live_meters(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    row()
        .key(format!("deck-{deck}-live-meter-dock"))
        .w_full()
        .px(6.)
        .items_center()
        .gap(6.0)
        .child(
            col()
                .key(format!("deck-{deck}-input-meter"))
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .items_center()
                .child(live_meter_bar(state, deck, 0))
                .child(live_meter_bar(state, deck, 1)),
        )
        .child(live_clip_pill(state, deck))
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1., p.line)
}

/// Reclaimed LIVE transport row: IN label + capped device selector, stream readout, health badge,
/// ON / OFF power switch and MUTE, all on one CONTROL_H_SMALL row.
pub(super) fn live_control_bar(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    let live_on = state.deck_live_is_on(deck);
    let muted = state.deck_live_is_muted(deck);
    let power = tiny_button(
        p,
        format!("deck-{deck}-live-power"),
        if live_on { "ON" } else { "OFF" },
        live_on,
        p.green,
        move |state| state.toggle_live_enabled(deck),
    )
    .role("switch")
    .checked(live_on)
    .h(CONTROL_H_SMALL)
    .shrink_by(0.0)
    .center()
    .label(if live_on {
        "Live input ON; activate to turn OFF (standby)"
    } else {
        "Live input OFF (standby); activate to turn ON"
    })
    .dynamic_tooltip(
        if live_on {
            "Turn live input OFF (standby)"
        } else {
            "Turn live input ON"
        },
        None,
    );
    let mute = tiny_button(
        p,
        format!("deck-{deck}-live-mute"),
        "MUTE",
        live_on && muted,
        p.amber,
        move |state| {
            if state.deck_live_is_on(deck) {
                state.toggle_live_mute(deck);
            }
        },
    )
    .h(CONTROL_H_SMALL)
    .shrink_by(0.0)
    .center()
    .label(if !live_on {
        "Live input OFF (standby); turn ON to enable MUTE"
    } else if muted {
        "Live input muted; activate to unmute"
    } else {
        "Mute live input"
    })
    .dynamic_tooltip(
        "Mute live input",
        Some(
            if !live_on {
                "Available when the live input is ON."
            } else {
                "Silence this deck's live input without stopping it."
            }
            .to_owned(),
        ),
    )
    .disabled(!live_on)
    .opacity(if live_on { 1.0 } else { LIVE_DISABLED_OPACITY });
    let device = dropdown_trigger(state, p, DropdownId::DeckInput(deck), accent, 280.0)
        .h(CONTROL_H_SMALL)
        .min_h(CONTROL_H_SMALL)
        .w_frac(
            if state.compact() && state.settings.layout == LayoutMode::DualDeck {
                0.45
            } else {
                0.5
            },
        )
        .max_w(280.)
        .min_w(0.0)
        .shrink_by(1.0);
    let info_text = text(state.live_input_info[deck].get().to_string())
        .key(format!("deck-{deck}-input-info"))
        .font(
            TextStyle::new(TYPE_META - 1.0, 600.0)
                .mono()
                .features("'tnum' 1"),
        )
        .color(p.ink)
        .min_w(0.0)
        .shrink_by(0.0)
        .live_text(&state.live_input_info[deck]);
    // Keep the stream readout, health badge, ON/OFF switch and MUTE at full content width; the IN
    // selector (capped at 50% via w_frac) gives up width first so metadata never turns into an ellipsis.
    let right = row()
        .grow(1.0)
        .min_w(0.0)
        .shrink_by(0.0)
        .items_center()
        .justify_end()
        .gap(5.0)
        .child(info_text)
        .child(live_health_badge(state, deck))
        .child(power)
        .child(mute);
    row()
        .key(format!("deck-{deck}-live-controls"))
        .w_full()
        .h(DECK_TRANSPORT_ROW_H)
        .min_h(DECK_TRANSPORT_ROW_H)
        .items_center()
        .gap(4.0)
        .child(label("IN", TYPE_META, 800.0, p.dim).shrink_by(0.0))
        .child(device)
        .child(right)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiveKnobKind {
    Gain,
    Hpf,
    Width,
    Buf,
}

const LIVE_KNOB_TEXT_SIZE: f32 = 8.0;
/// Compact RIAA switch in the LIVE knob column.
const LIVE_RIAA_W: f32 = 40.0;
const LIVE_RIAA_H: f32 = 16.0;

fn live_gain_fraction(db: f32) -> f32 {
    let db = if db.is_finite() { db } else { 0.0 };
    ((db - LIVE_GAIN_MIN_DB) / (LIVE_GAIN_MAX_DB - LIVE_GAIN_MIN_DB)).clamp(0.0, 1.0)
}

fn live_gain_from_fraction(fraction: f32) -> f32 {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.5
    };
    (LIVE_GAIN_MIN_DB + fraction * (LIVE_GAIN_MAX_DB - LIVE_GAIN_MIN_DB))
        .clamp(LIVE_GAIN_MIN_DB, LIVE_GAIN_MAX_DB)
}

fn live_hpf_fraction(hz: f32) -> f32 {
    if !hz.is_finite() || hz <= 0.0 {
        0.0
    } else {
        let span = MAX_LIVE_HPF_HZ - MIN_LIVE_HPF_HZ;
        let fraction = (hz.clamp(MIN_LIVE_HPF_HZ, MAX_LIVE_HPF_HZ) - MIN_LIVE_HPF_HZ) / span;
        LIVE_HPF_OFF_FRACTION + fraction * (1.0 - LIVE_HPF_OFF_FRACTION)
    }
}

fn live_hpf_from_fraction(fraction: f32) -> f32 {
    if !fraction.is_finite() || fraction < LIVE_HPF_OFF_FRACTION {
        return 0.0;
    }
    let fraction =
        ((fraction - LIVE_HPF_OFF_FRACTION) / (1.0 - LIVE_HPF_OFF_FRACTION)).clamp(0.0, 1.0);
    MIN_LIVE_HPF_HZ + fraction * (MAX_LIVE_HPF_HZ - MIN_LIVE_HPF_HZ)
}

fn live_width_fraction(pct: f32) -> f32 {
    if pct.is_finite() {
        (pct / 100.0).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn live_width_from_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0) * 100.0
    } else {
        100.0
    }
}

fn live_buf_fraction(ms: f32) -> f32 {
    if ms.is_finite() {
        ((ms - MIN_LIVE_BUFFER_MS) / (MAX_LIVE_BUFFER_MS - MIN_LIVE_BUFFER_MS)).clamp(0.0, 1.0)
    } else {
        (crate::audio::input::DEFAULT_LIVE_BUFFER_MS - MIN_LIVE_BUFFER_MS)
            / (MAX_LIVE_BUFFER_MS - MIN_LIVE_BUFFER_MS)
    }
}

fn live_buf_from_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        MIN_LIVE_BUFFER_MS + fraction.clamp(0.0, 1.0) * (MAX_LIVE_BUFFER_MS - MIN_LIVE_BUFFER_MS)
    } else {
        crate::audio::input::DEFAULT_LIVE_BUFFER_MS
    }
}

fn live_gain_text(db: f32) -> String {
    let db = if db.is_finite() { db } else { 0.0 };
    let db = if db.abs() < 0.05 { 0.0 } else { db };
    format!("{db:+.1} dB")
}

fn live_knob_fraction(state: &State, deck: usize, kind: LiveKnobKind) -> f32 {
    match kind {
        LiveKnobKind::Gain => live_gain_fraction(state.param(ParamId::DECK_GAINS[deck])),
        LiveKnobKind::Hpf => live_hpf_fraction(state.live_hpf_hz[deck]),
        LiveKnobKind::Width => live_width_fraction(state.live_width_pct[deck]),
        LiveKnobKind::Buf => live_buf_fraction(state.live_buf_ms[deck]),
    }
}

fn set_live_knob(state: &mut State, deck: usize, kind: LiveKnobKind, fraction: f32) {
    match kind {
        LiveKnobKind::Gain => {
            state.set_param(ParamId::DECK_GAINS[deck], live_gain_from_fraction(fraction));
        }
        LiveKnobKind::Hpf => state.set_live_hpf_hz(deck, live_hpf_from_fraction(fraction)),
        LiveKnobKind::Width => state.set_live_width_pct(deck, live_width_from_fraction(fraction)),
        LiveKnobKind::Buf => state.set_live_buf_ms(deck, live_buf_from_fraction(fraction)),
    }
}

/// Self-contained runtime live knob: local dial icons, drag saved in drag.data with dy/150 like
/// the ParamId-bound controls, and double-click reset to the locked default.
#[allow(clippy::too_many_arguments)]
fn live_knob(
    state: &State,
    deck: usize,
    key: String,
    caption: &'static str,
    kind: LiveKnobKind,
    fraction: f32,
    display: String,
    accent: Color,
    dial: f32,
    label_width: f32,
) -> El {
    let p = palette(state.settings.theme);
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let sweep = std::f32::consts::FRAC_PI_4 * 3.0;
    let angle = (fraction * 2.0 - 1.0) * sweep;
    let dial_el = el()
        .size(dial, dial)
        .shrink_by(0.0)
        .child(
            icon(&LIVE_KNOB_SCALE, dial)
                .color(p.muted.alpha(0.6))
                .absolute(0.0, 0.0),
        )
        .child(
            icon(&LIVE_KNOB_FACE, dial)
                .color(p.panel_hi)
                .absolute(0.0, 0.0),
        )
        .child(
            icon(&LIVE_KNOB_POINTER, dial)
                .color(accent)
                .absolute(0.0, 0.0)
                .origin(0.5, 0.5)
                .rotate(angle),
        );
    let knob = col()
        .key(key)
        .role("slider")
        .label(format!(
            "Deck {} live {caption}",
            if deck == 0 { "A" } else { "B" }
        ))
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .cursor(Cursor::Pointer)
        .child(dial_el)
        .child(
            label(caption, LIVE_KNOB_TEXT_SIZE, 700.0, p.muted)
                .truncate()
                .max_w(label_width),
        )
        .child(
            text(display)
                .font(
                    TextStyle::new(LIVE_KNOB_TEXT_SIZE, 600.0)
                        .mono()
                        .features("'tnum' 1"),
                )
                .color(p.ink)
                .truncate()
                .max_w(label_width),
        )
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = fraction;
            }
            let next = (drag.data - drag.dy / LIVE_KNOB_TRAVEL).clamp(0.0, 1.0);
            set_live_knob(state, deck, kind, next);
        })
        .wheel_position(
            move |state| live_knob_fraction(state, deck, kind),
            move |state, next| {
                // OFF is a stretch of travel that always reads back as 0, so a small step up
                // from it would never get out. Go straight to the lowest cutoff instead.
                let leaving_off =
                    matches!(kind, LiveKnobKind::Hpf) && state.live_hpf_hz[deck] <= 0.0;
                let next = if leaving_off {
                    next.max(LIVE_HPF_OFF_FRACTION)
                } else {
                    next
                };
                set_live_knob(state, deck, kind, next);
            },
        )
        .on_double_press(move |state: &mut State| match kind {
            LiveKnobKind::Gain => state.set_param(ParamId::DECK_GAINS[deck], 0.0),
            LiveKnobKind::Hpf => state.set_live_hpf_hz(deck, 0.0),
            LiveKnobKind::Width => state.set_live_width_pct(deck, 100.0),
            LiveKnobKind::Buf => state.set_live_buf_ms(deck, 25.0),
        });
    match kind {
        LiveKnobKind::Gain => knob.tooltip(TooltipId::MixerChannelGain),
        LiveKnobKind::Hpf => knob.dynamic_tooltip(
            "Live low cut",
            Some("Remove the deepest sounds from the live input.".to_owned()),
        ),
        LiveKnobKind::Width => knob.dynamic_tooltip(
            "Live stereo width",
            Some("Make the live input narrower or wider.".to_owned()),
        ),
        LiveKnobKind::Buf => knob.dynamic_tooltip(
            "Live buffer",
            Some("Use less for less delay, or more to stop crackles.".to_owned()),
        ),
    }
}

/// 2x2 live knob block: GAIN / HPF on the top row, WIDTH / BUF on the bottom row, separated by
/// a single subtle 1 pt horizontal rule. Dials size to the available cell so captions never
/// overflow.
fn live_dials(state: &State, deck: usize, accent: Color, dial: f32, label_width: f32) -> [El; 4] {
    let p = palette(state.settings.theme);
    let gain = state.param(ParamId::DECK_GAINS[deck]);
    let hpf = state.live_hpf_hz[deck];
    let width_pct = state.live_width_pct[deck];
    let buf = state.live_buf_ms[deck];
    [
        live_knob(
            state,
            deck,
            format!("deck-{deck}-live-gain"),
            "GAIN",
            LiveKnobKind::Gain,
            live_gain_fraction(gain),
            live_gain_text(gain),
            accent,
            dial,
            label_width,
        ),
        live_knob(
            state,
            deck,
            format!("deck-{deck}-live-hpf"),
            "HPF",
            LiveKnobKind::Hpf,
            live_hpf_fraction(hpf),
            crate::live_hpf_text(hpf),
            p.amber,
            dial,
            label_width,
        ),
        live_knob(
            state,
            deck,
            format!("deck-{deck}-live-width"),
            "WIDTH",
            LiveKnobKind::Width,
            live_width_fraction(width_pct),
            format!(
                "{:.0}%",
                if width_pct.abs() < 0.05 {
                    0.0
                } else {
                    width_pct
                }
            ),
            p.violet,
            dial,
            label_width,
        ),
        live_knob(
            state,
            deck,
            format!("deck-{deck}-live-buf"),
            "BUF",
            LiveKnobKind::Buf,
            live_buf_fraction(buf),
            format!("{:.0} ms", buf),
            p.blue,
            dial,
            label_width,
        ),
    ]
}

/// Small switch in the gap between HPF and WIDTH for a turntable wired straight into a line input.
fn live_riaa_toggle(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let on = state.live_riaa[deck];
    let tag = if deck == 0 { "A" } else { "B" };
    tiny_button(
        p,
        format!("deck-{deck}-live-riaa"),
        "RIAA",
        on,
        p.amber,
        move |state: &mut State| {
            let next = !state.live_riaa[deck];
            state.set_live_riaa(deck, next);
        },
    )
    .role("switch")
    .label(format!("Deck {tag} phono correction (RIAA)"))
    .checked(on)
    .focusable(true)
    .tooltip(TooltipId::DeckLiveRiaa)
    .size(LIVE_RIAA_W, LIVE_RIAA_H)
    .px(0.0)
    .py(0.0)
    .shrink_by(0.0)
    .center()
}

pub(super) fn live_knob_column(state: &State, deck: usize, accent: Color, width: f32) -> El {
    let [gain, hpf, width_knob, buf] = live_dials(state, deck, accent, 28., width);
    let gap = || el().w_full().grow(1.0).min_h(0.0);
    // Three equal flex gaps take the place of `justify_between`, so the four knobs stay exactly
    // where they were while the middle gap holds the RIAA switch.
    col()
        .w(width)
        .h_full()
        .shrink_by(0.)
        .items_center()
        .child(gain.grow(0.).w_full())
        .child(gap())
        .child(hpf.grow(0.).w_full())
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .justify_center()
                .child(live_riaa_toggle(state, deck)),
        )
        .child(width_knob.grow(0.).w_full())
        .child(gap())
        .child(buf.grow(0.).w_full())
}

/// One quick Live Input Preset pad matching the FILE hot-cue pad anatomy: the square slot
/// number badge is vertically centered on the left, with the preset title and compact
/// `BUF · HPF · WIDTH · RIAA` readout stacked to its right. Inactive pads stay dark neutral
/// with a hollow slot-colored number outline; the active pad carries a subtle tinted fill, a
/// full-perimeter slot-colored border and a solid filled number badge.
fn live_preset_pad(state: &State, deck: usize, slot: usize) -> El {
    let p = palette(state.settings.theme);
    let preset = state.live_presets[deck][slot];
    let color = p.slot_accents[slot];
    let compact_pad =
        state.settings.layout == LayoutMode::DualDeck && state.window_size()[0] < 1560.;
    let pad_label = match preset.label {
        "STREAM / CABLE" if compact_pad => "STREAM/CABLE",
        name => name,
    };
    let active = state.live_preset_active[deck] == Some(slot);
    let save_armed = state.live_preset_save_armed[deck];
    let subline =
        crate::live_preset_values_text(preset.buf_ms, preset.hpf_hz, preset.width_pct, preset.riaa);
    let badge_fill = if active { color } else { p.panel_hi };
    let badge_ink = if active { p.well } else { color };
    let deck_tag = if deck == 0 { "A" } else { "B" };
    let accessible = format!(
        "Deck {deck_tag} live input preset {}: {} ({subline}).{}",
        slot + 1,
        preset.label,
        if save_armed {
            " Save armed: click to overwrite with current settings."
        } else {
            ""
        }
    );
    el().key(format!("deck-{deck}-live-preset-{slot}"))
        .role("button")
        .label(accessible)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(HOT_CUE_STRIP_H)
        .px(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { color.alpha(0.18) } else { p.well })
        .border(1.0, if active { color } else { p.line })
        .hover_fill(if active {
            color.alpha(0.28)
        } else {
            p.control_hover
        })
        .hover_border(if active { color } else { color.alpha(0.75) })
        .cursor(Cursor::Pointer)
        .dynamic_tooltip(
            format!("Live preset {}: {}", slot + 1, preset.label),
            Some(if save_armed {
                "Overwrite it with the current BUF/HPF/WIDTH/RIAA.".to_owned()
            } else {
                format!("Recall it ({subline}).")
            }),
        )
        .on_press(move |state: &mut State| state.press_live_preset(deck, slot))
        .child(
            row()
                .w_full()
                .h(HOT_CUE_STRIP_H)
                .items_center()
                .gap(4.0)
                .child(
                    el().w(17.0)
                        .h(16.0)
                        .shrink_by(0.0)
                        .radius(2.0)
                        .fill(badge_fill)
                        .border(1.0, color)
                        .center()
                        .child(label(&format!("{}", slot + 1), TYPE_META, 800.0, badge_ink)),
                )
                .child(
                    label(
                        pad_label,
                        if compact_pad { 8. } else { TYPE_META },
                        700.,
                        if active { p.ink } else { p.muted },
                    )
                    .truncate()
                    .grow(1.)
                    .min_w(0.),
                ),
        )
}

/// Four quick Live Input Preset pads occupying the waveform container's width.
fn live_preset_strip(state: &State, deck: usize) -> El {
    let mut strip = row()
        .key(format!("deck-{deck}-live-presets"))
        .h(HOT_CUE_STRIP_H)
        .min_h(HOT_CUE_STRIP_H)
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .items_center();
    for slot in 0..4 {
        strip = strip.child(live_preset_pad(state, deck, slot));
    }
    strip
}

/// SAVE + RESET replace the FILE beat-jump buttons. SAVE uses the native active
/// amber button state while overwrite arming is armed; RESET returns the live knobs to flat
/// defaults and clears the active preset selection, dimming only when everything is flat and
/// no preset is selected.
fn live_preset_actions(state: &State, deck: usize, width: f32) -> El {
    let p = palette(state.settings.theme);
    let save_armed = state.live_preset_save_armed[deck];
    let can_reset = state.live_reset_available(deck);
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let action = |key: String,
                  caption: &'static str,
                  glyph: &'static Icon,
                  active: bool,
                  accent: Color| {
        row()
            .key(key)
            .role("button")
            .focusable(true)
            .cursor(Cursor::Pointer)
            .fill(if active { accent } else { p.panel_hi })
            .border(1., p.line)
            .radius(HARDWARE_RADIUS)
            .hover_border(accent)
            .gap(5.)
            .child(icon(glyph, super::theme::ICON_LG).color(if active { p.bg } else { p.muted }))
            .children(single.then(|| {
                label(
                    caption,
                    TYPE_META,
                    700.,
                    if active { p.bg } else { p.muted },
                )
            }))
    };
    let save=action(format!("deck-{deck}-live-preset-save"),"SAVE",&super::icons::PRESET,save_armed,p.amber)
    .on_press(move|state:&mut State|state.toggle_live_preset_save(deck))
    .grow(1.0)
    .min_w(0.0)
    .h(HOT_CUE_STRIP_H)
    .px(1.0)
    .py(0.0)
    .center()
    .label("Save current live settings to a preset")
    .dynamic_tooltip(
        "Save live preset",
        Some(
            if save_armed {
                "Click a pad to overwrite it with the current BUF/HPF/WIDTH/RIAA. Click SAVE again to cancel."
            } else {
                "The next pad click stores the current BUF/HPF/WIDTH/RIAA in that slot."
            }
            .to_owned(),
        ),
    );
    let reset = action(
        format!("deck-{deck}-live-preset-reset"),
        "RESET",
        &super::icons::RESET,
        false,
        p.blue,
    )
    .on_press(move |state: &mut State| {
        if state.live_reset_available(deck) {
            state.reset_live_knobs(deck)
        }
    })
    .grow(1.0)
    .min_w(0.0)
    .h(HOT_CUE_STRIP_H)
    .px(1.0)
    .py(0.0)
    .center()
    .label("Reset live knobs to flat defaults and clear preset selection")
    .dynamic_tooltip(
        "Reset live knobs",
        Some(
            if can_reset {
                "GAIN +0.0 dB, HPF OFF, RIAA off, WIDTH 100%, BUF 25 ms, and no active preset."
            } else {
                "Available when a knob is changed or a preset is selected."
            }
            .to_owned(),
        ),
    )
    .disabled(!can_reset)
    .opacity(if can_reset { 1.0 } else { 0.42 });
    row()
        .key(format!("deck-{deck}-live-preset-actions"))
        .w(width)
        .h(HOT_CUE_STRIP_H)
        .min_h(HOT_CUE_STRIP_H)
        .shrink_by(0.0)
        .gap(3.)
        .items_center()
        .child(save)
        .child(reset)
}

/// LIVE bottom row: the four preset pads match the waveform container width, while SAVE/RESET
/// occupy the FILE beat-jump slots.
pub(super) fn live_bottom_row(state: &State, deck: usize, actions_width: f32) -> El {
    row()
        .key(format!("deck-{deck}-live-bottom"))
        .w_full()
        .h(HOT_CUE_STRIP_H)
        .min_h(HOT_CUE_STRIP_H)
        .gap(3.)
        .items_center()
        .child(live_preset_strip(state, deck))
        .child(live_preset_actions(state, deck, actions_width))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::{BeatGrid, HotCue};

    fn constant_analysis(bpm: f64, anchor: f64, downbeat: f64) -> TrackAnalysis {
        let mut analysis = TrackAnalysis::default();
        analysis.set_bpm(bpm, 0.9);
        analysis.beat_grid = BeatGrid::constant(bpm, anchor);
        analysis.downbeat_offset = downbeat;
        analysis
    }

    #[test]
    fn constant_grid_extrapolates_backward_to_track_start() {
        let analysis = constant_analysis(120.0, 5.0, 5.0);
        let resolved = resolve_grid_markers(&analysis, 10.0);
        assert!(!resolved.markers.is_empty());
        let first = resolved.markers[0].seconds;
        assert!((0.0..0.5).contains(&first), "intro beat at {first}s");
        let downbeats = resolved
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert!(downbeats.iter().any(|time| *time < 2.0));
        assert!(downbeats.iter().any(|time| *time > 5.0));
        assert!(resolved.markers.iter().any(|marker| !marker.downbeat));
    }

    #[test]
    fn set_downbeat_and_nudge_shift_resolved_markers() {
        let mut analysis = constant_analysis(120.0, 1.0, 1.0);
        let before = resolve_grid_markers(&analysis, 12.0);
        let before_bars = before
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert!(analysis.set_downbeat(2.0));
        let shifted = resolve_grid_markers(&analysis, 12.0);
        let shifted_bars = shifted
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert_ne!(before_bars, shifted_bars, "SET 1 must move bar markers");
        assert_eq!(analysis.nudge_beat_grid(0.010), Some(0.010));
        let nudged = resolve_grid_markers(&analysis, 12.0);
        let nudged_bars = nudged
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert!(
            (nudged_bars[0] - shifted_bars[0] - 0.010).abs() < 1.0e-6,
            "nudge shifts bars by 10 ms"
        );
    }

    #[test]
    fn variable_grid_uses_explicit_beats_and_anchors_bars_to_downbeat_offset() {
        let mut analysis = TrackAnalysis {
            beat_grid: Some(BeatGrid::variable(
                120.0,
                0.25,
                vec![0.25, 0.75, 1.25, 1.75, 2.25, 2.75],
                vec![0.25, 2.25],
                vec![0.25],
            )),
            downbeat_offset: 0.25,
            ..Default::default()
        };
        let resolved = resolve_grid_markers(&analysis, 4.0);
        let bars = resolved
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert_eq!(bars, vec![0.25, 2.25]);
        let beats = resolved
            .markers
            .iter()
            .filter(|marker| !marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert_eq!(beats, vec![0.75, 1.25, 1.75, 2.75]);

        assert!(analysis.set_downbeat(1.25));
        let moved = resolve_grid_markers(&analysis, 4.0);
        let moved_bars = moved
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert_eq!(moved_bars, vec![1.25, 3.25], "SET 1 re-anchors bars");
        let moved_beats = moved
            .markers
            .iter()
            .filter(|marker| !marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert_eq!(
            moved_beats,
            vec![0.25, 0.75, 1.75, 2.25, 2.75],
            "variable explicit beat timing stays intact"
        );
    }

    #[test]
    fn grid_marker_thinning_scales_with_track_length_and_width() {
        let analysis = constant_analysis(140.0, 0.2, 0.2);
        let short = resolve_grid_markers(&analysis, 30.0);
        let short_visible = visible_grid_markers(&short, 30.0, 600.0);
        assert_eq!(
            short_visible.len(),
            short.markers.len(),
            "short tracks show every beat and bar"
        );
        assert!(
            short_visible.iter().filter(|m| m.downbeat).count() >= 6,
            "short tracks keep readable bars"
        );

        let long = resolve_grid_markers(&analysis, 900.0);
        let long_bars = long.markers.iter().filter(|m| m.downbeat).count();
        let long_beats = long.markers.iter().filter(|m| !m.downbeat).count();
        let visible = visible_grid_markers(&long, 900.0, 600.0);
        let visible_bars = visible.iter().filter(|m| m.downbeat).count();
        let visible_beats = visible.iter().filter(|m| !m.downbeat).count();
        assert!(long_bars > 100, "long fixture resolves enough bars");
        assert!(long_beats > 100, "long fixture resolves enough beats");
        assert!(visible_bars > 0, "phrase bars stay visible");
        assert!(
            visible_bars <= long_bars / 3 + 2,
            "bars thin to every fourth phrase mark: {} of {long_bars}",
            visible_bars
        );
        assert!(
            visible_beats < long_beats / 4,
            "sub-bar beats are thinned on long tracks: {} of {long_beats}",
            visible_beats
        );
        assert!(
            visible.len() < 250,
            "thinned overlay stays legible: {}",
            visible.len()
        );

        let dense_analysis = constant_analysis(140.0, 0.0, 0.0);
        // 45 s at 600 px: beats are too dense, so keep every other one; bars stay readable.
        let medium = resolve_grid_markers(&dense_analysis, 45.0);
        let medium_visible = visible_grid_markers(&medium, 45.0, 600.0);
        let medium_beats = medium.markers.iter().filter(|m| !m.downbeat).count();
        let medium_visible_beats = medium_visible.iter().filter(|m| !m.downbeat).count();
        assert_eq!(
            medium_visible_beats,
            medium_beats.div_ceil(2),
            "dense beats are thinned by half at medium zoom"
        );
        assert_eq!(
            medium_visible.iter().filter(|m| m.downbeat).count(),
            medium.markers.iter().filter(|m| m.downbeat).count(),
            "readable bars are not phrased yet"
        );

        // 120 s at 400 px: bars become dense too and keep every fourth phrase mark.
        let dense = resolve_grid_markers(&dense_analysis, 120.0);
        let dense_visible = visible_grid_markers(&dense, 120.0, 400.0);
        let dense_bars = dense.markers.iter().filter(|m| m.downbeat).count();
        let dense_visible_bars = dense_visible.iter().filter(|m| m.downbeat).count();
        assert!(
            dense_visible_bars <= dense_bars.div_ceil(4),
            "dense bars thin to every fourth phrase mark: {dense_visible_bars} of {dense_bars}"
        );
        assert!(
            dense_visible.iter().filter(|m| !m.downbeat).count() > 0,
            "dense tracks still show some beats"
        );
    }

    #[test]
    fn hot_cue_overlays_map_positions_and_resolve_colors() {
        let analysis = TrackAnalysis {
            hot_cues: vec![
                HotCue {
                    index: 0,
                    position_seconds: 2.5,
                    label: None,
                    color: Some(0x22E55E),
                },
                HotCue {
                    index: 3,
                    position_seconds: 7.5,
                    label: None,
                    color: None,
                },
            ],
            ..Default::default()
        };
        let p = palette(crate::preset::Theme::default());
        let cues = cue_overlays(&analysis, 10.0, p);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].slot, 0);
        assert!((cues[0].fraction - 0.25).abs() < 1.0e-6);
        assert_eq!(cues[0].color, packed_cue_color(0x22E55E).unwrap());
        assert_eq!(cues[1].slot, 3);
        assert!((cues[1].fraction - 0.75).abs() < 1.0e-6);
        assert_eq!(cues[1].color, p.slot_accents[3]);
    }

    #[test]
    fn live_knob_ranges_map_between_fractions_and_values() {
        assert!((live_gain_from_fraction(0.0) - (-12.0)).abs() < 1.0e-6);
        assert!((live_gain_from_fraction(0.5) - 0.0).abs() < 1.0e-6);
        assert!((live_gain_from_fraction(1.0) - 12.0).abs() < 1.0e-6);
        assert!((live_gain_fraction(-12.0) - 0.0).abs() < 1.0e-6);
        assert!((live_gain_fraction(0.0) - 0.5).abs() < 1.0e-6);
        assert!((live_gain_fraction(12.0) - 1.0).abs() < 1.0e-6);
        assert_eq!(live_gain_text(0.0), "+0.0 dB");
        assert_eq!(live_gain_text(-0.04), "+0.0 dB");
        assert_eq!(live_gain_text(-6.26), "-6.3 dB");
        assert_eq!(live_gain_text(f32::NAN), "+0.0 dB");

        // HPF: OFF at the bottom of the sweep, then 20..=150 Hz.
        assert_eq!(live_hpf_from_fraction(0.0), 0.0);
        assert_eq!(live_hpf_from_fraction(0.04), 0.0);
        assert!((live_hpf_from_fraction(0.05) - 20.0).abs() < 1.0e-6);
        assert_eq!(live_hpf_from_fraction(0.049), 0.0);
        assert!((live_hpf_fraction(0.0) - 0.0).abs() < 1.0e-6);
        for hz in [20.0, 35.0, 100.0, 150.0] {
            let round_trip = live_hpf_from_fraction(live_hpf_fraction(hz));
            assert!(
                (round_trip - hz).abs() < 0.01,
                "HPF round trip for {hz}: {round_trip}"
            );
        }
        assert!((live_hpf_from_fraction(1.0) - 150.0).abs() < 1.0e-6);

        assert!((live_width_from_fraction(0.0) - 0.0).abs() < 1.0e-6);
        assert!((live_width_from_fraction(1.0) - 100.0).abs() < 1.0e-6);
        assert!((live_width_fraction(100.0) - 1.0).abs() < 1.0e-6);
        assert!((live_width_fraction(0.0) - 0.0).abs() < 1.0e-6);
        assert!((live_buf_from_fraction(0.0) - MIN_LIVE_BUFFER_MS).abs() < 1.0e-6);
        assert!((live_buf_from_fraction(1.0) - MAX_LIVE_BUFFER_MS).abs() < 1.0e-6);
        assert!(
            (live_buf_fraction(25.0)
                - (25.0 - MIN_LIVE_BUFFER_MS) / (MAX_LIVE_BUFFER_MS - MIN_LIVE_BUFFER_MS))
                .abs()
                < 1.0e-6
        );
        assert!((live_buf_from_fraction(live_buf_fraction(25.0)) - 25.0).abs() < 0.01);
        assert_eq!(live_buf_from_fraction(f32::NAN), 25.0);
    }

    #[test]
    fn live_waveform_bins_are_sanitized_and_mirrored() {
        assert_eq!(INPUT_WAVEFORM_BINS, 192);
        assert_eq!(live_wave_peak(0.5), 0.5);
        assert_eq!(live_wave_peak(-0.25), 0.25);
        assert_eq!(live_wave_peak(2.0), 1.0);
        assert_eq!(live_wave_peak(f32::NAN), 0.0);
        let max_half = 20.0;
        assert_eq!(live_wave_bar_half(0.0, max_half), 0.6);
        assert_eq!(live_wave_bar_half(1.0, max_half), max_half);
        let quarter = live_wave_bar_half(0.25, max_half);
        assert!(quarter > 0.6 && quarter < max_half);
    }
}
