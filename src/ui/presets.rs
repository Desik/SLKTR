//! Factory presets and preset-file actions for the top bar.

use super::controls::{tiny_button, tiny_button_tx};
use super::theme::{BLUE, GREEN, MUTED, label};
use crate::State;
use rune::{El, row};

pub(crate) fn preset_strip(_state: &State) -> El {
    row()
        .gap(4.0)
        .items_center()
        .child(label("PRESET", 8.0, 700.0, MUTED))
        .child(tiny_button(
            "preset-default",
            "DEF",
            false,
            GREEN,
            |state| state.apply_factory_preset(0),
        ))
        .child(tiny_button("preset-heavy", "DUB", false, GREEN, |state| {
            state.apply_factory_preset(1)
        }))
        .child(tiny_button("preset-fx", "FX", false, GREEN, |state| {
            state.apply_factory_preset(2)
        }))
        .child(tiny_button("preset-save", "SAV", false, BLUE, |state| {
            state.save_preset_to_config()
        }))
        .child(tiny_button("preset-load", "LOD", false, BLUE, |state| {
            state.load_preset_from_config()
        }))
        .child(tiny_button_tx(
            "preset-export",
            "EXP",
            false,
            BLUE,
            |_, tx| super::actions::export_preset(tx),
        ))
        .child(tiny_button_tx(
            "preset-import",
            "IMP",
            false,
            BLUE,
            |_, tx| super::actions::import_preset(tx),
        ))
}
