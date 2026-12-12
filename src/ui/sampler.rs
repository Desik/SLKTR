//! Sample pad grid, selected-pad controls and recording controls.

use super::actions::choose_sample;
use super::controls::{chip, chip_tx, inline_knob, tiny_button};
use super::learn::LearnControl;
use super::theme::{
    HARDWARE_RADIUS, TYPE_META, TYPE_PANEL_TITLE, TYPE_VALUE, label, mono, palette, panel_col,
};
use crate::State;
use crate::drop_files::{DropTarget, accepts_audio_file};
use crate::midi::mapping::MidiAction;
use crate::params::ParamId;
use rune::{Cursor, El, Live, col, el, row};
use std::path::PathBuf;

fn sample_pad(state: &State, index: usize) -> El {
    let p = palette(state.settings.theme);
    let name = state.sample_names[index].as_str();
    let loaded = !name.is_empty();
    let loading = state.sample_loading[index];
    let selected = state.selected_pad == index;
    let accent = p.band_colors[index % p.band_colors.len()];
    let meter: Live<f32> = state.live_pad_meters[index].clone();
    let drop_hover = state.drag_hover_target(DropTarget::SamplePad(index));

    el().key(format!("sample-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(54.0)
        .radius(HARDWARE_RADIUS)
        .padding(6.0)
        .fill(if drop_hover {
            accent.alpha(0.22)
        } else if selected {
            accent.alpha(0.13)
        } else if loaded {
            p.panel_hi
        } else {
            p.well
        })
        .border(
            if drop_hover { 2.0 } else { 1.0 },
            if drop_hover || selected || loaded {
                accent
            } else {
                p.line
            },
        )
        .learn_area(super::learn::selection(
            state,
            MidiAction::TriggerPad(index),
        ))
        .accepts_drag(|_: &State, paths: &[PathBuf]| {
            paths.iter().any(|path| accepts_audio_file(path))
        })
        .on_drop_files(
            move |state: &mut State, paths: &[PathBuf], _: &mut rune::Tx| {
                state.handle_file_drop(DropTarget::SamplePad(index), paths);
            },
        )
        .on_drop_rejected(
            move |state: &mut State, paths: &[PathBuf], _: &mut rune::Tx| {
                state.handle_rejected_drop(DropTarget::SamplePad(index), paths);
            },
        )
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut rune::Tx| {
            state.set_drag_hover(DropTarget::SamplePad(index), over);
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.select_and_trigger_sample(index))
        .learn_arm(state, MidiAction::TriggerPad(index))
        .child(
            col()
                .w_full()
                .h_full()
                .gap(2.0)
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(mono(format!("{:02}", index + 1), TYPE_VALUE, 700.0, accent))
                        .child(if selected {
                            label("EDIT", TYPE_META, 750.0, accent)
                        } else {
                            el().size(0.0, 0.0)
                        }),
                )
                .child(
                    label(
                        if loading {
                            "LOADING…"
                        } else if loaded {
                            name
                        } else {
                            "+  DROP SAMPLE"
                        },
                        TYPE_META,
                        550.0,
                        if loading {
                            p.amber
                        } else if loaded {
                            p.ink
                        } else {
                            p.muted
                        },
                    )
                    .truncate()
                    .w_full(),
                )
                .child(el().grow(1.0).min_h(0.0))
                .child(if loaded && !loading {
                    el().w_full()
                        .h(4.0)
                        .fill(p.panel_hi)
                        .child(el().h(4.0).w(1.0).fill(accent).live_width(&meter))
                } else {
                    el().h(4.0)
                }),
        )
}

pub(crate) fn sampler_panel(state: &State, extra_height: f32) -> El {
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

    // One tight 28 pt header row: identity, inline-labelled pad sends and pad actions share
    // the same centreline. The pad grid sits immediately below with no dead vertical band.
    const HEADER_HEIGHT: f32 = 28.0;
    const KNOB: f32 = 24.0;

    panel_col(p)
        .w_full()
        .h(104.0 + extra_height)
        .min_h(104.0)
        .padding(8.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .h(HEADER_HEIGHT)
                .min_h(HEADER_HEIGHT)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .items_start()
                        .justify_center()
                        .child(
                            row()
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
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .items_center()
                        .justify_center()
                        .child(
                            row()
                                .items_center()
                                .gap(7.0)
                                .child(inline_knob(
                                    state,
                                    "pad-gain",
                                    "GAIN",
                                    ParamId::SAMPLE_GAIN[selected],
                                    p.green,
                                    KNOB,
                                ))
                                .child(el().w(1.0).h(16.0).fill(p.line))
                                .child(inline_knob(
                                    state,
                                    "pad-echo",
                                    "ECHO",
                                    ParamId::SAMPLE_ECHO_SEND[selected],
                                    p.green,
                                    KNOB,
                                ))
                                .child(el().w(1.0).h(16.0).fill(p.line))
                                .child(inline_knob(
                                    state,
                                    "pad-verb",
                                    "VERB",
                                    ParamId::SAMPLE_REVERB_SEND[selected],
                                    p.violet,
                                    KNOB,
                                )),
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .items_end()
                        .justify_center()
                        .child(
                            row()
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
