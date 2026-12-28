//! MIDI learn toggle, arm status and mapping-profile actions.

use super::controls::{down_chevron, tiny_button, tiny_button_tx};
use super::theme::{HARDWARE_RADIUS, ICON_SM, Palette, TYPE_BUTTON_SMALL, label, mono, palette};
use super::tooltip::TooltipExt;
use crate::State;
use crate::midi::mapping::{
    BindingKind, BindingResolution, BindingSource, LearnTarget, MappingTable, MidiAction,
};
use rune::{Color, Cursor, El, el, row};
use slktr_core::tooltips::TooltipId;
use slktr_ipc::protocol::MidiSetParams;
use slktr_ui::button::{TextButton, TextButtonColors, text_button};
use std::cell::RefCell;
use std::time::{Duration, Instant};

/// Height shared by the learn bar's own pills, matching its small buttons.
const PILL_H: f32 = 20.0;
const PRESET_W: f32 = 128.0;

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
        slktr_ui::learn::learn_overlay_opt(self, color)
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

/// `CH 1 CC 14 (14-bit)`. A binding without a channel listens on all of them.
fn source_summary(source: BindingSource) -> String {
    let channel = source
        .channel
        .map_or_else(|| "ANY CH".to_owned(), |channel| format!("CH {channel}"));
    let control = match source.kind {
        BindingKind::Cc => format!("CC {}", source.number),
        BindingKind::Note => format!("NOTE {}", source.number),
        BindingKind::PitchBend => "PITCH BEND".to_owned(),
    };
    // Pitch bend is always 14-bit, so saying it adds nothing.
    let detail = if source.encoding.is_some() {
        " (relative)"
    } else if source.kind == BindingKind::Cc && source.resolution == BindingResolution::FourteenBit
    {
        " (14-bit)"
    } else {
        ""
    };
    format!("{channel} {control}{detail}")
}

/// The control bound to `target`, and how many more there are.
fn binding_summary(mapping: &MappingTable, target: LearnTarget) -> Option<String> {
    let mut bindings = mapping
        .bindings()
        .iter()
        .filter(|binding| binding.target() == target);
    let first = bindings.next()?;
    let summary = source_summary(BindingSource {
        channel: first.channel,
        kind: first.kind,
        number: first.number,
        resolution: first.resolution,
        encoding: first.encoding,
    });
    Some(match bindings.count() {
        0 => summary,
        more => format!("{summary} +{more}"),
    })
}

pub(super) fn feedback(state: &State, short: bool) -> Option<El> {
    let target = state.learn.selected()?;
    let p = palette(state.settings.theme);
    let binding = binding_summary(&state.mapping, target);
    let (badge, color, detail, current) = match state.learn.confirmation() {
        None => (
            "WAITING",
            p.learn,
            "Move a knob or fader, or press a button".to_owned(),
            Some(format!(
                "Current: {}",
                binding.as_deref().unwrap_or("Unmapped")
            )),
        ),
        Some((event, saved)) => {
            // The table knows what the event cannot: a 14-bit upgrade or a relative encoder.
            let source = binding.unwrap_or_else(|| source_summary(event.into()));
            let result = if saved {
                "Saved"
            } else {
                "Not saved · use SAV to retry"
            };
            ("MAPPED", p.green, format!("{source} · {result}"), None)
        }
    };
    let target_name = learn_target_name(target);
    let countdown = state
        .learn
        .timeout_remaining_ms()
        .map(|ms| format!("{}s", ms.div_ceil(1000)));
    let mut bar = row()
        .key("learn-feedback")
        .grow(1.)
        .min_w(0.)
        .h(if short { PILL_H } else { 28. })
        .px(if short { 4. } else { 6. })
        .items_center()
        .gap(if short { 6. } else { 12. })
        .radius(4.)
        .fill(color.alpha(0.02))
        .clip_x()
        .child(
            el().w(84.)
                .h(if short { 18. } else { 20. })
                .shrink_by(0.)
                .radius(2.)
                .center()
                .fill(color)
                .child(label(badge, 12., 800., p.bg)),
        )
        .children(countdown.map(|left| {
            mono(left, 12., 750., p.amber)
                .key("learn-timeout")
                .shrink_by(0.)
        }))
        .child(
            label(&target_name, 13., 750., p.ink)
                .truncate()
                .max_w(if short { 140. } else { 180. })
                .dynamic_tooltip(target_name.clone(), None),
        )
        .children(current.map(|current| {
            mono(current, 12., 650., p.muted)
                .key("learn-current-binding")
                .truncate()
                .max_w(if short { 150. } else { 260. })
                .shrink_by(0.)
        }))
        .child(
            mono(detail.clone(), 12., 700., color)
                .truncate()
                .min_w(0.)
                .grow(1.)
                .dynamic_tooltip(detail, None),
        );
    if state.learn.confirmation().is_some() && state.window_size()[0] >= 1600. {
        bar = bar.child(label(
            "Click again to remap  ·  Esc to exit",
            12.,
            650.,
            p.muted,
        ));
    }
    Some(bar)
}

/// Built-in and saved MIDI preset names, cached for the preset picker and its menu. The folder is
/// read at most every few seconds, never on each frame.
pub(crate) fn midi_preset_names() -> Vec<String> {
    const MAX_AGE: Duration = Duration::from_secs(5);
    thread_local! {
        static CACHE: RefCell<Option<(Instant, Vec<String>)>> = const { RefCell::new(None) };
    }
    CACHE.with_borrow_mut(|cache| {
        if let Some((read, names)) = cache.as_ref()
            && read.elapsed() < MAX_AGE
        {
            return names.clone();
        }
        let mut names: Vec<String> = slktr_core::midi::presets::builtin_presets()
            .into_iter()
            .map(|preset| preset.name)
            .collect();
        names.extend(crate::preset::list_user_midi_presets().unwrap_or_default());
        dedup_names(&mut names);
        *cache = Some((Instant::now(), names.clone()));
        names
    })
}

/// A saved preset replaces the built-in one of the same name, so each name is offered once.
fn dedup_names(names: &mut Vec<String>) {
    let mut kept: Vec<String> = Vec::with_capacity(names.len());
    names.retain(|name| {
        let new = !kept.iter().any(|seen| seen.eq_ignore_ascii_case(name));
        if new {
            kept.push(name.clone());
        }
        new
    });
}

/// Every other preset in the order to try them, starting after `active`.
#[cfg(test)]
fn presets_after(mut names: Vec<String>, active: &str) -> Vec<String> {
    dedup_names(&mut names);
    if let Some(index) = names
        .iter()
        .position(|name| name.eq_ignore_ascii_case(active))
    {
        names.rotate_left(index);
        names.remove(0);
    }
    names
}

fn set_midi(state: &mut State, params: MidiSetParams) {
    if let Err(error) = state.ipc_midi_set(params, &mut false) {
        state.status = format!("Could not change the MIDI setting: {}", error.message);
    }
}

fn preset_picker(state: &State, p: &Palette) -> El {
    let active = &state.midi_host.active_preset;
    let open = state.dropdown_is_open(crate::DropdownId::MidiPreset);
    let names = midi_preset_names()
        .iter()
        .map(|name| {
            if name.eq_ignore_ascii_case(active) {
                format!("{name} (current)")
            } else {
                name.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    row()
        .key("learn-preset")
        .role("button")
        .label(format!("MIDI preset {active}. Choose a controller mapping"))
        .focusable(true)
        .size(PRESET_W, PILL_H)
        .shrink_by(0.)
        .px(6.)
        .gap(4.)
        .items_center()
        .justify_between()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1., if open { p.learn } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { p.learn } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .tooltip_with_note(
            TooltipId::MidiLearnPresetPicker,
            format!("Choose controller mapping. Presets: {names}"),
        )
        .on_press(|state: &mut State| state.toggle_dropdown(crate::DropdownId::MidiPreset))
        .on_layout(|state: &mut State, rect: [f32; 4]| {
            state.set_dropdown_anchor(crate::DropdownId::MidiPreset, rect);
        })
        .child(
            label(active, TYPE_BUTTON_SMALL, 700., p.ink)
                .truncate()
                .grow(1.0)
                .min_w(0.),
        )
        .child(down_chevron(ICON_SM, p.muted).shrink_by(0.0))
}

/// An on/off pill: solid when lit, outlined in `color` when on but not working, dim when off.
#[allow(clippy::too_many_arguments)]
fn toggle_pill(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    on: bool,
    lit: bool,
    color: Color,
    tip: TooltipId,
    help: String,
) -> El {
    let (fill, border, ink) = match (on, lit) {
        (true, true) => (color, color, p.bg),
        (true, false) => (color.alpha(0.14), color, color),
        (false, _) => (p.panel_hi, p.line, p.dim),
    };
    text_button(
        TextButton {
            label: help.clone(),
            role: "switch",
            checked: Some(on),
            height: Some(PILL_H),
            pad_x: 6.0,
            font: TYPE_BUTTON_SMALL,
            weight: 750.0,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill,
            border: Some(border),
            ink,
            hover_fill: Some(if on { fill } else { p.control_hover }),
            hover_border: Some(if on { border } else { p.control_hover_line }),
            press_fill: None,
        },
    )
    .tooltip_with_note(tip, help)
}

fn takeover_pill(state: &State, p: &Palette) -> El {
    let on = state.settings.midi.soft_takeover;
    let help = if on {
        "Pickup ON: a knob or fader waits until it reaches the on-screen value"
    } else {
        "Pickup OFF: a knob or fader takes over at once, so values can jump"
    };
    toggle_pill(
        p,
        "learn-pickup",
        "PICKUP",
        on,
        on,
        p.green,
        TooltipId::MidiLearnPickupToggle,
        help.into(),
    )
    .on_press(|state: &mut State| {
        let next = !state.settings.midi.soft_takeover;
        set_midi(
            state,
            MidiSetParams {
                soft_takeover: Some(next),
                ..Default::default()
            },
        );
    })
}

fn led_pill(state: &State, p: &Palette) -> El {
    let on = state.midi_host.out.enabled();
    let port = state.midi_host.out.port();
    let help = match (on, port) {
        (true, Some(port)) => format!("Controller lights ON: {port}"),
        (true, None) => "Controller lights ON, but no MIDI output is connected".to_owned(),
        (false, _) => "Controller lights OFF".to_owned(),
    };
    let color = if port.is_some() { p.green } else { p.amber };
    toggle_pill(
        p,
        "learn-led",
        "LED",
        on,
        port.is_some(),
        color,
        TooltipId::MidiLearnLedToggle,
        help,
    )
    .on_press(|state: &mut State| {
        let next = !state.midi_host.out.enabled();
        set_midi(
            state,
            MidiSetParams {
                feedback_enabled: Some(next),
                ..Default::default()
            },
        );
    })
}

fn compact_button(button: El) -> El {
    button.h(PILL_H).min_h(PILL_H).py(0.0).shrink_by(0.0)
}

pub(crate) fn learn_bar(state: &State) -> El {
    let p = palette(state.settings.theme);
    let bar = row().gap(4.0).h(PILL_H).items_center().shrink_by(0.);
    // The captions are abbreviations, so each button spells out what it does.
    let named = |button: El, text: &'static str| {
        compact_button(button)
            .label(text)
            .dynamic_tooltip(text, None)
    };
    let identified = |button: El, text: &'static str, tip| {
        compact_button(button)
            .label(text)
            .tooltip_with_note(tip, text)
    };
    bar.child(preset_picker(state, p))
        .child(takeover_pill(state, p))
        .child(led_pill(state, p))
        .child(identified(
            tiny_button(
                p,
                "learn-clear",
                "CLEAR",
                state.learn.armed().is_some(),
                p.learn,
                |state| state.clear_armed_mapping(),
            ),
            "Clear the selected control's mapping",
            TooltipId::MidiLearnClearBinding,
        ))
        .child(named(
            tiny_button(p, "map-default", "DEF", false, p.blue, |state| {
                state.reset_mapping_to_builtin()
            }),
            "Restore the built-in mapping; this replaces the current one",
        ))
        .child(named(
            tiny_button(p, "map-save", "SAV", false, p.blue, |state| {
                state.save_mapping_to_config()
            }),
            "Save the mapping",
        ))
        .child(named(
            tiny_button(p, "map-load", "LOD", false, p.blue, |state| {
                state.load_mapping_from_config()
            }),
            "Load the saved mapping",
        ))
        .child(named(
            tiny_button_tx(p, "map-export", "EXP", false, p.blue, |_, tx| {
                super::actions::export_mapping(tx)
            }),
            "Export the mapping to a file",
        ))
        .child(named(
            tiny_button_tx(p, "map-import", "IMP", false, p.blue, |_, tx| {
                super::actions::import_mapping(tx)
            }),
            "Import a mapping from a file",
        ))
        .child(identified(
            tiny_button(p, "learn-exit", "EXIT", false, p.learn, |state| {
                state.toggle_midi_learn()
            }),
            "Exit MIDI Learn (F6)",
            TooltipId::MidiLearnExit,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::mapping::RelativeEncoding;
    use crate::params::ParamId;

    #[test]
    fn binding_summary_names_the_bound_control_and_its_format() {
        let target = LearnTarget::Param(ParamId::DECK_PITCHES[0]);
        let mut mapping = MappingTable::builtin();
        mapping.clear_param(ParamId::DECK_PITCHES[0]);
        assert_eq!(binding_summary(&mapping, target), None);

        let fine = BindingSource {
            channel: Some(1),
            kind: BindingKind::Cc,
            number: 14,
            resolution: BindingResolution::FourteenBit,
            encoding: None,
        };
        let encoder = BindingSource {
            channel: None,
            resolution: BindingResolution::SevenBit,
            encoding: Some(RelativeEncoding::BinaryOffset),
            ..fine
        };
        let bend = BindingSource {
            kind: BindingKind::PitchBend,
            number: 0,
            ..fine
        };
        for (source, expected) in [
            (fine, "CH 1 CC 14 (14-bit)"),
            (encoder, "ANY CH CC 14 (relative)"),
            (bend, "CH 1 PITCH BEND"),
        ] {
            mapping.bind_explicit(target, source).expect("valid source");
            assert_eq!(binding_summary(&mapping, target).as_deref(), Some(expected));
        }
    }

    #[test]
    fn preset_cycle_offers_each_other_preset_once() {
        let names = || {
            ["Akai", "Reloop", "Generic", "reloop"]
                .map(str::to_owned)
                .to_vec()
        };
        assert_eq!(presets_after(names(), "reloop"), ["Generic", "Akai"]);
        assert_eq!(presets_after(names(), "Generic"), ["Akai", "Reloop"]);
        // A preset that was deleted or renamed starts the cycle again.
        assert_eq!(
            presets_after(names(), "Gone"),
            ["Akai", "Reloop", "Generic"]
        );
        assert!(presets_after(vec!["Akai".to_owned()], "Akai").is_empty());
    }
}
