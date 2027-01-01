//! Preset pills, dropdown triggers and menu rows.

use crate::button::{TextButton, TextButtonColors, down_chevron, text_button};
use crate::icons::{CHEVRON_DOWN, MENU_DOWN, MODIFIED_MARKER, PRESET_MENU};
use crate::popover::palette_swatches;
use crate::theme::{
    CONTROL_H, DROPDOWN_ROW_H, HARDWARE_RADIUS, ICON_LG, ICON_SM, ICON_XS, Palette, TYPE_BUTTON,
    TYPE_BUTTON_SMALL,
};
use rune::{Color, Cursor, El, Icon, el, icon, row};

/// Recessed chip surface of the active skin, so preset pills and inactive favorite squares stay
/// darker than the module card.
pub const fn module_chip_fill(p: &Palette) -> Color {
    p.dvs_meter_well
}

/// Visual description of one compact FX preset pill.
#[derive(Clone, Debug)]
pub struct PresetPill {
    pub key: String,
    pub label: String,
    pub value: String,
    /// Optional element key for the visible value label.
    pub value_key: Option<String>,
    /// Optional element key for the wide-window down triangle.
    pub glyph_key: Option<String>,
    pub edited: bool,
    pub open: bool,
    pub wide: bool,
    pub accent: Color,
}

impl PresetPill {
    /// A closed, unedited narrow pill showing `value`.
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
        accent: Color,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            value: value.into(),
            value_key: None,
            glyph_key: None,
            edited: false,
            open: false,
            wide: false,
            accent,
        }
    }
}

/// Compact `20 pt` FX preset pill: active preset name, an edited marker when tweaked and, on
/// wide windows, a solid down triangle. Left-click, right-click, wheel, tooltip and layout
/// callbacks are attached by the caller.
pub fn preset_pill(p: &Palette, spec: PresetPill) -> El {
    let text_color = if spec.open { spec.accent } else { p.muted };
    let mut value = crate::theme::label(&spec.value, TYPE_BUTTON_SMALL, 700.0, text_color)
        .group_color(spec.accent)
        .truncate()
        .shrink_by(1.0)
        .min_w(0.0);
    if let Some(key) = spec.value_key {
        value = value.key(key);
    }
    let mut pill = row()
        .key(spec.key)
        .role("button")
        .label(spec.label)
        .focusable(true)
        .h(20.0)
        .min_h(20.0)
        .px(6.0)
        .gap(if spec.edited || spec.wide { 4.0 } else { 0.0 })
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(if spec.open {
            spec.accent.alpha(0.18)
        } else {
            module_chip_fill(p)
        })
        .border(
            1.0,
            if spec.open {
                spec.accent
            } else {
                Color::TRANSPARENT
            },
        )
        .hover_fill(spec.accent.alpha(0.16))
        .hover_border(spec.accent)
        .hover_group()
        .cursor(Cursor::Pointer)
        .child(value);
    if spec.edited {
        pill = pill.child(
            icon(&MODIFIED_MARKER, ICON_XS)
                .color(spec.accent)
                .group_color(spec.accent)
                .shrink_by(0.0),
        );
    }
    if spec.wide {
        let mut glyph = icon(&MENU_DOWN, ICON_SM)
            .color(text_color)
            .group_color(spec.accent)
            .shrink_by(0.0);
        if let Some(key) = spec.glyph_key {
            glyph = glyph.key(key);
        }
        pill = pill.child(glyph);
    }
    pill
}

/// Visible content of one [`DropdownTrigger`] field.
#[derive(Clone, Debug)]
pub enum DropdownFace {
    /// Text value with optional edited marker and down chevron. Device inputs use a muted
    /// `11 pt` value on the recessed well surface.
    Value {
        value: String,
        edited: bool,
        input: bool,
    },
    /// Compact skin selector showing only the five-chip palette strip.
    Swatches([Color; 5]),
    /// Compact button with a caption and a chevron, or its icon alone on narrow windows.
    Preset { caption: String, compact: bool },
}

/// Visual description of one hardware dropdown trigger field.
#[derive(Clone, Debug)]
pub struct DropdownTrigger {
    pub key: String,
    pub label: String,
    pub open: bool,
    pub accent: Color,
    /// Recessed popover field: `26 pt` tall on `p.well` rather than the raised `28 pt` face.
    pub recessed: bool,
    pub face: DropdownFace,
}

impl DropdownTrigger {
    /// A closed raised value field.
    pub fn value(
        key: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
        accent: Color,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            open: false,
            accent,
            recessed: false,
            face: DropdownFace::Value {
                value: value.into(),
                edited: false,
                input: false,
            },
        }
    }
}

/// Dropdown trigger face. The caller adds its press, layout, tooltip and MIDI Learn handlers.
pub fn dropdown_trigger(p: &Palette, spec: DropdownTrigger) -> El {
    dropdown_trigger_impl(p, spec, false)
}

/// Settings uses the sidebar's text weight and contrast for unselected options.
pub fn settings_dropdown_trigger(p: &Palette, spec: DropdownTrigger) -> El {
    dropdown_trigger_impl(p, spec, true)
}

fn dropdown_trigger_impl(p: &Palette, spec: DropdownTrigger, settings: bool) -> El {
    let height = if spec.recessed {
        crate::popover::POPOVER_DROPDOWN_H
    } else if matches!(spec.face, DropdownFace::Swatches(_)) {
        // Match the compact header chips beside it rather than a full value field.
        20.0
    } else {
        CONTROL_H
    };
    let input = matches!(spec.face, DropdownFace::Value { input: true, .. });
    let trigger = row()
        .key(spec.key)
        .role("button")
        .label(spec.label)
        .focusable(true)
        .h(height)
        .min_h(height)
        .px(8.0)
        .items_center()
        .gap(6.0)
        .radius(HARDWARE_RADIUS)
        .fill(if spec.recessed || input {
            p.well
        } else {
            p.panel_hi
        })
        .border(1.0, if spec.open { spec.accent } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if spec.open {
            spec.accent
        } else {
            p.control_hover_line
        })
        .cursor(Cursor::Pointer);
    match spec.face {
        DropdownFace::Preset { caption, compact } => {
            let trigger = trigger.justify_center();
            if compact {
                return trigger.child(icon(&PRESET_MENU, ICON_LG).color(p.muted));
            }
            trigger
                .child(crate::theme::label(&caption, 10., 750., p.ink))
                .child(down_chevron(ICON_XS, p.muted))
        }
        DropdownFace::Swatches(colors) => trigger
            .justify_center()
            .child(palette_swatches(p, colors, 8.0, 2.0)),
        DropdownFace::Value {
            value,
            edited,
            input,
        } => {
            let mut trigger = trigger.justify_between().child(
                crate::theme::label(
                    &value,
                    if input || settings {
                        TYPE_BUTTON_SMALL
                    } else {
                        TYPE_BUTTON
                    },
                    if settings && spec.open {
                        700.0
                    } else if input || settings {
                        500.
                    } else {
                        650.
                    },
                    if settings && spec.open {
                        spec.accent
                    } else if input || settings {
                        p.muted
                    } else {
                        p.ink
                    },
                )
                .truncate()
                .grow(1.0)
                .min_w(0.0),
            );
            if edited {
                trigger = trigger.child(icon(&MODIFIED_MARKER, ICON_XS).color(spec.accent));
            }
            trigger.child(icon(&CHEVRON_DOWN, ICON_SM).color(p.muted).shrink_by(0.0))
        }
    }
}

/// Visual description of one recessed audio-matrix device field.
#[derive(Clone, Debug)]
pub struct DeviceButton {
    pub key: String,
    pub label: String,
    pub value: String,
    pub open: bool,
    /// `true` when the slot has no routed device: the value dims to `p.dim`.
    pub off: bool,
    pub accent: Color,
}

/// Recessed device field with the device name on the left and a down chevron on the right.
/// The caller adds tooltip, press and layout handlers.
pub fn device_button(p: &Palette, spec: DeviceButton) -> El {
    let ink = if spec.off {
        p.dim
    } else if spec.open {
        spec.accent
    } else {
        p.muted
    };
    row()
        .key(spec.key)
        .role("button")
        .label(spec.label)
        .focusable(true)
        .press_on_return()
        .h(24.0)
        .min_h(24.0)
        .items_center()
        .justify_between()
        .gap(4.0)
        .px(8.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, if spec.open { spec.accent } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if spec.open {
            spec.accent
        } else {
            p.control_hover_line
        })
        .press_fill(p.well)
        .cursor(Cursor::Pointer)
        .child(
            crate::theme::label(
                &spec.value,
                TYPE_BUTTON_SMALL,
                if spec.open { 700.0 } else { 500.0 },
                ink,
            )
            .truncate()
            .min_w(0.0),
        )
        .child(
            icon(&CHEVRON_DOWN, ICON_SM)
                .color(if spec.open { spec.accent } else { p.dim })
                .shrink_by(0.0),
        )
}

/// Visual description of one field button that steps through options on click.
#[derive(Clone, Debug)]
pub struct CycleButton {
    pub key: String,
    pub label: String,
    pub caption: String,
    pub ink: Color,
    pub width: Option<f32>,
    pub min_width: Option<f32>,
    pub height: f32,
    pub shrink: bool,
    /// Centre the caption and chevron instead of spreading them to the edges.
    pub centered: bool,
    pub pad_x: f32,
    pub gap: f32,
    pub font: f32,
    pub weight: f32,
}

impl CycleButton {
    /// An audio-matrix style `24 pt` cycling field with the caption on the left.
    pub fn new(key: impl Into<String>, caption: impl Into<String>, ink: Color) -> Self {
        let caption = caption.into();
        Self {
            key: key.into(),
            label: caption.clone(),
            caption,
            ink,
            width: None,
            min_width: None,
            height: 24.0,
            shrink: false,
            centered: false,
            pad_x: 8.0,
            gap: 4.0,
            font: TYPE_BUTTON_SMALL,
            weight: 650.0,
        }
    }
}

/// Field button that steps through options, with a down chevron after the truncated caption.
/// The caller adds tooltip, press and secondary-press handlers.
pub fn cycle_button(p: &Palette, spec: CycleButton) -> El {
    let mut button = row()
        .key(spec.key)
        .role("button")
        .label(spec.label)
        .focusable(true)
        .press_on_return()
        .h(spec.height)
        .min_h(spec.height);
    if let Some(width) = spec.width {
        button = button.w(width);
    }
    if let Some(min_width) = spec.min_width {
        button = button.min_w(min_width);
    }
    if spec.shrink {
        button = button.shrink_by(0.0);
    }
    button = button.items_center();
    button = if spec.centered {
        button.justify_center()
    } else {
        button.justify_between()
    };
    button
        .gap(spec.gap)
        .px(spec.pad_x)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .press_fill(p.well)
        .cursor(Cursor::Pointer)
        .child(
            crate::theme::label(&spec.caption, spec.font, spec.weight, spec.ink)
                .truncate()
                .min_w(0.0),
        )
        .child(icon(&CHEVRON_DOWN, ICON_SM).color(p.dim).shrink_by(0.0))
}

/// Leading marker inside one hardware dropdown row.
#[derive(Clone, Copy, Debug)]
pub enum MenuMarker {
    /// Small round dot: filled with the accent when active, otherwise `p.line`.
    Dot,
    /// Five-chip skin palette strip.
    Swatches([Color; 5]),
}

/// Visual description of one hardware dropdown menu row.
#[derive(Clone, Debug)]
pub struct MenuRow {
    pub key: String,
    pub label: String,
    pub text: String,
    pub active: bool,
    pub accent: Color,
    /// Tighter DVS menu rows (`6 px` inset, `5 px` gap).
    pub compact: bool,
    pub marker: Option<MenuMarker>,
}

impl MenuRow {
    /// A full-width-style menu row with the active dot marker.
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        text: impl Into<String>,
        active: bool,
        accent: Color,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            text: text.into(),
            active,
            accent,
            compact: false,
            marker: Some(MenuMarker::Dot),
        }
    }
}

/// Dropdown row face with its marker and truncated caption. The caller adds the press handler,
/// tooltip, MIDI Learn target and any surrounding width or favorite wrapper.
pub fn menu_row(p: &Palette, spec: MenuRow) -> El {
    menu_row_impl(p, spec, false)
}

/// Settings uses the sidebar's text weight and contrast for unselected options.
pub fn settings_menu_row(p: &Palette, spec: MenuRow) -> El {
    menu_row_impl(p, spec, true)
}

fn menu_row_impl(p: &Palette, spec: MenuRow, settings: bool) -> El {
    let (row_px, row_gap) = if spec.compact { (6.0, 5.0) } else { (8.0, 7.0) };
    let mut built = row()
        .key(spec.key)
        .role("button")
        .label(spec.label)
        .focusable(true)
        .h(DROPDOWN_ROW_H)
        .min_h(DROPDOWN_ROW_H)
        .px(row_px)
        .gap(row_gap)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(if spec.active {
            spec.accent.alpha(0.13)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(p.panel_hi)
        .cursor(Cursor::Pointer);
    match spec.marker {
        Some(MenuMarker::Swatches(colors)) => {
            built = built.child(palette_swatches(p, colors, 10.0, 2.0));
        }
        Some(MenuMarker::Dot) => {
            built = built.child(
                el().size(6.0, 6.0)
                    .radius(3.0)
                    .fill(if spec.active { spec.accent } else { p.line })
                    .shrink_by(0.0),
            );
        }
        None => {}
    }
    let (size, weight, ink) = if settings {
        if spec.active {
            (TYPE_BUTTON_SMALL, 700.0, spec.accent)
        } else {
            (TYPE_BUTTON_SMALL, 500.0, p.muted)
        }
    } else {
        (TYPE_BUTTON, 650.0, p.ink)
    };
    built.child(
        crate::theme::label(&spec.text, size, weight, ink)
            .truncate()
            .grow(1.0)
            .min_w(0.0),
    )
}

/// Outline star glyph for an unstarred module-preset favorite toggle.
pub static STAR_OUTLINE: Icon = Icon {
    name: "slktr-star-outline",
    view: 16.0,
    body: r#"<path d="M8 1.7l1.85 3.75 4.15.6-3 2.92.71 4.13L8 11.15 4.29 13.1 5 8.97 2 6.05l4.15-.6L8 1.7z" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>"#,
};

/// Favourite state drawn inside a [`favorite_toggle`] button.
#[derive(Clone, Copy, Debug)]
pub enum FavoriteMark {
    /// Outline star; `available` says another favorite can still be added.
    Star { available: bool },
    /// Tinted numbered square, 1-based slot (clamped to `1..=4`).
    Number(usize),
}

/// Favourite mark drawn inside the favorite toggle: outline star or tinted numbered square.
pub fn favorite_mark(p: &Palette, mark: FavoriteMark, accent: Color) -> El {
    match mark {
        FavoriteMark::Star { available } => icon(&STAR_OUTLINE, ICON_SM).color(if available {
            p.muted
        } else {
            p.dim.alpha(0.45)
        }),
        FavoriteMark::Number(slot) => el()
            .size(20.0, 20.0)
            .radius(HARDWARE_RADIUS)
            .fill(accent.alpha(0.20))
            .center()
            .child(crate::theme::mono(
                slot.clamp(1, 4).to_string(),
                TYPE_BUTTON_SMALL,
                750.0,
                p.ink,
            )),
    }
}

/// Star toggle at the end of a module-preset menu row. The caller adds the tooltip and press
/// handler.
pub fn favorite_toggle(
    p: &Palette,
    key: impl Into<String>,
    label: impl Into<String>,
    mark: FavoriteMark,
    accent: Color,
) -> El {
    let available = match mark {
        FavoriteMark::Star { available } => available,
        FavoriteMark::Number(_) => true,
    };
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .size(22.0, DROPDOWN_ROW_H)
        .min_w(22.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .hover_fill(p.control_hover)
        .cursor(if available {
            Cursor::Pointer
        } else {
            Cursor::Default
        })
        .child(favorite_mark(p, mark, accent))
}

/// Numbered favourite preset square in a module header. The caller adds the tooltip and press
/// handler.
pub fn favorite_number_button(
    p: &Palette,
    key: impl Into<String>,
    label: impl Into<String>,
    caption: &str,
    active: bool,
    accent: Color,
) -> El {
    let colors = if active {
        TextButtonColors {
            fill: accent.alpha(0.20),
            border: None,
            ink: p.ink,
            hover_fill: Some(accent.alpha(0.28)),
            hover_border: None,
            press_fill: None,
        }
    } else {
        TextButtonColors {
            fill: module_chip_fill(p),
            border: None,
            ink: p.muted,
            hover_fill: Some(p.control_hover),
            hover_border: None,
            press_fill: None,
        }
    };
    text_button(
        TextButton {
            label: label.into(),
            width: Some(20.0),
            min_width: Some(20.0),
            height: Some(20.0),
            min_height: Some(20.0),
            font: TYPE_BUTTON_SMALL,
            weight: if active { 750.0 } else { 700.0 },
            mono: true,
            ..TextButton::new(key, caption)
        },
        colors,
    )
}
