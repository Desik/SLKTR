//! Shared hardware buttons and chips: sharp housings, a single silkscreen hairline and a
//! backlit LED only when the control is active.

use crate::icons::{CHEVRON_DOWN, CHEVRON_LEFT, CHEVRON_RIGHT};
use crate::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, ICON_MD, ICON_SM, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL,
};
use rune::{Color, Cursor, Drag, El, Icon, Phase, Tx, el, icon, row};

/// Which selector chevron a step button or field trigger draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChevronDirection {
    Left,
    Right,
    Down,
}

impl ChevronDirection {
    pub fn icon(self) -> &'static Icon {
        match self {
            Self::Left => &CHEVRON_LEFT,
            Self::Right => &CHEVRON_RIGHT,
            Self::Down => &CHEVRON_DOWN,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Previous preset",
            Self::Right => "Next preset",
            Self::Down => "Open preset menu",
        }
    }
}

pub fn chevron(direction: ChevronDirection, size: f32, color: Color) -> El {
    icon(direction.icon(), size).color(color)
}

/// Shared down-pointing selector chevron for compact toolbar triggers.
pub fn down_chevron(size: f32, color: Color) -> El {
    chevron(ChevronDirection::Down, size, color)
}

pub fn button_label(p: &Palette, caption: &'static str, active: bool, size: f32) -> El {
    crate::theme::label(caption, size, 750.0, if active { p.bg } else { p.muted })
}

pub fn button_face(
    p: &Palette,
    key: impl Into<String>,
    label: &str,
    active: bool,
    accent: Color,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
}

fn labeled_icon_button_impl(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: &'static Icon,
    active: bool,
    accent: Color,
    trailing: bool,
) -> El {
    let symbol = icon(glyph, ICON_SM)
        .color(if active { p.bg } else { p.muted })
        .shrink_by(0.0);
    let label = button_label(p, caption, active, TYPE_BUTTON);
    let content = if trailing {
        [label, symbol]
    } else {
        [symbol, label]
    };
    button_face(p, key, caption, active, accent)
        .px(7.0)
        .min_h(CONTROL_H_SMALL)
        .center()
        .child(row().items_center().gap(4.0).children(content))
}

/// A dense transport or utility control with a symbol alongside its visible label.
pub fn labeled_icon_button(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: &'static Icon,
    active: bool,
    accent: Color,
) -> El {
    labeled_icon_button_impl(p, key, caption, glyph, active, accent, false)
}

/// Same as [`labeled_icon_button`], but places the icon after the caption (e.g. `NEXT ▶|`).
pub fn labeled_icon_button_trailing(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: &'static Icon,
    active: bool,
    accent: Color,
) -> El {
    labeled_icon_button_impl(p, key, caption, glyph, active, accent, true)
}

/// A tighter button for deck rows and dense module headers.
pub fn dense_chip<S: 'static, F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut S) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(7.0)
        .py(4.0)
        .center()
        .min_h(CONTROL_H_SMALL)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut S| on_press(state))
        .child(button_label(p, caption, active, TYPE_BUTTON))
}

pub fn tiny_button<S: 'static, F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut S) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(6.0)
        .py(3.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut S| on_press(state))
        .child(button_label(p, caption, active, TYPE_BUTTON_SMALL))
}

/// Color treatment for the shared three-state deck toggle/action buttons: available (accent
/// outline and ink on a dark face), active (solid accent face with dark ink), and disabled
/// (muted grey outline and ink on a dark face).
pub struct DeckButtonColors {
    pub fill: Color,
    pub border: Color,
    pub ink: Color,
    pub hover_fill: Color,
    pub hover_border: Color,
}

pub fn deck_button_colors(
    p: &Palette,
    accent: Color,
    active: bool,
    disabled: bool,
) -> DeckButtonColors {
    if disabled {
        DeckButtonColors {
            fill: p.panel_hi,
            border: p.line,
            ink: p.dim,
            hover_fill: p.panel_hi,
            hover_border: p.line,
        }
    } else if active {
        DeckButtonColors {
            fill: accent,
            border: accent,
            ink: p.bg,
            hover_fill: accent,
            hover_border: accent,
        }
    } else {
        DeckButtonColors {
            fill: p.panel_hi,
            border: accent,
            ink: accent,
            hover_fill: p.control_hover,
            hover_border: accent,
        }
    }
}

/// Compact deck toggle/action button with the unified three-state treatment.
pub fn deck_state_button<S: 'static, F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    disabled: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut S) + 'static,
{
    let colors = deck_button_colors(p, accent, active, disabled);
    let mut button = el()
        .key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(6.0)
        .py(3.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(colors.fill)
        .border(1.0, colors.border)
        .hover_fill(colors.hover_fill)
        .hover_border(colors.hover_border)
        .disabled(disabled)
        .on_press(move |state: &mut S| on_press(state))
        .child(crate::theme::label(
            caption,
            TYPE_BUTTON_SMALL,
            750.0,
            colors.ink,
        ));
    if !disabled {
        button = button.cursor(Cursor::Pointer);
    }
    button
}

pub fn tiny_button_tx<S: 'static, F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut S, &mut Tx) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(6.0)
        .py(3.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut S, tx: &mut Tx| on_press(state, tx))
        .child(button_label(p, caption, active, TYPE_BUTTON_SMALL))
}

pub fn momentary_button<S: 'static, F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    font_size: f32,
    on_change: F,
) -> El
where
    F: Fn(&mut S, bool) + 'static,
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
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut S, drag: &mut Drag, _| match drag.phase {
            Phase::Down => on_change(state, true),
            Phase::Up => on_change(state, false),
            Phase::Move => {}
        })
        .child(button_label(p, caption, active, font_size))
}

/// A square momentary button whose face is a vector icon rather than a text glyph. Used by the
/// NUDGE pair, where the old `-`/`+` characters read like terminal text on a hardware face.
pub fn icon_momentary_button<S: 'static, F>(
    p: &Palette,
    key: impl Into<String>,
    label: &'static str,
    glyph: &'static Icon,
    active: bool,
    accent: Color,
    on_change: F,
) -> El
where
    F: Fn(&mut S, bool) + 'static,
{
    button_face(p, key, label, active, accent)
        .size(CONTROL_H_SMALL, CONTROL_H_SMALL)
        .shrink_by(0.0)
        .center()
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .on_drag(move |state: &mut S, drag: &mut Drag, _| match drag.phase {
            Phase::Down => on_change(state, true),
            Phase::Up => on_change(state, false),
            Phase::Move => {}
        })
        .child(icon(glyph, ICON_MD).color(if active { p.bg } else { p.muted }))
}
