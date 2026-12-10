//! Reusable rack controls. These are intentionally local to SLKTR rather than generic
//! rune-kit widgets: the fader and knob gestures are part of the instrument's feel.
//!
//! Every control is matte hardware: sharp housings, a single silkscreen hairline and a
//! backlit LED only when the control is active.

use super::theme::{
    CONTROL_H, CONTROL_H_SMALL, DROPDOWN_MAX_ROWS, DROPDOWN_PAD, DROPDOWN_ROW_H, HARDWARE_RADIUS,
    Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_KNOB, TYPE_VALUE,
};
use crate::State;
use crate::audio::Band;
use crate::params::{GAIN_UNITY_FADER, ParamId, gain_db_from_fader, gain_db_to_fader};
use crate::preset::{ModuleKind, Theme};
use crate::{DropdownAction, DropdownId, SOUND_PRESET_LABELS, SoundPresetChoice};
use rune::{Color, Cursor, Drag, El, Live, Phase, ScrollSpec, TextStyle, col, el, row, text};

fn button_label(p: &Palette, caption: &'static str, active: bool, size: f32) -> El {
    super::theme::label(caption, size, 750.0, if active { p.bg } else { p.muted })
}

pub(crate) fn chip<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(9.0)
        .py(5.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(button_label(p, caption, active, TYPE_BUTTON))
}

pub(crate) fn chip_tx<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State, &mut rune::Tx) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(9.0)
        .py(5.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| on_press(state, tx))
        .child(button_label(p, caption, active, TYPE_BUTTON))
}

/// A tighter button for deck rows and dense module headers.
pub(crate) fn dense_chip<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(7.0)
        .py(4.0)
        .min_h(CONTROL_H_SMALL)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(button_label(p, caption, active, TYPE_BUTTON))
}

pub(crate) fn tiny_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(6.0)
        .py(3.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(button_label(p, caption, active, TYPE_BUTTON_SMALL))
}

pub(crate) fn tiny_button_tx<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State, &mut rune::Tx) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(6.0)
        .py(3.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| on_press(state, tx))
        .child(button_label(p, caption, active, TYPE_BUTTON_SMALL))
}

pub(crate) fn momentary_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_change: F,
) -> El
where
    F: Fn(&mut State, bool) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(8.0)
        .py(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_drag(
            move |state: &mut State, drag: &mut Drag, _| match drag.phase {
                Phase::Down => on_change(state, true),
                Phase::Up => on_change(state, false),
                Phase::Move => {}
            },
        )
        .child(button_label(p, caption, active, TYPE_BUTTON))
}

/// The one vertical gap every knob uses between its ring, silkscreen caption and value
/// readout. Keeping this in one place makes every knob size share the same rhythm.
const KNOB_LABEL_GAP: f32 = 3.0;

fn knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
    width: f32,
) -> El {
    let p = super::theme::palette(state.settings.theme);
    let spec = id.spec();
    let value = state.param(id);
    let fraction = spec.normalize(value);
    let angle = -2.356 + fraction * 4.712;
    let radius = size * 0.5;
    let pointer_height = radius - 6.0;
    let dot = (size * 0.09).clamp(2.0, 3.5);
    let learning = state.learn.armed_param() == Some(id);
    let accent = if learning { p.learn } else { accent };

    let pointer = el()
        .absolute(radius - 1.25, 5.0)
        .size(2.5, pointer_height.max(4.0))
        .radius(1.0)
        .fill(accent)
        .origin(0.5, 1.0)
        .rotate(angle);

    let dial = el()
        .size(size, size)
        .radius(radius)
        .fill(p.panel_hi)
        .border(
            if learning { 2.0 } else { 1.0 },
            if learning { p.learn } else { p.line },
        )
        .child(pointer)
        .child(
            el().absolute(radius - dot * 0.5, radius - dot * 0.5)
                .size(dot, dot)
                .radius(dot * 0.5)
                .fill(accent),
        );

    col()
        .key(key)
        .role("slider")
        .label(caption)
        .focusable(true)
        .w(width)
        .items_center()
        .gap(KNOB_LABEL_GAP)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = fraction;
            }
            let next = (drag.data - drag.dy / 150.0).clamp(0.0, 1.0);
            state.set_param(id, spec.denormalize(next));
        })
        .on_double_press(move |state: &mut State| {
            state.set_param(id, spec.default);
        })
        .child(dial)
        .child(
            super::theme::label(caption, TYPE_KNOB, 700.0, p.muted)
                .truncate()
                .max_w(width),
        )
        .child(super::theme::mono(
            spec.format(value),
            TYPE_VALUE,
            600.0,
            p.dim,
        ))
}

pub(crate) fn param_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
) -> El {
    knob(
        state,
        key,
        caption,
        id,
        accent,
        size,
        (size + 30.0).max(74.0),
    )
}

/// A tighter knob for dense rack rows. Still draggable and double-click resettable.
pub(crate) fn compact_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
) -> El {
    knob(
        state,
        key,
        caption,
        id,
        accent,
        size,
        (size + 26.0).max(58.0),
    )
}

/// A compact knob with its caption and value under the dial, for crowded aux rows.
pub(crate) fn stacked_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
) -> El {
    knob(
        state,
        key,
        caption,
        id,
        accent,
        size,
        (size + 26.0).max(54.0),
    )
}

/// Fallback drag sensitivity for a band fader. The live meter is published on a 0..200 point
/// scale, so the LED ladder is bottom-anchored in its well.
pub(crate) const BAND_FADER_TRAVEL: f32 = 200.0;

pub(crate) fn band_fader(state: &State, deck: usize, index: usize) -> El {
    let p = super::theme::palette(state.settings.theme);
    let id = ParamId::BAND_GAINS[deck][index];
    let value = state.param(id);
    let fraction = gain_db_to_fader(value);
    let learning = state.learn.armed_param() == Some(id);
    let accent = if learning {
        p.learn
    } else {
        p.band_colors[index]
    };
    let meter: Live<f32> = if deck == 0 {
        state.live_meters[index].clone()
    } else {
        state.live_meters_b[index].clone()
    };

    let track = el()
        .absolute(14.0, 0.0)
        .w(10.0)
        .h_full()
        .fill(p.well)
        .border(1.0, p.line);

    let fill = col()
        .absolute(15.0, 0.0)
        .w(8.0)
        .h_full()
        .justify_end()
        .child(
            el().w_full()
                .h_frac(fraction.max(0.004))
                .fill(accent.alpha(0.72))
                .child(
                    el().absolute(-9.0, -5.0)
                        .size(28.0, 10.0)
                        .fill(p.panel_hi)
                        .border(1.0, accent),
                ),
        );

    let unity_mark = col()
        .absolute(24.0, 0.0)
        .w(8.0)
        .h_full()
        .justify_end()
        .child(
            col()
                .w_full()
                .h_frac(GAIN_UNITY_FADER)
                .justify_start()
                .child(el().w_full().h(1.0).fill(p.ink.alpha(0.42))),
        );

    let unity_label = col()
        .absolute(34.0, 0.0)
        .w(20.0)
        .h_full()
        .justify_end()
        .child(
            col()
                .w_full()
                .h_frac(GAIN_UNITY_FADER)
                .justify_start()
                .child(
                    text("0dB")
                        .font(TextStyle::new(TYPE_VALUE, 650.0))
                        .color(p.muted)
                        .truncate(),
                ),
        );

    let meter_well = el()
        .absolute(54.0, 0.0)
        .w(6.0)
        .h_full()
        .fill(p.well)
        .border(1.0, p.line)
        .clip_y();

    let meter_bar = el()
        .pin(None, None, Some(5.0), Some(1.0))
        .w(4.0)
        .fill(accent.alpha(0.78))
        .live_height(&meter);

    el().key(format!("fader-{deck}-{index}"))
        .role("slider")
        .label(format!(
            "Deck {} {} gain",
            if deck == 0 { "A" } else { "B" },
            Band::ALL[index].label()
        ))
        .focusable(true)
        .w(64.0)
        .grow(1.0)
        .min_h(96.0)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = gain_db_to_fader(state.param(id));
            }
            let travel = if drag.h > 1.0 {
                drag.h
            } else {
                BAND_FADER_TRAVEL
            };
            let next_position = (drag.data - drag.dy / travel).clamp(0.0, 1.0);
            state.set_param(id, gain_db_from_fader(next_position));
        })
        .on_double_press(move |state: &mut State| {
            state.set_param(id, 0.0);
        })
        .child(track)
        .child(fill)
        .child(unity_mark)
        .child(unity_label)
        .child(meter_well)
        .child(meter_bar)
}

/// A floating hardware menu. The root overlay positions `el` at the trigger anchor; the
/// control only decides its size and rows.
pub(crate) struct DropdownMenu {
    pub el: El,
    pub width: f32,
    pub height: f32,
}

struct MenuOption {
    label: String,
    action: DropdownAction,
    active: bool,
}

fn dropdown_width(id: DropdownId) -> f32 {
    match id {
        DropdownId::Output => 250.0,
        DropdownId::DeckInput(_) => 230.0,
        DropdownId::Skin => 150.0,
        DropdownId::SoundPreset => 220.0,
        DropdownId::ModulePreset(_) => 210.0,
    }
}

fn dropdown_height(row_count: usize) -> f32 {
    row_count.min(DROPDOWN_MAX_ROWS) as f32 * DROPDOWN_ROW_H + 2.0 * DROPDOWN_PAD
}

fn module_accent(p: &Palette, module: ModuleKind) -> Color {
    match module {
        ModuleKind::Siren => p.red,
        ModuleKind::Echo => p.green,
        ModuleKind::Reverb => p.violet,
        ModuleKind::Filter => p.amber,
    }
}

fn dropdown_accent(p: &Palette, id: DropdownId) -> Color {
    match id {
        DropdownId::Output | DropdownId::SoundPreset => p.green,
        DropdownId::Skin => p.violet,
        DropdownId::DeckInput(0) => p.deck_a,
        DropdownId::DeckInput(_) => p.deck_b,
        DropdownId::ModulePreset(module) => module_accent(p, module),
    }
}

fn dropdown_name(id: DropdownId) -> &'static str {
    match id {
        DropdownId::Output => "Master output",
        DropdownId::Skin => "Skin",
        DropdownId::SoundPreset => "Sound preset",
        DropdownId::DeckInput(0) => "Deck A input",
        DropdownId::DeckInput(_) => "Deck B input",
        DropdownId::ModulePreset(ModuleKind::Siren) => "Dub siren preset",
        DropdownId::ModulePreset(ModuleKind::Echo) => "Tape echo preset",
        DropdownId::ModulePreset(ModuleKind::Reverb) => "Reverb preset",
        DropdownId::ModulePreset(ModuleKind::Filter) => "Dub filter preset",
    }
}

fn dropdown_value(state: &State, id: DropdownId) -> String {
    match id {
        DropdownId::Output => state.output_device_label(),
        DropdownId::DeckInput(deck) => state.deck_input_device_name(deck),
        DropdownId::Skin => state.settings.theme.label().to_owned(),
        DropdownId::SoundPreset => state.sound_preset_label(),
        DropdownId::ModulePreset(module) => state.module_preset_label(module),
    }
}

/// A recessed selector well: current value on the left, chevron on the right. The root
/// overlay anchors its menu to this control's window rect.
pub(crate) fn dropdown_trigger(
    state: &State,
    p: &Palette,
    id: crate::DropdownId,
    accent: Color,
    width: f32,
) -> El {
    dropdown_trigger_impl(state, p, id, accent, width, true)
}

/// A transparent preset selector: no well, no border until open, and no chevron.
/// The menu still opens from the same trigger and anchors at root.
pub(crate) fn dropdown_trigger_ghost(
    state: &State,
    p: &Palette,
    id: crate::DropdownId,
    accent: Color,
    width: f32,
) -> El {
    dropdown_trigger_impl(state, p, id, accent, width, false)
}

fn dropdown_trigger_impl(
    state: &State,
    p: &Palette,
    id: crate::DropdownId,
    accent: Color,
    width: f32,
    field: bool,
) -> El {
    let open = state.dropdown_is_open(id);
    let full_value = dropdown_value(state, id);
    let label = format!("{}: {full_value}", dropdown_name(id));
    let (value, tweaked) = match full_value.strip_suffix(" *") {
        Some(value) => (value.to_owned(), true),
        None => (full_value, false),
    };
    let mut trigger = row()
        .key(format!("dropdown-trigger-{}", id.index()))
        .role("button")
        .label(label)
        .focusable(true)
        .w(width)
        .h(CONTROL_H)
        .min_h(CONTROL_H)
        .px(if field { 8.0 } else { 4.0 })
        .items_center()
        .gap(6.0)
        .radius(HARDWARE_RADIUS)
        .fill(if field { p.well } else { Color::TRANSPARENT })
        .border(
            if field || open { 1.0 } else { 0.0 },
            if open {
                accent
            } else if field {
                p.line
            } else {
                Color::TRANSPARENT
            },
        )
        .hover_fill(p.panel_hi)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.toggle_dropdown(id))
        .on_layout(move |state: &mut State, rect: [f32; 4]| {
            state.set_dropdown_anchor(id, rect);
        });
    if field {
        trigger = trigger.justify_between().child(
            super::theme::label(&value, TYPE_BUTTON, 650.0, p.ink)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        );
        if tweaked {
            trigger = trigger.child(super::theme::label("*", TYPE_BUTTON, 750.0, accent));
        }
        trigger.child(super::theme::label("v", TYPE_BUTTON_SMALL, 700.0, p.muted).shrink_by(0.0))
    } else {
        trigger = trigger.justify_center().child(
            super::theme::label(&value, TYPE_BUTTON, 650.0, p.ink)
                .truncate()
                .max_w(width - 8.0),
        );
        if tweaked {
            trigger = trigger.child(super::theme::label("*", TYPE_BUTTON, 750.0, accent));
        }
        trigger
    }
}

fn dropdown_options(state: &State, id: DropdownId) -> Vec<MenuOption> {
    let mut options = Vec::new();
    match id {
        DropdownId::Output => {
            let current = state.settings.output_device.as_deref();
            options.push(MenuOption {
                label: "System Default".to_owned(),
                action: DropdownAction::SelectOutput(0),
                active: current.is_none(),
            });
            options.extend(
                state
                    .output_devices
                    .iter()
                    .enumerate()
                    .map(|(index, device)| MenuOption {
                        label: device.name.clone(),
                        action: DropdownAction::SelectOutput(index + 1),
                        active: current == Some(device.name.as_str()),
                    }),
            );
        }
        DropdownId::DeckInput(deck) => {
            let saved = if deck == 0 {
                state.settings.deck_a_input_device.as_deref()
            } else {
                state.settings.deck_b_input_device.as_deref()
            };
            options.push(MenuOption {
                label: "System Default".to_owned(),
                action: DropdownAction::SelectDeckInput { deck, index: 0 },
                active: saved.is_none(),
            });
            options.extend(
                state
                    .input_devices
                    .iter()
                    .enumerate()
                    .map(|(index, device)| MenuOption {
                        label: device.name().to_owned(),
                        action: DropdownAction::SelectDeckInput {
                            deck,
                            index: index + 1,
                        },
                        active: saved == Some(device.name()),
                    }),
            );
        }
        DropdownId::Skin => {
            options.extend(
                Theme::ALL
                    .iter()
                    .enumerate()
                    .map(|(index, theme)| MenuOption {
                        label: theme.label().to_owned(),
                        action: DropdownAction::SelectSkin(index),
                        active: state.settings.theme == *theme,
                    }),
            );
        }
        DropdownId::SoundPreset => {
            options.extend(
                SOUND_PRESET_LABELS
                    .iter()
                    .enumerate()
                    .map(|(index, label)| MenuOption {
                        label: (*label).to_owned(),
                        action: DropdownAction::SelectSoundPreset(SoundPresetChoice::Factory(
                            index,
                        )),
                        active: state.sound_preset_active
                            == Some(SoundPresetChoice::Factory(index)),
                    }),
            );
            if let Some(name) = &state.user_preset_name {
                options.push(MenuOption {
                    label: if name == "User" {
                        "User".to_owned()
                    } else {
                        format!("User · {name}")
                    },
                    action: DropdownAction::SelectSoundPreset(SoundPresetChoice::User),
                    active: state.sound_preset_active == Some(SoundPresetChoice::User),
                });
            }
        }
        DropdownId::ModulePreset(module) => {
            let active_index = state.module_presets[module.index()];
            let tweaked = state.module_preset_tweaked(module);
            options.extend(module.presets().iter().enumerate().map(|(index, preset)| {
                let active = active_index == Some(index);
                let mut label = preset.name.to_owned();
                if active && tweaked {
                    label.push_str(" *");
                }
                MenuOption {
                    label,
                    action: DropdownAction::SelectModulePreset { module, index },
                    active,
                }
            }));
        }
    }
    options
}

fn dropdown_row(
    p: &Palette,
    accent: Color,
    id: DropdownId,
    index: usize,
    option: MenuOption,
) -> El {
    let MenuOption {
        label,
        action,
        active,
    } = option;
    row()
        .key(format!("dropdown-row-{}-{index}", id.index()))
        .role("button")
        .label(label.clone())
        .focusable(true)
        .w_full()
        .h(DROPDOWN_ROW_H)
        .min_h(DROPDOWN_ROW_H)
        .px(8.0)
        .gap(7.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(if active {
            accent.alpha(0.13)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(p.panel_hi)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.select_dropdown(action))
        .child(
            el().size(6.0, 6.0)
                .radius(3.0)
                .fill(if active { accent } else { p.line })
                .shrink_by(0.0),
        )
        .child(
            super::theme::label(&label, TYPE_BUTTON, 650.0, p.ink)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
}

/// The open hardware menu, if any. The root overlay owns positioning; this only builds the
/// surface and reports the width/height it must reserve for flipping.
pub(crate) fn dropdown_menu(state: &State) -> Option<DropdownMenu> {
    let id = state.dropdown_open()?;
    let p = super::theme::palette(state.settings.theme);
    let accent = dropdown_accent(p, id);
    let options = dropdown_options(state, id);
    let width = dropdown_width(id);
    let height = dropdown_height(options.len());

    let list = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(1.0)
        .scroll(ScrollSpec::default())
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, option)| dropdown_row(p, accent, id, index, option)),
        );

    let el = col()
        .w(width)
        .min_w(width)
        .h(height)
        .min_h(height)
        .padding(DROPDOWN_PAD)
        .fill(p.panel)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .child(list);

    Some(DropdownMenu { el, width, height })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropdown_widths_fit_their_contents() {
        assert_eq!(dropdown_width(DropdownId::Output), 250.0);
        assert_eq!(dropdown_width(DropdownId::DeckInput(0)), 230.0);
        assert_eq!(dropdown_width(DropdownId::DeckInput(1)), 230.0);
        assert_eq!(dropdown_width(DropdownId::Skin), 150.0);
        assert_eq!(dropdown_width(DropdownId::SoundPreset), 220.0);
        assert_eq!(
            dropdown_width(DropdownId::ModulePreset(ModuleKind::Siren)),
            210.0
        );
    }

    #[test]
    fn dropdown_height_caps_visible_rows() {
        assert_eq!(dropdown_height(1), DROPDOWN_ROW_H + 2.0 * DROPDOWN_PAD);
        assert_eq!(
            dropdown_height(DROPDOWN_MAX_ROWS),
            DROPDOWN_MAX_ROWS as f32 * DROPDOWN_ROW_H + 2.0 * DROPDOWN_PAD
        );
        assert_eq!(
            dropdown_height(DROPDOWN_MAX_ROWS + 3),
            DROPDOWN_MAX_ROWS as f32 * DROPDOWN_ROW_H + 2.0 * DROPDOWN_PAD
        );
    }
}
