//! MIDI learn toggle, arm status and mapping-profile actions.

use super::controls::{tiny_button, tiny_button_tx};
use super::theme::{TYPE_META, TYPE_VALUE, label, mono, palette};
use crate::State;
use crate::midi::mapping::LearnTarget;
use rune::{El, row};

fn learn_target_name(target: LearnTarget) -> String {
    match target {
        LearnTarget::Param(id) => id.name().to_owned(),
        LearnTarget::Action(action) => crate::action_label(action).to_owned(),
    }
}

pub(crate) fn learn_toggle(state: &State) -> El {
    let p = palette(state.settings.theme);
    tiny_button(
        p,
        "midi-learn",
        if state.learn.active() {
            "LEARN ON"
        } else {
            "MIDI LEARN"
        },
        state.learn.active(),
        p.learn,
        |state| state.toggle_midi_learn(),
    )
}

pub(crate) fn learn_bar(state: &State) -> El {
    let p = palette(state.settings.theme);
    let armed = state.learn.armed();
    row()
        .gap(4.0)
        .items_center()
        .child(label("ARM", TYPE_META, 800.0, p.muted))
        .child(
            mono(
                armed.map_or_else(|| "click a control".to_owned(), learn_target_name),
                TYPE_VALUE,
                650.0,
                if armed.is_some() { p.learn } else { p.dim },
            )
            .truncate()
            .max_w(160.0),
        )
        .child(tiny_button(
            p,
            "learn-clear",
            "CLEAR",
            armed.is_some(),
            p.learn,
            |state| state.clear_armed_mapping(),
        ))
        .child(tiny_button(
            p,
            "map-default",
            "DEF",
            false,
            p.blue,
            |state| state.reset_mapping_to_builtin(),
        ))
        .child(tiny_button(p, "map-save", "SAV", false, p.blue, |state| {
            state.save_mapping_to_config()
        }))
        .child(tiny_button(p, "map-load", "LOD", false, p.blue, |state| {
            state.load_mapping_from_config()
        }))
        .child(tiny_button_tx(
            p,
            "map-export",
            "EXP",
            false,
            p.blue,
            |_, tx| super::actions::export_mapping(tx),
        ))
        .child(tiny_button_tx(
            p,
            "map-import",
            "IMP",
            false,
            p.blue,
            |_, tx| super::actions::import_mapping(tx),
        ))
        .child(tiny_button(
            p,
            "learn-exit",
            "EXIT",
            false,
            p.learn,
            |state| state.toggle_midi_learn(),
        ))
}
