//! Factory presets and preset-file actions for the top bar.

use super::controls::{tiny_button, tiny_button_tx};
use super::header::{header_button, header_selector};
use super::theme::palette;
use crate::{DropdownId, State};
use rune::{El, row};

pub(crate) fn preset_strip(state: &State) -> El {
    let p = palette(state.settings.theme);
    row()
        .gap(4.0)
        .items_center()
        .child(header_selector(
            state,
            p,
            DropdownId::SoundPreset,
            p.green,
            96.0,
        ))
        .children(
            [
                tiny_button(p, "preset-save", "SAVE", false, p.blue, |state| {
                    state.save_preset_to_config()
                }),
                tiny_button(p, "preset-load", "LOAD", false, p.blue, |state| {
                    state.load_preset_from_config()
                }),
                tiny_button_tx(p, "preset-import", "IMPORT", false, p.blue, |_, tx| {
                    super::actions::import_preset(tx)
                }),
                tiny_button_tx(p, "preset-export", "EXPORT", false, p.blue, |_, tx| {
                    super::actions::export_preset(tx)
                }),
            ]
            .map(|button| header_button(button, 49.0)),
        )
}
