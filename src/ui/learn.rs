//! MIDI learn toggle, arm status and mapping-profile actions.

use super::controls::{tiny_button, tiny_button_tx};
use super::theme::{FOOTER_H, TYPE_META, label, mono, palette};
use crate::State;
use crate::midi::MidiEvent;
use crate::midi::mapping::{LearnTarget, MidiAction};
use rune::{Color, El, el, row};

fn learn_target_name(target: LearnTarget) -> String {
    match target {
        LearnTarget::Param(id) => id.name().to_owned(),
        LearnTarget::Action(MidiAction::TriggerPad(slot)) => format!("Sample pad {:02}", slot + 1),
        LearnTarget::Action(action) => crate::action_label(action).to_owned(),
    }
}

pub(super) fn selection(state: &State, target: impl Into<LearnTarget>) -> Option<Color> {
    let p = palette(state.settings.theme);
    state
        .learn
        .is_selected(target)
        .then_some(if state.learn.confirmation().is_some() {
            p.green
        } else {
            p.learn
        })
}

// Absolute, inert marks keep the control's hit box and layout identical in and out of Learn.
fn corners(mut face: El, color: Color, offset: f32) -> El {
    for (left, right) in [(Some(offset), None), (None, Some(offset))] {
        for (top, bottom) in [(Some(offset), None), (None, Some(offset))] {
            for (w, h) in [(8., 2.), (2., 8.)] {
                face = face.child(
                    el().pin(left, top, right, bottom)
                        .size(w, h)
                        .fill(color)
                        .inert(),
                );
            }
        }
    }
    face
}

fn arm(state: &mut State, target: LearnTarget) {
    match target {
        LearnTarget::Param(id) => {
            state.learn.arm(id);
        }
        LearnTarget::Action(action) => {
            state.learn.arm_action(action);
        }
    }
}

pub(super) trait LearnControl {
    fn learn_area(self, color: Option<Color>) -> El;
    fn learn_region(self, state: &State, target: impl Into<LearnTarget>) -> El;
    fn learn_arm(self, state: &State, target: impl Into<LearnTarget>) -> El;
    fn learn_press(self, state: &State, target: impl Into<LearnTarget>) -> El;
    fn learn_face(self, color: Option<Color>) -> El;
}

impl LearnControl for El {
    fn learn_area(self, color: Option<Color>) -> El {
        let Some(color) = color else { return self };
        corners(self.fill(color.alpha(0.11)), color, 0.)
    }

    fn learn_region(self, state: &State, target: impl Into<LearnTarget>) -> El {
        if !state.learn.active() {
            return self;
        }
        let target = target.into();
        let color = selection(state, target);
        self.learn_area(color)
            .on_background_press(move |state: &mut State| arm(state, target))
    }

    fn learn_face(self, color: Option<Color>) -> El {
        let Some(color) = color else { return self };
        corners(
            self.fill(color.alpha(0.32))
                .border(1., color)
                .hover_fill(color.alpha(0.4))
                .hover_border(color),
            color,
            0.,
        )
    }

    fn learn_press(self, state: &State, target: impl Into<LearnTarget>) -> El {
        if !state.learn.active() {
            return self;
        }
        let target = target.into();
        self.learn_arm(state, target)
            .learn_face(selection(state, target))
    }

    fn learn_arm(self, state: &State, target: impl Into<LearnTarget>) -> El {
        if !state.learn.active() {
            return self;
        }
        let target = target.into();
        self.on_press(move |state: &mut State| arm(state, target))
    }
}

pub(super) fn feedback(state: &State, short: bool) -> Option<El> {
    let target = state.learn.selected()?;
    let p = palette(state.settings.theme);
    let (badge, color, detail) = match state.learn.confirmation() {
        None => (
            "WAITING",
            p.learn,
            "Move a knob or fader, or press a button".to_string(),
        ),
        Some((event, saved)) => {
            let source = match event {
                MidiEvent::Control { controller, .. } => format!("CC {controller}"),
                MidiEvent::Note { note, .. } => format!("NOTE {note}"),
            };
            let result = if saved {
                "Saved"
            } else {
                "Not saved · use SAV to retry"
            };
            (
                "MAPPED",
                p.green,
                format!("CH {}   {source}   ·   {result}", event.channel()),
            )
        }
    };
    let mut bar = row()
        .key("learn-feedback")
        .grow(1.)
        .min_w(0.)
        .h(if short { 24. } else { FOOTER_H })
        .px(6.)
        .items_center()
        .gap(12.)
        .radius(4.)
        .fill(color.alpha(0.02))
        .child(
            el().w(84.)
                .h(20.)
                .radius(2.)
                .center()
                .fill(color)
                .child(label(badge, 12., 800., p.bg)),
        )
        .child(
            label(&learn_target_name(target), 13., 750., p.ink)
                .truncate()
                .max_w(180.),
        )
        .child(mono(detail, 12., 700., color).truncate().min_w(0.).grow(1.));
    if state.learn.confirmation().is_some() && state.window_size()[0] >= 1400. {
        bar = bar.child(label(
            "Click again to remap  ·  Esc to exit",
            12.,
            650.,
            p.muted,
        ));
    }
    Some(bar)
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
    let mut bar = row().gap(4.0).items_center().shrink_by(0.);
    if state.learn.selected().is_none() {
        bar = bar.child(label("Click a control", TYPE_META, 700., p.muted));
    }
    bar.child(tiny_button(
        p,
        "learn-clear",
        "CLEAR",
        state.learn.armed().is_some(),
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
