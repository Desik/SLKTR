//! Reusable rack controls. These are intentionally local to SLKTR rather than generic
//! toolkit widgets: the fader and knob gestures are part of the instrument's feel.
//!
//! Every control is matte hardware: sharp housings, a single silkscreen hairline and a
//! backlit LED only when the control is active.

use super::icons::{
    CHEVRON_DOWN, CHEVRON_LEFT, CHEVRON_RIGHT, MODIFIED_MARKER, POWER_OFF, POWER_ON,
};
pub(super) use super::icons::{MINUS as MINUS_ICON, PLUS as PLUS_ICON};
use super::learn::LearnControl;
use super::theme::{
    CONTROL_H, CONTROL_H_SMALL, DROPDOWN_MAX_ROWS, DROPDOWN_PAD, DROPDOWN_ROW_H, HARDWARE_RADIUS,
    ICON_LG, ICON_MD, ICON_SM, ICON_XS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_KNOB,
    TYPE_VALUE,
};
use super::tooltip::TooltipExt;
use crate::SegmentMeter;
use crate::State;
use crate::audio::Band;
use crate::autodj::CrossfadeDirection;
use crate::midi::mapping::MidiAction;
use crate::params::{
    GAIN_UNITY_FADER, ParamId, ParamStore, format_gain_db, gain_db_from_fader, gain_db_to_fader,
};
use crate::preset::{ModuleKind, Theme};
use crate::{DropdownAction, DropdownId, PhonesMenuChoice, SOUND_PRESET_LABELS, SoundPresetChoice};
use rune::{
    Color, Cursor, Drag, El, Icon, Live, LiveText, Phase, ScrollSpec, TextStyle, WheelEvent, col,
    el, icon, row, text,
};
use slktr_core::audio::dvs::DvsMode;
use slktr_core::tooltips::{TooltipId, tooltip_for};

static KNOB_SCALE: Icon = Icon {
    name: "slktr-knob-scale",
    view: 32.0,
    body: r#"<path d="M5.7 26.3 A14.6 14.6 0 1 1 26.3 26.3 M16 0.9V3.1" fill="none" stroke="currentColor" stroke-width="1.55" stroke-linecap="round"/>"#,
};
static KNOB_FACE: Icon = Icon {
    name: "slktr-knob-face",
    view: 32.0,
    body: r#"<circle cx="16" cy="16" r="11.4" fill="currentColor"/>"#,
};
static KNOB_POINTER: Icon = Icon {
    name: "slktr-knob-pointer",
    view: 32.0,
    body: r#"<path d="M16 7.5V15" fill="none" stroke="currentColor" stroke-width="3.3" stroke-linecap="round"/>"#,
};

/// Which selector chevron a step button or field trigger draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChevronDirection {
    Left,
    Right,
    Down,
}

impl ChevronDirection {
    fn icon(self) -> &'static Icon {
        match self {
            Self::Left => &CHEVRON_LEFT,
            Self::Right => &CHEVRON_RIGHT,
            Self::Down => &CHEVRON_DOWN,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Left => "Previous preset",
            Self::Right => "Next preset",
            Self::Down => "Open preset menu",
        }
    }
}

fn chevron(direction: ChevronDirection, size: f32, color: Color) -> El {
    icon(direction.icon(), size).color(color)
}

/// Shared down-pointing selector chevron for compact toolbar triggers.
pub(super) fn down_chevron(size: f32, color: Color) -> El {
    chevron(ChevronDirection::Down, size, color)
}

const PRESET_CONTROL_H: f32 = 23.0;

/// A compact hardware preset stepper, sized to the same height as the centre select well
/// so the three controls read as one continuous selector group.
pub(crate) fn preset_step_button<F>(
    p: &Palette,
    key: impl Into<String>,
    direction: ChevronDirection,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(direction.label())
        .dynamic_tooltip(direction.label(), None)
        .focusable(true)
        .w(21.0)
        .h(PRESET_CONTROL_H)
        .min_h(PRESET_CONTROL_H)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(accent)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(chevron(direction, ICON_SM, p.muted))
}

fn button_label(p: &Palette, caption: &'static str, active: bool, size: f32) -> El {
    super::theme::label(caption, size, 750.0, if active { p.bg } else { p.muted })
}

fn button_face(
    p: &Palette,
    key: impl Into<String>,
    label: &str,
    active: bool,
    accent: Color,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
}

fn labeled_icon_button_impl(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: &'static Icon,
    active: bool,
    accent: Color,
    trailing: bool,
) -> El {
    let symbol = icon(glyph, ICON_SM)
        .color(if active { p.bg } else { p.muted })
        .shrink_by(0.0);
    let label = button_label(p, caption, active, TYPE_BUTTON);
    let content = if trailing {
        [label, symbol]
    } else {
        [symbol, label]
    };
    button_face(p, key, caption, active, accent)
        .px(7.0)
        .min_h(CONTROL_H_SMALL)
        .center()
        .child(row().items_center().gap(4.0).children(content))
}

/// A dense transport or utility control with a symbol alongside its visible label.
pub(super) fn labeled_icon_button(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: &'static Icon,
    active: bool,
    accent: Color,
) -> El {
    labeled_icon_button_impl(p, key, caption, glyph, active, accent, false)
}

/// Same as [`labeled_icon_button`], but places the icon after the caption (e.g. `NEXT ▶|`).
pub(super) fn labeled_icon_button_trailing(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: &'static Icon,
    active: bool,
    accent: Color,
) -> El {
    labeled_icon_button_impl(p, key, caption, glyph, active, accent, true)
}

/// Square enable switch used beside rack and master insert titles.
pub(super) fn power_button(
    p: &Palette,
    key: impl Into<String>,
    title: &str,
    id: ParamId,
    enabled: bool,
    accent: Color,
) -> El {
    param_tooltip(button_face(p, key, title, enabled, accent), id)
        .role("switch")
        .checked(enabled)
        .size(18.0, 18.0)
        .min_w(18.0)
        .center()
        .on_press(move |state: &mut State| state.toggle_param(id))
        .child(
            icon(if enabled { &POWER_ON } else { &POWER_OFF }, ICON_MD).color(if enabled {
                p.bg
            } else {
                p.muted
            }),
        )
}

/// A tighter button for deck rows and dense module headers.
pub(crate) fn dense_chip<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(7.0)
        .py(4.0)
        .center()
        .min_h(CONTROL_H_SMALL)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(button_label(p, caption, active, TYPE_BUTTON))
}

pub(crate) fn tiny_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(6.0)
        .py(3.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(button_label(p, caption, active, TYPE_BUTTON_SMALL))
}

/// Color treatment for the shared three-state deck toggle/action buttons: available (accent
/// outline and ink on a dark face), active (solid accent face with dark ink), and disabled
/// (muted grey outline and ink on a dark face).
pub(super) struct DeckButtonColors {
    pub(super) fill: Color,
    pub(super) border: Color,
    pub(super) ink: Color,
    pub(super) hover_fill: Color,
    pub(super) hover_border: Color,
}

pub(super) fn deck_button_colors(
    p: &Palette,
    accent: Color,
    active: bool,
    disabled: bool,
) -> DeckButtonColors {
    if disabled {
        DeckButtonColors {
            fill: p.panel_hi,
            border: p.line,
            ink: p.dim,
            hover_fill: p.panel_hi,
            hover_border: p.line,
        }
    } else if active {
        DeckButtonColors {
            fill: accent,
            border: accent,
            ink: p.bg,
            hover_fill: accent,
            hover_border: accent,
        }
    } else {
        DeckButtonColors {
            fill: p.panel_hi,
            border: accent,
            ink: accent,
            hover_fill: p.control_hover,
            hover_border: accent,
        }
    }
}

/// Compact deck toggle/action button with the unified three-state treatment.
pub(super) fn deck_state_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    disabled: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    let colors = deck_button_colors(p, accent, active, disabled);
    let mut button = el()
        .key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(6.0)
        .py(3.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(colors.fill)
        .border(1.0, colors.border)
        .hover_fill(colors.hover_fill)
        .hover_border(colors.hover_border)
        .disabled(disabled)
        .on_press(move |state: &mut State| on_press(state))
        .child(super::theme::label(
            caption,
            TYPE_BUTTON_SMALL,
            750.0,
            colors.ink,
        ));
    if !disabled {
        button = button.cursor(Cursor::Pointer);
    }
    button
}

pub(crate) fn tiny_button_tx<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State, &mut rune::Tx) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(6.0)
        .py(3.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| on_press(state, tx))
        .child(button_label(p, caption, active, TYPE_BUTTON_SMALL))
}

pub(crate) fn momentary_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    font_size: f32,
    on_change: F,
) -> El
where
    F: Fn(&mut State, bool) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(8.0)
        .py(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_drag(
            move |state: &mut State, drag: &mut Drag, _| match drag.phase {
                Phase::Down => on_change(state, true),
                Phase::Up => on_change(state, false),
                Phase::Move => {}
            },
        )
        .child(button_label(p, caption, active, font_size))
}

/// A square momentary button whose face is a vector icon rather than a text glyph. Used by the
/// NUDGE pair, where the old `-`/`+` characters read like terminal text on a hardware face.
pub(crate) fn icon_momentary_button<F>(
    p: &Palette,
    key: impl Into<String>,
    label: &'static str,
    glyph: &'static Icon,
    active: bool,
    accent: Color,
    on_change: F,
) -> El
where
    F: Fn(&mut State, bool) + 'static,
{
    button_face(p, key, label, active, accent)
        .size(CONTROL_H_SMALL, CONTROL_H_SMALL)
        .shrink_by(0.0)
        .center()
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .on_drag(
            move |state: &mut State, drag: &mut Drag, _| match drag.phase {
                Phase::Down => on_change(state, true),
                Phase::Up => on_change(state, false),
                Phase::Move => {}
            },
        )
        .child(icon(glyph, ICON_MD).color(if active { p.bg } else { p.muted }))
}

/// A tooltip that names the current choice and explains it with `id`'s localized text.
fn named_tooltip(element: El, state: &State, title: String, id: TooltipId) -> El {
    let detail = tooltip_for(id, state.settings.locale).detail;
    element.dynamic_tooltip(title, Some(detail.to_owned()))
}

/// The tooltip for a control bound to `id`. Every knob, band fader and power switch goes
/// through here, so callers of those helpers must not attach a second tooltip.
fn param_tooltip(element: El, id: ParamId) -> El {
    use TooltipId as Tip;
    // Bands run from sub (0) to high (3).
    const BANDS: [TooltipId; 4] = [
        TooltipId::MixerIsoLow,
        TooltipId::MixerIsoMidLow,
        TooltipId::MixerIsoMid,
        TooltipId::MixerIsoHigh,
    ];
    let band = ParamId::BAND_GAINS
        .iter()
        .find_map(|bands| bands.iter().position(|band| *band == id));
    if let Some(index) = band {
        return element.tooltip(BANDS[index]);
    }
    if ParamId::DECK_GAINS.contains(&id) {
        return element.tooltip(Tip::DeckTrimGain);
    }
    if ParamId::SAMPLE_GAIN.contains(&id) {
        return element.tooltip(Tip::SamplerGain);
    }
    let tip = match id {
        ParamId::MASTER_GAIN => Tip::MixerMasterGain,
        ParamId::PHONES_LEVEL => Tip::MixerPhonesGain,
        ParamId::CUE_MIX => Tip::MixerCueMix,
        ParamId::MIC_ENABLED => Tip::MixerMicMute,
        ParamId::MIC_GAIN_DB => Tip::MixerMicGain,
        ParamId::MIC_HPF_HZ => return element.tooltip_with_note(Tip::MixerMicTone, "Low cut"),
        ParamId::MIC_EQ_LOW_DB => return element.tooltip_with_note(Tip::MixerMicTone, "Low tone"),
        ParamId::MIC_EQ_HIGH_DB => {
            return element.tooltip_with_note(Tip::MixerMicTone, "High tone");
        }
        ParamId::MIC_ECHO_SEND => return element.tooltip_with_note(Tip::MixerMicFxSend, "Echo"),
        ParamId::MIC_REVERB_SEND => {
            return element.tooltip_with_note(Tip::MixerMicFxSend, "Reverb");
        }
        ParamId::ECHO_ENABLED => Tip::FxTapeEchoToggle,
        ParamId::ECHO_TIME_MS => Tip::FxTapeEchoTime,
        ParamId::ECHO_FEEDBACK => Tip::FxTapeEchoFeedback,
        ParamId::ECHO_RETURN => Tip::FxTapeEchoMix,
        ParamId::ECHO_SEND_BANDPASS_HZ | ParamId::ECHO_SEND_BANDPASS_Q => Tip::FxTapeEchoFilter,
        ParamId::REVERB_ENABLED => Tip::FxReverbToggle,
        ParamId::REVERB_DECAY => Tip::FxReverbDecay,
        ParamId::REVERB_DAMPING => Tip::FxReverbDamp,
        ParamId::REVERB_RETURN => Tip::FxReverbMix,
        ParamId::FILTER_ENABLED => Tip::FxDubFilterToggle,
        ParamId::FILTER_CUTOFF_HZ => Tip::FxDubFilterFreq,
        ParamId::FILTER_RESONANCE => Tip::FxDubFilterRes,
        ParamId::AUX_PUNCH_ENABLED => Tip::FxAuxPunch,
        ParamId::SIREN_PITCH_HZ => Tip::FxDubSirenFreq,
        ParamId::SIREN_RATE_HZ => Tip::FxDubSirenRate,
        ParamId::SIREN_DEPTH => Tip::FxDubSirenDepth,
        _ => return element.dynamic_tooltip(id.name(), None),
    };
    element.tooltip(tip)
}

/// Control travel per wheel notch: 50 notches cover the full range.
const WHEEL_STEP: f32 = 0.02;
/// Shift makes each notch this much smaller.
const WHEEL_FINE: f32 = 0.1;
/// Touchpad scroll distance that counts as one wheel notch.
const WHEEL_NOTCH_POINTS: f32 = 100.0;

/// Notches the wheel turned, positive for up, already scaled for Shift.
pub(super) fn wheel_notches(event: &WheelEvent) -> f32 {
    // Windows turns Shift + wheel sideways; `ticks` and `unrouted_dy` keep the vertical turn.
    let notches = event
        .ticks
        .unwrap_or_else(|| event.unrouted_dy.unwrap_or(event.dy) / WHEEL_NOTCH_POINTS);
    if !notches.is_finite() {
        0.0
    } else if event.mods.shift {
        notches * WHEEL_FINE
    } else {
        notches
    }
}

/// Moves `value` by `delta` inside `min..=max`. The result sits on a fine decimal grid, so
/// stepping away from a centre or unity mark and back lands on it exactly.
pub(super) fn wheel_moved(value: f32, delta: f32, min: f32, max: f32) -> f32 {
    const GRID: f32 = 1.0e5;
    // Adding zero turns a rounded -0.0 into 0.0, which would otherwise read "-0.00".
    (((value + delta) * GRID).round() / GRID + 0.0).clamp(min, max)
}

/// Mouse-wheel editing for knobs and faders.
pub(super) trait WheelControl: Sized {
    /// Calls `edit` with the notches turned; it returns whether anything changed. The control
    /// takes every wheel over it, so a scrolling panel around it stays still even when the edit
    /// is blocked or the value is at its limit.
    fn wheel_edit(self, edit: impl Fn(&mut State, f32) -> bool + 'static) -> El;

    /// Steps a 0..1 control position, read fresh for each event.
    fn wheel_position(
        self,
        read: impl Fn(&State) -> f32 + 'static,
        write: impl Fn(&mut State, f32) + 'static,
    ) -> El {
        self.wheel_edit(move |state, notches| {
            let position = read(state);
            let next = wheel_moved(position, notches * WHEEL_STEP, 0.0, 1.0);
            let changed = next != position;
            if changed {
                write(state, next);
            }
            changed
        })
    }

    /// Steps a parameter along its own curve. `MIC_HPF_HZ` steps straight from `OFF` (`0 Hz`)
    /// to `20 Hz` on scroll up and snaps back to `OFF` below `20 Hz` on scroll down.
    fn wheel_param(self, id: ParamId) -> El {
        if id == ParamId::MIC_HPF_HZ {
            return self.wheel_edit(move |state, notches| {
                const MIN_ACTIVE_HZ: f32 = 20.0;
                let spec = id.spec();
                let current = state.param(id);
                let next = if current < MIN_ACTIVE_HZ {
                    if notches > 0.0 { MIN_ACTIVE_HZ } else { 0.0 }
                } else {
                    let position = spec.normalize(current);
                    let stepped = wheel_moved(position, notches * WHEEL_STEP, 0.0, 1.0);
                    let hz = spec.denormalize(stepped);
                    if notches < 0.0 && hz < MIN_ACTIVE_HZ {
                        0.0
                    } else {
                        hz.clamp(MIN_ACTIVE_HZ, spec.max)
                    }
                };
                let changed = (next - current).abs() > 1.0e-5;
                if changed {
                    state.set_param(id, next);
                }
                changed
            });
        }
        self.wheel_position(
            move |state| id.spec().normalize(state.param(id)),
            move |state, position| state.set_param(id, id.spec().denormalize(position)),
        )
    }

    /// Steps a gain along the fader law used by the volume and isolator faders.
    fn wheel_gain(self, id: ParamId) -> El {
        self.wheel_position(
            move |state| gain_db_to_fader(state.param(id)),
            move |state, position| state.set_param(id, gain_db_from_fader(position)),
        )
    }
}

impl WheelControl for El {
    fn wheel_edit(self, edit: impl Fn(&mut State, f32) -> bool + 'static) -> El {
        self.on_wheel(move |state: &mut State, event: WheelEvent, tx| {
            if event.touch {
                return false;
            }
            // Returning `true` stops the chain before the tooltip's own wheel handler.
            state.tooltip.dismiss();
            // Coasting after the fingers lift must not keep turning a control.
            let notches = if event.momentum || state.wheel_edits_blocked() {
                0.0
            } else {
                wheel_notches(&event)
            };
            if notches == 0.0 || !edit(state, notches) {
                tx.live_only();
            }
            true
        })
    }
}

/// The one vertical gap every knob uses between its ring, silkscreen caption and value
/// readout. Keeping this in one place makes every knob size share the same rhythm.
const KNOB_LABEL_GAP: f32 = 3.0;

pub(super) enum KnobLayout {
    Stacked(f32),
    /// Compact stacked dial for dense toolbars: tighter caption and 9 pt value readout.
    StackedCompact(f32, f32),
    SideLabel {
        dial_slot: f32,
        dial_on_right: bool,
    },
}

/// The rotary sweep shared by every knob: 270 degrees centred on twelve o'clock.
const KNOB_SWEEP: f32 = std::f32::consts::FRAC_PI_4 * 3.0;

/// The shared matte rotary dial face: scale ring, raised face and accent pointer. Learn mode
/// passes `p.learn` as the accent so the scale ring lights with the pointer.
fn knob_dial(p: &Palette, angle: f32, accent: Color, size: f32) -> El {
    el().size(size, size)
        .shrink_by(0.0)
        .child(
            icon(&KNOB_SCALE, size)
                .color(if accent == p.learn {
                    p.learn
                } else {
                    p.muted.alpha(0.6)
                })
                .absolute(0.0, 0.0),
        )
        .child(icon(&KNOB_FACE, size).color(p.panel_hi).absolute(0.0, 0.0))
        .child(
            icon(&KNOB_POINTER, size)
                .color(accent)
                .absolute(0.0, 0.0)
                .origin(0.5, 0.5)
                .rotate(angle),
        )
}

/// The vertical rhythm shared by the compact stacked knobs.
fn stacked_compact_stack(
    p: &Palette,
    dial: El,
    caption: &'static str,
    value_text: String,
    slot_width: f32,
) -> El {
    col()
        .w(slot_width)
        .shrink_by(0.0)
        .items_center()
        .gap(1.0)
        .child(dial)
        .child(
            super::theme::label(caption, TYPE_KNOB - 2.0, 700.0, p.muted)
                .truncate()
                .max_w(slot_width),
        )
        .child(super::theme::mono(value_text, 9.0, 600.0, p.dim))
}

pub(super) fn knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
    layout: KnobLayout,
) -> El {
    knob_with_format(
        state,
        key,
        caption,
        id,
        accent,
        size,
        layout,
        move |value| id.spec().format(value),
    )
}

/// A knob whose readout is formatted by the caller instead of the parameter's own unit. The
/// formatter runs once while the view is built, so it can read live state (such as a pad's
/// sample length) without storing a closure in the element tree.
#[allow(clippy::too_many_arguments)]
pub(super) fn knob_with_format<F>(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
    layout: KnobLayout,
    format: F,
) -> El
where
    F: Fn(f32) -> String + 'static,
{
    let p = super::theme::palette(state.settings.theme);
    let spec = id.spec();
    let value = state.param(id);
    let fraction = spec.normalize(value);
    let angle = (fraction * 2.0 - 1.0) * KNOB_SWEEP;
    let learning = state.learn.is_selected(id);
    let accent = if learning { p.learn } else { accent };
    let dial = knob_dial(p, angle, accent, size);

    let caption_el = super::theme::label(caption, TYPE_KNOB, 700.0, p.muted);
    let value_size = if matches!(layout, KnobLayout::SideLabel { .. }) {
        9.0
    } else {
        TYPE_VALUE
    };
    let value_color = if value_size < TYPE_VALUE {
        p.muted
    } else {
        p.dim
    };
    let value_text = format(value);
    let value_el = super::theme::mono(value_text.clone(), value_size, 600.0, value_color);
    let control = match layout {
        KnobLayout::Stacked(width) => col()
            .w(width)
            .items_center()
            .gap(KNOB_LABEL_GAP)
            .child(dial)
            .child(caption_el.truncate().max_w(width))
            .child(value_el),
        KnobLayout::StackedCompact(width, slot_height) => {
            let dial = if slot_height > size {
                el().w_full().h(slot_height).center().child(dial)
            } else {
                dial
            };
            stacked_compact_stack(p, dial, caption, value_text, width)
        }
        KnobLayout::SideLabel {
            dial_slot,
            dial_on_right,
        } => {
            let labels = col().grow(1.0).min_w(0.0).child(caption_el).child(value_el);
            let dial = el()
                .size(dial_slot, size)
                .shrink_by(0.0)
                .center()
                .child(dial);
            let content = if dial_on_right {
                [labels.items_end(), dial]
            } else {
                [dial, labels.items_start()]
            };
            row().w_full().items_center().gap(3.0).children(content)
        }
    };

    let control = control
        .learn_area(super::learn::selection(state, id))
        .key(key)
        .role("slider")
        .label(caption)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = fraction;
            }
            let next = (drag.data - drag.dy / 150.0).clamp(0.0, 1.0);
            let mut denorm = spec.denormalize(next);
            if id == ParamId::MIC_HPF_HZ && denorm < 20.0 {
                denorm = 0.0;
            }
            state.set_param(id, denorm);
        })
        .wheel_param(id)
        .on_double_press(move |state: &mut State| {
            state.set_param(id, spec.default);
        });
    param_tooltip(control, id)
}

pub(crate) fn param_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
) -> El {
    knob(
        state,
        key,
        caption,
        id,
        accent,
        size,
        KnobLayout::Stacked((size + 30.0).max(74.0)),
    )
}

pub(super) fn compact_knob_width(size: f32) -> f32 {
    (size + 26.0).max(58.0)
}

/// A tighter knob for dense rack rows. Still draggable and double-click resettable.
pub(crate) fn compact_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
) -> El {
    knob(
        state,
        key,
        caption,
        id,
        accent,
        size,
        KnobLayout::Stacked(compact_knob_width(size)),
    )
}

/// A compact knob with its caption and value under the dial, for crowded aux rows.
pub(crate) fn stacked_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
) -> El {
    knob(
        state,
        key,
        caption,
        id,
        accent,
        size,
        KnobLayout::Stacked((size + 26.0).max(54.0)),
    )
}

/// A compact stacked knob with tighter caption and 9 pt readout rhythm for dense toolbars.
#[allow(clippy::too_many_arguments)]
pub(super) fn stacked_compact_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    dial_size: f32,
    slot_width: f32,
) -> El {
    knob(
        state,
        key,
        caption,
        id,
        accent,
        dial_size,
        KnobLayout::StackedCompact(slot_width, dial_size),
    )
}

/// A compact stacked knob for controls not backed by a `ParamId` (such as the deck zoom dial),
/// using the shared compact stack with caller-owned drag and reset handlers. The caller adds the
/// wheel with [`WheelControl::wheel_position`].
#[allow(clippy::too_many_arguments)]
pub(super) fn custom_stacked_compact_knob(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    value_text: impl Into<String>,
    fraction: f32,
    accent: Color,
    dial_size: f32,
    slot_width: f32,
    on_drag: impl Fn(&mut State, f32) + 'static,
    on_reset: impl Fn(&mut State) + 'static,
) -> El {
    let fraction = fraction.clamp(0.0, 1.0);
    let angle = (fraction * 2.0 - 1.0) * KNOB_SWEEP;
    let dial = knob_dial(p, angle, accent, dial_size);
    stacked_compact_stack(p, dial, caption, value_text.into(), slot_width)
        .key(key)
        .role("slider")
        .label(caption)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = fraction;
            }
            let next = (drag.data - drag.dy / 150.0).clamp(0.0, 1.0);
            on_drag(state, next);
        })
        .on_double_press(move |state: &mut State| on_reset(state))
}

/// Fallback drag sensitivity for a band fader. The live meter is published on a 0..200 point
/// scale, so the LED ladder is bottom-anchored in its well.
pub(crate) const BAND_FADER_TRAVEL: f32 = 200.0;
const BAND_FADER_MIN_H: f32 = 48.0;
const BAND_FILL_X: f32 = 15.0;
const BAND_FILL_W: f32 = 8.0;
const BAND_THUMB_X: f32 = 6.0;
const BAND_THUMB_W: f32 = 28.0;
const BAND_THUMB_H: f32 = 10.0;
const BAND_FILL_FLOOR: f32 = 0.004;

/// The three ballistics zones shared by every segmented ladder: the bottom half is the normal
/// zone, the middle 28% is warning, and the top 22% is hot.
const SEGMENT_ZONES: [f32; 3] = [0.50, 0.28, 0.22];
/// One dark seam per LED cell inside each zone. Counts follow the zone height so the pitch stays
/// close to the hardware ladder's discrete segments without needing a live per-cell value.
const SEGMENT_CELLS: [usize; 3] = [9, 5, 4];

fn segment_accent(p: &Palette, zone: usize) -> Color {
    match zone {
        0 => p.green,
        1 => p.amber,
        _ => p.red,
    }
}

fn zone_block<F>(p: &Palette, weight: f32, accent: Color, cells: usize, live: F) -> El
where
    F: FnOnce(El) -> El,
{
    let fill = live(el().w_full().h_full().fill(accent).origin(0.5, 1.0));
    let seams = col()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .children((0..cells).map(|_| {
            el().w_full()
                .grow(1.0)
                .min_h(0.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.well)
        }));
    col()
        .w_full()
        .grow(weight)
        .min_h(0.0)
        .justify_end()
        .fill(p.panel_hi)
        .child(fill)
        .child(seams)
}

/// One vertical three-zone segmented LED ladder in a recessed well: green low, amber mid and red
/// hot blocks separated by crisp 1 px gaps, with a bright peak-hold cap bound straight to the
/// live peak. `height` may be overridden by the caller (`h_full`) when the ladder stretches.
pub(crate) fn segmented_vertical(p: &Palette, meter: &SegmentMeter, width: f32, height: f32) -> El {
    let mut segments = col().w_full().h_full().padding(1.0).gap(1.0);
    // Hardware order, bottom to top: green low, amber mid, red hot. The reversed iteration
    // paints hot first while every block still grows upward from its own bottom edge.
    for (zone, &weight) in SEGMENT_ZONES.iter().enumerate().rev() {
        let accent = segment_accent(p, zone);
        let live = match zone {
            0 => &meter.low,
            1 => &meter.mid,
            _ => &meter.hot,
        };
        segments = segments.child(zone_block(p, weight, accent, SEGMENT_CELLS[zone], |fill| {
            fill.live_h_frac(live)
        }));
    }
    el().w(width)
        .h(height)
        .fill(p.well)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .clip_y()
        .child(segments)
        .child(
            // The childless bordered box is itself live-scaled, so its top hairline is the cap.
            col()
                .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                .justify_end()
                .child(
                    el().w_full()
                        .h_full()
                        .origin(0.5, 1.0)
                        .live_h_frac(&meter.peak)
                        .border_sides([2.0, 0.0, 0.0, 0.0], p.ink),
                ),
        )
}

fn zone_row<F>(p: &Palette, weight: f32, accent: Color, cells: usize, live: F) -> El
where
    F: FnOnce(El) -> El,
{
    let fill = live(el().h_full().w_full().fill(accent).origin(0.0, 0.5));
    let seams = row()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .children((0..cells).map(|_| {
            el().h_full()
                .grow(1.0)
                .min_w(0.0)
                .border_sides([0.0, 1.0, 0.0, 0.0], p.well)
        }));
    row()
        .h_full()
        .grow(weight)
        .min_w(0.0)
        .justify_start()
        .fill(p.panel_hi)
        .child(fill)
        .child(seams)
}

/// The horizontal twin of [`segmented_vertical`], for the compact GR ladder and inline returns.
/// Bar-sized ladders (under 14 pt) drop the recessed frame so all three zones still read.
pub(crate) fn segmented_horizontal(
    p: &Palette,
    meter: &SegmentMeter,
    width: f32,
    height: f32,
) -> El {
    let framed = height >= 14.0;
    let pad = if framed { 1.0 } else { 0.0 };
    let mut segments = row().w_full().h_full().gap(1.0);
    if framed {
        segments = segments.padding(1.0);
    }
    for (zone, &weight) in SEGMENT_ZONES.iter().enumerate() {
        let accent = segment_accent(p, zone);
        let live = match zone {
            0 => &meter.low,
            1 => &meter.mid,
            _ => &meter.hot,
        };
        segments = segments.child(zone_row(p, weight, accent, SEGMENT_CELLS[zone], |fill| {
            fill.live_w_frac(live)
        }));
    }
    let mut well = el()
        .w(width)
        .h(height)
        .fill(p.well)
        .clip_x()
        .child(segments)
        .child(
            // Left-anchored childless box: its own right hairline is the live peak cap.
            row()
                .pin(Some(pad), Some(pad), Some(pad), Some(pad))
                .justify_start()
                .child(
                    el().h_full()
                        .w_full()
                        .origin(0.0, 0.5)
                        .live_w_frac(&meter.peak)
                        .border_sides([0.0, 2.0, 0.0, 0.0], p.ink),
                ),
        );
    if framed {
        well = well.border(1.0, p.line).radius(HARDWARE_RADIUS);
    }
    well
}

/// Flexible-width horizontal twin of [`segmented_horizontal`] for the LIVE deck's bottom docked
/// stereo meters. Uses the same green/amber/red ballistics, dim unlit backing, 1 px seams and
/// peak-hold cap, but with finer LED cells and a softened nominal green so the meters stay
/// subordinate to the scrolling waveform and match the Master/FX ladder feel.
pub(crate) fn segmented_horizontal_flex(p: &Palette, meter: &SegmentMeter, height: f32) -> El {
    /// Finer cells than the large vertical ladders, tuned to stay ~7-10 px wide on deck widths.
    const LIVE_SEGMENT_CELLS: [usize; 3] = [24, 14, 11];
    let mut segments = row().w_full().h_full().gap(1.0).padding(1.0);
    for (zone, &weight) in SEGMENT_ZONES.iter().enumerate() {
        let accent = match zone {
            0 => p.green.alpha(0.66),
            1 => p.amber,
            _ => p.red,
        };
        let live = match zone {
            0 => &meter.low,
            1 => &meter.mid,
            _ => &meter.hot,
        };
        let fill = el()
            .h_full()
            .w_full()
            .fill(accent)
            .origin(0.0, 0.5)
            .live_w_frac(live);
        let seams = row()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .children((0..LIVE_SEGMENT_CELLS[zone]).map(|_| {
                el().h_full()
                    .grow(1.0)
                    .min_w(0.0)
                    .border_sides([0.0, 1.0, 0.0, 0.0], p.well)
            }));
        segments = segments.child(
            row()
                .h_full()
                .grow(weight)
                .min_w(0.0)
                .justify_start()
                .fill(p.panel_hi.alpha(0.55))
                .child(fill)
                .child(seams),
        );
    }
    el().w_full()
        .h(height)
        .grow(1.0)
        .min_w(0.0)
        .fill(p.well)
        .clip_x()
        .child(segments)
        .child(
            // Left-anchored childless box: its own right hairline is the live peak cap.
            row()
                .pin(Some(1.0), Some(0.0), Some(1.0), Some(0.0))
                .justify_start()
                .child(
                    el().h_full()
                        .w_full()
                        .origin(0.0, 0.5)
                        .live_w_frac(&meter.peak)
                        .border_sides([0.0, 2.0, 0.0, 0.0], p.ink),
                ),
        )
}

pub(crate) fn band_fader(state: &State, deck: usize, index: usize) -> El {
    let p = super::theme::palette(state.settings.theme);
    let live = state.live_controls();
    live.publish_band(&state.params, deck, index);
    let id = ParamId::BAND_GAINS[deck][index];
    let learning = state.learn.is_selected(id);
    let accent = if learning {
        p.learn
    } else {
        p.band_colors[index]
    };
    let track = el()
        .absolute(14.0, 0.0)
        .w(10.0)
        .h_full()
        .fill(p.well)
        .border(1.0, p.line);

    let fill = el()
        .absolute(BAND_FILL_X, 0.0)
        .w(BAND_FILL_W)
        .h_full()
        .origin(0.5, 1.0)
        .live_h_frac(&live.band_fill[deck][index])
        .fill(accent.alpha(0.72));
    let thumb = el()
        .absolute(BAND_THUMB_X, 0.0)
        .size(BAND_THUMB_W, BAND_THUMB_H)
        .fill(p.panel_hi)
        .border(1.0, accent)
        .live_rect(&live.band_thumb[deck][index]);

    let unity_mark = col()
        .absolute(24.0, 0.0)
        .w(8.0)
        .h_full()
        .justify_end()
        .child(
            col()
                .w_full()
                .h_frac(GAIN_UNITY_FADER)
                .justify_start()
                .child(el().w_full().h(1.0).fill(p.ink.alpha(0.42))),
        );

    let unity_label = col()
        .absolute(34.0, 0.0)
        .w(20.0)
        .h_full()
        .justify_end()
        .child(
            col()
                .w_full()
                .h_frac(GAIN_UNITY_FADER)
                .justify_start()
                .child(
                    text("0dB")
                        .font(TextStyle::new(TYPE_VALUE, 650.0))
                        .color(p.muted)
                        .truncate(),
                ),
        );

    let meter = segmented_vertical(p, &state.live_band_segments[deck][index], 6.0, 48.0).h_full();

    let fader = el()
        .key(format!("fader-{deck}-{index}"))
        .role("slider")
        .label(format!(
            "Deck {} {} gain",
            if deck == 0 { "A" } else { "B" },
            Band::ALL[index].label()
        ))
        .focusable(true)
        .w(64.0)
        .grow(1.0)
        .min_h(BAND_FADER_MIN_H)
        .cursor(Cursor::Pointer)
        .on_layout_tx(
            move |state: &mut State, rect: [f32; 4], tx: &mut rune::Tx| {
                state
                    .live_controls()
                    .set_band_height(&state.params, deck, index, rect[3]);
                tx.live_only();
            },
        )
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = gain_db_to_fader(state.param(id));
            }
            let travel = if drag.h > 1.0 {
                drag.h
            } else {
                BAND_FADER_TRAVEL
            };
            let next_position = (drag.data - drag.dy / travel).clamp(0.0, 1.0);
            state.set_param(id, gain_db_from_fader(next_position));
        })
        .wheel_gain(id)
        .on_double_press(move |state: &mut State| {
            state.set_param(id, 0.0);
        })
        .child(track)
        .child(fill)
        .child(thumb)
        .child(unity_mark)
        .child(unity_label)
        .child(meter.absolute(54.0, 0.0));
    param_tooltip(fader, id)
}

/// One master channel strip: clickable `CLIP` latch, vertical segmented LED ladder and `L`/`R`
/// caption. `channel` is clamped to 0 (left) or 1 (right).
pub(super) fn master_channel_meter(state: &State, channel: usize, width: f32) -> El {
    let ch = channel.min(1);
    let p = super::theme::palette(state.settings.theme);
    let clip = state.clip_hold_lr[ch];
    let clip_label = if ch == 0 {
        "Reset left master clip hold"
    } else {
        "Reset right master clip hold"
    };
    let caption = if ch == 0 { "L" } else { "R" };
    let clip_pill_w = 22.0;
    let ladder_width = width.max(super::dj_master::METER_WIDTH);
    let column_width = ladder_width.max(clip_pill_w);

    let clip_pill = el()
        .key(if ch == 0 {
            "master-clip-l"
        } else {
            "master-clip-r"
        })
        .role("button")
        .label(clip_label)
        .dynamic_tooltip(clip_label, Some("Clear the clip warning light.".to_owned()))
        .focusable(true)
        .size(clip_pill_w, 14.0)
        .min_w(clip_pill_w)
        .min_h(13.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(if clip { p.red } else { p.well })
        .border(1.0, if clip { p.red } else { p.line })
        .hover_fill(if clip { p.red } else { p.control_hover })
        .hover_border(if clip { p.red } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .center()
        .on_press(move |state: &mut State| state.reset_clip_channel(ch))
        .child(
            text("CLIP")
                .font(TextStyle::new(8.0, 800.0))
                .color(if clip { p.bg } else { p.dim }),
        );

    let meter = segmented_vertical(p, &state.live_master_segments[ch], ladder_width, 160.0)
        .h_full()
        .grow(1.0)
        .min_h(80.0);

    col()
        .h_full()
        .w(column_width)
        .min_w(column_width)
        .items_center()
        .gap(3.0)
        .shrink_by(0.0)
        .child(clip_pill)
        .child(meter)
        .child(super::theme::mono(caption.to_owned(), 9.0, 800.0, p.muted).shrink_by(0.0))
}

/// Crossfader toolbar widget height, end-button size, and gap.
const CROSSFADER_WIDGET_H: f32 = 38.0;
const CROSSFADER_BUTTON_SIZE: f32 = 26.0;
const CROSSFADER_GAP: f32 = 6.0;
const CROSSFADER_TOTAL_W: f32 = super::dj_master::PANEL_WIDTH - 16.0;
const CROSSFADER_SLIDER_H: f32 = 18.0;
const CROSSFADER_HANDLE_W: f32 = 26.0;
const CROSSFADER_HANDLE_H: f32 = 16.0;

fn crossfader_travel() -> f32 {
    CROSSFADER_TOTAL_W - 2.0 * (CROSSFADER_BUTTON_SIZE + CROSSFADER_GAP)
}

fn crossfader_thumb_rect(fraction: f32) -> [f32; 4] {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let handle_left = fraction * (crossfader_travel() - CROSSFADER_HANDLE_W);
    let handle_y = (CROSSFADER_SLIDER_H - CROSSFADER_HANDLE_H) * 0.5;
    [
        handle_left,
        handle_y,
        CROSSFADER_HANDLE_W,
        CROSSFADER_HANDLE_H,
    ]
}

fn band_thumb_rect(height: f32, fraction: f32) -> [f32; 4] {
    let height = if height.is_finite() {
        height.max(0.0)
    } else {
        BAND_FADER_MIN_H
    };
    let fill = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0).max(BAND_FILL_FLOOR)
    } else {
        BAND_FILL_FLOOR
    };
    [
        BAND_THUMB_X,
        height * (1.0 - fill) - BAND_THUMB_H * 0.5,
        BAND_THUMB_W,
        BAND_THUMB_H,
    ]
}

/// Latest-wins presentation handles for the continuous controls AutoDJ moves. The handles live
/// per `ParamStore` in a small registry so the toolbar and isolator views share them across
/// rebuilds; [`State::publish_live_controls`] runs on the 30 Hz poll next to the meter updates,
/// while layout callbacks record the faders' laid-out height so no fader motion needs a
/// structural rebuild.
pub(super) struct LiveControls {
    pub(super) crossfader_thumb: Live<[f32; 4]>,
    pub(super) band_fill: [[Live<f32>; 4]; 2],
    pub(super) band_thumb: [[Live<[f32; 4]>; 4]; 2],
    pub(super) band_height: [[Live<f32>; 4]; 2],
    pub(super) band_text: [[LiveText; 4]; 2],
}

impl Default for LiveControls {
    fn default() -> Self {
        let rest_fraction = gain_db_to_fader(0.0);
        Self {
            crossfader_thumb: Live::new(crossfader_thumb_rect(0.5)),
            band_fill: std::array::from_fn(|_| {
                std::array::from_fn(|_| Live::new(rest_fraction.max(BAND_FILL_FLOOR)))
            }),
            band_thumb: std::array::from_fn(|_| {
                std::array::from_fn(|_| Live::new(band_thumb_rect(BAND_FADER_MIN_H, rest_fraction)))
            }),
            band_height: std::array::from_fn(|_| {
                std::array::from_fn(|_| Live::new(BAND_FADER_MIN_H))
            }),
            band_text: std::array::from_fn(|_| {
                std::array::from_fn(|_| LiveText::new(format_gain_db(0.0)))
            }),
        }
    }
}

impl LiveControls {
    /// Publishes every continuous control value. Equal values do not wake the window.
    pub(crate) fn publish(&self, params: &ParamStore) {
        self.publish_crossfader(params);
        for deck in 0..2 {
            for index in 0..4 {
                self.publish_band(params, deck, index);
            }
        }
    }

    pub(super) fn publish_crossfader(&self, params: &ParamStore) {
        let value = params.get(ParamId::CROSSFADER).clamp(-1.0, 1.0);
        self.crossfader_thumb
            .set(crossfader_thumb_rect((value + 1.0) * 0.5));
    }

    pub(super) fn publish_band(&self, params: &ParamStore, deck: usize, index: usize) {
        let value = params.get(ParamId::BAND_GAINS[deck][index]);
        let fraction = gain_db_to_fader(value);
        self.band_fill[deck][index].set(fraction.max(BAND_FILL_FLOOR));
        let height = self.band_height[deck][index].get();
        self.band_thumb[deck][index].set(band_thumb_rect(height, fraction));
        self.band_text[deck][index].set(format_gain_db(value));
    }

    /// Records the laid-out fader height from `on_layout_tx` and keeps the thumb aligned with
    /// the current gain without triggering a view rebuild.
    pub(super) fn set_band_height(
        &self,
        params: &ParamStore,
        deck: usize,
        index: usize,
        height: f32,
    ) {
        let height = if height.is_finite() {
            height.max(0.0)
        } else {
            BAND_FADER_MIN_H
        };
        self.band_height[deck][index].set(height);
        self.publish_band(params, deck, index);
    }
}

type LiveControlsKey = usize;
type LiveControlsEntry = (
    LiveControlsKey,
    std::sync::Weak<ParamStore>,
    std::sync::Arc<LiveControls>,
);
static LIVE_CONTROLS: std::sync::OnceLock<std::sync::Mutex<Vec<LiveControlsEntry>>> =
    std::sync::OnceLock::new();

fn live_controls_for(state: &State) -> std::sync::Arc<LiveControls> {
    let registry = LIVE_CONTROLS.get_or_init(|| std::sync::Mutex::new(Vec::new()));
    let mut entries = registry
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    entries.retain(|(_, params, _)| params.strong_count() > 0);
    let key = std::sync::Arc::as_ptr(&state.params) as LiveControlsKey;
    if let Some((_, _, controls)) = entries.iter().find(|(entry, _, _)| *entry == key) {
        return std::sync::Arc::clone(controls);
    }
    let controls = std::sync::Arc::new(LiveControls::default());
    entries.push((
        key,
        std::sync::Arc::downgrade(&state.params),
        std::sync::Arc::clone(&controls),
    ));
    controls
}

impl State {
    pub(super) fn live_controls(&self) -> std::sync::Arc<LiveControls> {
        live_controls_for(self)
    }

    /// Publishes continuous control values for the 30 Hz `Tx::live_only` poll path.
    pub(crate) fn publish_live_controls(&self) {
        live_controls_for(self).publish(&self.params);
    }
}

fn crossfader_side_button(
    p: &Palette,
    key: &'static str,
    letter: &'static str,
    label: &'static str,
    active: bool,
    accent: Color,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .tooltip_with_note(TooltipId::MixerCrossfader, label)
        .focusable(true)
        .w(CROSSFADER_BUTTON_SIZE)
        .h(CROSSFADER_BUTTON_SIZE)
        .min_w(CROSSFADER_BUTTON_SIZE)
        .min_h(CROSSFADER_BUTTON_SIZE)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(
            text(letter)
                .font(TextStyle::new(12.0, 800.0))
                .color(if active { p.bg } else { accent }),
        )
}

pub(super) fn crossfader_widget(state: &State) -> El {
    let p = super::theme::palette(state.settings.theme);
    state.publish_live_controls();
    let live = state.live_controls();
    let visual = state.cached_autodj_visual();
    let auto_owns = visual.auto_owns_crossfader;
    let auto_dir = if auto_owns {
        visual.sweep_direction
    } else {
        None
    };
    let value = state.param(ParamId::CROSSFADER).clamp(-1.0, 1.0);
    let fraction = (value + 1.0) * 0.5;

    let a_active = state.crossfader_button_active(-1.0);
    let b_active = state.crossfader_button_active(1.0);
    let total_width = CROSSFADER_TOTAL_W;
    let travel = crossfader_travel();
    let slider_h = CROSSFADER_SLIDER_H;
    let track_h = 6.0;
    let track_y = (slider_h - track_h) * 0.5;
    let handle_w = CROSSFADER_HANDLE_W;
    let handle_h = CROSSFADER_HANDLE_H;
    let handle_left = fraction * (travel - handle_w);
    let handle_y = (slider_h - handle_h) * 0.5;

    let mut slider = el()
        .learn_area(super::learn::selection(state, ParamId::CROSSFADER))
        .key("crossfader")
        .role("slider")
        .label("Crossfader, minus one Deck A to plus one Deck B")
        .focusable(true)
        .size(travel, slider_h)
        .shrink_by(0.0)
        .cursor(Cursor::Pointer)
        .on_drag(|state: &mut State, drag: &mut Drag, _| {
            state.handle_manual_crossfader_touch();
            if drag.w > 0.0 {
                let position = (drag.x / drag.w).clamp(0.0, 1.0) * 2.0 - 1.0;
                state.set_param(ParamId::CROSSFADER, position);
            }
        })
        .wheel_param(ParamId::CROSSFADER)
        .tooltip(TooltipId::MixerCrossfader)
        .on_double_press(State::reset_crossfader)
        .child(
            el().absolute(0.0, track_y)
                .size(travel, track_h)
                .radius(1.0)
                .fill(p.well)
                .border(1.0, p.line),
        );
    if auto_dir.is_some() {
        slider = slider.child(
            el().absolute(1.0, track_y + 1.0)
                .size((travel - 2.0).max(0.0), (track_h - 2.0).max(0.0))
                .radius(1.0)
                .fill(p.green.alpha(0.28)),
        );
    }
    // Sparse calibration ticks sit just above the slot; the centre detent is twice as wide and
    // runs the full slot height so it stays readable as the cap travels away from centre.
    for step in 0..=6 {
        let x = handle_w * 0.5 + (travel - handle_w) * step as f32 / 6.0;
        let centre = step == 3;
        slider = slider.child(
            el().absolute(x - if centre { 1.0 } else { 0.5 }, track_y - 4.0)
                .size(
                    if centre { 2.0 } else { 1.0 },
                    if centre { 12.0 } else { 4.0 },
                )
                .fill(if centre { p.ink } else { p.muted }),
        );
    }
    // Thumb is the last child so ticks and the slot never paint over or obstruct it.
    let (thumb_fill, thumb_border, thumb_center) = if auto_owns {
        (p.green.alpha(0.26), p.green, p.ink)
    } else {
        (p.panel_hi, p.muted, p.ink)
    };
    slider = slider.child(
        el().absolute(handle_left, handle_y)
            .size(handle_w, handle_h)
            .center()
            .radius(HARDWARE_RADIUS)
            .fill(thumb_fill)
            .border(1.0, thumb_border)
            .live_rect(&live.crossfader_thumb)
            .child(el().size(2.0, 12.0).fill(thumb_center)),
    );

    let mut center = col()
        .w(travel)
        .min_w(travel)
        .shrink_by(0.0)
        .h(CROSSFADER_WIDGET_H)
        .justify_center()
        .items_center();
    if let Some(direction) = auto_dir {
        let arrow = match direction {
            CrossfadeDirection::AToB => ChevronDirection::Right,
            CrossfadeDirection::BToA => ChevronDirection::Left,
        };
        center = center.child(
            row()
                .key("crossfader-auto-dir")
                .items_center()
                .gap(2.0)
                .shrink_by(0.0)
                .child(super::theme::mono("A".to_owned(), 8.0, 750.0, p.green))
                .child(chevron(arrow, ICON_SM, p.green))
                .child(super::theme::mono("B".to_owned(), 8.0, 750.0, p.green)),
        );
    }
    center = center.child(slider);

    row()
        .key("crossfader-widget")
        .w(total_width)
        .min_w(total_width)
        .h(CROSSFADER_WIDGET_H)
        .min_h(CROSSFADER_WIDGET_H)
        .shrink_by(0.0)
        .items_center()
        .gap(CROSSFADER_GAP)
        .child(crossfader_side_button(
            p,
            "crossfader-a",
            "A",
            "Auto-crossfade to Deck A",
            a_active,
            p.deck_a,
            |state| state.start_auto_crossfade(-1.0),
        ))
        .child(center)
        .child(crossfader_side_button(
            p,
            "crossfader-b",
            "B",
            "Auto-crossfade to Deck B",
            b_active,
            p.deck_b,
            |state| state.start_auto_crossfade(1.0),
        ))
}

/// A floating hardware menu. The root overlay positions `el` at the trigger anchor; the
/// control only decides its size and rows.
pub(crate) struct DropdownMenu {
    pub el: El,
    pub width: f32,
    pub height: f32,
}

struct MenuOption {
    label: String,
    action: DropdownAction,
    active: bool,
    /// Exactly five swatches for the skin menu: faceplate background plus four accents.
    swatches: Option<[Color; 5]>,
}

fn dropdown_width(id: DropdownId) -> f32 {
    match id {
        DropdownId::Output | DropdownId::PhonesOutput => 250.0,
        DropdownId::DeckInput(_) | DropdownId::MicInput => 230.0,
        DropdownId::Skin => 150.0,
        DropdownId::SoundPreset => 220.0,
        DropdownId::SampleKit => 160.0,
        DropdownId::ModulePreset(_) => 210.0,
        DropdownId::DvsMode(_) => 80.0,
    }
}

fn dvs_mode_label(mode: DvsMode) -> &'static str {
    match mode {
        DvsMode::Int => "INT",
        DvsMode::Abs => "ABS",
        DvsMode::Rel => "REL",
        DvsMode::Thru => "THRU",
    }
}

fn dvs_mode_slug(mode: DvsMode) -> &'static str {
    match mode {
        DvsMode::Int => "int",
        DvsMode::Abs => "abs",
        DvsMode::Rel => "rel",
        DvsMode::Thru => "thru",
    }
}

fn dvs_mode_tooltip(mode: DvsMode) -> TooltipId {
    match mode {
        DvsMode::Int => TooltipId::DeckDvsInt,
        DvsMode::Abs => TooltipId::DeckDvsAbs,
        DvsMode::Rel => TooltipId::DeckDvsRel,
        DvsMode::Thru => TooltipId::DeckDvsThru,
    }
}

fn dropdown_height(row_count: usize) -> f32 {
    row_count.min(DROPDOWN_MAX_ROWS) as f32 * DROPDOWN_ROW_H + 2.0 * DROPDOWN_PAD
}

/// Five representative colours for one skin: the faceplate background plus the four isolator
/// LED accents. `Theme::ALL` order matters only for the row order, not for this palette.
fn skin_palette_preview(theme: Theme) -> [Color; 5] {
    let p = super::theme::palette(theme);
    [
        p.bg,
        p.band_colors[0],
        p.band_colors[1],
        p.band_colors[2],
        p.band_colors[3],
    ]
}

/// A compact five-chip palette preview. The border keeps the dark background chip visible
/// against the menu surface.
fn palette_swatches(p: &Palette, colors: [Color; 5], size: f32, gap: f32) -> El {
    row()
        .items_center()
        .gap(gap)
        .children(colors.into_iter().map(move |color| {
            el().size(size, size)
                .radius(1.0)
                .fill(color)
                .border(1.0, p.line)
        }))
}

fn module_accent(p: &Palette, module: ModuleKind) -> Color {
    match module {
        ModuleKind::Siren => p.red,
        ModuleKind::Echo => p.green,
        ModuleKind::Reverb => p.violet,
        ModuleKind::Filter => p.amber,
    }
}

fn dropdown_accent(p: &Palette, id: DropdownId) -> Color {
    match id {
        DropdownId::Output | DropdownId::SoundPreset => p.green,
        DropdownId::PhonesOutput | DropdownId::SampleKit => p.amber,
        DropdownId::Skin | DropdownId::MicInput => p.violet,
        DropdownId::DeckInput(0) | DropdownId::DvsMode(0) => p.deck_a,
        DropdownId::DeckInput(_) | DropdownId::DvsMode(_) => p.deck_b,
        DropdownId::ModulePreset(module) => module_accent(p, module),
    }
}

fn dropdown_name(id: DropdownId) -> &'static str {
    match id {
        DropdownId::Output => "Master output",
        DropdownId::PhonesOutput => "Phones output",
        DropdownId::Skin => "Skin",
        DropdownId::SoundPreset => "Sound preset",
        DropdownId::SampleKit => "Sample preset",
        DropdownId::DeckInput(0) => "Deck A input",
        DropdownId::DeckInput(_) => "Deck B input",
        DropdownId::MicInput => "Mic input",
        DropdownId::ModulePreset(ModuleKind::Siren) => "Dub siren preset",
        DropdownId::ModulePreset(ModuleKind::Echo) => "Tape echo preset",
        DropdownId::ModulePreset(ModuleKind::Reverb) => "Reverb preset",
        DropdownId::ModulePreset(ModuleKind::Filter) => "Dub filter preset",
        DropdownId::DvsMode(0) => "Deck A DVS mode",
        DropdownId::DvsMode(_) => "Deck B DVS mode",
    }
}

fn dropdown_value(state: &State, id: DropdownId) -> String {
    match id {
        DropdownId::Output => state.output_device_label(),
        DropdownId::PhonesOutput => state.phones_output_label(),
        DropdownId::DeckInput(deck) => state.deck_input_device_name(deck),
        DropdownId::MicInput => state.mic_input_device_name(),
        DropdownId::Skin => state.settings.theme.label().to_owned(),
        DropdownId::SoundPreset => state.sound_preset_label(),
        DropdownId::SampleKit => {
            if state.sample_loads.kit_is_loading() {
                "LOADING…".to_owned()
            } else if let Some(index) = state.sample_kit {
                crate::sample_kit::KITS[index].0.to_owned()
            } else if let Some(name) = state.custom_sample_kit_name.as_deref() {
                name.to_owned()
            } else if state.sample_names.iter().any(|name| !name.is_empty()) {
                "CUSTOM".to_owned()
            } else {
                "PRESET".to_owned()
            }
        }
        DropdownId::ModulePreset(module) => state.module_preset_label(module),
        DropdownId::DvsMode(deck) => dvs_mode_label(state.dvs_settings(deck).mode).to_owned(),
    }
}

/// A hardware selector face: current value on the left, vector chevron on the right. It shares
/// the preset trigger's raised `panel_hi` surface, hairline, hover face and open accent. The root
/// overlay anchors its menu to this control's window rect.
/// Shared popover section header typography and segmented control height.
pub(super) const POPOVER_SECTION_FONT: f32 = 10.0;
pub(super) const POPOVER_SEGMENT_H: f32 = 24.0;
pub(super) const POPOVER_DROPDOWN_H: f32 = 26.0;

/// Unified elevated shell for header popovers (`AUTO`, `MIX`, `Settings`).
/// Uses `p.panel`, a crisp visible outer border (`p.control_hover_line`), a soft drop shadow,
/// uniform `12 px` outer padding, and `10 px` section spacing.
pub(super) fn popover_shell(key: &'static str, p: &Palette, width: f32) -> El {
    col()
        .key(key)
        .w(width)
        .min_w(width)
        .padding(12.0)
        .gap(10.0)
        .fill(p.panel.alpha(1.0))
        .border(1.0, p.control_hover_line)
        .radius(HARDWARE_RADIUS)
        .shadow(6.0, 22.0, Color::BLACK.alpha(0.55))
        .on_press(|_: &mut State| {})
}

/// Uniform uppercase muted section header (`10 px`, bold, `p.muted`) for header popovers.
pub(super) fn popover_section_header(p: &Palette, caption: &str) -> El {
    super::theme::label(caption, POPOVER_SECTION_FONT, 800.0, p.muted)
}

/// Uniform `1 px` full-width divider for header popovers.
pub(super) fn popover_divider(p: &Palette) -> El {
    super::theme::divider(p)
}

/// Unified segmented choice button (`24 px` tall) shared by `STYLE`, `LENGTH`, `BPM MATCH`,
/// `CROSSFADER`, and popover toggle pills: recessed dark well when inactive, subtle tinted
/// surface + crisp accent border + bright text when active.
pub(super) fn popover_segmented_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .h(POPOVER_SEGMENT_H)
        .min_h(POPOVER_SEGMENT_H)
        .px(7.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent.alpha(0.16) } else { p.well })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active {
            accent.alpha(0.22)
        } else {
            p.control_hover
        })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(super::theme::label(
            caption,
            10.0,
            800.0,
            if active { accent } else { p.muted },
        ))
}

/// Uniform `26 px` recessed dropdown trigger for popover routing rows (`MAIN / MASTER OUT`,
/// `PHONES OUT`, `MIC INPUT`), ensuring identical `p.well` surface, border, and typography.
pub(super) fn popover_dropdown_trigger(
    state: &State,
    p: &Palette,
    id: crate::DropdownId,
    accent: Color,
    width: f32,
) -> El {
    let open = state.dropdown_is_open(id);
    dropdown_trigger_impl(state, p, id, accent, true)
        .w(width)
        .min_w(width)
        .h(POPOVER_DROPDOWN_H)
        .min_h(POPOVER_DROPDOWN_H)
        .px(8.0)
        .gap(6.0)
        .fill(p.well)
        .border(1.0, if open { accent } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { accent } else { p.control_hover_line })
}

pub(crate) fn dropdown_trigger(
    state: &State,
    p: &Palette,
    id: crate::DropdownId,
    accent: Color,
    width: f32,
) -> El {
    dropdown_trigger_impl(state, p, id, accent, true).w(width)
}

/// The centre preset selector: a deliberate `panel_hi` surface with a 1 pt hairline in every
/// state, a lifted hover face, and an accent border while its menu is open. It has no chevron;
/// the value sits between the flanking step buttons. The menu still opens from the same trigger
/// and anchors at root.
pub(crate) fn dropdown_trigger_ghost(
    state: &State,
    p: &Palette,
    id: crate::DropdownId,
    accent: Color,
) -> El {
    dropdown_trigger_impl(state, p, id, accent, false)
}

fn dropdown_trigger_impl(
    state: &State,
    p: &Palette,
    id: crate::DropdownId,
    accent: Color,
    field: bool,
) -> El {
    let open = state.dropdown_is_open(id);
    let full_value = dropdown_value(state, id);
    let label = format!("{}: {full_value}", dropdown_name(id));
    let (value, tweaked) = match full_value.strip_suffix(" *") {
        Some(value) => (value.to_owned(), true),
        None => (full_value, false),
    };
    let input = matches!(id, DropdownId::DeckInput(_) | DropdownId::MicInput);
    let skin_swatches =
        (id == DropdownId::Skin).then(|| skin_palette_preview(state.settings.theme));
    let height = if skin_swatches.is_some() {
        // Match the compact header chips beside it rather than a full value field.
        20.0
    } else if field {
        CONTROL_H
    } else {
        PRESET_CONTROL_H
    };
    let mut trigger = row()
        .key(format!("dropdown-trigger-{}", id.index()))
        .role("button")
        .label(label.clone())
        .focusable(true)
        .h(height)
        .min_h(height)
        .px(if field { 8.0 } else { 4.0 })
        .items_center()
        .gap(6.0)
        .radius(HARDWARE_RADIUS)
        .fill(if input { p.well } else { p.panel_hi })
        .border(1.0, if open { accent } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            state.toggle_dropdown(id);
        })
        .on_layout(move |state: &mut State, rect: [f32; 4]| {
            state.set_dropdown_anchor(id, rect);
        });
    // Long device and preset names are cut off on the trigger, so the tooltip spells them out.
    trigger = match id {
        DropdownId::SoundPreset => trigger.tooltip_with_note(TooltipId::PresetMenu, value.clone()),
        DropdownId::Skin => trigger.tooltip_with_note(TooltipId::ThemeToggle, value.clone()),
        DropdownId::ModulePreset(_) | DropdownId::DvsMode(_) => {
            trigger.dynamic_tooltip(label, None)
        }
        DropdownId::SampleKit => named_tooltip(trigger, state, label, TooltipId::SamplerBank),
        DropdownId::Output
        | DropdownId::PhonesOutput
        | DropdownId::DeckInput(_)
        | DropdownId::MicInput => {
            named_tooltip(trigger, state, label, TooltipId::AudioSettingsDevice)
        }
    };
    if id == DropdownId::SoundPreset {
        trigger = trigger.justify_center();
        return if state.window_size()[0] < super::FULL_HEADER_WIDTH {
            trigger.child(icon(&super::icons::PRESET, ICON_LG).color(p.muted))
        } else {
            trigger
                .child(super::theme::label("PRESET", 9., 750., p.ink))
                .child(down_chevron(ICON_XS, p.muted))
        };
    }
    if field {
        if let Some(colors) = skin_swatches {
            // The skin face is a palette strip only: no value label and no chevron.
            return trigger
                .justify_center()
                .child(palette_swatches(p, colors, 8.0, 2.0));
        }
        trigger = trigger.justify_between().child(
            super::theme::label(
                &value,
                if input { 11. } else { TYPE_BUTTON },
                if input { 500. } else { 650. },
                if input { p.muted } else { p.ink },
            )
            .truncate()
            .grow(1.0)
            .min_w(0.0),
        );
        if tweaked {
            trigger = trigger.child(icon(&MODIFIED_MARKER, ICON_XS).color(accent));
        }
        trigger.child(chevron(ChevronDirection::Down, ICON_SM, p.muted).shrink_by(0.0))
    } else {
        trigger = trigger.justify_center().child(
            super::theme::label(
                &value,
                if input { 11. } else { TYPE_BUTTON },
                if input { 500. } else { 650. },
                if input { p.muted } else { p.ink },
            )
            .truncate()
            .min_w(0.0),
        );
        if tweaked {
            trigger = trigger.child(icon(&MODIFIED_MARKER, ICON_XS).color(accent));
        }
        trigger
    }
}

fn dropdown_options(state: &State, id: DropdownId) -> Vec<MenuOption> {
    let mut options = Vec::new();
    match id {
        DropdownId::Output => {
            let current = state.settings.output_device.as_deref();
            options.push(MenuOption {
                label: "System Default".to_owned(),
                action: DropdownAction::SelectOutput(0),
                active: current.is_none(),
                swatches: None,
            });
            options.extend(
                state
                    .output_devices
                    .iter()
                    .enumerate()
                    .map(|(index, device)| MenuOption {
                        label: device.name.clone(),
                        action: DropdownAction::SelectOutput(index + 1),
                        active: current == Some(device.name.as_str()),
                        swatches: None,
                    }),
            );
        }
        DropdownId::PhonesOutput => {
            let current = &state.settings.phones_output;
            options.push(MenuOption {
                label: "Off / Split".to_owned(),
                action: DropdownAction::SelectPhonesOutput(PhonesMenuChoice::Off),
                active: current.is_off(),
                swatches: None,
            });
            if state.main_ch34_available {
                options.push(MenuOption {
                    label: "Main Ch 3/4".to_owned(),
                    action: DropdownAction::SelectPhonesOutput(PhonesMenuChoice::MainCh34),
                    active: matches!(current, crate::preset::PhonesOutput::MainCh34),
                    swatches: None,
                });
            }
            options.extend(state.phones_output_devices.iter().enumerate().map(
                |(index, device)| MenuOption {
                    label: device.name.clone(),
                    action: DropdownAction::SelectPhonesOutput(PhonesMenuChoice::Device(index)),
                    active: current.device_name() == Some(device.name.as_str()),
                    swatches: None,
                },
            ));
        }
        DropdownId::DeckInput(deck) => {
            let saved = if deck == 0 {
                state.settings.deck_a_input_device.as_deref()
            } else {
                state.settings.deck_b_input_device.as_deref()
            };
            options.push(MenuOption {
                label: "System Default".to_owned(),
                action: DropdownAction::SelectDeckInput { deck, index: 0 },
                active: saved.is_none(),
                swatches: None,
            });
            options.extend(
                state
                    .input_devices
                    .iter()
                    .enumerate()
                    .map(|(index, device)| MenuOption {
                        label: device.name().to_owned(),
                        action: DropdownAction::SelectDeckInput {
                            deck,
                            index: index + 1,
                        },
                        active: saved == Some(device.name()),
                        swatches: None,
                    }),
            );
        }
        DropdownId::MicInput => {
            let saved = state.settings.mic_input_device.as_deref();
            options.push(MenuOption {
                label: "System Default".to_owned(),
                action: DropdownAction::SelectMicInput(0),
                active: saved.is_none(),
                swatches: None,
            });
            options.extend(
                state
                    .input_devices
                    .iter()
                    .enumerate()
                    .map(|(index, device)| MenuOption {
                        label: device.name().to_owned(),
                        action: DropdownAction::SelectMicInput(index + 1),
                        active: saved == Some(device.name()),
                        swatches: None,
                    }),
            );
        }
        DropdownId::Skin => {
            options.extend(
                Theme::ALL
                    .iter()
                    .enumerate()
                    .map(|(index, theme)| MenuOption {
                        label: theme.label().to_owned(),
                        action: DropdownAction::SelectSkin(index),
                        active: state.settings.theme == *theme,
                        swatches: Some(skin_palette_preview(*theme)),
                    }),
            );
        }
        DropdownId::SampleKit => {
            for (index, &(name, _)) in crate::sample_kit::KITS.iter().enumerate() {
                options.push(MenuOption {
                    label: name.to_owned(),
                    action: DropdownAction::SelectSampleKit(index),
                    active: state.sample_kit == Some(index),
                    swatches: None,
                });
            }
        }
        DropdownId::SoundPreset => {
            options.extend(super::presets::COMMANDS.map(|command| MenuOption {
                label: format!("{command:?}"),
                action: DropdownAction::Preset(command),
                active: false,
                swatches: None,
            }));
            options.extend(
                SOUND_PRESET_LABELS
                    .iter()
                    .enumerate()
                    .map(|(index, label)| MenuOption {
                        label: (*label).to_owned(),
                        action: DropdownAction::SelectSoundPreset(SoundPresetChoice::Factory(
                            index,
                        )),
                        active: state.sound_preset_active
                            == Some(SoundPresetChoice::Factory(index)),
                        swatches: None,
                    }),
            );
            if let Some(name) = &state.user_preset_name {
                options.push(MenuOption {
                    label: if name == "User" {
                        "User".to_owned()
                    } else {
                        format!("User · {name}")
                    },
                    action: DropdownAction::SelectSoundPreset(SoundPresetChoice::User),
                    active: state.sound_preset_active == Some(SoundPresetChoice::User),
                    swatches: None,
                });
            }
        }
        DropdownId::ModulePreset(module) => {
            let active_index = state.module_presets[module.index()];
            let tweaked = state.module_preset_tweaked(module);
            options.extend(module.presets().iter().enumerate().map(|(index, preset)| {
                let active = active_index == Some(index);
                let mut label = preset.name.to_owned();
                if active && tweaked {
                    label.push_str(" *");
                }
                MenuOption {
                    label,
                    action: DropdownAction::SelectModulePreset { module, index },
                    active,
                    swatches: None,
                }
            }));
        }
        DropdownId::DvsMode(deck) => {
            let wanted = state.dvs_settings(deck).mode;
            options.extend(
                [DvsMode::Int, DvsMode::Abs, DvsMode::Rel, DvsMode::Thru].map(|mode| MenuOption {
                    label: dvs_mode_label(mode).to_owned(),
                    action: DropdownAction::SelectDvsMode { deck, mode },
                    active: mode == wanted,
                    swatches: None,
                }),
            );
        }
    }
    options
}

fn dropdown_row(
    state: &State,
    p: &Palette,
    accent: Color,
    id: DropdownId,
    index: usize,
    option: MenuOption,
) -> El {
    let MenuOption {
        label,
        action,
        active,
        swatches,
    } = option;
    let dvs = match (id, action) {
        (DropdownId::DvsMode(deck), DropdownAction::SelectDvsMode { mode, .. }) => {
            Some((deck, mode))
        }
        _ => None,
    };
    let marker = match swatches {
        Some(colors) => palette_swatches(p, colors, 10.0, 2.0),
        None => el()
            .size(6.0, 6.0)
            .radius(3.0)
            .fill(if active { accent } else { p.line })
            .shrink_by(0.0),
    };
    // DVS mode rows are tighter than other menus so `THRU` plus the active dot fits inside the
    // compact 80 px popover with room to spare at 1.0x and 1.5x display scale.
    let (row_px, row_gap) = if dvs.is_some() {
        (6.0, 5.0)
    } else {
        (8.0, 7.0)
    };
    let mut built = row()
        .key(match dvs {
            Some((deck, mode)) => format!("dj-deck-{deck}-dvs-{}", dvs_mode_slug(mode)),
            None => format!("dropdown-row-{}-{index}", id.index()),
        })
        .role("button")
        .label(match dvs {
            Some((_, mode)) => format!("DVS mode {}", dvs_mode_label(mode)),
            None => label.clone(),
        })
        .focusable(true)
        .w_full()
        .h(DROPDOWN_ROW_H)
        .min_h(DROPDOWN_ROW_H)
        .px(row_px)
        .gap(row_gap)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(if active {
            accent.alpha(0.13)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(p.panel_hi)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| state.select_dropdown(action, tx));
    built = match dvs {
        Some((deck, mode)) => built
            .tooltip(dvs_mode_tooltip(mode))
            .learn_press(state, MidiAction::DeckDvsMode { deck, mode }),
        None => built.dynamic_tooltip(label.clone(), None),
    };
    built.child(marker).child(
        super::theme::label(&label, TYPE_BUTTON, 650.0, p.ink)
            .truncate()
            .grow(1.0)
            .min_w(0.0),
    )
}

/// The open hardware menu, if any. The root overlay owns positioning; this only builds the
/// surface and reports the width/height it must reserve for flipping.
pub(crate) fn dropdown_menu(state: &State) -> Option<DropdownMenu> {
    let id = state.dropdown_open()?;
    let p = super::theme::palette(state.settings.theme);
    let accent = dropdown_accent(p, id);
    let options = dropdown_options(state, id);
    let width = dropdown_width(id);
    let height = dropdown_height(options.len());

    let list = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(1.0)
        .scroll(ScrollSpec::default())
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, option)| dropdown_row(state, p, accent, id, index, option)),
        );

    let el = col()
        .w(width)
        .min_w(width)
        .h(height)
        .min_h(height)
        .padding(DROPDOWN_PAD)
        .fill(p.panel_hi)
        .border(1.0, accent)
        .radius(HARDWARE_RADIUS)
        // The padding and gaps between rows are part of the menu, not the scrim behind it.
        .on_background_press(|_: &mut State| {})
        .child(list);

    Some(DropdownMenu { el, width, height })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PendingModal;

    const FRAME: f64 = 1.0 / 60.0;

    /// One mouse-wheel notch as Windows delivers it: Shift turns the points sideways.
    fn notch(up: f32, shift: bool) -> WheelEvent {
        let mods = rune::Mods {
            shift,
            ..Default::default()
        };
        let points = up * 100.0;
        if shift {
            WheelEvent::new(points, 0.0).unrouted_dy(Some(points))
        } else {
            WheelEvent::new(0.0, points)
        }
        .ticks(Some(up))
        .notch(true)
        .mods(mods)
    }

    #[test]
    fn wheel_steps_scale_with_shift_and_clamp() {
        assert_eq!(wheel_notches(&notch(1.0, false)), 1.0);
        assert_eq!(wheel_notches(&notch(-2.0, false)), -2.0);
        assert_eq!(wheel_notches(&notch(1.0, true)), WHEEL_FINE);
        assert_eq!(wheel_notches(&notch(-1.0, true)), -WHEEL_FINE);
        // A touchpad reports points only, and a sideways tilt is not a vertical turn.
        let touchpad = WheelEvent::new(0.0, 50.0).precise(true);
        assert_eq!(wheel_notches(&touchpad), 0.5);
        assert_eq!(wheel_notches(&WheelEvent::new(100.0, 0.0)), 0.0);
        assert_eq!(wheel_notches(&WheelEvent::new(0.0, f32::NAN)), 0.0);

        assert_eq!(wheel_moved(0.99, 0.02, 0.0, 1.0), 1.0);
        assert_eq!(wheel_moved(0.01, -0.02, 0.0, 1.0), 0.0);
        // Away from unity and back lands on 0 dB exactly, not near it.
        let mut position = GAIN_UNITY_FADER;
        for _ in 0..7 {
            position = wheel_moved(position, WHEEL_STEP, 0.0, 1.0);
        }
        for _ in 0..7 {
            position = wheel_moved(position, -WHEEL_STEP, 0.0, 1.0);
        }
        assert_eq!(gain_db_from_fader(position), 0.0);
        assert!(wheel_moved(0.1, -0.1, -8.0, 8.0).is_sign_positive());
    }

    struct Rig(rune::Runtime<State>);

    impl Rig {
        fn new(size: (f32, f32), setup: impl FnOnce(&mut State)) -> Self {
            let mut rt = crate::app().headless_runtime(size, rune::Env::default());
            rt.update(|state, _| setup(state));
            rt.frame(FRAME);
            rt.frame(FRAME);
            Self(rt)
        }

        fn rects(&self) -> std::collections::HashMap<String, [f32; 4]> {
            self.0
                .elements()
                .into_iter()
                .filter_map(|element| Some((element.key?.to_string(), element.rect)))
                .collect()
        }

        fn rect(&self, key: &str) -> [f32; 4] {
            self.rects()
                .remove(key)
                .unwrap_or_else(|| panic!("no {key}"))
        }

        /// Turns the wheel over a control; several events arrive within one frame.
        fn wheel<const N: usize>(&mut self, key: &str, events: [WheelEvent; N]) {
            let [x, y, w, h] = self.rect(key);
            let (x, y) = (x + w * 0.5, y + h * 0.5);
            self.0.pointer_move(x, y);
            // A new gesture picks its own target. Waiting out the last one costs many frames.
            self.0.wheel_began();
            for event in events {
                self.0.wheel_event(event.at(x, y));
            }
            self.0.frame(FRAME);
        }
    }

    #[test]
    fn wheel_moves_each_kind_of_control_through_its_own_law() {
        type Read = fn(&State) -> f32;
        type Law = fn(f32) -> f32;
        let fader: Law = gain_db_to_fader;
        let same: Law = |value| value;
        // key, stored value, value to control position, position moved by one notch
        let controls: [(&str, Read, Law, f32); 6] = [
            (
                "dj-deck-0-gain",
                |s| s.param(ParamId::DECK_GAINS[0]),
                |v| ParamId::DECK_GAINS[0].spec().normalize(v),
                WHEEL_STEP,
            ),
            (
                "fader-0-1",
                |s| s.param(ParamId::BAND_GAINS[0][1]),
                fader,
                WHEEL_STEP,
            ),
            (
                "center-bay-deck-1-volume",
                |s| s.param(ParamId::DECK_GAINS[1]),
                fader,
                WHEEL_STEP,
            ),
            (
                "crossfader",
                |s| s.param(ParamId::CROSSFADER),
                same,
                WHEEL_STEP * 2.0,
            ),
            (
                "dj-deck-1-pitch",
                |s| s.param(ParamId::DECK_PITCHES[1]),
                same,
                0.1,
            ),
            (
                "dj-deck-0-zoom",
                |s| s.deck_wave_zoom_fraction(0),
                same,
                WHEEL_STEP,
            ),
        ];
        let mut rig = Rig::new((1600.0, 960.0), |state| {
            state.library_visible = false;
        });
        for (key, read, position, step) in controls {
            let at = |rig: &Rig| position(read(&rig.0.state));
            let start = at(&rig);
            // Events in one frame each build on the one before.
            rig.wheel(key, [notch(1.0, false), notch(1.0, false)]);
            let up = at(&rig);
            assert!(
                (up - start - step * 2.0).abs() < 1.0e-4,
                "{key}: {start} {up}"
            );
            rig.wheel(key, [notch(-1.0, true)]);
            let fine = at(&rig);
            assert!(
                (up - fine - step * WHEEL_FINE).abs() < 1.0e-4,
                "{key}: {up} {fine}"
            );
            rig.wheel(key, [notch(500.0, false)]);
            let top = at(&rig);
            // Turning on past the limit must not have to be unwound first.
            rig.wheel(key, [notch(1.0, false), notch(-1.0, false)]);
            assert!((top - at(&rig) - step).abs() < 1.0e-4, "{key} comes back");
        }
    }

    /// Mic, FX and LIVE controls. Both high-pass knobs jump between OFF and 20 Hz.
    #[test]
    fn wheel_edits_mic_fx_and_live_knobs_and_steps_high_pass_out_of_off() {
        let mut rig = Rig::new((1600.0, 960.0), |state| {
            state.library_visible = false;
            state.mic_visible = true;
            state.fx_visible = true;
            state.params.set(ParamId::MIC_HPF_HZ, 0.0);
            state.params.set(ParamId::DECK_SOURCES[0], 1.0);
        });
        type Read = fn(&State) -> f32;
        let filters: [(&str, Read); 2] = [
            ("mic-hpf", |s| s.param(ParamId::MIC_HPF_HZ)),
            ("deck-0-live-hpf", |s| s.live_hpf_hz[0]),
        ];
        for (key, read) in filters {
            assert_eq!(read(&rig.0.state), 0.0, "{key}");
            // Even a Shift-fine notch up from OFF steps straight to 20 Hz.
            rig.wheel(key, [notch(1.0, true)]);
            assert_eq!(read(&rig.0.state), 20.0, "{key}");
            rig.wheel(key, [notch(1.0, false)]);
            assert!(read(&rig.0.state) > 20.0, "{key}");
            rig.wheel(key, [notch(-1.0, false), notch(-1.0, false)]);
            assert_eq!(read(&rig.0.state), 0.0, "{key} snaps back to OFF");
        }
        for (key, id) in MIC_AND_FX_KNOBS {
            let before = rig.0.state.param(id);
            let up = if before < id.spec().max { 1.0 } else { -1.0 };
            rig.wheel(key, [notch(up, false)]);
            assert_ne!(rig.0.state.param(id), before, "{key} ignored the wheel");
        }
    }

    const MIC_AND_FX_KNOBS: [(&str, ParamId); 14] = [
        ("mic-gain", ParamId::MIC_GAIN_DB),
        ("mic-hpf", ParamId::MIC_HPF_HZ),
        ("mic-eq-low", ParamId::MIC_EQ_LOW_DB),
        ("mic-eq-high", ParamId::MIC_EQ_HIGH_DB),
        ("mic-talkover-depth", ParamId::MIC_TALKOVER_DEPTH_DB),
        ("mic-talkover-threshold", ParamId::MIC_TALKOVER_THRESHOLD_DB),
        ("mic-echo-send", ParamId::MIC_ECHO_SEND),
        ("mic-reverb-send", ParamId::MIC_REVERB_SEND),
        ("dj-master-mic", ParamId::MIC_GAIN_DB),
        ("echo-saturation", ParamId::ECHO_SATURATION),
        ("echo-to-reverb", ParamId::ECHO_TO_REVERB_SEND),
        ("reverb-pre-delay", ParamId::REVERB_PRE_DELAY_MS),
        ("fx-return-hpf", ParamId::FX_RETURN_HPF_HZ),
        ("fx-return-level", ParamId::FX_RETURN_LEVEL),
    ];

    /// Nothing covers the knobs during MIDI Learn, so every one is tried there. Each other block
    /// is tried on one knob per panel.
    #[test]
    fn wheel_is_ignored_behind_modals_armed_reset_and_midi_learn() {
        type Toggle = fn(&mut State);
        let blocks: [(&str, Toggle, Toggle); 4] = [
            ("MIDI Learn", State::toggle_midi_learn, |s| {
                assert_eq!(s.learn.armed(), None, "the wheel never arms Learn");
                s.toggle_midi_learn();
            }),
            (
                "confirm modal",
                |s| s.ask(PendingModal::Stop),
                |s| s.modal = None,
            ),
            ("editor modal", State::open_smart_crate_modal_create, |s| {
                s.modal = None
            }),
            (
                "armed RESET LIBRARY",
                |s| {
                    s.toggle_hamburger();
                    s.arm_library_reset(true);
                },
                State::close_hamburger,
            ),
        ];
        let mut knobs = vec![("dj-deck-0-gain", ParamId::DECK_GAINS[0])];
        knobs.extend(MIC_AND_FX_KNOBS);
        let mut rig = Rig::new((1600.0, 960.0), |state| {
            state.library_visible = false;
            state.mic_visible = true;
            state.fx_visible = true;
        });
        for (block, open, close) in blocks {
            rig.0.update(|state, _| open(state));
            assert!(rig.0.state.wheel_edits_blocked(), "{block}");
            rig.0.frame(FRAME);
            for &(key, id) in &knobs {
                let before = rig.0.state.param(id);
                let up = if before < id.spec().max { 1.0 } else { -1.0 };
                rig.wheel(key, [notch(up, false)]);
                assert_eq!(rig.0.state.param(id), before, "{key} behind {block}");
            }
            knobs
                .retain(|(key, _)| ["dj-deck-0-gain", "mic-gain", "echo-saturation"].contains(key));
            rig.0.update(|state, _| close(state));
            assert!(!rig.0.state.wheel_edits_blocked(), "{block} closed");
        }
    }

    #[test]
    fn wheel_over_a_knob_never_scrolls_the_console() {
        let mut rig = Rig::new(crate::MIN_WINDOW_SIZE, |state| {
            state.library_visible = false;
            state.fx_visible = true;
            state.sampler_drawer = true;
        });
        let id = ParamId::DECK_GAINS[0];
        let key = "dj-deck-0-gain";
        let resting = rig.rect(key);
        rig.wheel(key, [notch(-1.0, false)]);
        let lowered = rig.0.state.param(id);
        assert!(lowered < 0.0);
        // At its lowest value, or blocked by Learn, the knob still takes the wheel.
        rig.0.update(|state, _| state.params.set(id, id.spec().min));
        rig.wheel(key, [notch(-1.0, false)]);
        rig.0.frame(0.11);
        assert_eq!(rig.rect(key), resting);
        rig.0.update(|state, _| state.toggle_midi_learn());
        rig.0.frame(FRAME);
        let learning = rig.rect(key);
        rig.wheel(key, [notch(-1.0, false)]);
        assert_eq!(rig.rect(key), learning);
        rig.0.update(|state, _| state.toggle_midi_learn());
        rig.0.frame(FRAME);
        // The same wheel beside the knob does scroll, so the check above means something.
        let [x, y, ..] = rig.rect("console-scroll");
        let at = (x + 2.0, y + 2.0);
        rig.0.pointer_move(at.0, at.1);
        rig.0.wheel_began();
        rig.0
            .wheel_event(WheelEvent::new(0.0, -100.0).precise(true).at(at.0, at.1));
        rig.0.frame(FRAME);
        assert!(rig.rect(key)[1] < resting[1]);
    }

    fn rect_inside(child: [f32; 4], parent: [f32; 4], eps: f32) -> bool {
        child[0] >= parent[0] - eps
            && child[1] >= parent[1] - eps
            && child[0] + child[2] <= parent[0] + parent[2] + eps
            && child[1] + child[3] <= parent[1] + parent[3] + eps
    }

    fn rects_overlap(a: [f32; 4], b: [f32; 4], eps: f32) -> bool {
        let x_overlap = a[0] + a[2] > b[0] + eps && b[0] + b[2] > a[0] + eps;
        let y_overlap = a[1] + a[3] > b[1] + eps && b[1] + b[3] > a[1] + eps;
        x_overlap && y_overlap
    }

    #[test]
    fn mic_fx_and_master_layouts_fit_without_overflow_or_overlap_at_min_window_size() {
        // The panel that must hold the controls (the whole window when empty), then the controls.
        let groups: [(&str, &[&str]); 3] = [
            (
                "mic-channel-strip",
                &[
                    "mic-enabled",
                    "mic-capture-badge",
                    "mic-gain",
                    "mic-hpf",
                    "mic-eq-low",
                    "mic-eq-high",
                    "mic-mute",
                    "mic-ptt",
                    "mic-talkover",
                    "mic-talkover-depth",
                    "mic-talkover-threshold",
                    "mic-echo-send",
                    "mic-reverb-send",
                    "mic-level-meter",
                ],
            ),
            (
                "",
                &[
                    "echo-time",
                    "echo-feedback",
                    "echo-tone",
                    "echo-saturation",
                    "echo-mod",
                    "echo-to-reverb",
                    "echo-return",
                    "echo-tap",
                    "echo-sync",
                    "echo-division",
                    "echo-clock-sync",
                    "echo-ping-pong",
                    "reverb-size",
                    "reverb-tone",
                    "reverb-damp",
                    "reverb-return",
                    "reverb-pre-delay",
                    "fx-return-hpf",
                    "fx-return-level",
                    "reverb-type",
                    "fx-return-kill",
                ],
            ),
            (
                "dj-master",
                &[
                    "dj-master-gr",
                    "dj-master-gain",
                    "dj-master-mic",
                    "dj-phones-level",
                    "dj-master-cue-mix",
                    "dj-master-cue-split",
                ],
            ),
        ];
        let (win_w, win_h) = crate::MIN_WINDOW_SIZE;
        let window = [0.0, 0.0, win_w, win_h];
        for layout in [
            crate::preset::LayoutMode::DualDeck,
            crate::preset::LayoutMode::SingleDeck,
        ] {
            for library_visible in [false, true] {
                let case = format!("{layout:?} lib={library_visible}");
                let mut rig = Rig::new(crate::MIN_WINDOW_SIZE, |state| {
                    state.settings.layout = layout;
                    state.library_visible = library_visible;
                    state.mic_visible = true;
                    state.fx_visible = true;
                });
                // Extra frame after layout settles.
                rig.0.frame(FRAME);
                let rects = rig.rects();
                let rect =
                    |key: &str| *rects.get(key).unwrap_or_else(|| panic!("{case}: no {key}"));
                for (panel, keys) in groups {
                    let (bounds, slack) = if panel.is_empty() {
                        (window, 1.0)
                    } else {
                        (rect(panel), 1.5)
                    };
                    assert!(
                        rect_inside(bounds, window, 1.0),
                        "{case}: {panel} {bounds:?} overflowed the window"
                    );
                    for (index, key) in keys.iter().enumerate() {
                        let own = rect(key);
                        assert!(own[2] > 0.0 && own[3] > 0.0, "{case}: {key} collapsed");
                        assert!(
                            rect_inside(own, bounds, slack),
                            "{case}: {key} {own:?} overflowed {panel} {bounds:?}"
                        );
                        for other in &keys[index + 1..] {
                            assert!(
                                !rects_overlap(own, rect(other), 0.5),
                                "{case}: {key} {own:?} overlapped {other} {:?}",
                                rect(other)
                            );
                        }
                    }
                }
            }
        }
    }
}
