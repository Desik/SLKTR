//! Compact source bar: deck transport and live input controls.

use super::controls::{chip, param_knob};
use super::theme::{AMBER, DIM, GREEN, INK, LINE, MUTED, PANEL, RED, label};
use crate::State;
use crate::params::ParamId;
use rune::{Cursor, El, TextStyle, col, el, row, text};

fn device_chip(state: &State) -> El {
    let name = state.input_device_name();
    el().key("input-device")
        .role("button")
        .label(format!("Input device: {name}"))
        .focusable(true)
        .px(8.0)
        .py(5.0)
        .radius(4.0)
        .fill(PANEL)
        .border(1.0, LINE)
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.cycle_input_device())
        .child(label(&name, 9.0, 600.0, INK).truncate().max_w(120.0))
}

pub(crate) fn source_bar(state: &State) -> El {
    let input_on = state.params.get_bool(ParamId::INPUT_ENABLED);
    let ab_on = state.params.get_bool(ParamId::DECK_LOOP_AB);

    row()
        .w_full()
        .h(54.0)
        .px(10.0)
        .gap(12.0)
        .items_center()
        .fill(PANEL)
        .border(1.0, LINE)
        .radius(10.0)
        .child(label("DECK", 8.5, 700.0, MUTED))
        .child(param_knob(
            state,
            "deck-gain",
            "GAIN",
            ParamId::DECK_GAIN,
            GREEN,
            34.0,
        ))
        .child(param_knob(
            state,
            "deck-pitch",
            "PITCH",
            ParamId::DECK_PITCH,
            AMBER,
            34.0,
        ))
        .child(chip("cue-set", "SET CUE", false, AMBER, |state| {
            state.set_cue()
        }))
        .child(chip("cue-jump", "CUE", false, AMBER, |state| {
            state.jump_to_cue()
        }))
        .child(chip("loop-a", "A", false, GREEN, |state| {
            state.set_loop_a()
        }))
        .child(chip("loop-b", "B", false, GREEN, |state| {
            state.set_loop_b()
        }))
        .child(chip("loop-ab", "A/B", ab_on, GREEN, |state| {
            state.toggle_loop_ab()
        }))
        .child(el().w(1.0).h(28.0).fill(LINE))
        .child(label("INPUT", 8.5, 700.0, MUTED))
        .child(chip(
            "input-enable",
            if input_on { "INPUT ON" } else { "INPUT OFF" },
            input_on,
            if input_on { RED } else { GREEN },
            |state| state.toggle_input(),
        ))
        .child(device_chip(state))
        .child(param_knob(
            state,
            "input-gain",
            "GAIN",
            ParamId::INPUT_GAIN,
            GREEN,
            34.0,
        ))
        .child(
            col()
                .gap(1.0)
                .child(
                    text(state.input_status.as_str())
                        .key("input-status")
                        .font(TextStyle::new(7.5, 550.0))
                        .color(if input_on { MUTED } else { DIM })
                        .truncate()
                        .max_w(150.0),
                )
                .child(
                    text("UR 0 · OR 0")
                        .key("input-stats")
                        .font(TextStyle::new(7.0, 500.0).mono().features("'tnum' 1"))
                        .color(DIM)
                        .live_text(&state.live_input_stats),
                ),
        )
}
