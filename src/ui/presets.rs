//! Factory presets and NEW / LOAD / SAVE / RESET preset actions for the top bar.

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
                tiny_button_tx(p, "preset-new", "NEW", false, p.green, |_, tx| {
                    super::actions::new_preset(tx)
                }),
                tiny_button_tx(p, "preset-load", "LOAD", false, p.blue, |_, tx| {
                    super::actions::import_preset(tx)
                }),
                tiny_button_tx(p, "preset-save", "SAVE", false, p.blue, |state, tx| {
                    super::actions::save_preset_as(state, tx)
                }),
                tiny_button(p, "preset-reset", "RESET", false, p.amber, |state| {
                    state.reset_preset_to_default()
                }),
            ]
            .map(|button| header_button(button, 49.0)),
        )
}
