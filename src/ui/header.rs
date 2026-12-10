//! Slim global utility bar: identity and layout, live input, sound presets, skin, crate,
//! MIDI learn and recording.

use super::controls::{chip_tx, dense_chip, mini_knob, selector};
use super::theme::{HARDWARE_RADIUS, Palette, label, palette, panel_col};
use crate::State;
use crate::params::ParamId;
use crate::preset::LayoutMode;
use rune::{Cursor, El, TextStyle, col, el, row, text};

fn version_badge(p: &Palette) -> El {
    el().px(4.0)
        .py(1.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .child(label("0.2.0", 6.8, 800.0, p.amber))
}

fn layout_toggle(p: &Palette, state: &State) -> El {
    let single = state.settings.layout == LayoutMode::SingleDeck;
    row()
        .gap(2.0)
        .items_center()
        .child(dense_chip(
            p,
            "layout-single",
            "1 DECK",
            single,
            p.deck_a,
            |state| {
                if state.settings.layout != LayoutMode::SingleDeck {
                    state.set_layout(LayoutMode::SingleDeck);
                }
            },
        ))
        .child(dense_chip(
            p,
            "layout-dual",
            "2 DECK",
            !single,
            p.deck_b,
            |state| {
                if state.settings.layout != LayoutMode::DualDeck {
                    state.set_layout(LayoutMode::DualDeck);
                }
            },
        ))
}

fn brand(p: &Palette, state: &State) -> El {
    row()
        .gap(6.0)
        .items_center()
        .child(el().w(3.0).h(17.0).fill(p.green))
        .child(
            text("SLKTR")
                .font(TextStyle::new(14.0, 850.0).tracking(0.8))
                .color(p.ink),
        )
        .child(version_badge(p))
        .child(layout_toggle(p, state))
}

fn device_chip(p: &Palette, state: &State) -> El {
    let name = state.input_device_name();
    el().key("input-device")
        .role("button")
        .label(format!("Input device: {name}"))
        .focusable(true)
        .px(5.0)
        .py(3.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.cycle_input_device())
        .child(label(&name, 7.0, 600.0, p.muted).truncate().max_w(92.0))
}

fn route_chip(p: &Palette, state: &State) -> El {
    let routing = state.params.get_choice(ParamId::INPUT_ROUTING).min(2);
    let caption = ["THRU", "A", "B"][routing];
    el().key("input-routing")
        .role("button")
        .label(format!("Live input routing: {caption}"))
        .focusable(true)
        .px(5.0)
        .py(3.0)
        .radius(HARDWARE_RADIUS)
        .fill(if routing == 0 {
            p.panel_hi
        } else {
            p.blue.alpha(0.18)
        })
        .border(1.0, if routing == 0 { p.line } else { p.blue })
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.cycle_input_routing())
        .child(label(
            caption,
            7.5,
            750.0,
            if routing == 0 { p.muted } else { p.blue },
        ))
}

fn input_cluster(p: &Palette, state: &State) -> El {
    let on = state.params.get_bool(ParamId::INPUT_ENABLED);
    row()
        .items_center()
        .gap(4.0)
        .child(label("IN", 6.5, 800.0, p.dim))
        .child(dense_chip(
            p,
            "input-enable",
            if on { "ON" } else { "OFF" },
            on,
            p.green,
            |state| state.toggle_input(),
        ))
        .child(device_chip(p, state))
        .child(mini_knob(
            state,
            "input-gain",
            "GAIN",
            ParamId::INPUT_GAIN,
            p.green,
        ))
        .child(label("ROUTE", 6.0, 750.0, p.dim))
        .child(route_chip(p, state))
        .child(
            col()
                .gap(0.0)
                .child(
                    text("UR 0 · OR 0")
                        .key("input-stats")
                        .font(TextStyle::new(6.8, 700.0).mono().features("'tnum' 1"))
                        .color(if on { p.ink } else { p.muted })
                        .truncate()
                        .max_w(96.0)
                        .live_text(&state.live_input_stats),
                )
                .child(
                    text(state.input_status.as_str())
                        .key("input-status")
                        .font(TextStyle::new(5.8, 500.0))
                        .color(p.dim)
                        .truncate()
                        .max_w(82.0),
                ),
        )
}

fn rule(p: &Palette) -> El {
    el().w(1.0).h(20.0).fill(p.line)
}

pub(crate) fn header(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p).w_full().h(40.0).padding(5.0).child(
        row()
            .w_full()
            .h_full()
            .items_center()
            .gap(6.0)
            .child(brand(p, state))
            .child(rule(p))
            .child(input_cluster(p, state))
            .child(el().grow(1.0))
            .child(super::presets::preset_strip(state))
            .child(rule(p))
            .child(label("SKIN", 6.2, 800.0, p.dim))
            .child(selector(
                p,
                "skin-cycle",
                state.settings.theme.label(),
                p.violet,
                |state| state.cycle_theme(),
            ))
            .child(super::crate_panel::crate_toggle(state))
            .child(super::learn::learn_toggle(state))
            .child(chip_tx(
                p,
                "record",
                if state.recording { "STOP" } else { "REC" },
                state.recording,
                p.red,
                |state, tx| state.toggle_recording(tx),
            )),
    )
}
