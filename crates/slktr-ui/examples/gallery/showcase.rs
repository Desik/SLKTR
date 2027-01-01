//! Extra CONTROLS-tab panels below the first screen: every public `slktr-ui` widget with
//! its states, each captioned in small text. The tab scrolls as one page.

use super::Gallery;
use rune::{Color, El, Icon, Live, LiveRev, col, el, icon, row, spacer};
use slktr_ui::badge::{Badge, badge, deck_tag, status_tag};
use slktr_ui::button::{
    ChevronDirection, TextButton, TextButtonColors, accent_keycap, button_face, button_label,
    chevron, down_chevron, fx_hold_paddle_face, keycap, labeled_icon_button,
    labeled_icon_button_trailing, popover_trigger_face, power_button_face, text_button,
    tiny_button_tx, workspace_toggle,
};
use slktr_ui::crossfader::{crossfader_side_button_face, hidden_fader_mark};
use slktr_ui::deck::{
    BeatPulseSpec, HotCuePadSpec, LiveHealthSpec, LiveHealthTone, LoopFaceSpec, PlatterRingLook,
    PlayFaceSpec, PlayLook, PresetPadSpec, beat_pulse_indicator, classic_platter_face,
    compact_rewind_face, countdown_pill, dvs_platter_face, hot_cue_pad_face, live_health_badge,
    live_knob_dial, loop_face, mix_badge, platter_ring_face, play_face, preset_pad_face,
    resolve_platter_ring_visual, resolve_play_visual, signal_meter, sonar_face, wave_alert_strip,
    zero_rpm_readout,
};
use slktr_ui::icons;
use slktr_ui::knob::{KnobArc, KnobLayout, KnobSpec, knob_layout_view};
use slktr_ui::learn::{learn_overlay, learn_overlay_opt};
use slktr_ui::pill::{
    CycleButton, DeviceButton, DropdownFace, DropdownTrigger, FavoriteMark, MenuMarker, MenuRow,
    PresetPill, cycle_button, device_button, dropdown_trigger, favorite_mark,
    favorite_number_button, favorite_toggle, menu_row, preset_pill,
};
use slktr_ui::popover::{palette_swatches, skin_palette_preview, theme_palette_swatches};
use slktr_ui::settings::{
    KeybindCaptureSpec, SelectOption, SelectSpec, SettingRowSpec, SlotReorderSpec, SlotWords,
    TabBadgeTone, TabItem, TabOrientation, TabStripSpec, ToggleSwitchSpec, keybind_capture_row,
    nav_section_header, segmented_control, select_control, select_trigger, setting_row,
    settings_card, slot_reorder_row, tab_strip, toggle_switch,
};
use slktr_ui::theme::{self, HARDWARE_RADIUS, ICON_SM, Palette};
use slktr_ui::toggle::{
    IconTileSpec, SegmentSpec, SegmentTone, SwitchSpec, ToggleSpec, WarningPillSpec, action_chip,
    chip, chip_face, icon_tile_face, segment_face, switch_face, toggle_face, warning_pill,
};

/// Inner width of a full-width controls panel after its 12 pt padding.
const PANEL_INNER_W: f32 = 1288.0;

fn caption(p: &Palette, text: &'static str) -> El {
    theme::label(text, 8.5, 650.0, p.dim)
        .nowrap()
        .shrink_by(0.0)
}

fn state_cell(p: &Palette, widget: El, label: &'static str, width: f32) -> El {
    col()
        .items_center()
        .gap(5.0)
        .w(width)
        .min_w(width)
        .shrink_by(0.0)
        .child(widget)
        .child(caption(p, label))
}

fn flow(p: &Palette, cell_w: f32, gap: f32, items: Vec<(El, &'static str)>) -> El {
    let cols = (((PANEL_INNER_W + gap) / (cell_w + gap)).floor() as usize).max(1);
    let mut grid = col().w_full().min_w(0.0).gap(12.0);
    let mut iter = items.into_iter();
    loop {
        let mut row_el = row().w_full().min_w(0.0).items_start().gap(gap);
        let mut any = false;
        for _ in 0..cols {
            match iter.next() {
                Some((widget, label)) => {
                    any = true;
                    row_el = row_el.child(state_cell(p, widget, label, cell_w));
                }
                None => break,
            }
        }
        if !any {
            break;
        }
        grid = grid.child(row_el);
    }
    grid
}

fn panel(p: &Palette, key: &'static str, title: &'static str, hint: &'static str) -> El {
    theme::panel_col(p)
        .key(key)
        .w_full()
        .min_w(0.0)
        .padding(12.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(theme::label(title, 10.0, 800.0, p.muted))
                .child(spacer())
                .child(theme::label(hint, 9.0, 600.0, p.dim)),
        )
}

fn sub_header(p: &Palette, title: &'static str) -> El {
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(theme::label(title, 9.0, 800.0, p.dim))
        .child(el().grow(1.0).h(1.0).fill(p.line))
}

fn well(p: &Palette, w: f32, h: f32, child: El) -> El {
    el().w(w)
        .min_w(w)
        .h(h)
        .min_h(h)
        .shrink_by(0.0)
        .fill(p.well)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .clip_rounded(HARDWARE_RADIUS)
        .child(child)
}

fn slide_platter(size: f32, children: Vec<El>) -> El {
    let mut box_el = el().size(size, size).min_w(size).min_h(size).shrink_by(0.0);
    for child in children {
        box_el = box_el.child(child);
    }
    box_el
}

fn text_panel(p: &Palette) -> El {
    let button =
        |key: &'static str, active: bool, disabled: bool, colors: TextButtonColors| -> El {
            text_button(
                TextButton {
                    label: format!("Text button {key}"),
                    height: Some(26.0),
                    min_height: Some(26.0),
                    width: Some(116.0),
                    min_width: Some(116.0),
                    pad_x: 8.0,
                    font: 10.0,
                    disabled,
                    checked: Some(active),
                    ..TextButton::new(key, "BUTTON")
                },
                colors,
            )
        };
    let items = vec![
        (
            button(
                "show-tb-solid-idle",
                false,
                false,
                TextButtonColors::solid(p, false, p.green),
            ),
            "SOLID · IDLE",
        ),
        (
            button(
                "show-tb-solid-active",
                true,
                false,
                TextButtonColors::solid(p, true, p.green),
            ),
            "SOLID · ACTIVE",
        ),
        (
            button(
                "show-tb-solid-disabled",
                false,
                true,
                TextButtonColors::solid(p, false, p.green),
            ),
            "SOLID · DISABLED",
        ),
        (
            button(
                "show-tb-tinted-idle",
                false,
                false,
                TextButtonColors::tinted(p, false, p.blue),
            ),
            "TINTED · IDLE",
        ),
        (
            button(
                "show-tb-tinted-active",
                true,
                false,
                TextButtonColors::tinted(p, true, p.blue),
            ),
            "TINTED · ACTIVE",
        ),
        (
            button(
                "show-tb-tinted-disabled",
                false,
                true,
                TextButtonColors::tinted(p, false, p.blue),
            ),
            "TINTED · DISABLED",
        ),
        (
            button(
                "show-tb-outline",
                false,
                false,
                TextButtonColors::outline(p, p.amber),
            ),
            "OUTLINE",
        ),
        (
            button(
                "show-tb-outline-disabled",
                false,
                true,
                TextButtonColors::outline(p, p.amber),
            ),
            "OUTLINE · DISABLED",
        ),
    ];
    let extras = vec![
        (
            labeled_icon_button_trailing(
                p,
                "show-next-trailing",
                "NEXT",
                &icons::NEXT_TRACK,
                false,
                p.green,
            ),
            "LABELED ICON · TRAILING",
        ),
        (
            tiny_button_tx::<Gallery, _>(
                p,
                "show-tiny-tx",
                "TINY TX",
                false,
                p.blue,
                |_: &mut Gallery, _: &mut rune::Tx| {},
            ),
            "TINY BUTTON · TX",
        ),
        (
            button_face(p, "show-face-idle", "Bare face idle", false, p.green)
                .h(24.0)
                .px(10.0)
                .center()
                .child(button_label(p, "FACE", false, 10.0)),
            "BUTTON FACE · IDLE",
        ),
        (
            button_face(p, "show-face-active", "Bare face active", true, p.green)
                .h(24.0)
                .px(10.0)
                .center()
                .child(button_label(p, "FACE", true, 10.0)),
            "BUTTON FACE · ACTIVE",
        ),
        (
            labeled_icon_button(p, "show-icon-play", "PLAY", &icons::PLAY, false, p.green),
            "LABELED ICON",
        ),
    ];
    panel(
        p,
        "showcase-text-buttons",
        "TEXT BUTTONS & COLOR SETS",
        "solid · tinted · outline · idle / active / disabled",
    )
    .child(flow(p, 140.0, 10.0, items))
    .child(sub_header(p, "BUTTON EXTRAS"))
    .child(flow(p, 166.0, 10.0, extras))
}

fn keycap_panel(p: &Palette) -> El {
    let chevrons = row()
        .items_center()
        .gap(6.0)
        .child(chevron(ChevronDirection::Left, 12.0, p.muted))
        .child(chevron(ChevronDirection::Right, 12.0, p.muted))
        .child(chevron(ChevronDirection::Down, 12.0, p.muted))
        .child(down_chevron(12.0, p.dim));
    let items = vec![
        (
            keycap(
                p,
                "show-key-idle",
                "LIB",
                Some(&icons::LIBRARY),
                false,
                p.green,
                76.0,
            ),
            "KEYCAP · IDLE",
        ),
        (
            keycap(
                p,
                "show-key-active",
                "LIB",
                Some(&icons::LIBRARY),
                true,
                p.green,
                76.0,
            ),
            "KEYCAP · ACTIVE",
        ),
        (
            keycap(
                p,
                "show-key-narrow",
                "LIB",
                Some(&icons::LIBRARY),
                false,
                p.green,
                28.0,
            ),
            "KEYCAP · NARROW",
        ),
        (
            keycap(p, "show-key-text", "1", None, false, p.green, 36.0),
            "KEYCAP · TEXT",
        ),
        (
            accent_keycap(
                p,
                "show-accent-idle",
                "DJ",
                Some(&icons::CONSOLE),
                false,
                p.amber,
                68.0,
            ),
            "ACCENT KEYCAP · IDLE",
        ),
        (
            accent_keycap(
                p,
                "show-accent-active",
                "DJ",
                Some(&icons::CONSOLE),
                true,
                p.amber,
                68.0,
            ),
            "ACCENT KEYCAP · ACTIVE",
        ),
        (
            accent_keycap(
                p,
                "show-accent-narrow",
                "DJ",
                Some(&icons::CONSOLE),
                false,
                p.amber,
                28.0,
            ),
            "ACCENT KEYCAP · NARROW",
        ),
        (
            workspace_toggle(
                p,
                "show-ws-idle",
                "LIBRARY",
                &icons::LIBRARY,
                false,
                p.green,
                88.0,
            ),
            "WORKSPACE · IDLE",
        ),
        (
            workspace_toggle(
                p,
                "show-ws-active",
                "LIBRARY",
                &icons::LIBRARY,
                true,
                p.green,
                88.0,
            ),
            "WORKSPACE · ACTIVE",
        ),
        (
            workspace_toggle(
                p,
                "show-ws-narrow",
                "LIBRARY",
                &icons::LIBRARY,
                false,
                p.green,
                28.0,
            ),
            "WORKSPACE · NARROW",
        ),
        (
            popover_trigger_face(p, "show-pop-closed", "Open preset menu", false, p.green),
            "POPOVER TRIGGER · CLOSED",
        ),
        (
            popover_trigger_face(p, "show-pop-open", "Open preset menu", true, p.green),
            "POPOVER TRIGGER · OPEN",
        ),
        (
            power_button_face(p, "show-power-on", "Tape Echo power", true, p.green),
            "POWER SWITCH · ON",
        ),
        (
            power_button_face(p, "show-power-off", "Tape Echo power", false, p.green),
            "POWER SWITCH · OFF",
        ),
        (
            fx_hold_paddle_face(p, "show-hold-up", "FX HOLD up", false, p.green),
            "FX HOLD · UP",
        ),
        (
            fx_hold_paddle_face(p, "show-hold-down", "FX HOLD held", true, p.green),
            "FX HOLD · HELD",
        ),
        (chevrons, "CHEVRONS ← → ↓"),
    ];
    panel(
        p,
        "showcase-keycaps",
        "KEYCAPS, WORKSPACE & SWITCHES",
        "idle · active · narrow · text",
    )
    .child(flow(p, 150.0, 10.0, items))
}

fn pill_panel(p: &Palette) -> El {
    let pill = |key: &'static str, edited: bool, open: bool, wide: bool, accent: Color| {
        preset_pill(
            p,
            PresetPill {
                edited,
                open,
                wide,
                ..PresetPill::new(key, "Tape Echo preset: DUB", "DUB", accent)
            },
        )
    };
    let fav = |key: &'static str, caption: &'static str, active: bool| {
        favorite_number_button(
            p,
            key,
            format!("Favourite {caption}"),
            caption,
            active,
            p.green,
        )
    };
    let items = vec![
        (
            pill("show-pill-narrow", false, false, false, p.green),
            "PRESET · NARROW",
        ),
        (
            pill("show-pill-edited", true, false, false, p.green),
            "PRESET · EDITED",
        ),
        (
            pill("show-pill-open", false, true, false, p.green),
            "PRESET · OPEN",
        ),
        (
            pill("show-pill-wide", false, false, true, p.green),
            "PRESET · WIDE",
        ),
        (
            pill("show-pill-wide-edited", true, false, true, p.green),
            "PRESET · WIDE + EDITED",
        ),
        (fav("show-fav-active", "1", true), "FAVOURITE · ACTIVE"),
        (fav("show-fav-idle", "2", false), "FAVOURITE · IDLE"),
        (
            favorite_mark(p, FavoriteMark::Star { available: true }, p.green),
            "STAR · AVAILABLE",
        ),
        (
            favorite_mark(p, FavoriteMark::Star { available: false }, p.green),
            "STAR · FULL",
        ),
        (
            favorite_mark(p, FavoriteMark::Number(2), p.green),
            "NUMBER MARK · 2",
        ),
    ];
    panel(
        p,
        "showcase-pills",
        "PRESET PILLS & FAVOURITES",
        "default · edited · open · wide · narrow",
    )
    .child(flow(p, 140.0, 10.0, items))
}

fn trigger_panel(state: &Gallery, p: &Palette) -> El {
    let drop = |spec: DropdownTrigger| dropdown_trigger(p, spec).w(170.0);
    let items = vec![
        (
            drop(DropdownTrigger::value(
                "show-dd-normal",
                "Output device",
                "BOOTH",
                p.green,
            )),
            "DROPDOWN · NORMAL",
        ),
        (
            drop(DropdownTrigger {
                face: DropdownFace::Value {
                    value: "BOOTH".to_owned(),
                    edited: true,
                    input: false,
                },
                ..DropdownTrigger::value("show-dd-edited", "Output device", "BOOTH", p.green)
            }),
            "DROPDOWN · EDITED",
        ),
        (
            drop(DropdownTrigger {
                open: true,
                ..DropdownTrigger::value("show-dd-open", "Output device", "BOOTH", p.green)
            }),
            "DROPDOWN · OPEN",
        ),
        (
            drop(DropdownTrigger {
                recessed: true,
                ..DropdownTrigger::value(
                    "show-dd-recessed",
                    "Output device",
                    "SYSTEM DEFAULT",
                    p.green,
                )
            }),
            "DROPDOWN · RECESSED",
        ),
        (
            drop(DropdownTrigger {
                recessed: true,
                face: DropdownFace::Value {
                    value: "Deck A · WASAPI".to_owned(),
                    edited: false,
                    input: true,
                },
                ..DropdownTrigger::value("show-dd-input", "Input device", "", p.green)
            }),
            "DROPDOWN · INPUT",
        ),
        (
            drop(DropdownTrigger {
                face: DropdownFace::Swatches(skin_palette_preview(state.theme)),
                ..DropdownTrigger::value("show-dd-swatches", "Skin", "", p.green)
            }),
            "DROPDOWN · SKIN SWATCHES",
        ),
        (
            drop(DropdownTrigger {
                face: DropdownFace::Preset {
                    caption: "PRESET".to_owned(),
                    compact: false,
                },
                ..DropdownTrigger::value("show-dd-preset", "Preset menu", "", p.green)
            }),
            "DROPDOWN · PRESET",
        ),
        (
            drop(DropdownTrigger {
                face: DropdownFace::Preset {
                    caption: "PRESET".to_owned(),
                    compact: true,
                },
                ..DropdownTrigger::value("show-dd-preset-compact", "Preset menu", "", p.green)
            }),
            "DROPDOWN · PRESET COMPACT",
        ),
        (
            device_button(
                p,
                DeviceButton {
                    key: "show-device".to_owned(),
                    label: "Deck A output device".to_owned(),
                    value: "UltraLite MK5".to_owned(),
                    open: false,
                    off: false,
                    accent: p.green,
                },
            )
            .w(170.0),
            "DEVICE · NORMAL",
        ),
        (
            device_button(
                p,
                DeviceButton {
                    key: "show-device-off".to_owned(),
                    label: "Deck A output device".to_owned(),
                    value: "Not connected".to_owned(),
                    open: false,
                    off: true,
                    accent: p.green,
                },
            )
            .w(170.0),
            "DEVICE · OFF",
        ),
        (
            device_button(
                p,
                DeviceButton {
                    key: "show-device-open".to_owned(),
                    label: "Deck A output device".to_owned(),
                    value: "UltraLite MK5".to_owned(),
                    open: true,
                    off: false,
                    accent: p.green,
                },
            )
            .w(170.0),
            "DEVICE · OPEN",
        ),
        (
            cycle_button(
                p,
                CycleButton {
                    width: Some(140.0),
                    min_width: Some(140.0),
                    shrink: true,
                    ..CycleButton::new("show-cycle", "48 kHz", p.ink)
                },
            ),
            "CYCLE · NORMAL",
        ),
        (
            cycle_button(
                p,
                CycleButton {
                    width: Some(140.0),
                    min_width: Some(140.0),
                    shrink: true,
                    centered: true,
                    ink: p.muted,
                    ..CycleButton::new("show-cycle-centered", "ASYNC", p.muted)
                },
            ),
            "CYCLE · CENTERED",
        ),
    ];
    panel(
        p,
        "showcase-triggers",
        "DROPDOWN TRIGGERS, DEVICES & CYCLES",
        "normal · recessed · skin swatches · compact · open",
    )
    .child(flow(p, 190.0, 10.0, items))
}

fn menu_panel(p: &Palette, theme: theme::ThemeId) -> El {
    let row_well = |widget: El| col().w(260.0).min_w(260.0).shrink_by(0.0).child(widget);
    let pair = |key: &'static str, text: &'static str, mark: FavoriteMark| {
        row()
            .w(260.0)
            .min_w(260.0)
            .items_center()
            .gap(2.0)
            .child(
                menu_row(p, MenuRow::new(key, text, text, false, p.green))
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(favorite_toggle(
                p,
                format!("{key}-fav"),
                format!("Star {text}"),
                mark,
                p.green,
            ))
    };
    let marks = row().items_center().gap(4.0).children((0..4).map(|slot| {
        favorite_toggle(
            p,
            format!("show-fav-mark-{slot}"),
            format!("Favourite mark {}", slot + 1),
            FavoriteMark::Number(slot + 1),
            p.green,
        )
    }));
    let items = vec![
        (
            row_well(
                menu_row(
                    p,
                    MenuRow::new(
                        "show-menu-active",
                        "Serato 48 kHz",
                        "SERATO · 48 kHz",
                        true,
                        p.green,
                    ),
                )
                .w_full(),
            ),
            "MENU ROW · ACTIVE DOT",
        ),
        (
            row_well(
                menu_row(
                    p,
                    MenuRow::new(
                        "show-menu-idle",
                        "Traktor 44.1 kHz",
                        "TRAKTOR · 44.1 kHz",
                        false,
                        p.green,
                    ),
                )
                .w_full(),
            ),
            "MENU ROW · IDLE DOT",
        ),
        (
            row_well(
                menu_row(
                    p,
                    MenuRow {
                        marker: Some(MenuMarker::Swatches(skin_palette_preview(theme))),
                        ..MenuRow::new("show-menu-swatch", "Matte", "Matte", true, p.green)
                    },
                )
                .w_full(),
            ),
            "MENU ROW · SWATCHES",
        ),
        (
            row_well(
                menu_row(
                    p,
                    MenuRow {
                        compact: true,
                        ..MenuRow::new("show-menu-compact", "ABS mode", "ABS", false, p.green)
                    },
                )
                .w_full(),
            ),
            "MENU ROW · COMPACT",
        ),
        (
            row_well(
                menu_row(
                    p,
                    MenuRow {
                        marker: None,
                        ..MenuRow::new("show-menu-plain", "Off", "Off", false, p.green)
                    },
                )
                .w_full(),
            ),
            "MENU ROW · NO MARKER",
        ),
        (
            pair(
                "show-star-avail",
                "DUB DELAY",
                FavoriteMark::Star { available: true },
            ),
            "MENU + STAR · AVAILABLE",
        ),
        (
            pair(
                "show-star-full",
                "TAPE ECHO",
                FavoriteMark::Star { available: false },
            ),
            "MENU + STAR · FULL",
        ),
        (marks, "FAVOURITE MARKS 1 – 4"),
    ];
    panel(
        p,
        "showcase-menus",
        "MENUS & STARS",
        "dot marker · swatches · compact · star states",
    )
    .child(flow(p, 286.0, 10.0, items))
}

fn badge_panel(p: &Palette) -> El {
    let items = vec![
        (badge(p, Badge::solid("LIVE", p.red)), "BADGE · SOLID RED"),
        (badge(p, Badge::solid("OK", p.green)), "BADGE · SOLID GREEN"),
        (
            badge(p, Badge::tinted("UP NEXT", p.green, 0.18, 0.65)),
            "BADGE · TINTED GREEN",
        ),
        (
            badge(p, Badge::tinted("LOADING", p.amber, 0.16, 0.60)),
            "BADGE · TINTED AMBER",
        ),
        (
            badge(p, Badge::well("48 kHz", p.muted)),
            "BADGE · WELL MONO",
        ),
        (
            badge(p, Badge::outline("OUTLINE", p.blue)),
            "BADGE · OUTLINE",
        ),
        (
            deck_tag("UP NEXT", p.green.alpha(0.18), p.green),
            "DECK TAG",
        ),
        (
            deck_tag("LOADING", p.panel_hi, p.amber),
            "DECK TAG · LOADING",
        ),
        (
            status_tag("CALIBRATED", "Calibration complete".to_owned(), p.green),
            "STATUS TAG · OK",
        ),
        (
            status_tag("CHECK SIGNAL", "Signal needs attention".to_owned(), p.red),
            "STATUS TAG · WARN",
        ),
    ];
    panel(
        p,
        "showcase-badges",
        "BADGES & TAGS",
        "solid · tinted · well · outline · deck tag · status tag",
    )
    .child(flow(p, 140.0, 10.0, items))
}

fn toggle_panel(state: &Gallery, p: &Palette) -> El {
    let segment = |key: String,
                   caption: &'static str,
                   tone: SegmentTone,
                   checked: bool,
                   pulse: Option<&Live<f32>>| {
        segment_face(
            p,
            SegmentSpec {
                key,
                caption,
                accessible: format!("{caption} segment"),
                tone,
                accent: p.deck_a,
                checked,
                pulse,
            },
        )
    };
    let seg_pair = |prefix: &'static str, gain: SegmentTone, vol: SegmentTone, pulse: bool| {
        row()
            .w(96.0)
            .min_w(96.0)
            .gap(2.0)
            .child(segment(
                format!("{prefix}-gain"),
                "GAIN",
                gain,
                gain == SegmentTone::Active,
                None,
            ))
            .child(segment(
                format!("{prefix}-vol"),
                "VOL",
                vol,
                vol != SegmentTone::Idle,
                if pulse { Some(&state.play_pulse) } else { None },
            ))
    };
    let tile = |key: &'static str, checked: bool, active: bool, disabled: bool| -> El {
        let fill = if active {
            p.green.alpha(0.18)
        } else if disabled {
            p.panel
        } else {
            p.panel_hi
        };
        let border = if active { p.green } else { p.line };
        let ink = if active {
            p.green
        } else if disabled {
            p.dim
        } else {
            p.muted
        };
        icon_tile_face(IconTileSpec {
            key: key.to_owned(),
            accessible: format!("Icon tile {key}"),
            checked: Some(checked),
            focusable: !disabled,
            width: 26.0,
            height: 22.0,
            fill,
            border,
            hover_fill: p.control_hover,
            hover_border: p.control_hover_line,
            disabled,
            opacity: None,
            pulse: None,
        })
        .child(icon(&icons::SWAP_DISC, ICON_SM).color(ink))
    };
    let hidden_mark = el()
        .size(18.0, 18.0)
        .min_w(18.0)
        .min_h(18.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .child(hidden_fader_mark(p));
    let items = vec![
        (
            seg_pair("show-seg-idle", SegmentTone::Idle, SegmentTone::Idle, false),
            "SEGMENTS · IDLE",
        ),
        (
            seg_pair(
                "show-seg-gain",
                SegmentTone::Active,
                SegmentTone::Idle,
                false,
            ),
            "GAIN ACTIVE",
        ),
        (
            seg_pair(
                "show-seg-vol",
                SegmentTone::Idle,
                SegmentTone::Active,
                false,
            ),
            "VOL ACTIVE",
        ),
        (
            seg_pair(
                "show-seg-warning",
                SegmentTone::Idle,
                SegmentTone::Warning,
                false,
            ),
            "VOL WARNING",
        ),
        (
            seg_pair(
                "show-seg-pulse",
                SegmentTone::Idle,
                SegmentTone::Warning,
                true,
            ),
            "WARNING · PULSING",
        ),
        (
            warning_pill(
                p,
                WarningPillSpec {
                    key: "show-warning-pill".to_owned(),
                    caption: "A VOL",
                    accessible: "Deck A volume fader is low and hidden".to_owned(),
                    pulse: None,
                },
            ),
            "WARNING PILL",
        ),
        (
            warning_pill(
                p,
                WarningPillSpec {
                    key: "show-warning-pill-pulse".to_owned(),
                    caption: "A VOL",
                    accessible: "Deck A volume fader is low and hidden".to_owned(),
                    pulse: Some(&state.play_pulse),
                },
            ),
            "WARNING PILL · PULSE",
        ),
        (
            toggle_face(
                p,
                ToggleSpec {
                    key: "show-toggle-active".to_owned(),
                    caption: "SYNC",
                    active: true,
                    accent: p.deck_a,
                    disabled: false,
                    pad: 6.0,
                },
            ),
            "TOGGLE · ACTIVE",
        ),
        (
            toggle_face(
                p,
                ToggleSpec {
                    key: "show-toggle-idle".to_owned(),
                    caption: "SYNC",
                    active: false,
                    accent: p.deck_a,
                    disabled: false,
                    pad: 6.0,
                },
            ),
            "TOGGLE · IDLE",
        ),
        (
            toggle_face(
                p,
                ToggleSpec {
                    key: "show-toggle-disabled".to_owned(),
                    caption: "SYNC",
                    active: false,
                    accent: p.deck_a,
                    disabled: true,
                    pad: 6.0,
                },
            ),
            "TOGGLE · DISABLED",
        ),
        (
            switch_face(
                p,
                SwitchSpec {
                    key: "show-switch-on".to_owned(),
                    caption: "RIAA",
                    active: true,
                    accent: p.amber,
                    width: 44.0,
                    height: 18.0,
                },
            ),
            "SWITCH · ON",
        ),
        (
            switch_face(
                p,
                SwitchSpec {
                    key: "show-switch-off".to_owned(),
                    caption: "RIAA",
                    active: false,
                    accent: p.amber,
                    width: 44.0,
                    height: 18.0,
                },
            ),
            "SWITCH · OFF",
        ),
        (
            tile("show-tile-idle", false, false, false),
            "ICON TILE · IDLE",
        ),
        (
            tile("show-tile-checked", true, true, false),
            "ICON TILE · CHECKED",
        ),
        (
            tile("show-tile-disabled", false, false, true),
            "ICON TILE · DISABLED",
        ),
        (hidden_mark, "HIDDEN FADER MARK"),
        (
            crossfader_side_button_face(
                p,
                "show-xf-idle",
                "A",
                "Auto-crossfade to Deck A",
                false,
                p.deck_a,
                false,
            ),
            "CROSSFADER · IDLE",
        ),
        (
            crossfader_side_button_face(
                p,
                "show-xf-active",
                "A",
                "Auto-crossfade to Deck A",
                true,
                p.deck_a,
                false,
            ),
            "CROSSFADER · ACTIVE",
        ),
        (
            crossfader_side_button_face(
                p,
                "show-xf-hidden",
                "B",
                "Auto-crossfade to Deck B, hidden low fader",
                false,
                p.deck_b,
                true,
            ),
            "CROSSFADER · HIDDEN FADER",
        ),
        (
            crossfader_side_button_face(
                p,
                "show-xf-hidden-active",
                "B",
                "Auto-crossfade to Deck B, active with hidden low fader",
                true,
                p.deck_b,
                true,
            ),
            "CROSSFADER · ACTIVE + HIDDEN",
        ),
        (
            chip_face(
                p,
                "show-chipface-off",
                "CHIP",
                "Choice chip off",
                Some(false),
                p.green,
            ),
            "CHIP FACE · OFF",
        ),
        (
            chip_face(
                p,
                "show-chipface-on",
                "CHIP",
                "Choice chip on",
                Some(true),
                p.green,
            ),
            "CHIP FACE · ON",
        ),
        (
            chip(
                p,
                "show-chip-off",
                "CHIP",
                "Choice chip off",
                Some(false),
                p.green,
            ),
            "CHIP · OFF",
        ),
        (
            chip(
                p,
                "show-chip-on",
                "CHIP",
                "Choice chip on",
                Some(true),
                p.green,
            ),
            "CHIP · ON",
        ),
        (
            action_chip(p, "show-action-on", "ACTION", "Action chip", true),
            "ACTION CHIP · ENABLED",
        ),
        (
            action_chip(
                p,
                "show-action-disabled",
                "ACTION",
                "Action chip disabled",
                false,
            ),
            "ACTION CHIP · DISABLED",
        ),
    ];
    panel(
        p,
        "showcase-toggles",
        "SEGMENTS, WARNINGS, TOGGLES & CHIPS",
        "idle · active · warning · warning pulsing · disabled",
    )
    .child(flow(p, 150.0, 10.0, items))
}

fn transport_pad_panel(state: &Gallery, p: &Palette) -> El {
    let play = |key: &'static str, caption: &'static str, glyph: &'static Icon, look: PlayLook| {
        play_face(PlayFaceSpec {
            key: key.to_owned(),
            caption,
            glyph,
            visual: resolve_play_visual(p, p.deck_a, look),
            button_px: 8.0,
            pulse: Some(&state.play_pulse),
        })
    };
    let loop_btn = |key: &'static str, caption: &'static str, active: bool, disabled: bool| {
        loop_face(
            p,
            LoopFaceSpec {
                key: key.to_owned(),
                accessible: format!("Auto-loop {caption} beats"),
                caption,
                glyph: &icons::LOOP,
                accent: p.deck_a,
                active,
                disabled,
            },
        )
    };
    let cue_pad =
        |key: &'static str, caption: &str, slot: usize, populated: bool, enabled: bool| {
            row().w(150.0).child(hot_cue_pad_face(
                p,
                HotCuePadSpec {
                    key: key.to_owned(),
                    accessible: format!("Hot cue {}: {caption}", slot + 1),
                    slot,
                    caption: caption.to_owned(),
                    color: p.slot_accents[slot.min(3)],
                    populated,
                    enabled,
                },
            ))
        };
    let preset_pad =
        |key: &'static str, caption: &'static str, slot: usize, active: bool, compact: bool| {
            row().w(150.0).child(preset_pad_face(
                p,
                PresetPadSpec {
                    key: key.to_owned(),
                    accessible: format!("Live preset {}: {caption}", slot + 1),
                    slot,
                    caption: caption.to_owned(),
                    color: p.slot_accents[slot.min(3)],
                    active,
                    compact,
                },
            ))
        };
    let items = vec![
        (
            play("show-play-solid", "PAUSE", &icons::PAUSE, PlayLook::Solid),
            "PLAY · SOLID",
        ),
        (
            play("show-play-waiting", "PLAY", &icons::PLAY, PlayLook::Waiting),
            "PLAY · WAITING · PULSE",
        ),
        (
            play(
                "show-play-disabled",
                "PLAY",
                &icons::PLAY,
                PlayLook::Disabled,
            ),
            "PLAY · DISABLED",
        ),
        (
            compact_rewind_face(
                p,
                "show-rewind".to_owned(),
                "Return to track start",
                &icons::REWIND,
            ),
            "COMPACT REWIND",
        ),
        (loop_btn("show-loop-idle", "4", false, false), "LOOP · IDLE"),
        (
            loop_btn("show-loop-active", "4", true, false),
            "LOOP · ACTIVE",
        ),
        (
            loop_btn("show-loop-disabled", "8", false, true),
            "LOOP · DISABLED",
        ),
        (
            cue_pad("show-cue-populated", "INTRO", 0, true, true),
            "HOT CUE · POPULATED",
        ),
        (
            cue_pad("show-cue-empty", "DROP", 1, false, true),
            "HOT CUE · EMPTY",
        ),
        (
            cue_pad("show-cue-disabled", "LOOP", 2, true, false),
            "HOT CUE · DISABLED",
        ),
        (
            preset_pad("show-preset-active", "LOW CUT", 0, true, false),
            "PRESET PAD · ACTIVE",
        ),
        (
            preset_pad("show-preset-idle", "BRIGHT", 1, false, false),
            "PRESET PAD · IDLE",
        ),
        (
            preset_pad("show-preset-compact", "WIDE BAND", 2, false, true),
            "PRESET PAD · COMPACT",
        ),
    ];
    panel(
        p,
        "showcase-transport",
        "TRANSPORT, PADS & LOOPING",
        "play looks · rewind · loop states · hot cue and preset pads",
    )
    .child(flow(p, 156.0, 10.0, items))
}

fn platter_panel(state: &Gallery, p: &Palette) -> El {
    let classic = |key: &'static str, dimmed: bool| {
        let rev = LiveRev::new();
        let angle = Live::new(0.35);
        slide_platter(
            56.0,
            vec![classic_platter_face(
                p,
                format!("{key}-face"),
                &rev,
                &angle,
                p.deck_a,
                dimmed,
            )],
        )
    };
    let dvs = |key: &'static str, look: PlatterRingLook| {
        let rev = LiveRev::new();
        let angle = Live::new(0.35);
        slide_platter(
            56.0,
            vec![
                dvs_platter_face(
                    p,
                    format!("{key}-face"),
                    &rev,
                    &angle,
                    p.deck_a.alpha(0.95),
                    p.deck_a,
                ),
                platter_ring_face(
                    format!("{key}-ring"),
                    resolve_platter_ring_visual(p, p.deck_a, look),
                    56.0,
                    &state.play_pulse,
                ),
            ],
        )
    };
    let signal = |key: &'static str, lit: bool, quality: f32| {
        let quality_live = Live::new(quality);
        well(
            p,
            32.0,
            20.0,
            signal_meter(p, key, lit, &quality_live, p.deck_a),
        )
    };
    let phase_locked = Live::new(0.42);
    let phase_master = Live::new(0.64);
    let phase_slave = Live::new(0.26);
    let beat = |key: &'static str,
                accessible: &str,
                border: Color,
                bar: Color,
                lamp: Color,
                phase: &Live<f32>| {
        beat_pulse_indicator(
            p,
            BeatPulseSpec {
                key: key.to_owned(),
                accessible: accessible.to_owned(),
                border,
                dot_color: p.amber,
                bar_color: bar,
                lamp_color: lamp,
                pulse: &state.play_pulse,
                phase,
            },
        )
    };
    let items = vec![
        (classic("show-classic-play", false), "CLASSIC · PLAYING"),
        (classic("show-classic-dim", true), "CLASSIC · DIMMED"),
        (
            dvs("show-dvs-solid", PlatterRingLook::Solid),
            "DVS · SOLID RING",
        ),
        (
            dvs("show-dvs-dimmed", PlatterRingLook::Dimmed),
            "DVS · DIMMED RING",
        ),
        (
            dvs("show-dvs-pulsing", PlatterRingLook::PulsingRed),
            "DVS · PULSING RED",
        ),
        (
            dvs("show-dvs-amber", PlatterRingLook::StaticAmber),
            "DVS · STATIC AMBER",
        ),
        (
            slide_platter(
                56.0,
                sonar_face(p, "show-sonar-accent", p.deck_a, &state.play_pulse),
            ),
            "SONAR · ACCENT",
        ),
        (
            slide_platter(
                56.0,
                sonar_face(p, "show-sonar-amber", p.amber, &state.play_pulse),
            ),
            "SONAR · AMBER",
        ),
        (signal("show-sig-lit", true, 0.72), "SIGNAL METER · LIT"),
        (signal("show-sig-unlit", false, 0.0), "SIGNAL METER · UNLIT"),
        (
            beat(
                "show-beat-locked",
                "Beat phase locked",
                p.green.alpha(0.7),
                p.green,
                p.green,
                &phase_locked,
            ),
            "BEAT PULSE · LOCKED",
        ),
        (
            beat(
                "show-beat-master",
                "Master beat phase",
                p.line,
                p.deck_a,
                p.deck_a,
                &phase_master,
            ),
            "BEAT PULSE · MASTER",
        ),
        (
            beat(
                "show-beat-slave",
                "Beat phase",
                p.line,
                p.muted,
                p.dim,
                &phase_slave,
            ),
            "BEAT PULSE · SLAVE",
        ),
        (
            countdown_pill(
                p,
                "show-countdown-2".to_owned(),
                "Handoff countdown: 2".to_owned(),
                2,
            ),
            "COUNTDOWN · BEAT 2",
        ),
        (
            countdown_pill(
                p,
                "show-countdown-4".to_owned(),
                "Handoff countdown: 4".to_owned(),
                4,
            ),
            "COUNTDOWN · BEAT 4",
        ),
    ];
    panel(
        p,
        "showcase-platters",
        "PLATTERS, SONAR & SIGNALS",
        "classic · DVS ring looks · sonar accent and amber · signal and beat indicators",
    )
    .child(flow(p, 130.0, 10.0, items))
}

fn live_panel(p: &Palette) -> El {
    let alert_well = |key: &'static str,
                      accessible: &str,
                      caption_text: &'static str,
                      color: Color,
                      chips: Vec<El>| {
        well(
            p,
            360.0,
            30.0,
            wave_alert_strip(
                p,
                key.to_owned(),
                accessible.to_owned(),
                caption_text,
                color,
                chips,
            ),
        )
    };
    let red_chips = vec![
        slktr_ui::deck::alert_chip(
            p.red,
            "show-alert-relock".to_owned(),
            "RELOCK",
            "Relock timecode",
        ),
        slktr_ui::deck::alert_chip(
            p.red,
            "show-alert-fallback".to_owned(),
            "FALLBACK",
            "Fall back to internal",
        ),
    ];
    let amber_chips = vec![slktr_ui::deck::alert_chip(
        p.amber,
        "show-alert-exit".to_owned(),
        "EXIT",
        "Leave vinyl passthrough",
    )];
    let zero_well = well(
        p,
        360.0,
        30.0,
        zero_rpm_readout(
            p,
            "show-zero-rpm".to_owned(),
            "Deck A platter stopped at 0 RPM".to_owned(),
        ),
    );
    let upper = vec![
        (
            alert_well(
                "show-alert-lost",
                "Deck A warning: timecode signal lost",
                "SIGNAL LOST",
                p.red,
                red_chips,
            ),
            "WAVE ALERT STRIP · RED + CHIPS",
        ),
        (
            alert_well(
                "show-alert-thru",
                "Deck A warning: vinyl passthrough",
                "VINYL THRU",
                p.amber,
                amber_chips,
            ),
            "WAVE ALERT STRIP · AMBER",
        ),
        (
            mix_badge(
                p,
                "show-mix-badge".to_owned(),
                "Mixing to Rockers Dub".to_owned(),
                0.62,
            ),
            "MIX BADGE",
        ),
        (zero_well, "0 RPM READOUT"),
    ];
    let health = |key: &'static str, tone: LiveHealthTone, accessible: &str| {
        live_health_badge(
            p,
            LiveHealthSpec {
                key: key.to_owned(),
                accessible: accessible.to_owned(),
                caption: match tone {
                    LiveHealthTone::Standby => "STANDBY",
                    LiveHealthTone::Healthy => "OK",
                    LiveHealthTone::Drops => "DROPS",
                }
                .to_owned(),
                tone,
            },
        )
    };
    let live_knob = |key: &'static str, accent: Color, fraction: f32, value: &'static str| {
        col()
            .items_center()
            .gap(3.0)
            .child(live_knob_dial(p, accent, 36.0, fraction))
            .child(theme::mono(value.to_owned(), 8.5, 600.0, p.dim))
            .key(key)
    };
    let lower = vec![
        (
            health(
                "show-health-standby",
                LiveHealthTone::Standby,
                "LIVE input on standby",
            ),
            "LIVE HEALTH · STANDBY",
        ),
        (
            health(
                "show-health-ok",
                LiveHealthTone::Healthy,
                "LIVE input healthy",
            ),
            "LIVE HEALTH · OK",
        ),
        (
            health(
                "show-health-drops",
                LiveHealthTone::Drops,
                "LIVE input has dropouts",
            ),
            "LIVE HEALTH · DROPS",
        ),
        (
            live_knob("show-live-gain", p.green, 0.5, "+0.0 dB"),
            "LIVE KNOB · GAIN",
        ),
        (
            live_knob("show-live-hpf", p.amber, 0.35, "58 Hz"),
            "LIVE KNOB · HPF",
        ),
        (
            live_knob("show-live-width", p.blue, 0.62, "62%"),
            "LIVE KNOB · WIDTH",
        ),
        (
            live_knob("show-live-buf", p.violet, 0.42, "12 ms"),
            "LIVE KNOB · BUF",
        ),
    ];
    panel(
        p,
        "showcase-live",
        "LIVE INPUT, ALERTS & HEALTH",
        "alert strips · 0 RPM · mix badge · health badges · live knob dials",
    )
    .child(flow(p, 390.0, 14.0, upper))
    .child(sub_header(p, "LIVE HEALTH & KNOB DIALS"))
    .child(flow(p, 150.0, 10.0, lower))
}

fn extra_panel(state: &Gallery, p: &Palette) -> El {
    let side_knob = |key: &'static str, right: bool, accent: Color, arc: KnobArc| {
        col().w(210.0).min_w(210.0).shrink_by(0.0).child(
            knob_layout_view::<Gallery>(
                p,
                KnobSpec {
                    arc,
                    center_detent: true,
                    ..KnobSpec::new(0.58, accent, 32.0)
                },
                "GAIN",
                "+4.0 dB",
                KnobLayout::SideLabel {
                    dial_slot: 40.0,
                    dial_on_right: right,
                },
            )
            .key(key),
        )
    };
    let compact_knob = knob_layout_view::<Gallery>(
        p,
        KnobSpec::new(0.66, p.violet, 44.0),
        "COMPACT",
        "0.66",
        KnobLayout::StackedCompact(80.0, 44.0),
    )
    .key("show-knob-compact");
    let learn_on = learn_overlay(
        el().size(72.0, 28.0)
            .shrink_by(0.0)
            .center()
            .radius(HARDWARE_RADIUS)
            .fill(p.panel_hi)
            .border(1.0, p.line)
            .child(theme::label("LEARN", 10.0, 750.0, p.muted)),
        p.learn,
    );
    let learn_off = learn_overlay_opt(
        el().size(72.0, 28.0)
            .shrink_by(0.0)
            .center()
            .radius(HARDWARE_RADIUS)
            .fill(p.panel_hi)
            .border(1.0, p.line)
            .child(theme::label("LEARN", 10.0, 750.0, p.muted)),
        None,
    );
    let items = vec![
        (
            side_knob("show-knob-side-left", false, p.green, KnobArc::Unipolar),
            "KNOB · SIDE LABEL LEFT",
        ),
        (
            side_knob("show-knob-side-right", true, p.blue, KnobArc::Bipolar),
            "KNOB · SIDE LABEL RIGHT",
        ),
        (compact_knob, "KNOB · STACKED COMPACT"),
        (
            theme_palette_swatches(p, state.theme, 12.0, 3.0),
            "THEME PALETTE SWATCHES",
        ),
        (
            palette_swatches(p, skin_palette_preview(state.theme), 12.0, 3.0),
            "PALETTE SWATCHES",
        ),
        (learn_on, "LEARN OVERLAY · ON"),
        (learn_off, "LEARN OVERLAY · OFF"),
    ];
    panel(
        p,
        "showcase-extra",
        "KNOB LAYOUTS, SWATCHES & OVERLAYS",
        "side labels · stacked compact · palette swatches · MIDI learn brackets",
    )
    .child(flow(p, 220.0, 12.0, items))
}

/// Every extra CONTROLS panel, stacked below the original first screen.
pub(crate) fn controls_extra(state: &Gallery, p: &Palette) -> El {
    col()
        .key("gallery-controls-extra")
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .child(text_panel(p))
        .child(keycap_panel(p))
        .child(pill_panel(p))
        .child(trigger_panel(state, p))
        .child(menu_panel(p, state.theme))
        .child(badge_panel(p))
        .child(toggle_panel(state, p))
        .child(transport_pad_panel(state, p))
        .child(platter_panel(state, p))
        .child(live_panel(p))
        .child(extra_panel(state, p))
}

fn token_chip(p: &Palette, name: &'static str, color: Color) -> El {
    row()
        .w_full()
        .items_center()
        .gap(6.0)
        .child(
            el().size(14.0, 14.0)
                .shrink_by(0.0)
                .radius(HARDWARE_RADIUS)
                .fill(color)
                .border(1.0, p.line),
        )
        .child(
            theme::mono(name.to_owned(), 9.0, 600.0, p.muted)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
}

/// Dedicated SETTINGS tab showcasing every Phase 2 pure-presentation primitive and semantic token
/// inside the 1360x720 gallery viewport.
pub(crate) fn settings_body(state: &Gallery, p: &Palette) -> El {
    let demo = &state.settings_demo;

    // ── Column 1: Navigation Rail, Horizontal TabStrip, Semantic Tokens ──────
    let engine_strip = tab_strip::<Gallery, _>(
        p,
        TabStripSpec {
            key: "demo-nav-engine".into(),
            items: vec![
                TabItem::new("Audio Routing"),
                TabItem::new("Decks & Mixer"),
                TabItem::new("DVS Timecode").badge("CAL", TabBadgeTone::Warning),
                TabItem::new("Recording"),
            ],
            active: (demo.sidebar_section == 0).then_some(demo.sidebar_index),
            orientation: TabOrientation::Vertical,
        },
        |s, idx| {
            s.settings_demo.sidebar_section = 0;
            s.settings_demo.sidebar_index = idx;
        },
    );
    let control_strip = tab_strip::<Gallery, _>(
        p,
        TabStripSpec {
            key: "demo-nav-control".into(),
            items: vec![
                TabItem::new("MIDI Devices"),
                TabItem::new("Keybinds").badge(
                    if demo.conflict_resolved { "0" } else { "1" },
                    TabBadgeTone::Conflict,
                ),
                TabItem::new("Layout"),
            ],
            active: (demo.sidebar_section == 1).then_some(demo.sidebar_index),
            orientation: TabOrientation::Vertical,
        },
        |s, idx| {
            s.settings_demo.sidebar_section = 1;
            s.settings_demo.sidebar_index = idx;
        },
    );
    let sidebar_card = settings_card(p, "demo-card-sidebar", "SIDEBAR RAIL", None)
        .child(nav_section_header(p, "ENGINE"))
        .child(engine_strip)
        .child(nav_section_header(p, "CONTROL"))
        .child(control_strip);

    let horizontal_card =
        settings_card(p, "demo-card-htabs", "HORIZONTAL TAB STRIP", None).child(tab_strip::<
            Gallery,
            _,
        >(
            p,
            TabStripSpec {
                key: "demo-htabs".into(),
                items: vec![
                    TabItem::new("Audio"),
                    TabItem::new("DVS"),
                    TabItem::new("Keys").badge("1", TabBadgeTone::Conflict),
                ],
                active: Some(demo.horizontal_tab.min(2)),
                orientation: TabOrientation::Horizontal,
            },
            |s, idx| s.settings_demo.horizontal_tab = idx,
        ));

    let tokens_card = settings_card(
        p,
        "demo-card-tokens",
        "SEMANTIC TOKENS (JSON)",
        Some(theme::mono(
            state.theme.name().to_uppercase(),
            9.0,
            700.0,
            p.dim,
        )),
    )
    .child(
        row()
            .w_full()
            .gap(8.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(5.0)
                    .child(token_chip(p, "status_ok", p.status_ok))
                    .child(token_chip(p, "status_warn", p.status_warn))
                    .child(token_chip(p, "status_error", p.status_error))
                    .child(token_chip(p, "status_conflict", p.status_conflict))
                    .child(token_chip(p, "focus_ring", p.focus_ring)),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(5.0)
                    .child(token_chip(p, "surface_menu", p.surface_menu))
                    .child(token_chip(p, "surface_tooltip", p.surface_tooltip))
                    .child(token_chip(p, "border_tooltip", p.border_tooltip))
                    .child(token_chip(p, "dvs_meter_well", p.dvs_meter_well))
                    .child(token_chip(p, "dvs_meter_unlit", p.dvs_meter_unlit)),
            ),
    );

    let left_col = col()
        .key("demo-settings-col-left")
        .w(248.0)
        .min_w(248.0)
        .shrink_by(0.0)
        .gap(10.0)
        .child(sidebar_card)
        .child(horizontal_card)
        .child(tokens_card);

    // ── Column 2: SettingRow, ToggleSwitch, SegmentedControl, Select/Dropdown ─
    let toggles_card = settings_card(
        p,
        "demo-card-toggles",
        "SETTING ROWS · TOGGLES · SEGMENTED",
        None,
    )
    .child(setting_row(
        p,
        SettingRowSpec {
            key: "demo-row-split-mono".into(),
            label: "Split-Mono Cueing".into(),
            description: Some("Cue on left ear, Master sum on right ear.".into()),
            divider: false,
        },
        toggle_switch::<Gallery, _>(
            p,
            ToggleSwitchSpec {
                key: "demo-toggle-split-mono".into(),
                label: "Split-Mono Cueing".into(),
                on: demo.toggle_split_mono,
                on_label: "ON".into(),
                off_label: "OFF".into(),
                disabled: false,
                accent: None,
            },
            |s| s.settings_demo.toggle_split_mono = !s.settings_demo.toggle_split_mono,
        ),
    ))
    .child(setting_row(
        p,
        SettingRowSpec {
            key: "demo-row-auto-analyze".into(),
            label: "Auto-Analyze New Tracks".into(),
            description: Some("Compute BPM, key and waveform peaks on folder scan.".into()),
            divider: true,
        },
        toggle_switch::<Gallery, _>(
            p,
            ToggleSwitchSpec {
                key: "demo-toggle-auto-analyze".into(),
                label: "Auto-Analyze New Tracks".into(),
                on: demo.toggle_auto_analyze,
                on_label: "ON".into(),
                off_label: "OFF".into(),
                disabled: false,
                accent: None,
            },
            |s| s.settings_demo.toggle_auto_analyze = !s.settings_demo.toggle_auto_analyze,
        ),
    ))
    .child(setting_row(
        p,
        SettingRowSpec {
            key: "demo-row-disabled-toggle".into(),
            label: "Hardware RIAA Preamp".into(),
            description: Some("Disabled when no phono input is routed.".into()),
            divider: true,
        },
        toggle_switch::<Gallery, _>(
            p,
            ToggleSwitchSpec {
                key: "demo-toggle-disabled".into(),
                label: "Hardware RIAA Preamp".into(),
                on: false,
                on_label: "ON".into(),
                off_label: "OFF".into(),
                disabled: true,
                accent: None,
            },
            |_| {},
        ),
    ))
    .child(setting_row(
        p,
        SettingRowSpec {
            key: "demo-row-isolator".into(),
            label: "Isolator Crossover Mode".into(),
            description: Some("4-band LR4 split points for Master EQ.".into()),
            divider: true,
        },
        segmented_control::<Gallery, _>(
            p,
            "demo-seg-isolator",
            &["SOUND SYSTEM", "CLUB", "STANDARD"],
            demo.isolator_mode,
            |s, idx| s.settings_demo.isolator_mode = idx,
        ),
    ));

    let rate_spec = SelectSpec {
        key: "demo-select-rate".into(),
        label: "Sample Rate".into(),
        options: vec![
            SelectOption::new("44.1 kHz"),
            SelectOption::new("48.0 kHz"),
            SelectOption::new("96.0 kHz"),
        ],
        selected_index: demo.rate_selected,
        open: demo.rate_open,
        width: 148.0,
        accent: p.status_ok,
        max_visible_rows: 4,
    };

    let device_spec = SelectSpec {
        key: "demo-select-device".into(),
        label: "Master Output Device".into(),
        options: vec![
            SelectOption {
                label: "System Default (WASAPI)".into(),
                detail: Some("48 kHz".into()),
            },
            SelectOption {
                label: "Focusrite USB ASIO".into(),
                detail: Some("128 smp".into()),
            },
            SelectOption {
                label: "RME Babyface Pro FS".into(),
                detail: Some("64 smp".into()),
            },
            SelectOption {
                label: "MOTU M4 Out 1-2".into(),
                detail: Some("48 kHz".into()),
            },
            SelectOption {
                label: "Pioneer DJM-S11 ASIO".into(),
                detail: Some("48 kHz".into()),
            },
            SelectOption {
                label: "Allen & Heath Xone:96".into(),
                detail: Some("96 kHz".into()),
            },
            SelectOption {
                label: "Realtek HD Audio (Shared)".into(),
                detail: Some("48 kHz".into()),
            },
        ],
        selected_index: demo.device_selected,
        open: demo.device_open,
        width: 240.0,
        accent: p.status_ok,
        max_visible_rows: 4,
    };

    let dropdown_card = settings_card(
        p,
        "demo-card-dropdowns",
        "DROPDOWN / SELECT (CLOSED & SCROLLABLE OPEN)",
        None,
    )
    .child(setting_row(
        p,
        SettingRowSpec {
            key: "demo-row-rate".into(),
            label: "Sample Rate".into(),
            description: Some("Closed recessed select trigger.".into()),
            divider: false,
        },
        select_trigger::<Gallery, _>(p, &rate_spec, |s| {
            s.settings_demo.rate_open = !s.settings_demo.rate_open;
        }),
    ))
    .child(setting_row(
        p,
        SettingRowSpec {
            key: "demo-row-device".into(),
            label: "Master Output".into(),
            description: Some("Open flat surface_menu list with scrollbar.".into()),
            divider: true,
        },
        select_control::<Gallery, _, _>(
            p,
            &device_spec,
            &demo.device_scroll,
            |s| s.settings_demo.device_open = !s.settings_demo.device_open,
            |s, idx| {
                s.settings_demo.device_selected = idx;
                s.settings_demo.device_open = false;
            },
        ),
    ));

    let middle_col = col()
        .key("demo-settings-col-mid")
        .w(500.0)
        .min_w(500.0)
        .shrink_by(0.0)
        .gap(10.0)
        .child(toggles_card)
        .child(dropdown_card);

    // ── Column 3: KeybindCaptureRow & SlotReorderRow / SlotChip ──────────────
    let keybinds_card = settings_card(
        p,
        "demo-card-keybinds",
        "KEYBIND CAPTURE ROWS (DEFAULT · MODIFIED · ARMED · CONFLICT)",
        None,
    )
    .child(keybind_capture_row::<Gallery, _, _, _>(
        p,
        KeybindCaptureSpec {
            key: "demo-kb-play".into(),
            action_label: "Deck A Play / Pause".into(),
            description: Some("Default chord (reset disabled).".into()),
            chord: "Space".into(),
            armed: demo.armed_row == Some(0),
            modified: false,
            conflict_action: None,
        },
        |s| s.settings_demo.armed_row = Some(0),
        |_| {},
        |_| {},
    ))
    .child(theme::divider(p))
    .child(keybind_capture_row::<Gallery, _, _, _>(
        p,
        KeybindCaptureSpec {
            key: "demo-kb-tap".into(),
            action_label: "Tap Tempo".into(),
            description: Some("User override (reset enabled).".into()),
            chord: "Shift+T".into(),
            armed: demo.armed_row == Some(1),
            modified: true,
            conflict_action: None,
        },
        |s| s.settings_demo.armed_row = Some(1),
        |_| {},
        |s| s.settings_demo.armed_row = None,
    ))
    .child(theme::divider(p))
    .child(keybind_capture_row::<Gallery, _, _, _>(
        p,
        KeybindCaptureSpec {
            key: "demo-kb-cue".into(),
            action_label: "Deck A Cue".into(),
            description: Some("Armed capture waiting for key input.".into()),
            chord: "Q".into(),
            armed: demo.armed_row == Some(2),
            modified: false,
            conflict_action: None,
        },
        |s| {
            s.settings_demo.armed_row = if s.settings_demo.armed_row == Some(2) {
                None
            } else {
                Some(2)
            };
        },
        |_| {},
        |_| {},
    ))
    .child(theme::divider(p))
    .child(keybind_capture_row::<Gallery, _, _, _>(
        p,
        KeybindCaptureSpec {
            key: "demo-kb-sync".into(),
            action_label: "Deck B Sync".into(),
            description: Some("Collision highlights status_conflict + swap.".into()),
            chord: if demo.conflict_resolved {
                "Shift+S".into()
            } else {
                "S".into()
            },
            armed: demo.armed_row == Some(3),
            modified: true,
            conflict_action: (!demo.conflict_resolved).then(|| "Deck A Sync".into()),
        },
        |s| s.settings_demo.armed_row = Some(3),
        |s| s.settings_demo.conflict_resolved = !s.settings_demo.conflict_resolved,
        |s| s.settings_demo.conflict_resolved = true,
    ));

    let unit_accents = [p.green, p.violet, p.amber];
    let unit_len = demo.unit_slots.len();
    let mut slots_card = settings_card(
        p,
        "demo-card-slots",
        "SLOT REORDER ROWS & CHIPS (UNIT & FULL ROW)",
        None,
    );
    for (idx, (title, subtitle, visible)) in demo.unit_slots.iter().enumerate() {
        let accent = unit_accents[idx % unit_accents.len()];
        slots_card = slots_card.child(slot_reorder_row::<Gallery, _, _, _>(
            p,
            SlotReorderSpec {
                key: format!("demo-slot-unit-{idx}"),
                title: (*title).into(),
                subtitle: Some((*subtitle).into()),
                words: slot_words(title, "UNIT", *visible),
                visible: *visible,
                accent,
                can_move_up: idx > 0,
                can_move_down: idx + 1 < unit_len,
            },
            move |s| s.settings_demo.unit_slots[idx].2 = !s.settings_demo.unit_slots[idx].2,
            move |s| {
                if idx > 0 {
                    s.settings_demo.unit_slots.swap(idx - 1, idx);
                }
            },
            move |s| {
                if idx + 1 < s.settings_demo.unit_slots.len() {
                    s.settings_demo.unit_slots.swap(idx, idx + 1);
                }
            },
        ));
    }
    slots_card = slots_card.child(theme::divider(p));
    let full_len = demo.full_rows.len();
    for (idx, (title, subtitle, visible)) in demo.full_rows.iter().enumerate() {
        slots_card = slots_card.child(slot_reorder_row::<Gallery, _, _, _>(
            p,
            SlotReorderSpec {
                key: format!("demo-slot-full-{idx}"),
                title: (*title).into(),
                subtitle: Some((*subtitle).into()),
                words: slot_words(title, "FULL ROW", *visible),
                visible: *visible,
                accent: p.blue,
                can_move_up: idx > 0,
                can_move_down: idx + 1 < full_len,
            },
            move |s| s.settings_demo.full_rows[idx].2 = !s.settings_demo.full_rows[idx].2,
            move |s| {
                if idx > 0 {
                    s.settings_demo.full_rows.swap(idx - 1, idx);
                }
            },
            move |s| {
                if idx + 1 < s.settings_demo.full_rows.len() {
                    s.settings_demo.full_rows.swap(idx, idx + 1);
                }
            },
        ));
    }

    let right_col = col()
        .key("demo-settings-col-right")
        .grow(1.0)
        .min_w(0.0)
        .gap(10.0)
        .child(keybinds_card)
        .child(slots_card);

    row()
        .key("gallery-settings")
        .w_full()
        .h(super::BODY_H)
        .shrink_by(0.0)
        .gap(12.0)
        .items_start()
        .child(left_col)
        .child(middle_col)
        .child(right_col)
}

fn slot_words(title: &str, tag: &str, visible: bool) -> SlotWords {
    SlotWords {
        tag: tag.to_owned(),
        hidden: "hidden".to_owned(),
        toggle: if visible { "HIDE" } else { "SHOW" },
        toggle_label: format!("{} {title}", if visible { "Hide" } else { "Show" }),
        move_up: format!("Move {title} up"),
        move_down: format!("Move {title} down"),
    }
}
