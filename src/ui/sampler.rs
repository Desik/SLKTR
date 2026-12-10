//! Sample pad grid, selected-pad controls and recording controls.

use super::actions::choose_sample;
use super::controls::{chip, chip_tx, stacked_knob, tiny_button};
use super::theme::{
    AMBER, BAND_COLORS, BG, DIM, GREEN, INK, LINE, MUTED, PANEL_HI, RED, VIOLET, label, mono,
    panel_col,
};
use crate::State;
use crate::params::ParamId;
use rune::{Color, Cursor, El, Live, col, el, row};

fn sample_pad(state: &State, index: usize) -> El {
    let name = state.sample_names[index].as_str();
    let loaded = !name.is_empty();
    let loading = state.sample_loading[index];
    let selected = state.selected_pad == index;
    let accent = BAND_COLORS[index % BAND_COLORS.len()];
    let meter: Live<f32> = state.live_pad_meters[index].clone();

    el().key(format!("sample-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .h(48.0)
        .radius(7.0)
        .padding(6.0)
        .fill(if selected {
            Color { a: 0.10, ..accent }
        } else if loaded {
            PANEL_HI
        } else {
            BG
        })
        .border(
            if selected { 2.0 } else { 1.0 },
            if selected || loaded { accent } else { LINE },
        )
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.select_and_trigger_sample(index))
        .child(
            col()
                .gap(2.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(mono(format!("{:02}", index + 1), 8.5, 700.0, accent))
                        .child(if loading {
                            label("LOAD", 7.0, 750.0, AMBER)
                        } else if selected {
                            label("EDIT", 7.0, 750.0, accent)
                        } else {
                            el().size(0.0, 0.0)
                        }),
                )
                .child(
                    label(
                        if loading {
                            "loading…"
                        } else if loaded {
                            name
                        } else {
                            "empty"
                        },
                        9.0,
                        550.0,
                        if loaded || loading { INK } else { DIM },
                    )
                    .truncate()
                    .max_w(102.0),
                )
                .child(
                    el().w_full()
                        .h(3.0)
                        .radius(1.5)
                        .fill(Color { a: 0.55, ..DIM })
                        .child(
                            el().h_full()
                                .w(1.0)
                                .radius(1.5)
                                .fill(accent)
                                .live_width(&meter),
                        ),
                ),
        )
}

pub(crate) fn sampler_panel(state: &State) -> El {
    let pads = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(6.0)
        .children((0..8).map(|index| sample_pad(state, index)));

    let selected = state.selected_pad;
    let through = state.params.get_bool(ParamId::SAMPLER_THROUGH_KILLS);
    let selected_name = state.selected_pad_name();

    panel_col()
        .w_full()
        .h(112.0)
        .padding(10.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    row()
                        .gap(8.0)
                        .items_center()
                        .child(label("SAMPLE PLAYER", 11.0, 750.0, INK))
                        .child(mono(format!("PAD {:02}", selected + 1), 8.5, 700.0, GREEN))
                        .child(
                            label(
                                if selected_name.is_empty() {
                                    "empty"
                                } else {
                                    selected_name
                                },
                                8.5,
                                550.0,
                                if selected_name.is_empty() { DIM } else { MUTED },
                            )
                            .truncate()
                            .max_w(110.0),
                        )
                        .child(tiny_button(
                            "sampler-routing",
                            if through { "THRU KILLS" } else { "DIRECT" },
                            through,
                            AMBER,
                            |state| state.toggle_sampler_through_kills(),
                        )),
                )
                .child(super::presets::preset_strip(state))
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(stacked_knob(
                            state,
                            "pad-gain",
                            "GAIN",
                            ParamId::SAMPLE_GAIN[selected],
                            GREEN,
                            24.0,
                        ))
                        .child(stacked_knob(
                            state,
                            "pad-echo",
                            "ECHO",
                            ParamId::SAMPLE_ECHO_SEND[selected],
                            GREEN,
                            24.0,
                        ))
                        .child(stacked_knob(
                            state,
                            "pad-verb",
                            "VERB",
                            ParamId::SAMPLE_REVERB_SEND[selected],
                            VIOLET,
                            24.0,
                        ))
                        .child(chip_tx(
                            "load-pad",
                            "LOAD PAD",
                            false,
                            GREEN,
                            |state, tx| choose_sample(tx, state.selected_pad),
                        ))
                        .child(chip("clear-pad", "CLEAR", false, RED, |state| {
                            state.clear_sample(state.selected_pad)
                        }))
                        .child(chip_tx(
                            "record",
                            if state.recording { "STOP REC" } else { "REC" },
                            state.recording,
                            RED,
                            |state, tx| state.toggle_recording(tx),
                        )),
                ),
        )
        .child(pads)
}
