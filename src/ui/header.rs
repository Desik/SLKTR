//! Slim global utility bar: identity and layout, master output, sound presets, skin,
//! MIDI learn and recording.

use super::controls::{
    dense_chip, dropdown_trigger, labeled_icon_button, tiny_button, tiny_button_tx,
};
use super::icons::{RECORD, RESCAN, STOP};
use super::learn::LearnControl;
use super::theme::{
    HARDWARE_RADIUS, HEADER_H, Palette, TYPE_BRAND, TYPE_META, label, palette, panel_col,
};
use crate::midi::mapping::MidiAction;
use crate::preset::LayoutMode;
use crate::{DropdownId, RecordingUi, State};
use rune::{El, Family, Icon, TextStyle, el, icon, row, text};

static SLKTR_MARK: Icon = Icon::svg(
    "slktr-mark",
    include_str!("../../assets/icons/slktr-dub-stripes-color-black.svg"),
);

const HEADER_CONTROL_H: f32 = 20.0;

pub(super) fn header_button(button: El, width: f32) -> El {
    button
        .size(width, HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .padding(0.0)
        .center()
}

pub(super) fn header_selector(
    state: &State,
    p: &Palette,
    id: DropdownId,
    accent: rune::Color,
    width: f32,
) -> El {
    dropdown_trigger(state, p, id, accent, width)
        .h(HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .px(if id == DropdownId::Skin { 3.0 } else { 5.0 })
        .gap(3.0)
}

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
    row().gap(2.0).items_center().children(
        [
            dense_chip(p, "layout-single", "1 DECK", single, p.deck_a, |state| {
                if state.settings.layout != LayoutMode::SingleDeck {
                    state.set_layout(LayoutMode::SingleDeck);
                }
            }),
            dense_chip(p, "layout-dual", "2 DECK", !single, p.deck_b, |state| {
                if state.settings.layout != LayoutMode::DualDeck {
                    state.set_layout(LayoutMode::DualDeck);
                }
            }),
        ]
        .map(|button| header_button(button, 54.0)),
    )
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
        .child(header_selector(
            state,
            p,
            DropdownId::Output,
            p.green,
            132.0,
        ))
        .child(label("PHONES OUT", TYPE_META, 800.0, p.dim))
        .child(header_selector(
            state,
            p,
            DropdownId::PhonesOutput,
            p.amber,
            132.0,
        ))
        .child(header_button(
            labeled_icon_button(p, "output-scan", "SCAN", &RESCAN, false, p.green)
                .on_press(|state: &mut State| state.refresh_output_devices()),
            54.0,
        ))
}

fn rule(p: &Palette) -> El {
    el().w(1.0).h(24.0).fill(p.line)
}

/// Global Stop / Panic sits at the far right, separated by a rule from the routine header
/// utilities. It pauses both decks, stops sampler loops, mutes live inputs and clears FX tails.
fn global_stop_control(state: &State, p: &Palette) -> El {
    let stop = labeled_icon_button(p, "global-stop", "PANIC", &STOP, false, p.red)
        .fill(p.red.alpha(0.14))
        .border(1.0, p.red.alpha(0.8))
        .hover_fill(p.red.alpha(0.28))
        .hover_border(p.red)
        .label("Global stop / panic")
        .help(format!(
            "Global stop: pause both decks, stop sampler loops, mute live inputs, clear FX tails. Shortcut: {}",
            crate::GLOBAL_STOP_SHORTCUT
        ))
        .on_press(|state: &mut State| state.global_stop());
    header_button(stop, 62.0).learn_press(state, MidiAction::GlobalStop)
}

fn recording_controls(state: &State, p: &Palette) -> El {
    let active = match state.recording {
        RecordingUi::Pending(id) => {
            let save = tiny_button_tx(p, "record", "SAVE", true, p.amber, State::toggle_recording)
                .label("Save recording");
            let discard = tiny_button(p, "record-discard", "×", false, p.red, move |state| {
                state.discard_take(id)
            })
            .label("Discard recording");
            return row()
                .key("pending-recording")
                .gap(4.0)
                .items_center()
                .child(header_button(save, 54.0))
                .child(header_button(discard, 24.0));
        }
        RecordingUi::ChoosingPath(_) | RecordingUi::Writing(_) => {
            return label("Saving…", TYPE_META, 700.0, p.amber)
                .key("saving-recording")
                .w(54.0);
        }
        RecordingUi::Capturing(_) => true,
        RecordingUi::Idle => false,
    };
    header_button(
        labeled_icon_button(
            p,
            "record",
            if active { "STOP" } else { "REC" },
            if active { &STOP } else { &RECORD },
            active,
            p.red,
        )
        .on_press(|state: &mut State, tx: &mut rune::Tx| state.toggle_recording(tx)),
        54.0,
    )
    .learn_press(state, MidiAction::ToggleRecord)
}

pub(crate) fn header(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p).w_full().h(HEADER_H).padding(4.0).child(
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
            .child(header_selector(state, p, DropdownId::Skin, p.violet, 59.0))
            .child(header_button(super::learn::learn_toggle(state), 80.0))
            .child(recording_controls(state, p))
            .child(rule(p))
            .child(global_stop_control(state, p)),
    )
}
