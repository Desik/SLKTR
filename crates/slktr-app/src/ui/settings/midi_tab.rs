//! MIDI: ports, presets, how new mappings are learned, and a live controller check.

#![forbid(unsafe_code)]

use super::{hairline, pane, section_title, setting_line};
use crate::State;
use crate::midi::mapping::{BindingKind, RelativeEncoding};
use crate::midi_host::MidiActivity;
use crate::ui::learn::{
    forget_midi_preset_names, is_saved_midi_preset, learn_target_name, midi_preset_names,
};
use crate::ui::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono};
use crate::ui::tooltip::{TooltipExt, tr};
use rune::{Color, Cx, El, ScrollSpec, Tx, col, el, row};
use slktr_core::i18n::TextKey;
use slktr_core::i18n::reason;
use slktr_core::say;
use slktr_core::tooltips::Locale;
use slktr_core::tooltips::TooltipId;
use slktr_ipc::protocol::{MidiPresetLoadParams, MidiPresetSaveParams, MidiSetParams};
use slktr_ui::badge::{Badge, badge};
use slktr_ui::button::{TextButton, TextButtonColors, text_button};
use slktr_ui::pill::{DeviceButton, MenuRow, device_button, settings_menu_row as menu_row};
use slktr_ui::theme::DROPDOWN_ROW_H;

const FIELD_H: f32 = 24.0;
const DEVICE_W: f32 = 210.0;
const PRESET_W: f32 = 180.0;
const ENCODER_W: f32 = 180.0;
const BADGE_W: f32 = 72.0;
const PORT_LIST_W: f32 = DEVICE_W + BADGE_W + 8.0;
const PRESET_LIST_W: f32 = 220.0;
const AUTOMATIC: TextKey = TextKey::UiAutomatic;

const ENCODERS: [(Option<RelativeEncoding>, &str); 4] = [
    (None, "Absolute"),
    (Some(RelativeEncoding::BinaryOffset), "Binary Offset"),
    (Some(RelativeEncoding::TwosComplement), "Two's Complement"),
    (Some(RelativeEncoding::SignMagnitude), "Sign-Magnitude"),
];

/// The list that floats beside its field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    Input,
    Output,
    Preset,
    Encoder,
}

/// What the tab remembers between frames.
#[derive(Default)]
pub(crate) struct MidiTabState {
    menu: Option<Menu>,
    /// Delete was pressed and asks for confirmation.
    delete_armed: bool,
}

impl MidiTabState {
    /// Forgets what must not survive leaving the tab.
    pub(crate) fn leave(&mut self) {
        *self = Self::default();
    }

    /// Closes the open list, if there is one. True when it did.
    pub(crate) fn close_open_dropdown(&mut self) -> bool {
        self.menu.take().is_some()
    }
}

fn toggle_menu(state: &mut State, menu: Menu) {
    let ui = &mut state.settings_ui.midi;
    ui.delete_armed = false;
    ui.menu = (ui.menu != Some(menu)).then_some(menu);
}

fn field(
    state: &State,
    p: &Palette,
    menu: Menu,
    key: &'static str,
    name: &'static str,
    value: String,
    width: f32,
) -> El {
    device_button(
        p,
        DeviceButton {
            key: key.to_owned(),
            label: format!("{name}: {value}"),
            value,
            open: state.settings_ui.midi.menu == Some(menu),
            off: false,
            accent: p.learn,
        },
    )
    .w(width)
    .shrink_by(0.0)
    .on_press(move |state: &mut State| toggle_menu(state, menu))
}

fn option_list(
    p: &Palette,
    key: &'static str,
    width: f32,
    max_height: f32,
    options: Vec<(String, bool)>,
    select: fn(&mut State, usize),
) -> El {
    col()
        .key(key)
        .w(width)
        .max_h(max_height)
        .padding(3.0)
        .gap(1.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.learn)
        .scroll(ScrollSpec::default())
        // Blank parts of the list must not count as the backdrop.
        .on_background_press(|_: &mut State| {})
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (text, active))| {
                    menu_row(
                        p,
                        MenuRow::new(
                            format!("{key}-{index}"),
                            text.clone(),
                            text.clone(),
                            active,
                            p.learn,
                        ),
                    )
                    .w_full()
                    .shrink_by(0.0)
                    .dynamic_tooltip(text, None)
                    .on_press(move |state: &mut State| {
                        select(state, index);
                        state.settings_ui.midi.menu = None;
                    })
                }),
        )
}

/// The open list, floating over the popup so that the pane never moves. The shell draws it in the
/// popup's overlay layer, above the scroll area.
pub(super) fn menu_layer(state: &State, p: &Palette, cx: &Cx<State>) -> Option<El> {
    let locale = state.settings.locale;
    let menu = state.settings_ui.midi.menu?;
    let (trigger, key, width) = match menu {
        Menu::Input => (
            "settings-midi-input",
            "settings-midi-input-list",
            PORT_LIST_W,
        ),
        Menu::Output => (
            "settings-midi-output",
            "settings-midi-output-list",
            PORT_LIST_W,
        ),
        Menu::Preset => (
            "settings-midi-preset",
            "settings-midi-preset-list",
            PRESET_LIST_W,
        ),
        Menu::Encoder => (
            "settings-midi-encoder",
            "settings-midi-encoder-list",
            ENCODER_W,
        ),
    };
    let anchor = cx.window_layout(trigger)?;
    let (options, select): (_, fn(&mut State, usize)) = match menu {
        Menu::Input => (
            port_options(
                locale,
                state.midi.available_ports(),
                state.midi.wanted_port(),
            ),
            select_input,
        ),
        Menu::Output => (
            port_options(
                locale,
                state.midi_host.out.available_ports(),
                state.midi_host.out.wanted_port(),
            ),
            select_output,
        ),
        Menu::Preset => (preset_options(&state.midi_host.active_preset), load_preset),
        Menu::Encoder => (
            encoder_options(state.midi_host.learn_options.relative),
            select_encoder,
        ),
    };
    let window = state.window_size();
    let max_height = (window[1] - 12.0).max(DROPDOWN_ROW_H);
    // Rows, the 1 pt gaps between them, then padding and border.
    let height = (options.len() as f32 * (DROPDOWN_ROW_H + 1.0) + 7.0).min(max_height);
    let [x, y] = crate::ui::dropdown_position(anchor, [width, height], window);
    let scrim = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::TRANSPARENT)
        .on_background_press(|state: &mut State| state.settings_ui.midi.menu = None);
    Some(
        el().key("settings-midi-menu-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(scrim)
            .child(option_list(p, key, width, max_height, options, select).absolute(x, y)),
    )
}

fn button_face(p: &Palette, key: &'static str, caption: &'static str, pressed: bool) -> El {
    text_button(
        TextButton {
            height: Some(FIELD_H),
            min_height: Some(FIELD_H),
            pad_x: 8.0,
            font: TYPE_BUTTON_SMALL,
            weight: if pressed { 700.0 } else { 500.0 },
            press_on_return: true,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: p.panel_hi,
            border: Some(if pressed { p.red } else { p.line }),
            ink: if pressed { p.red } else { p.ink },
            hover_fill: Some(p.control_hover),
            hover_border: Some(if pressed { p.red } else { p.control_hover_line }),
            press_fill: Some(p.well),
        },
    )
    .shrink_by(0.0)
}

fn toggle_pill(p: &Palette, key: &'static str, caption: &'static str, on: bool) -> El {
    text_button(
        TextButton {
            role: "switch",
            checked: Some(on),
            height: Some(FIELD_H),
            min_height: Some(FIELD_H),
            pad_x: 8.0,
            font: TYPE_BUTTON_SMALL,
            weight: if on { 700.0 } else { 500.0 },
            press_on_return: true,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: if on {
                p.status_ok.alpha(0.14)
            } else {
                p.panel_hi
            },
            border: Some(if on { p.status_ok.alpha(0.3) } else { p.line }),
            ink: if on { p.status_ok } else { p.dim },
            hover_fill: Some(if on {
                p.status_ok.alpha(0.2)
            } else {
                p.control_hover
            }),
            hover_border: Some(if on {
                p.status_ok
            } else {
                p.control_hover_line
            }),
            press_fill: Some(p.well),
        },
    )
    .shrink_by(0.0)
}

/// The MIDI Learn button of the pane header. Learning needs the console, so Settings closes.
pub(super) fn header_action(_state: &State, p: &Palette) -> Option<El> {
    Some(
        button_face(p, "settings-midi-learn", "MIDI Learn", false)
            .tooltip(TooltipId::MidiLearn)
            .on_press(|state: &mut State| {
                state.close_settings();
                if !state.settings_open() && !state.learn.active() {
                    state.toggle_midi_learn();
                }
            }),
    )
}

// ── MIDI device ──────────────────────────────────────────────────────────────────────────────

fn set_midi(state: &mut State, params: MidiSetParams) {
    if let Err(error) = state.ipc_midi_set(params, &mut false) {
        state.status = say!(TextKey::SayCouldNotChangeTheMidiSetting, error.message);
    }
}

/// `connected` is a port that is open. Without one, `waiting` says whether one is expected.
fn port_badge(
    locale: Locale,
    p: &Palette,
    key: &'static str,
    connected: bool,
    waiting: bool,
) -> El {
    let (text, color) = if connected {
        (TextKey::UiConnectedCaps.text(locale), p.status_ok)
    } else if waiting {
        (TextKey::UiWaitingCaps.text(locale), p.status_warn)
    } else {
        (TextKey::SwitchOff.text(locale), p.dim)
    };
    row()
        .w(BADGE_W)
        .shrink_by(0.0)
        .child(badge(p, Badge::well(text, color)).key(key))
}

fn port_options(locale: Locale, ports: &[String], wanted: Option<&str>) -> Vec<(String, bool)> {
    let mut options = vec![(AUTOMATIC.text(locale).to_owned(), wanted.is_none())];
    options.extend(ports.iter().map(|port| {
        let active = wanted.is_some_and(|wanted| wanted.eq_ignore_ascii_case(port));
        (port.clone(), active)
    }));
    options
}

/// The port request for a row of [`port_options`].
fn port_request(ports: &[String], index: usize) -> Option<String> {
    match index.checked_sub(1) {
        None => Some("auto".to_owned()),
        Some(port) => ports.get(port).cloned(),
    }
}

fn device_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let input = state.midi.active_port();
    let wanted_in = state.midi.wanted_port();
    let output = state.midi_host.out.active_port();
    let wanted_out = state.midi_host.out.wanted_port();
    let feedback = state.midi_host.out.enabled();
    let note = TextKey::UiWantedRestoresLEDsOnReconnect
        .with(locale, &[wanted_in.unwrap_or(AUTOMATIC.text(locale))]);
    let shown = |port: Option<&str>, wanted: Option<&str>| {
        port.or(wanted).unwrap_or(AUTOMATIC.text(locale)).to_owned()
    };

    col()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(label(
            TextKey::MidiDevice.text(locale),
            TYPE_BUTTON_SMALL,
            700.0,
            p.ink,
        ))
        .child(
            label(&note, TYPE_META, 500.0, p.muted)
                .truncate()
                .w_full()
                .text_tooltip(
                    tr(
                        note.clone(),
                        format!(
                            "Elegido: {} · Restaura los LED al reconectar",
                            wanted_in.unwrap_or(AUTOMATIC.text(Locale::Es))
                        ),
                    ),
                    Some(state.midi.status().into()),
                ),
        )
        .child(
            row()
                .w_full()
                .shrink_by(0.0)
                .items_center()
                .gap(8.0)
                .child(port_badge(
                    locale,
                    p,
                    "settings-midi-input-status",
                    input.is_some(),
                    state.midi.is_waiting(),
                ))
                .child(field(
                    state,
                    p,
                    Menu::Input,
                    "settings-midi-input",
                    TextKey::MidiInputDevice.text(locale),
                    shown(input, wanted_in),
                    DEVICE_W,
                ))
                .child(
                    label(TextKey::MidiInput.text(locale), TYPE_META, 500.0, p.muted)
                        .shrink_by(0.0),
                ),
        )
        .child(
            row()
                .w_full()
                .shrink_by(0.0)
                .items_center()
                .gap(8.0)
                .child(port_badge(
                    locale,
                    p,
                    "settings-midi-output-status",
                    feedback && output.is_some(),
                    feedback && state.midi_host.out.is_waiting(),
                ))
                .child(field(
                    state,
                    p,
                    Menu::Output,
                    "settings-midi-output",
                    TextKey::MidiOutputDevice.text(locale),
                    shown(output, wanted_out),
                    DEVICE_W,
                ))
                .child(
                    label(TextKey::MidiOutput.text(locale), TYPE_META, 500.0, p.muted)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    toggle_pill(p, "settings-midi-led", "LED", feedback)
                        .tooltip(TooltipId::MidiLearnLedToggle)
                        .on_press(move |state: &mut State| {
                            set_midi(
                                state,
                                MidiSetParams {
                                    feedback_enabled: Some(!feedback),
                                    ..Default::default()
                                },
                            );
                        }),
                ),
        )
}

fn select_input(state: &mut State, index: usize) {
    if let Some(port) = port_request(state.midi.available_ports(), index) {
        set_midi(
            state,
            MidiSetParams {
                input_port: Some(port),
                ..Default::default()
            },
        );
    }
}

fn select_output(state: &mut State, index: usize) {
    if let Some(port) = port_request(state.midi_host.out.available_ports(), index) {
        set_midi(
            state,
            MidiSetParams {
                output_port: Some(port),
                ..Default::default()
            },
        );
    }
}

// ── Preset & actions ─────────────────────────────────────────────────────────────────────────

fn load_preset(state: &mut State, index: usize) {
    let Some(name) = midi_preset_names().get(index).cloned() else {
        return;
    };
    if let Err(error) = state.ipc_midi_preset_load(MidiPresetLoadParams { name }, &mut false) {
        state.status = say!(TextKey::SayCouldNotLoadMidiPreset, error.message);
    }
}

impl State {
    /// Save, in Settings and in the MIDI Learn bar: saves the mapping, and writes it back into
    /// the saved preset in use.
    pub(crate) fn save_mapping_and_preset(&mut self) {
        self.save_mapping_to_config();
        let name = self.midi_host.active_preset.clone();
        if !is_saved_midi_preset(&name) {
            return;
        }
        let params = MidiPresetSaveParams {
            name,
            overwrite: true,
        };
        if let Err(error) = self.ipc_midi_preset_save(params) {
            self.status = say!(TextKey::SayCouldNotSaveMidiPreset, error.message);
        }
    }
}

/// The first press asks, the second removes the preset file. The loaded mapping stays.
fn delete_preset(state: &mut State) {
    if !state.settings_ui.midi.delete_armed {
        state.settings_ui.midi.delete_armed = true;
        return;
    }
    state.settings_ui.midi.delete_armed = false;
    let name = state.midi_host.active_preset.clone();
    if !is_saved_midi_preset(&name) {
        return;
    }
    let path = crate::preset::midi_presets_dir().join(format!("{name}.json"));
    state.status = match std::fs::remove_file(&path) {
        Ok(()) => say!(TextKey::SayDeletedMidiPresetTheMappingStays, &name),
        Err(error) => say!(TextKey::SayCouldNotDeleteMidiPreset, &name, reason(&error)),
    };
    forget_midi_preset_names();
}

fn preset_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let active = state.midi_host.active_preset.as_str();
    let saved = is_saved_midi_preset(active);
    let armed = state.settings_ui.midi.delete_armed;
    let actions = row()
        .shrink_by(0.0)
        .items_center()
        .gap(5.0)
        .child(
            button_face(
                p,
                "settings-midi-default",
                TextKey::MidiDefaultButton.text(locale),
                false,
            )
            .text_tooltip(
                tr(
                    "Restore the built-in mapping; this replaces the current one",
                    "Restaurar la asignación de fábrica; sustituye la actual",
                ),
                None,
            )
            .on_press(State::reset_mapping_to_builtin),
        )
        .child(
            button_face(
                p,
                "settings-midi-save",
                TextKey::MidiSaveButton.text(locale),
                false,
            )
            .text_tooltip(tr("Save the mapping", "Guardar la asignación"), None)
            .on_press(State::save_mapping_and_preset),
        )
        .child(
            button_face(
                p,
                "settings-midi-load",
                TextKey::MidiLoadButton.text(locale),
                false,
            )
            .text_tooltip(
                tr("Load the saved mapping", "Cargar la asignación guardada"),
                None,
            )
            .on_press(State::load_mapping_from_config),
        )
        .child(
            button_face(
                p,
                "settings-midi-export",
                TextKey::MidiExportButton.text(locale),
                false,
            )
            .text_tooltip(
                tr(
                    "Export the mapping to a file",
                    "Exportar la asignación a un archivo",
                ),
                None,
            )
            .on_press(|state: &mut State, tx: &mut Tx| {
                crate::ui::actions::export_mapping(state.settings.locale, tx)
            }),
        )
        .child(
            button_face(
                p,
                "settings-midi-import",
                TextKey::MidiImportButton.text(locale),
                false,
            )
            .text_tooltip(
                tr(
                    "Import a mapping from a file",
                    "Importar una asignación de un archivo",
                ),
                None,
            )
            .on_press(|state: &mut State, tx: &mut Tx| {
                crate::ui::actions::import_mapping(state.settings.locale, tx)
            }),
        );

    col()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(label(
            TextKey::UiPresetActions.text(locale),
            TYPE_BUTTON_SMALL,
            700.0,
            p.ink,
        ))
        .child(
            row()
                .w_full()
                .shrink_by(0.0)
                .items_center()
                .gap(8.0)
                .child(
                    field(
                        state,
                        p,
                        Menu::Preset,
                        "settings-midi-preset",
                        TextKey::UiMidiPreset.text(locale),
                        active.to_owned(),
                        PRESET_W,
                    )
                    .tooltip_with_note(TooltipId::MidiLearnPresetPicker, active),
                )
                .children(saved.then(|| {
                    let caption = if armed {
                        TextKey::UiConfirmDelete.text(locale)
                    } else {
                        TextKey::UiDelete.text(locale)
                    };
                    button_face(p, "settings-midi-delete", caption, armed)
                        .text_tooltip(
                            tr("Delete this saved preset", "Borrar este preajuste guardado"),
                            None,
                        )
                        .on_press(delete_preset)
                })),
        )
        .child(actions)
}

fn preset_options(active: &str) -> Vec<(String, bool)> {
    midi_preset_names()
        .into_iter()
        .map(|name| {
            let current = name.eq_ignore_ascii_case(active);
            (name, current)
        })
        .collect()
}

// ── Mapping behavior ─────────────────────────────────────────────────────────────────────────

fn behavior_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let fine = state.midi_host.learn_options.fourteen_bit;
    let pickup = state.settings.midi.soft_takeover;
    let encoder = state.midi_host.learn_options.relative;
    let encoder_name = ENCODERS
        .iter()
        .find(|(encoding, _)| *encoding == encoder)
        .map_or("Absolute", |(_, name)| name);

    let pills = row()
        .shrink_by(0.0)
        .gap(5.0)
        .child(
            toggle_pill(p, "settings-midi-14bit", "14-BIT", fine)
                .text_tooltip(
                    tr("Learn 14-bit controls", "Aprender controles de 14 bits"),
                    Some(tr(
                        "A matching fine message raises a new mapping to 14-bit.",
                        "Un mensaje fino coincidente sube la asignación a 14 bits.",
                    )),
                )
                .on_press(move |state: &mut State| {
                    state.midi_host.learn_options.fourteen_bit = !fine;
                    state.remember_learn_options();
                }),
        )
        .child(
            toggle_pill(p, "settings-midi-pickup", "PICKUP", pickup)
                .tooltip(TooltipId::MidiLearnPickupToggle)
                .on_press(move |state: &mut State| {
                    set_midi(
                        state,
                        MidiSetParams {
                            soft_takeover: Some(!pickup),
                            ..Default::default()
                        },
                    );
                }),
        );

    col()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(section_title(p, TextKey::MidiMappingBehavior.text(locale)))
        .child(hairline(p))
        .child(setting_line(
            p,
            TextKey::MidiNewMappings.text(locale),
            pills,
        ))
        .child(hairline(p))
        .child(setting_line(
            p,
            TextKey::MidiEncoderMode.text(locale),
            field(
                state,
                p,
                Menu::Encoder,
                "settings-midi-encoder",
                TextKey::MidiNewEncoder.text(locale),
                encoder_name.to_owned(),
                ENCODER_W,
            )
            .text_tooltip(
                tr(
                    "How new knob mappings read an endless encoder",
                    "Cómo leen un encoder sin fin las nuevas asignaciones",
                ),
                None,
            ),
        ))
}

fn encoder_options(current: Option<RelativeEncoding>) -> Vec<(String, bool)> {
    ENCODERS
        .iter()
        .map(|(encoding, name)| ((*name).to_owned(), *encoding == current))
        .collect()
}

fn select_encoder(state: &mut State, index: usize) {
    if let Some((encoding, _)) = ENCODERS.get(index) {
        state.midi_host.learn_options.relative = *encoding;
        state.remember_learn_options();
    }
}

// ── Controller check ─────────────────────────────────────────────────────────────────────────

/// The raw value over the top of its range.
fn value_text(last: MidiActivity) -> String {
    let fine = last.fourteen_bit || last.kind == BindingKind::PitchBend;
    let max = if fine { 16_383 } else { 127 };
    format!("{} / {max}", last.value)
}

fn readout(p: &Palette, name: &str, value: &str) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(label(name, TYPE_META, 500.0, p.muted))
        .child(mono(value.to_owned(), TYPE_BUTTON_SMALL, 500.0, p.muted).truncate())
}

fn controller_check(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let last = state.midi_host.last_message();
    let none = || "--".to_owned();
    let (channel, control, value, target, share) = last.map_or_else(
        || (none(), none(), none(), none(), 0.0),
        |last| {
            (
                format!("{:02}", last.channel),
                last.control_label(locale),
                value_text(last),
                last.target.map_or_else(
                    || TextKey::UiUnmapped.text(locale).to_owned(),
                    |target| learn_target_name(target).get(locale).to_owned(),
                ),
                last.normalized(),
            )
        },
    );
    let heading = if last.is_some() {
        TextKey::UiLiveInputCaps.text(locale)
    } else {
        TextKey::UiWaitingForMidiInput.text(locale)
    };
    let note = if state.settings.midi.soft_takeover {
        TextKey::UiPickupWaitsForTheKnobTo.text(locale)
    } else {
        TextKey::UiPickupIsOffAKnobTakes.text(locale)
    };
    col()
        .key("settings-midi-check")
        .w_full()
        .shrink_by(0.0)
        .padding(12.0)
        .gap(10.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(section_title(p, TextKey::MidiControllerCheck.text(locale)))
                .child(label(heading, TYPE_META, 700.0, p.muted).shrink_by(0.0)),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(readout(p, TextKey::UiChannel.text(locale), &channel))
                .child(readout(p, TextKey::UiControl.text(locale), &control))
                .child(readout(p, TextKey::UiValue.text(locale), &value))
                .child(
                    readout(p, TextKey::UiTarget.text(locale), &target)
                        .grow(1.5)
                        .dynamic_tooltip(target.clone(), None),
                ),
        )
        .child(
            el().w_full()
                .h(4.0)
                .shrink_by(0.0)
                .fill(p.line)
                .child(el().h_full().w_frac(share).fill(p.status_ok)),
        )
        .child(label(note, TYPE_META, 500.0, p.muted).wrap().w_full())
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    pane()
        .child(device_section(state, p))
        .child(hairline(p))
        .child(preset_section(state, p))
        .child(behavior_section(state, p))
        .child(controller_check(state, p))
}
