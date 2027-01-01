//! Layout settings: Mirrored Decks, the order of the full-width rows and the rack's unit slots.

#![forbid(unsafe_code)]

use super::{SettingsTab, hairline, pane, placeholder, section_title, setting_line};
use crate::State;
use crate::preset::{FullRowId, LayoutConfig, LayoutMode, UnitSlotId};
use crate::ui::theme::{HARDWARE_RADIUS, Palette, TYPE_META, label};
use crate::ui::tooltip::TooltipExt;
use rune::{Color, Cursor, El, Icon, col, el, icon, row};
use slktr_core::i18n::reason;
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::Locale;
use slktr_ui::button::{TextButton, TextButtonColors, text_button};
use slktr_ui::icons::{MENU_DOWN, MENU_UP};
use slktr_ui::settings::{
    SlotReorderSpec, SlotWords, ToggleSwitchSpec, slot_chip, slot_reorder_row, toggle_switch,
};

const DECKS_WORDS: &str = "decks deck b mirrored mirror symmetrical waveforms";
const ROWS_WORDS: &str =
    "full-width rows order move show hide panels library fx rack sampler isolators";
const UNITS_WORDS: &str =
    "unit slots order move mic tape echo reverb dub filter aux punch dub siren fx rack";
const RESET_WORDS: &str = "reset default layout";
pub(super) const KEYWORDS: &[&str] = &[DECKS_WORDS, ROWS_WORDS, UNITS_WORDS, RESET_WORDS];

/// Copies the live panel visibility into the layout and writes the settings.
fn persist(state: &mut State) {
    let layout = &mut state.settings.layout_config;
    layout.show_library = state.library_visible;
    layout.show_fx_rack = state.fx_visible;
    layout.show_mic = state.mic_visible;
    layout.show_sampler = !state.settings.sampler_hidden;
    if let Err(error) = crate::preset::save_settings(&state.settings) {
        state.status = say::StatusSettingsSaveFailed {
            error: reason(&error),
        }
        .say();
    }
}

fn set_library(state: &mut State, show: bool) {
    // The header's own toggle also closes the library menu and any half-made crate.
    if state.library_visible != show {
        state.toggle_dj_library();
    }
}

fn set_fx_rack(state: &mut State, show: bool) {
    if state.fx_visible != show {
        state.toggle_fx_console();
    }
}

fn set_mic(state: &mut State, show: bool) {
    if state.mic_visible != show {
        state.toggle_mic_panel();
    }
}

fn set_sampler(state: &mut State, show: bool) {
    // The header's own toggle, so both behave the same at every window height.
    if state.sampler_shown() != show {
        state.toggle_sampler_panel();
    }
}

fn row_visible(state: &State, id: FullRowId) -> bool {
    match id {
        FullRowId::Library => state.library_visible,
        FullRowId::FxRack => state.fx_visible,
        FullRowId::Sampler => state.sampler_shown(),
    }
}

/// Swaps `item` with its neighbour, `-1` up or `1` down.
fn shift<T: Copy + PartialEq>(list: &mut [T], item: T, direction: isize) {
    let Some(from) = list.iter().position(|&other| other == item) else {
        return;
    };
    let Some(to) = from
        .checked_add_signed(direction)
        .filter(|&to| to < list.len())
    else {
        return;
    };
    list.swap(from, to);
}

fn move_full_row(state: &mut State, id: FullRowId, direction: isize) {
    state.settings.layout_config = state.settings.layout_config.sanitized();
    shift(&mut state.settings.layout_config.full_rows, id, direction);
    persist(state);
}

fn move_unit(state: &mut State, id: UnitSlotId, direction: isize) {
    state.settings.layout_config = state.settings.layout_config.sanitized();
    shift(&mut state.settings.layout_config.unit_slots, id, direction);
    persist(state);
}

fn reset(state: &mut State) {
    let defaults = LayoutConfig::default();
    set_library(state, defaults.show_library);
    set_fx_rack(state, defaults.show_fx_rack);
    set_mic(state, defaults.show_mic);
    // A short window's drawer leaves the saved choice alone, so reset that as well.
    state.settings.sampler_hidden = !defaults.show_sampler;
    set_sampler(state, defaults.show_sampler);
    state.settings.layout_config = defaults;
    persist(state);
}

fn note(p: &Palette, text: &str) -> El {
    label(text, TYPE_META, 500.0, p.muted)
        .wrap()
        .w_full()
        .shrink_by(0.0)
}

fn section(p: &Palette, title: &str) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(4.0)
        .child(section_title(p, title))
}

fn decks(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let on = state.settings.layout_config.mirrored_decks;
    let switch = toggle_switch(
        p,
        ToggleSwitchSpec {
            key: "settings-layout-mirrored".to_owned(),
            label: TextKey::SettingsLayoutMirrored.text(locale).to_owned(),
            on,
            on_label: TextKey::CommonSwitchOn.text(locale).to_owned(),
            off_label: TextKey::CommonSwitchOff.text(locale).to_owned(),
            disabled: false,
            accent: None,
        },
        |state: &mut State| {
            let layout = &mut state.settings.layout_config;
            layout.mirrored_decks = !layout.mirrored_decks;
            persist(state);
        },
    );
    section(p, TextKey::SettingsLayoutDecks.text(locale))
        .child(setting_line(
            p,
            TextKey::SettingsLayoutMirrored.text(locale),
            switch,
        ))
        .child(note(p, TextKey::SettingsLayoutMirroredHint.text(locale)))
}

fn full_rows(state: &State, p: &Palette, order: &[FullRowId]) -> El {
    let locale = state.settings.locale;
    let mut list = section(p, TextKey::SettingsLayoutFullWidth.text(locale));
    for (index, &id) in order.iter().enumerate() {
        let (key, title, accent) = match id {
            FullRowId::Library => (
                "settings-layout-row-library",
                TextKey::SettingsLibraryNav.text(locale),
                p.blue,
            ),
            FullRowId::FxRack => (
                "settings-layout-row-fx-rack",
                TextKey::SettingsLayoutFxRack.text(locale),
                p.green,
            ),
            FullRowId::Sampler => ("settings-layout-row-sampler", "Sampler", p.amber),
        };
        let visible = row_visible(state, id);
        list = list.child(slot_reorder_row(
            p,
            SlotReorderSpec {
                key: key.to_owned(),
                title: title.to_owned(),
                subtitle: (id == FullRowId::Library && !visible).then(|| {
                    if state.settings.layout == LayoutMode::DualDeck {
                        TextKey::SettingsLayoutIsolatorHiddenDual
                            .text(locale)
                            .to_owned()
                    } else {
                        TextKey::SettingsLayoutIsolatorHiddenSingle
                            .text(locale)
                            .to_owned()
                    }
                }),
                words: slot_words(locale, title, TextKey::SettingsLayoutFullRow, visible),
                visible,
                accent,
                can_move_up: index > 0,
                can_move_down: index + 1 < order.len(),
            },
            move |state: &mut State| {
                let show = !row_visible(state, id);
                match id {
                    FullRowId::Library => set_library(state, show),
                    FullRowId::FxRack => set_fx_rack(state, show),
                    FullRowId::Sampler => set_sampler(state, show),
                }
                persist(state);
            },
            move |state: &mut State| move_full_row(state, id, -1),
            move |state: &mut State| move_full_row(state, id, 1),
        ));
    }
    list
}

/// Up or down button for a slot that has no visibility switch of its own.
fn move_button(
    p: &Palette,
    key: String,
    name: String,
    glyph: &'static Icon,
    enabled: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let face = el()
        .key(key)
        .role("button")
        .label(name)
        .size(22.0, 22.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .child(icon(glyph, 12.0).color(if enabled { p.muted } else { p.dim }));
    if !enabled {
        return face.focusable(false).disabled(true).opacity(0.4);
    }
    face.focusable(true)
        .press_on_return()
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
}

fn slot_words(locale: Locale, title: &str, tag: TextKey, visible: bool) -> SlotWords {
    let (toggle, toggle_label) = if visible {
        (
            TextKey::TransferHide,
            say::SettingsLayoutHideSlot { title }.with(locale),
        )
    } else {
        (
            TextKey::SettingsLayoutShowButton,
            say::SettingsLayoutShowSlot { title }.with(locale),
        )
    };
    SlotWords {
        tag: tag.text(locale).to_owned(),
        hidden: TextKey::SettingsLayoutSlotHidden.text(locale).to_owned(),
        toggle: toggle.text(locale),
        toggle_label,
        move_up: say::SettingsLayoutMoveUp { title }.with(locale),
        move_down: say::SettingsLayoutMoveDown { title }.with(locale),
    }
}

fn unit_info(locale: Locale, p: &Palette, id: UnitSlotId) -> (&'static str, &'static str, Color) {
    match id {
        UnitSlotId::TapeEcho => ("tape-echo", "Tape Echo", p.green),
        UnitSlotId::Reverb => ("reverb", "Reverb", p.violet),
        UnitSlotId::DubFilter => ("dub-filter", "Dub Filter", p.amber),
        UnitSlotId::AuxPunch => ("aux-punch", "Aux Punch", p.green),
        UnitSlotId::DubSiren => ("dub-siren", "Dub Siren", p.red),
        UnitSlotId::Mic => ("mic", TextKey::CommonStemMic.text(locale), p.violet),
    }
}

fn unit_slots(state: &State, p: &Palette, order: &[UnitSlotId]) -> El {
    let locale = state.settings.locale;
    let mut list = section(p, TextKey::SettingsLayoutRackSlots.text(locale))
        .child(note(p, TextKey::SettingsLayoutMicRackHint.text(locale)));
    for (index, &id) in order.iter().enumerate() {
        let (slug, title, accent) = unit_info(locale, p, id);
        let key = format!("settings-layout-unit-{slug}");
        let can_move_up = index > 0;
        let can_move_down = index + 1 < order.len();
        let up = move |state: &mut State| move_unit(state, id, -1);
        let down = move |state: &mut State| move_unit(state, id, 1);
        list = list.child(if id == UnitSlotId::Mic {
            slot_reorder_row(
                p,
                SlotReorderSpec {
                    key,
                    title: title.to_owned(),
                    subtitle: None,
                    words: slot_words(
                        locale,
                        title,
                        TextKey::SettingsLayoutUnit,
                        state.mic_visible,
                    ),
                    visible: state.mic_visible,
                    accent,
                    can_move_up,
                    can_move_down,
                },
                |state: &mut State| {
                    set_mic(state, !state.mic_visible);
                    persist(state);
                },
                up,
                down,
            )
        } else {
            row()
                .key(key.clone())
                .w_full()
                .shrink_by(0.0)
                .items_center()
                .gap(5.0)
                .py(3.0)
                .child(row().grow(1.0).min_w(0.0).child(slot_chip(
                    p,
                    format!("{key}-chip"),
                    title,
                    TextKey::SettingsLayoutUnit.text(locale),
                    None,
                    accent,
                )))
                .child(move_button(
                    p,
                    format!("{key}-up"),
                    say::SettingsLayoutMoveUp { title }.with(locale),
                    &MENU_UP,
                    can_move_up,
                    up,
                ))
                .child(move_button(
                    p,
                    format!("{key}-down"),
                    say::SettingsLayoutMoveDown { title }.with(locale),
                    &MENU_DOWN,
                    can_move_down,
                    down,
                ))
        });
    }
    list
}

fn reset_row(locale: Locale, p: &Palette) -> El {
    let button = text_button(
        TextButton {
            label: TextKey::SettingsLayoutResetAction.text(locale).to_owned(),
            height: Some(24.0),
            pad_x: 9.0,
            font: 10.0,
            press_on_return: true,
            ..TextButton::new(
                "settings-layout-reset".to_owned(),
                TextKey::SettingsLayoutReset.text(locale),
            )
        },
        TextButtonColors::solid(p, false, p.ink),
    )
    .on_press(reset)
    .text_tooltip(
        TextKey::SettingsLayoutResetLayout.say(),
        Some(TextKey::SettingsLayoutPutEveryPanelBackInIts.say()),
    );
    row().w_full().shrink_by(0.0).child(button)
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let shows = |words| state.settings_shows(SettingsTab::Layout, words);
    let layout = state.settings.layout_config.sanitized();
    let mut sections = Vec::new();
    if shows(DECKS_WORDS) {
        sections.push(decks(state, p));
    }
    if shows(ROWS_WORDS) {
        sections.push(full_rows(state, p, &layout.full_rows));
    }
    if shows(UNITS_WORDS) {
        sections.push(unit_slots(state, p, &layout.unit_slots));
    }
    if sections.is_empty() && !shows(RESET_WORDS) {
        return pane().child(placeholder(p, TextKey::SettingsNoResults.text(locale)));
    }
    let mut body = pane();
    for section in sections {
        body = body.child(section).child(hairline(p));
    }
    body.child(reset_row(locale, p))
}
