//! Factory presets and preset-file actions for the top bar.

use super::controls::{tiny_button, tiny_button_tx};
use super::theme::{label, palette};
use crate::State;
use rune::{El, row};

pub(crate) fn preset_strip(state: &State) -> El {
    let p = palette(state.settings.theme);
    row()
        .gap(3.0)
        .items_center()
        .child(label("PRESET", 6.2, 800.0, p.dim))
        .child(tiny_button(
            p,
            "preset-default",
            "DEF",
            false,
            p.green,
            |state| state.apply_factory_preset(0),
        ))
        .child(tiny_button(
            p,
            "preset-heavy",
            "DUB",
            false,
            p.green,
            |state| state.apply_factory_preset(1),
        ))
        .child(tiny_button(p, "preset-fx", "FX", false, p.green, |state| {
            state.apply_factory_preset(2)
        }))
        .child(tiny_button(
            p,
            "preset-save",
            "SAV",
            false,
            p.blue,
            |state| state.save_preset_to_config(),
        ))
        .child(tiny_button(
            p,
            "preset-load",
            "LOD",
            false,
            p.blue,
            |state| state.load_preset_from_config(),
        ))
        .child(tiny_button_tx(
            p,
            "preset-export",
            "EXP",
            false,
            p.blue,
            |_, tx| super::actions::export_preset(tx),
        ))
        .child(tiny_button_tx(
            p,
            "preset-import",
            "IMP",
            false,
            p.blue,
            |_, tx| super::actions::import_preset(tx),
        ))
}
