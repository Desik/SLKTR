//! Reusable rack controls. These are intentionally local to SLKTR rather than generic
//! rune-kit widgets: the fader and knob gestures are part of the instrument's feel.

use super::theme::{BAND_COLORS, BG, DIM, INK, LEARN, LINE, MUTED, PANEL_HI};
use crate::State;
use crate::audio::Band;
use crate::params::{GAIN_UNITY_FADER, ParamId, gain_db_from_fader, gain_db_to_fader};
use rune::{Color, Cursor, Drag, El, Live, Phase, TextStyle, col, el, text};

pub(crate) fn chip<F>(
    key: &'static str,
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
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .fill(if active { accent } else { PANEL_HI })
        .border(1.0, if active { accent } else { LINE })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(super::theme::label(
            caption,
            10.0,
            750.0,
            if active { BG } else { INK },
        ))
}

pub(crate) fn chip_tx<F>(
    key: &'static str,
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
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .fill(if active { accent } else { PANEL_HI })
        .border(1.0, if active { accent } else { LINE })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| on_press(state, tx))
        .child(super::theme::label(
            caption,
            10.0,
            750.0,
            if active { BG } else { INK },
        ))
}

pub(crate) fn tiny_button<F>(
    key: &'static str,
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
        .py(5.0)
        .radius(4.0)
        .fill(if active { accent } else { PANEL_HI })
        .border(1.0, if active { accent } else { LINE })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(super::theme::label(
            caption,
            9.0,
            700.0,
            if active { BG } else { MUTED },
        ))
}

pub(crate) fn tiny_button_tx<F>(
    key: &'static str,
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
        .py(5.0)
        .radius(4.0)
        .fill(if active { accent } else { PANEL_HI })
        .border(1.0, if active { accent } else { LINE })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| on_press(state, tx))
        .child(super::theme::label(
            caption,
            9.0,
            700.0,
            if active { BG } else { MUTED },
        ))
}

pub(crate) fn momentary_button<F>(
    key: &'static str,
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
        .px(8.0)
        .py(5.0)
        .radius(4.0)
        .fill(if active { accent } else { PANEL_HI })
        .border(1.0, if active { accent } else { LINE })
        .cursor(Cursor::Pointer)
        .on_drag(
            move |state: &mut State, drag: &mut Drag, _| match drag.phase {
                Phase::Down => on_change(state, true),
                Phase::Up => on_change(state, false),
                Phase::Move => {}
            },
        )
        .child(super::theme::label(
            caption,
            9.0,
            700.0,
            if active { BG } else { MUTED },
        ))
}

#[allow(clippy::too_many_arguments)]
fn knob(
    state: &State,
    key: &'static str,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
    width: f32,
    caption_size: f32,
    value_size: f32,
    stacked: bool,
) -> El {
    let spec = id.spec();
    let value = state.param(id);
    let fraction = spec.normalize(value);
    let angle = -2.356 + fraction * 4.712;
    let radius = size * 0.5;
    let pointer_height = radius - 7.0;
    let dot = (size * 0.09).clamp(2.5, 4.0);
    let learning = state.learn.armed() == Some(id);
    let accent = if learning { LEARN } else { accent };

    let pointer = el()
        .absolute(radius - 1.5, 7.0)
        .size(3.0, pointer_height.max(4.0))
        .radius(1.5)
        .fill(accent)
        .origin(0.5, 1.0)
        .rotate(angle);

    let dial = el()
        .size(size, size)
        .radius(radius)
        .fill(PANEL_HI)
        .border(
            if learning { 2.0 } else { 1.5 },
            if learning { LEARN } else { LINE },
        )
        .child(pointer)
        .child(
            el().absolute(radius - dot * 0.5, radius - dot * 0.5)
                .size(dot, dot)
                .radius(dot * 0.5)
                .fill(accent),
        );

    let root = if stacked { col().gap(1.0) } else { el() };
    root.key(key)
        .role("slider")
        .label(caption)
        .focusable(true)
        .w(width)
        .items_center()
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
            col()
                .items_center()
                .gap(1.0)
                .child(
                    super::theme::label(caption, caption_size, 700.0, MUTED)
                        .truncate()
                        .max_w(width),
                )
                .child(super::theme::mono(
                    spec.format(value),
                    value_size,
                    600.0,
                    DIM,
                )),
        )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn param_knob(
    state: &State,
    key: &'static str,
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
        (size + 20.0).max(60.0),
        8.5,
        8.0,
        false,
    )
}

/// A tighter knob for dense rack rows. Still draggable and double-click resettable.
pub(crate) fn compact_knob(
    state: &State,
    key: &'static str,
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
        (size + 12.0).max(44.0),
        7.0,
        6.8,
        false,
    )
}

/// A compact knob with its caption and value under the dial, for crowded aux rows.
pub(crate) fn stacked_knob(
    state: &State,
    key: &'static str,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
) -> El {
    knob(state, key, caption, id, accent, size, 44.0, 6.5, 6.5, true)
}

pub(crate) fn band_fader(state: &State, index: usize) -> El {
    let value = state.param(ParamId::BAND_GAIN[index]);
    let fraction = gain_db_to_fader(value);
    let travel = 300.0;
    let fill_height = fraction * travel;
    let learning = state.learn.armed() == Some(ParamId::BAND_GAIN[index]);
    let accent = if learning { LEARN } else { BAND_COLORS[index] };
    let meter: Live<f32> = state.live_meters[index].clone();
    let unity_y = travel * (1.0 - GAIN_UNITY_FADER);

    let track = el()
        .absolute(24.0, 0.0)
        .size(8.0, travel)
        .radius(4.0)
        .fill(Color { a: 0.55, ..DIM });

    let fill = el()
        .absolute(24.0, travel - fill_height)
        .size(8.0, fill_height.max(1.0))
        .radius(4.0)
        .fill(accent);

    let handle = el()
        .absolute(13.0, (travel - fill_height - 7.0).max(0.0))
        .size(30.0, 14.0)
        .radius(7.0)
        .fill(INK)
        .border(2.0, accent);

    let unity_mark = el()
        .absolute(34.0, unity_y)
        .w(18.0)
        .h(1.0)
        .fill(INK.alpha(0.55));

    let unity_label = el().absolute(43.5, (unity_y - 9.0).max(0.0)).w(13.0).child(
        text("0dB")
            .font(TextStyle::new(6.5, 650.0))
            .color(INK.alpha(0.55)),
    );

    let meter_bar = el()
        .pin(None, None, Some(8.0), Some(0.0))
        .w(4.0)
        .radius(2.0)
        .fill(accent.alpha(0.55))
        .live_height(&meter);

    el().key(format!("fader-{index}"))
        .role("slider")
        .label(format!("{} gain", Band::ALL[index].label()))
        .focusable(true)
        .size(56.0, travel)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = gain_db_to_fader(state.param(ParamId::BAND_GAIN[index]));
            }
            let next_position = (drag.data - drag.dy / travel).clamp(0.0, 1.0);
            let next_db = gain_db_from_fader(next_position);
            state.set_param(ParamId::BAND_GAIN[index], next_db);
        })
        .on_double_press(move |state: &mut State| {
            state.set_param(ParamId::BAND_GAIN[index], 0.0);
        })
        .child(track)
        .child(fill)
        .child(handle)
        .child(unity_mark)
        .child(unity_label)
        .child(meter_bar)
}
