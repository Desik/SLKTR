//! Sample pad grid, selected-pad controls and recording controls.

use super::actions::choose_sample;
use super::controls::{chip, chip_tx, stacked_knob, tiny_button};
use super::theme::{
    HARDWARE_RADIUS, TYPE_META, TYPE_PANEL_TITLE, TYPE_VALUE, label, mono, palette, panel_col,
};
use crate::State;
use crate::params::ParamId;
use rune::{Cursor, El, Live, col, el, row};

fn sample_pad(state: &State, index: usize) -> El {
    let p = palette(state.settings.theme);
    let name = state.sample_names[index].as_str();
    let loaded = !name.is_empty();
    let loading = state.sample_loading[index];
    let selected = state.selected_pad == index;
    let accent = p.band_colors[index % p.band_colors.len()];
    let meter: Live<f32> = state.live_pad_meters[index].clone();

    el().key(format!("sample-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .h(54.0)
        .radius(HARDWARE_RADIUS)
        .padding(6.0)
        .fill(if selected {
            accent.alpha(0.13)
        } else if loaded {
            p.panel_hi
        } else {
            p.well
        })
        .border(1.0, if selected || loaded { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.select_and_trigger_sample(index))
        .child(
            col()
                .w_full()
                .gap(2.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(mono(format!("{:02}", index + 1), TYPE_VALUE, 700.0, accent))
                        .child(if loading {
                            label("LOAD", TYPE_META, 750.0, p.amber)
                        } else if selected {
                            label("EDIT", TYPE_META, 750.0, accent)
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
                        TYPE_META,
                        550.0,
                        if loaded || loading { p.ink } else { p.dim },
                    )
                    .truncate()
                    .max_w(140.0),
                )
                .child(
                    el().w_full()
                        .h(4.0)
                        .fill(p.well)
                        .child(el().h(4.0).w(1.0).fill(accent).live_width(&meter)),
                ),
        )
}

pub(crate) fn sampler_panel(state: &State) -> El {
    let p = palette(state.settings.theme);
    let pads = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(5.0)
        .children((0..8).map(|index| sample_pad(state, index)));

    let selected = state.selected_pad;
    let through = state.params.get_bool(ParamId::SAMPLER_THROUGH_KILLS);
    let selected_name = state.selected_pad_name();

    // One fixed header row: the title group, the knob rings and the pad buttons all share
    // the same 28 pt centreline. The captions and values hang below it, and the row's
    // 58 pt height plus the 8 pt gap keeps the pad grid's top/bottom paddings equal.
    const HEADER_HEIGHT: f32 = 58.0;
    const RING_HEIGHT: f32 = 28.0;

    panel_col(p)
        .w_full()
        .h(136.0)
        .padding(8.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .h(HEADER_HEIGHT)
                .items_start()
                .justify_between()
                .child(
                    row()
                        .h(RING_HEIGHT)
                        .items_center()
                        .gap(7.0)
                        .child(label("SAMPLE PLAYER", TYPE_PANEL_TITLE, 750.0, p.ink))
                        .child(mono(
                            format!("PAD {:02}", selected + 1),
                            TYPE_VALUE,
                            700.0,
                            p.green,
                        ))
                        .child(
                            label(
                                if selected_name.is_empty() {
                                    "empty"
                                } else {
                                    selected_name
                                },
                                TYPE_META,
                                550.0,
                                if selected_name.is_empty() {
                                    p.dim
                                } else {
                                    p.muted
                                },
                            )
                            .truncate()
                            .max_w(120.0),
                        )
                        .child(tiny_button(
                            p,
                            "sampler-routing",
                            if through { "THRU KILLS" } else { "DIRECT" },
                            through,
                            p.amber,
                            |state| state.toggle_sampler_through_kills(),
                        )),
                )
                .child(
                    row()
                        .items_start()
                        .gap(5.0)
                        .child(stacked_knob(
                            state,
                            "pad-gain",
                            "GAIN",
                            ParamId::SAMPLE_GAIN[selected],
                            p.green,
                            26.0,
                        ))
                        .child(stacked_knob(
                            state,
                            "pad-echo",
                            "ECHO",
                            ParamId::SAMPLE_ECHO_SEND[selected],
                            p.green,
                            26.0,
                        ))
                        .child(stacked_knob(
                            state,
                            "pad-verb",
                            "VERB",
                            ParamId::SAMPLE_REVERB_SEND[selected],
                            p.violet,
                            26.0,
                        ))
                        .child(
                            row()
                                .h(RING_HEIGHT)
                                .items_center()
                                .gap(5.0)
                                .child(chip_tx(
                                    p,
                                    "load-pad",
                                    "LOAD PAD",
                                    false,
                                    p.green,
                                    |state, tx| choose_sample(tx, state.selected_pad),
                                ))
                                .child(chip(p, "clear-pad", "CLEAR", false, p.red, |state| {
                                    state.clear_sample(state.selected_pad)
                                })),
                        ),
                ),
        )
        .child(pads)
}
