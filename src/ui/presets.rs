//! Factory presets and NEW / LOAD / SAVE / RESET preset actions for the top bar.

use super::controls::{tiny_button, tiny_button_tx};
use super::header::{header_button, header_selector};
use super::theme::palette;
use crate::{DropdownId, State};
use rune::{El, row};

/// Preset strip at the right side of the unified header. Compact widths keep the right header
/// wing under 530 px at 1360x720 in both Selector and DJ Mode with zero mode-switch jump.
pub(crate) fn preset_strip(state: &State, compact: bool) -> El {
    let p = palette(state.settings.theme);
    let widths = if compact {
        [26.0, 30.0, 30.0, 34.0]
    } else {
        [32.0, 36.0, 36.0, 40.0]
    };
    row()
        .gap(2.0)
        .items_center()
        .child(header_selector(
            state,
            p,
            DropdownId::SoundPreset,
            p.green,
            if compact { 68.0 } else { 72.0 },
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
            .into_iter()
            .zip(widths)
            .map(|(button, width)| header_button(button, width)),
        )
}
