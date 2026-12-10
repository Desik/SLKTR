//! MIDI learn toggle, arm status and mapping-profile actions.

use super::controls::{tiny_button, tiny_button_tx};
use super::theme::{BLUE, DIM, LEARN, MUTED, label, mono};
use crate::State;
use rune::{El, row};

pub(crate) fn learn_toggle(state: &State) -> El {
    tiny_button(
        "midi-learn",
        if state.learn.active() {
            "LEARN ON"
        } else {
            "LEARN"
        },
        state.learn.active(),
        LEARN,
        |state| state.toggle_midi_learn(),
    )
}

pub(crate) fn learn_bar(state: &State) -> El {
    let armed = state.learn.armed();
    row()
        .gap(4.0)
        .items_center()
        .child(label("ARM", 8.0, 700.0, MUTED))
        .child(
            mono(
                armed.map_or_else(|| "click a control".to_owned(), |id| id.name().to_owned()),
                8.5,
                650.0,
                if armed.is_some() { LEARN } else { DIM },
            )
            .truncate()
            .max_w(130.0),
        )
        .child(tiny_button(
            "learn-clear",
            "CLEAR",
            armed.is_some(),
            LEARN,
            |state| state.clear_armed_mapping(),
        ))
        .child(tiny_button("map-default", "DEF", false, BLUE, |state| {
            state.reset_mapping_to_builtin()
        }))
        .child(tiny_button("map-save", "SAV", false, BLUE, |state| {
            state.save_mapping_to_config()
        }))
        .child(tiny_button("map-load", "LOD", false, BLUE, |state| {
            state.load_mapping_from_config()
        }))
        .child(tiny_button_tx("map-export", "EXP", false, BLUE, |_, tx| {
            super::actions::export_mapping(tx)
        }))
        .child(tiny_button_tx("map-import", "IMP", false, BLUE, |_, tx| {
            super::actions::import_mapping(tx)
        }))
        .child(tiny_button("learn-exit", "EXIT", false, LEARN, |state| {
            state.toggle_midi_learn()
        }))
}
