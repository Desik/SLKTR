//! Split slim header wings above Deck A and Deck B (34 px tall) plus the top-left hamburger
//! audio/routing & fullscreen popover menu. Leaving a 292 px gap in the center allows the
//! Master module to extend flush to the top edge of the window.

use super::controls::{
    dense_chip, dropdown_trigger, labeled_icon_button, tiny_button, tiny_button_tx,
};
use super::icons::{MENU, RECORD, RESCAN, STOP};
use super::learn::LearnControl;
use super::theme::{
    HARDWARE_RADIUS, HEADER_H, Palette, TYPE_BRAND, TYPE_BUTTON, TYPE_META, divider, label,
    palette, panel_col,
};
use crate::midi::mapping::MidiAction;
use crate::preset::{ConsoleMode, LayoutMode};
use crate::{DropdownId, MasterSideMode, RecordingUi, State};
use rune::{Color, Cursor, El, Family, Icon, TextStyle, col, el, icon, row, text};

static SLKTR_MARK: Icon = Icon::svg(
    "slktr-mark",
    include_str!("../../assets/icons/slktr-dub-stripes-color-black.svg"),
);

/// Fixed height of both split slim header wings (strictly above Deck A and Deck B).
pub(super) const HEADER_WING_H: f32 = HEADER_H;
const HEADER_CONTROL_H: f32 = 22.0;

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
    accent: Color,
    width: f32,
) -> El {
    dropdown_trigger(state, p, id, accent, width)
        .h(HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .px(if width < 72.0 { 3.0 } else { 5.0 })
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

/// Flat dark hamburger menu button `[ ☰ ]` placed before the layout/mode toggles.
fn hamburger_button(p: &Palette, state: &State) -> El {
    let open = state.hamburger_open;
    el().key("header-hamburger")
        .role("button")
        .label("Audio routing and general menu")
        .checked(open)
        .focusable(true)
        .size(26.0, HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if open { p.control_hover } else { p.panel_hi })
        .border(1.0, if open { p.amber } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { p.amber } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_layout(|state: &mut State, rect: [f32; 4]| state.set_hamburger_anchor(rect))
        .on_press(|state: &mut State| {
            state.autodj_popover_open = false;
            state.toggle_hamburger();
        })
        .child(icon(&MENU, 11.0).color(if open { p.amber } else { p.ink }))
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
        .map(|button| header_button(button, 52.0)),
    )
}

/// Top-level console mode segmented toggle: SELECTOR and DJ MODE share the unified compact top row.
fn mode_toggle(p: &Palette, state: &State) -> El {
    let selector = state.console_mode() == ConsoleMode::Selector;
    let selector_button = dense_chip(
        p,
        "mode-selector",
        "SELECTOR",
        selector,
        p.violet,
        |state| state.set_console_mode(ConsoleMode::Selector),
    );
    let dj_button = dense_chip(p, "mode-dj", "DJ MODE", !selector, p.amber, |state| {
        state.set_console_mode(ConsoleMode::Dj)
    });
    row()
        .gap(2.0)
        .items_center()
        .child(header_button(selector_button, 68.0))
        .child(header_button(dj_button, 62.0))
}

fn brand(p: &Palette) -> El {
    row()
        .gap(3.0)
        .items_center()
        .shrink_by(0.0)
        .child(icon(&SLKTR_MARK, 20.0))
        .child(
            text("SLKTR")
                .font(TextStyle::new(TYPE_BRAND - 2.0, 900.0).family(Family::Named("OpenMono")))
                .color(p.ink),
        )
        .child(version_badge(p))
}

/// Subtle hardware pill toggle switch `FX (●   ) ISO` abutting the Master module edge:
/// muted gray `FX` and `ISO` labels flanking a dark recessed capsule track with a round
/// accent-colored sliding thumb dot (left = FX, right = ISO).
fn recessed_side_toggle(p: &Palette, state: &State, deck: usize) -> El {
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let mode = state.master_side_mode(deck);
    let fx_active = mode == MasterSideMode::Fx;
    let next_mode = if fx_active {
        MasterSideMode::Iso
    } else {
        MasterSideMode::Fx
    };

    let fx_lbl = el()
        .key(format!("header-master-deck-{deck}-fx"))
        .role("button")
        .label(format!(
            "Deck {} Master FX bank",
            if deck == 0 { "A" } else { "B" }
        ))
        .checked(fx_active)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.set_master_side_mode(deck, MasterSideMode::Fx))
        .child(label(
            "FX",
            8.5,
            if fx_active { 750.0 } else { 650.0 },
            if fx_active { p.muted } else { p.dim },
        ));

    let iso_lbl = el()
        .key(format!("header-master-deck-{deck}-iso"))
        .role("button")
        .label(format!(
            "Deck {} Master ISO bank",
            if deck == 0 { "A" } else { "B" }
        ))
        .checked(!fx_active)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.set_master_side_mode(deck, MasterSideMode::Iso))
        .child(label(
            "ISO",
            8.5,
            if !fx_active { 750.0 } else { 650.0 },
            if !fx_active { p.muted } else { p.dim },
        ));

    let thumb = el().size(9.0, 9.0).radius(4.5).fill(accent).shrink_by(0.0);

    let mut track = row()
        .key(format!("header-master-deck-{deck}-switch"))
        .role("button")
        .label(format!(
            "Toggle Deck {} Master FX / ISO bank",
            if deck == 0 { "A" } else { "B" }
        ))
        .focusable(true)
        .size(28.0, 14.0)
        .px(2.0)
        .items_center()
        .shrink_by(0.0)
        .radius(7.0)
        .fill(p.well)
        .border(1.0, p.line)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.set_master_side_mode(deck, next_mode));
    track = if fx_active {
        track.justify_start().child(thumb)
    } else {
        track.justify_end().child(thumb)
    };

    let control = row()
        .key(format!("header-master-deck-{deck}-toggle"))
        .h(22.0)
        .gap(4.0)
        .items_center()
        .shrink_by(0.0)
        .child(fx_lbl)
        .child(track)
        .child(iso_lbl);

    if deck == 1 && state.settings.layout == LayoutMode::SingleDeck {
        control.opacity(0.45)
    } else {
        control
    }
}

fn rule(p: &Palette) -> El {
    el().w(1.0).h(20.0).fill(p.line)
}

pub(super) fn window_controls(p: &Palette, maximized: bool, fullscreen: bool) -> El {
    static MIN: Icon = Icon {
        name: "window-min",
        view: 12.0,
        body: r#"<path fill="currentColor" d="M1 8h10v1.4H1Z"/>"#,
    };
    static MAX: Icon = Icon {
        name: "window-max",
        view: 12.0,
        body: r#"<path fill="none" stroke="currentColor" stroke-width="1.3" d="M2 2h8v8H2Z"/>"#,
    };
    static RESTORE: Icon = Icon {
        name: "window-restore",
        view: 12.0,
        body: r#"<path fill="none" stroke="currentColor" stroke-width="1.2" d="M1.5 4h6.5v6.5H1.5ZM4 3V1.5h6.5V8H9"/>"#,
    };
    static CLOSE: Icon = Icon {
        name: "window-close",
        view: 12.0,
        body: r#"<path stroke="currentColor" stroke-width="1.5" d="M2 2l8 8M2 10l8-8"/>"#,
    };
    let button = |glyph: &'static Icon, caption: &'static str| {
        header_button(
            el().key(glyph.name)
                .role("button")
                .label(caption)
                .help(caption)
                .focusable(true)
                .cursor(Cursor::Pointer)
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.line)
                .hover_fill(p.control_hover)
                .hover_border(p.control_hover_line)
                .child(icon(glyph, 12.0).color(p.ink)),
            22.0,
        )
    };
    let zoom = if maximized || fullscreen {
        button(&RESTORE, "Restore")
    } else {
        button(&MAX, "Maximize")
    };
    row()
        .gap(2.0)
        .shrink_by(0.0)
        .child(button(&MIN, "Minimize").on_press(|_: &mut State, tx: &mut rune::Tx| tx.minimize()))
        .child(zoom.on_press(move |_: &mut State, tx: &mut rune::Tx| {
            if fullscreen {
                tx.set_full_screen(false);
            } else {
                tx.toggle_maximized();
            }
        }))
        .child(
            button(&CLOSE, "Close")
                .hover_fill(p.red.alpha(0.4))
                .hover_border(p.red)
                .on_press(|state: &mut State, tx: &mut rune::Tx| {
                    // Rune's programmatic close bypasses the user close hook.
                    if matches!(
                        crate::on_close_request(state, tx),
                        rune::CloseResponse::Close
                    ) {
                        tx.close_window();
                    }
                }),
        )
}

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
    header_button(stop, 54.0).learn_press(state, MidiAction::GlobalStop)
}

fn recording_controls(state: &State, p: &Palette) -> El {
    let (rec_w, save_w, discard_w, gap) = (44.0, 34.0, 18.0, 2.0);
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
                .gap(gap)
                .items_center()
                .child(header_button(save, save_w))
                .child(header_button(discard, discard_w));
        }
        RecordingUi::ChoosingPath(_) | RecordingUi::Writing(_) => {
            return label("Saving…", TYPE_META, 700.0, p.amber)
                .key("saving-recording")
                .w(rec_w);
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
        rec_w,
    )
    .learn_press(state, MidiAction::ToggleRecord)
}

/// Slim 34 px left header wing strictly above Deck A:
/// `SLKTR <version>` · `[ ☰ ]` · `[ 1 DECK | 2 DECK ]` · `[ SELECTOR | DJ MODE ]` ... `[ FX | ISO ]`
pub(crate) fn left_header_wing(state: &State, compact: bool) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .key("header-left-wing")
        .w_full()
        .window_drag()
        .h(HEADER_WING_H)
        .min_h(HEADER_WING_H)
        .shrink_by(0.0)
        .px(6.0)
        .py(0.0)
        .justify_center()
        .child(
            row()
                .w_full()
                .h_full()
                .items_center()
                .gap(if compact { 2.0 } else { 6.0 })
                .child(brand(p))
                .child(hamburger_button(p, state))
                .child(layout_toggle(p, state))
                .child(mode_toggle(p, state))
                .child(el().grow(1.0).min_w(0.0))
                .children(
                    compact.then(|| header_selector(state, p, DropdownId::Skin, p.violet, 55.0)),
                )
                .child(recessed_side_toggle(p, state, 0)),
        )
}

/// Slim 34 px right header wing strictly above Deck B:
/// `[ FX | ISO ]` ... `[ PRESET ▼ ] [ NEW ] [ LOAD ] [ SAVE ] [ RESET ] SKIN [ ■■■▼ ] [ MIDI LEARN ] ● REC [ PANIC ] [ Window controls ]`
pub(crate) fn right_header_wing(state: &State, compact: bool, controls: El) -> El {
    let p = palette(state.settings.theme);
    let mut r = row()
        .w_full()
        .h_full()
        .items_center()
        .gap(if compact { 1.0 } else { 2.0 })
        .child(recessed_side_toggle(p, state, 1))
        .child(el().grow(1.0).min_w(0.0))
        .child(super::presets::preset_strip(state, compact))
        .child(rule(p));
    if !compact {
        r = r
            .child(label("SKIN", TYPE_META, 800.0, p.dim).key("header-skin-label"))
            .child(header_selector(state, p, DropdownId::Skin, p.violet, 55.0));
    }
    let r = r
        .child(header_button(super::learn::learn_toggle(state), 64.0))
        .child(recording_controls(state, p))
        .child(rule(p))
        .child(global_stop_control(state, p))
        .child(controls);
    panel_col(p)
        .key("header-right-wing")
        .w_full()
        .window_drag()
        .h(HEADER_WING_H)
        .min_h(HEADER_WING_H)
        .shrink_by(0.0)
        .px(if compact { 4.0 } else { 6.0 })
        .py(0.0)
        .justify_center()
        .child(r)
}

/// Combined slim header wing used only in `SingleDeck` mode where there is no Deck B right wing.
pub(crate) fn single_deck_header_wing(state: &State, compact: bool, controls: El) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .key("header-single-wing")
        .w_full()
        .window_drag()
        .h(HEADER_WING_H)
        .min_h(HEADER_WING_H)
        .shrink_by(0.0)
        .px(6.0)
        .py(0.0)
        .justify_center()
        .child(
            row()
                .w_full()
                .h_full()
                .items_center()
                .gap(if compact { 3.0 } else { 5.0 })
                .child(brand(p))
                .child(hamburger_button(p, state))
                .child(layout_toggle(p, state))
                .child(mode_toggle(p, state))
                .child(el().grow(1.0).min_w(0.0))
                .child(super::presets::preset_strip(state, compact))
                .child(rule(p))
                .child(label("SKIN", TYPE_META, 800.0, p.dim))
                .child(header_selector(state, p, DropdownId::Skin, p.violet, 55.0))
                .child(header_button(super::learn::learn_toggle(state), 64.0))
                .child(recording_controls(state, p))
                .child(rule(p))
                .child(recessed_side_toggle(p, state, 0))
                .child(global_stop_control(state, p))
                .child(controls),
        )
}

fn menu_section_label(p: &Palette, caption: &'static str) -> El {
    el().w_full()
        .px(6.0)
        .pt(4.0)
        .pb(2.0)
        .child(label(caption, 8.5, 800.0, p.dim))
}

fn menu_routing_row(
    state: &State,
    p: &Palette,
    caption: &'static str,
    id: DropdownId,
    accent: Color,
) -> El {
    row()
        .w_full()
        .px(6.0)
        .py(3.0)
        .gap(8.0)
        .items_center()
        .justify_between()
        .child(label(caption, TYPE_META, 800.0, p.muted))
        .child(header_selector(state, p, id, accent, 152.0))
}

fn menu_action_row<F>(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    badge: Option<(&str, Color)>,
    icon_glyph: Option<&'static Icon>,
    on_press: F,
) -> El
where
    F: Fn(&mut State, &mut rune::Tx) + 'static,
{
    let mut r = row()
        .key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .w_full()
        .h(26.0)
        .min_h(26.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .on_press(on_press);
    if let Some(glyph) = icon_glyph {
        r = r.child(icon(glyph, 10.0).color(p.green));
    }
    r = r.child(
        label(caption, TYPE_BUTTON, 700.0, p.ink)
            .grow(1.0)
            .min_w(0.0),
    );
    if let Some((tag, color)) = badge {
        r = r.child(
            el().px(5.0)
                .py(1.0)
                .radius(HARDWARE_RADIUS)
                .fill(color.alpha(0.16))
                .border(1.0, color.alpha(0.6))
                .child(label(tag, 8.0, 800.0, color)),
        );
    }
    r
}

/// Hamburger audio/routing & general settings popover anchored beneath `[ ☰ ]`.
pub(crate) fn hamburger_menu_overlay(state: &State, is_full_screen: bool) -> Option<El> {
    if !state.hamburger_open {
        return None;
    }
    let p = palette(state.settings.theme);
    let anchor = state.hamburger_anchor();
    let [window_w, _window_h] = state.window_size();
    let menu_w = 304.0;
    let menu_x = if anchor[2] > 0.0 {
        anchor[0].clamp(6.0, (window_w - menu_w - 6.0).max(6.0))
    } else {
        118.0
    };
    let menu_y = if anchor[3] > 0.0 {
        anchor[1] + anchor[3] + 4.0
    } else {
        HEADER_WING_H + 4.0
    };

    let fs_badge = if is_full_screen {
        ("ON", p.amber)
    } else {
        ("OFF", p.dim)
    };
    let engine_summary = if state.output_status.is_empty() {
        "RUNNING"
    } else {
        "LIVE"
    };

    let card = col()
        .key("hamburger-menu-popover")
        .w(menu_w)
        .min_w(menu_w)
        .padding(6.0)
        .gap(2.0)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .child(menu_section_label(p, "AUDIO OUTPUTS"))
        .child(menu_routing_row(
            state,
            p,
            "MAIN / MASTER OUT",
            DropdownId::Output,
            p.green,
        ))
        .child(menu_routing_row(
            state,
            p,
            "PHONES OUT",
            DropdownId::PhonesOutput,
            p.amber,
        ))
        .child(menu_routing_row(
            state,
            p,
            "MIC INPUT",
            DropdownId::DeckInput(0),
            p.violet,
        ))
        .child(el().w_full().py(3.0).child(divider(p)))
        .child(menu_section_label(p, "GENERAL"))
        .child(menu_action_row(
            p,
            "hamburger-toggle-fullscreen",
            "TOGGLE FULLSCREEN (F11)",
            Some(fs_badge),
            None,
            |state, tx| {
                tx.toggle_full_screen();
                state.close_hamburger();
            },
        ))
        .child(menu_action_row(
            p,
            "hamburger-audio-settings",
            "AUDIO ENGINE SETTINGS",
            Some((engine_summary, p.green)),
            None,
            |state, _| {
                state.status = format!(
                    "Audio engine: {} · Phones: {}",
                    state.output_status,
                    state.phones_output_label()
                );
                state.close_hamburger();
            },
        ))
        .child(menu_action_row(
            p,
            "hamburger-rescan-devices",
            "RESCAN DEVICES",
            None,
            Some(&RESCAN),
            |state, _| {
                state.refresh_output_devices();
            },
        ))
        .child(el().w_full().py(3.0).child(divider(p)))
        .child(menu_section_label(p, "LIBRARY"))
        .child(if state.reset_library_confirm {
            row()
                .key("hamburger-reset-library-confirm-row")
                .w_full()
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .items_center()
                .radius(HARDWARE_RADIUS)
                .fill(p.red.alpha(0.14))
                .border(1.0, p.red.alpha(0.55))
                .child(
                    label("RESET ALL LIBRARY DATA?", TYPE_META, 800.0, p.red)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    tiny_button(
                        p,
                        "hamburger-reset-library-confirm",
                        "CONFIRM",
                        true,
                        p.red,
                        |state| {
                            state.reset_library();
                            state.close_hamburger();
                        },
                    )
                    .px(6.0),
                )
                .child(
                    tiny_button(
                        p,
                        "hamburger-reset-library-cancel",
                        "CANCEL",
                        false,
                        p.muted,
                        |state| {
                            state.reset_library_confirm = false;
                        },
                    )
                    .px(5.0),
                )
        } else {
            menu_action_row(
                p,
                "hamburger-reset-library",
                "RESET LIBRARY",
                Some(("CLEAR ALL", p.red)),
                None,
                |state, _| {
                    state.reset_library_confirm = true;
                },
            )
        });

    let scrim = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::TRANSPARENT)
        .on_background_press(|state: &mut State| state.close_hamburger());

    Some(
        el().key("hamburger-menu-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(scrim)
            .child(card.absolute(menu_x, menu_y)),
    )
}
