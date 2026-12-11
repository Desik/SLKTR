//! Slim global utility bar: identity and layout, master output, sound presets, skin,
//! MIDI learn and recording.

use super::controls::{chip_tx, dense_chip, dropdown_trigger, tiny_button};
use super::theme::{
    HARDWARE_RADIUS, HEADER_H, Palette, TYPE_BRAND, TYPE_META, label, palette, panel_col,
};
use crate::preset::LayoutMode;
use crate::{DropdownId, State};
use rune::{El, Family, Icon, TextStyle, el, icon, row, text};

static SLKTR_MARK: Icon = Icon::svg(
    "slktr-mark",
    include_str!("../../assets/icons/slktr-dub-stripes-color-black.svg"),
);

fn version_badge(p: &Palette) -> El {
    el().px(5.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .child(label(env!("CARGO_PKG_VERSION"), TYPE_META, 800.0, p.amber))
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
        .child(icon(&SLKTR_MARK, 30.0))
        .child(
            text("SLKTR")
                .font(TextStyle::new(TYPE_BRAND, 900.0).family(Family::Named("OpenMono")))
                .color(p.ink),
        )
        .child(version_badge(p))
        .child(layout_toggle(p, state))
}

/// Master output and dedicated PHONES OUT selectors, with one SCAN for both endpoint lists.
fn output_cluster(p: &Palette, state: &State) -> El {
    row()
        .items_center()
        .gap(5.0)
        .child(label("OUT", TYPE_META, 800.0, p.dim))
        .child(dropdown_trigger(
            state,
            p,
            DropdownId::Output,
            p.green,
            150.0,
        ))
        .child(label("PHONES OUT", TYPE_META, 800.0, p.dim))
        .child(dropdown_trigger(
            state,
            p,
            DropdownId::PhonesOutput,
            p.amber,
            150.0,
        ))
        .child(tiny_button(
            p,
            "output-scan",
            "SCAN",
            false,
            p.green,
            |state| state.refresh_output_devices(),
        ))
}

fn rule(p: &Palette) -> El {
    el().w(1.0).h(24.0).fill(p.line)
}

pub(crate) fn header(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p).w_full().h(HEADER_H).padding(6.0).child(
        row()
            .w_full()
            .h_full()
            .items_center()
            .gap(6.0)
            .child(brand(p, state))
            .child(rule(p))
            .child(output_cluster(p, state))
            .child(el().grow(1.0))
            .child(super::presets::preset_strip(state))
            .child(rule(p))
            .child(label("SKIN", TYPE_META, 800.0, p.dim))
            .child(dropdown_trigger(state, p, DropdownId::Skin, p.violet, 90.0))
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
