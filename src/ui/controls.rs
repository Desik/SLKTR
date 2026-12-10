//! Reusable rack controls. These are intentionally local to SLKTR rather than generic
//! rune-kit widgets: the fader and knob gestures are part of the instrument's feel.
//!
//! Every control is matte hardware: sharp housings, a single silkscreen hairline and a
//! backlit LED only when the control is active.

use super::theme::{HARDWARE_RADIUS, Palette};
use crate::State;
use crate::audio::Band;
use crate::params::{GAIN_UNITY_FADER, ParamId, gain_db_from_fader, gain_db_to_fader};
use rune::{Color, Cursor, Drag, El, Live, Phase, TextStyle, col, el, text};

fn button_label(p: &Palette, caption: &'static str, active: bool, size: f32) -> El {
    super::theme::label(caption, size, 750.0, if active { p.bg } else { p.muted })
}

pub(crate) fn chip<F>(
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
        .px(8.0)
        .py(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(button_label(p, caption, active, 8.5))
}

pub(crate) fn chip_tx<F>(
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
        .px(8.0)
        .py(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| on_press(state, tx))
        .child(button_label(p, caption, active, 8.5))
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
        .px(6.0)
        .py(3.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(button_label(p, caption, active, 8.0))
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
        .px(5.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(button_label(p, caption, active, 7.5))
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
        .px(5.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| on_press(state, tx))
        .child(button_label(p, caption, active, 7.5))
}

/// A selector: matte housing with a coloured legend, never a lamp until it opens a menu.
pub(crate) fn selector<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption.to_owned())
        .focusable(true)
        .px(6.0)
        .py(3.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(super::theme::label(caption, 8.0, 750.0, accent))
}

pub(crate) fn momentary_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_change: F,
) -> El
where
    F: Fn(&mut State, bool) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(6.0)
        .py(3.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_drag(
            move |state: &mut State, drag: &mut Drag, _| match drag.phase {
                Phase::Down => on_change(state, true),
                Phase::Up => on_change(state, false),
                Phase::Move => {}
            },
        )
        .child(button_label(p, caption, active, 8.0))
}

/// The one vertical gap every knob uses between its ring, silkscreen caption and value
/// readout. Keeping this in one place makes every knob size share the same rhythm.
const KNOB_LABEL_GAP: f32 = 2.0;

#[allow(clippy::too_many_arguments)]
fn knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
    width: f32,
    caption_size: f32,
    value_size: f32,
    bright_value: bool,
) -> El {
    let p = super::theme::palette(state.settings.theme);
    let spec = id.spec();
    let value = state.param(id);
    let fraction = spec.normalize(value);
    let angle = -2.356 + fraction * 4.712;
    let radius = size * 0.5;
    let pointer_height = radius - 6.0;
    let dot = (size * 0.09).clamp(2.0, 3.5);
    let learning = state.learn.armed() == Some(id);
    let accent = if learning { p.learn } else { accent };

    let pointer = el()
        .absolute(radius - 1.25, 5.0)
        .size(2.5, pointer_height.max(4.0))
        .radius(1.0)
        .fill(accent)
        .origin(0.5, 1.0)
        .rotate(angle);

    let dial = el()
        .size(size, size)
        .radius(radius)
        .fill(p.panel_hi)
        .border(
            if learning { 2.0 } else { 1.0 },
            if learning { p.learn } else { p.line },
        )
        .child(pointer)
        .child(
            el().absolute(radius - dot * 0.5, radius - dot * 0.5)
                .size(dot, dot)
                .radius(dot * 0.5)
                .fill(accent),
        );

    col()
        .key(key)
        .role("slider")
        .label(caption)
        .focusable(true)
        .w(width)
        .items_center()
        .gap(KNOB_LABEL_GAP)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = fraction;
            }
            let next = (drag.data - drag.dy / 150.0).clamp(0.0, 1.0);
            state.set_param(id, spec.denormalize(next));
        })
        .on_double_press(move |state: &mut State| {
            state.set_param(id, spec.default);
        })
        .child(dial)
        .child(
            super::theme::label(caption, caption_size, 700.0, p.muted)
                .truncate()
                .max_w(width),
        )
        .child(super::theme::mono(
            spec.format(value),
            value_size,
            600.0,
            if bright_value { p.muted } else { p.dim },
        ))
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
        (size + 24.0).max(68.0),
        8.0,
        7.5,
        false,
    )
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
        (size + 14.0).max(46.0),
        7.0,
        6.6,
        false,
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
        (size + 12.0).max(40.0),
        6.5,
        6.4,
        false,
    )
}

/// The smallest knob, for the global utility bar. The 40 pt bar leaves only 30 pt of inner
/// height, so the ring is 17 pt and the caption/value keep the standard two-point rhythm;
/// the whole column then clears the top and bottom silkscreen by just over two points. The
/// value uses the brighter muted tone so the dB readout still reads at this size.
pub(crate) fn mini_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
) -> El {
    knob(state, key, caption, id, accent, 17.0, 34.0, 5.8, 5.8, true)
}

/// Fallback drag sensitivity for a band fader. The live meter is published on a 0..200 point
/// scale, so the LED ladder is bottom-anchored in its well.
pub(crate) const BAND_FADER_TRAVEL: f32 = 200.0;

pub(crate) fn band_fader(state: &State, deck: usize, index: usize) -> El {
    let p = super::theme::palette(state.settings.theme);
    let id = ParamId::BAND_GAINS[deck][index];
    let value = state.param(id);
    let fraction = gain_db_to_fader(value);
    let learning = state.learn.armed() == Some(id);
    let accent = if learning {
        p.learn
    } else {
        p.band_colors[index]
    };
    let meter: Live<f32> = if deck == 0 {
        state.live_meters[index].clone()
    } else {
        state.live_meters_b[index].clone()
    };

    let track = el()
        .absolute(16.0, 0.0)
        .w(10.0)
        .h_full()
        .fill(p.well)
        .border(1.0, p.line);

    let fill = col()
        .absolute(17.0, 0.0)
        .w(8.0)
        .h_full()
        .justify_end()
        .child(
            el().w_full()
                .h_frac(fraction.max(0.004))
                .fill(accent.alpha(0.72))
                .child(
                    el().absolute(-9.0, -5.0)
                        .size(28.0, 10.0)
                        .fill(p.panel_hi)
                        .border(1.0, accent),
                ),
        );

    let unity_mark = col()
        .absolute(26.0, 0.0)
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
        .absolute(41.0, 0.0)
        .w(13.0)
        .h_full()
        .justify_end()
        .child(
            col()
                .w_full()
                .h_frac(GAIN_UNITY_FADER)
                .justify_start()
                .child(text("0dB").font(TextStyle::new(5.4, 650.0)).color(p.muted)),
        );

    let meter_well = el()
        .absolute(34.0, 0.0)
        .w(6.0)
        .h_full()
        .fill(p.well)
        .border(1.0, p.line);

    let meter_bar = el()
        .pin(None, None, Some(16.0), Some(1.0))
        .w(4.0)
        .fill(accent.alpha(0.78))
        .live_height(&meter);

    el().key(format!("fader-{deck}-{index}"))
        .role("slider")
        .label(format!(
            "Deck {} {} gain",
            if deck == 0 { "A" } else { "B" },
            Band::ALL[index].label()
        ))
        .focusable(true)
        .w(54.0)
        .grow(1.0)
        .min_h(96.0)
        .cursor(Cursor::Pointer)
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
        .on_double_press(move |state: &mut State| {
            state.set_param(id, 0.0);
        })
        .child(track)
        .child(fill)
        .child(unity_mark)
        .child(unity_label)
        .child(meter_well)
        .child(meter_bar)
}
