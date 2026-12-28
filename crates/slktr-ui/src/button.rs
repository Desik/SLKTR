//! Shared hardware buttons and chips: sharp housings, a single silkscreen hairline and a
//! backlit LED only when the control is active.

use crate::icons::{CHEVRON_DOWN, CHEVRON_LEFT, CHEVRON_RIGHT, POWER_OFF, POWER_ON, RECORD, STOP};
use crate::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, ICON_LG, ICON_MD, ICON_SM, ICON_XS, Palette, TYPE_BUTTON,
    TYPE_BUTTON_SMALL,
};
use rune::{Color, Cursor, Drag, El, Icon, Phase, TextStyle, Tx, el, icon, row, text};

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
        .group_color(if active { p.bg } else { p.ink })
}

/// Fill, border, ink and hover colors for one flat hardware face.
fn button_colors(p: &Palette, active: bool, accent: Color) -> DeckButtonColors {
    if active {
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
            border: p.line,
            ink: p.muted,
            hover_fill: p.control_hover,
            hover_border: p.control_hover_line,
        }
    }
}

/// Applies the shared flat face paint and interaction affordances. Hovering the face lights its
/// `hover_group` so labels and icons carrying `group_color` brighten; disabled faces stay
/// recessed with no hover lift and no pointer cursor.
fn button_surface(face: El, colors: &DeckButtonColors, disabled: bool) -> El {
    let face = face
        .radius(HARDWARE_RADIUS)
        .fill(colors.fill)
        .border(1.0, colors.border)
        .hover_fill(colors.hover_fill)
        .hover_border(colors.hover_border)
        .hover_group();
    if disabled {
        face.disabled(true)
    } else {
        face.cursor(Cursor::Pointer)
    }
}

pub fn button_face(
    p: &Palette,
    key: impl Into<String>,
    label: &str,
    active: bool,
    accent: Color,
) -> El {
    let colors = button_colors(p, active, accent);
    button_surface(
        el().key(key).role("button").label(label).focusable(true),
        &colors,
        false,
    )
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
        .group_color(if active { p.bg } else { p.ink })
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
    button_face(p, key, caption, active, accent)
        .px(7.0)
        .py(4.0)
        .center()
        .min_h(CONTROL_H_SMALL)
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
    button_face(p, key, caption, active, accent)
        .px(6.0)
        .py(3.0)
        .center()
        .on_press(move |state: &mut S| on_press(state))
        .child(button_label(p, caption, active, TYPE_BUTTON_SMALL))
}

/// Color treatment for the shared three-state deck toggle/action buttons: available (crisp
/// accent outline and ink on a dark face with an accent-tinted hover lift), active (solid accent
/// face with dark `p.bg` ink), and disabled (recessed `p.panel` face with muted `p.line` outline
/// and `p.dim` ink, and no hover lift).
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
            fill: p.panel,
            border: p.line,
            ink: p.dim,
            hover_fill: p.panel,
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
            hover_fill: p.control_hover.mix(accent, 0.10),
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
    button_surface(
        el().key(key)
            .role("button")
            .label(caption)
            .focusable(true)
            .px(6.0)
            .py(3.0)
            .center(),
        &colors,
        disabled,
    )
    .on_press(move |state: &mut S| on_press(state))
    .child(
        crate::theme::label(caption, TYPE_BUTTON_SMALL, 750.0, colors.ink).group_color(colors.ink),
    )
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
    button_face(p, key, caption, active, accent)
        .px(6.0)
        .py(3.0)
        .center()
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
    button_face(p, key, caption, active, accent)
        .px(8.0)
        .py(4.0)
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
        .on_drag(move |state: &mut S, drag: &mut Drag, _| match drag.phase {
            Phase::Down => on_change(state, true),
            Phase::Up => on_change(state, false),
            Phase::Move => {}
        })
        .child(
            icon(glyph, ICON_MD)
                .color(if active { p.bg } else { p.muted })
                .group_color(if active { p.bg } else { p.ink }),
        )
}

/// Geometry and text of one flat hardware text button. Start from [`TextButton::new`] and set
/// the fields directly, e.g. `TextButton { height: 20.0, ..TextButton::new(key, caption) }`.
#[derive(Clone, Debug)]
pub struct TextButton {
    pub key: String,
    pub label: String,
    pub caption: String,
    pub role: &'static str,
    pub checked: Option<bool>,
    pub height: Option<f32>,
    pub min_height: Option<f32>,
    pub width: Option<f32>,
    pub min_width: Option<f32>,
    pub pad_x: f32,
    pub font: f32,
    pub weight: f32,
    pub mono: bool,
    pub shrink: bool,
    pub press_on_return: bool,
    pub disabled: bool,
    pub disabled_opacity: f32,
}

impl TextButton {
    /// A normal `role="button"` face with the caption as its accessible label.
    pub fn new(key: impl Into<String>, caption: impl Into<String>) -> Self {
        let caption = caption.into();
        Self {
            key: key.into(),
            label: caption.clone(),
            caption,
            role: "button",
            checked: None,
            height: None,
            min_height: None,
            width: None,
            min_width: None,
            pad_x: 0.0,
            font: TYPE_BUTTON,
            weight: 750.0,
            mono: false,
            shrink: true,
            press_on_return: false,
            disabled: false,
            disabled_opacity: 0.4,
        }
    }
}

/// Paint for one flat [`TextButton`] face. Unset entries leave Rune's matching attribute unset.
#[derive(Clone, Copy, Debug)]
pub struct TextButtonColors {
    pub fill: Color,
    pub border: Option<Color>,
    pub ink: Color,
    pub hover_fill: Option<Color>,
    pub hover_border: Option<Color>,
    pub press_fill: Option<Color>,
}

impl TextButtonColors {
    /// Solid accent fill when active, raised `p.panel_hi` when idle.
    pub fn solid(p: &Palette, active: bool, accent: Color) -> Self {
        if active {
            Self {
                fill: accent,
                border: Some(accent),
                ink: p.bg,
                hover_fill: Some(accent),
                hover_border: Some(accent),
                press_fill: None,
            }
        } else {
            Self {
                fill: p.panel_hi,
                border: Some(p.line),
                ink: p.muted,
                hover_fill: Some(p.control_hover),
                hover_border: Some(p.control_hover_line),
                press_fill: None,
            }
        }
    }

    /// Tinted accent fill and outline when active, raised `p.panel_hi` when idle.
    pub fn tinted(p: &Palette, active: bool, accent: Color) -> Self {
        if active {
            Self {
                fill: accent.alpha(0.18),
                border: Some(accent),
                ink: accent,
                hover_fill: Some(accent.alpha(0.28)),
                hover_border: Some(accent),
                press_fill: None,
            }
        } else {
            Self {
                fill: p.panel_hi,
                border: Some(p.line),
                ink: p.muted,
                hover_fill: Some(p.control_hover),
                hover_border: Some(p.control_hover_line),
                press_fill: None,
            }
        }
    }

    /// Neutral raised face with an accent perimeter and accent ink.
    pub fn outline(p: &Palette, accent: Color) -> Self {
        Self {
            fill: p.panel_hi,
            border: Some(accent),
            ink: accent,
            hover_fill: Some(accent.alpha(0.16)),
            hover_border: Some(accent),
            press_fill: None,
        }
    }
}

/// Draws one flat hardware text button face. The caller adds its press, wheel, tooltip and
/// MIDI Learn handlers afterwards.
pub fn text_button(spec: TextButton, colors: TextButtonColors) -> El {
    let mut face = el().key(spec.key).role(spec.role).label(spec.label);
    if let Some(checked) = spec.checked {
        face = face.checked(checked);
    }
    if let Some(height) = spec.height {
        face = face.h(height);
    }
    if let Some(min_height) = spec.min_height {
        face = face.min_h(min_height);
    }
    if let Some(width) = spec.width {
        face = face.w(width);
    }
    if let Some(min_width) = spec.min_width {
        face = face.min_w(min_width);
    }
    if spec.shrink {
        face = face.shrink_by(0.0);
    }
    face = face
        .px(spec.pad_x)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(colors.fill);
    if let Some(border) = colors.border {
        face = face.border(1.0, border);
    }
    let caption = if spec.mono {
        crate::theme::mono(spec.caption, spec.font, spec.weight, colors.ink)
    } else {
        crate::theme::label(&spec.caption, spec.font, spec.weight, colors.ink)
    };
    if spec.disabled {
        return face
            .opacity(spec.disabled_opacity)
            .disabled(true)
            .child(caption);
    }
    face = face.focusable(true);
    if spec.press_on_return {
        face = face.press_on_return();
    }
    if let Some(hover_fill) = colors.hover_fill {
        face = face.hover_fill(hover_fill);
    }
    if let Some(hover_border) = colors.hover_border {
        face = face.hover_border(hover_border);
    }
    if let Some(press_fill) = colors.press_fill {
        face = face.press_fill(press_fill);
    }
    face.cursor(Cursor::Pointer).child(caption)
}

/// Square keyboard keycap face: solid accent with dark ink when active, raised `p.panel_hi`
/// with ink text otherwise. `RECORD` and `STOP` glyphs use the compact 12 pt size; every other
/// glyph uses 16 pt. The caption hides on narrow icon-only keycaps (`width <= 30`).
pub fn keycap(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: Option<&'static Icon>,
    active: bool,
    accent: Color,
    width: f32,
) -> El {
    let color = if active { p.bg } else { p.ink };
    let mut button = row()
        .key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .size(width, 22.)
        .shrink_by(0.)
        .center()
        .px(4.)
        .gap(3.)
        .radius(HARDWARE_RADIUS)
        .cursor(Cursor::Pointer)
        .fill(if active { accent } else { p.panel_hi })
        .border(1., if active { accent } else { p.line })
        .hover_border(accent);
    if let Some(g) = glyph {
        let size = if std::ptr::eq(g, &RECORD) || std::ptr::eq(g, &STOP) {
            ICON_SM
        } else {
            ICON_LG
        };
        button = button.child(icon(g, size).color(color));
    }
    if glyph.is_none() || width > 30. {
        button = button.child(crate::theme::label(caption, 9., 750., color));
    }
    button
}

/// Hardware toggle keycap for layout, mode and console controls: active keys fill solid with
/// dark ink; inactive keys sit recessed on `p.panel` with muted text and a tinted accent glyph.
pub fn accent_keycap(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: Option<&'static Icon>,
    active: bool,
    accent: Color,
    width: f32,
) -> El {
    let text_color = if active { p.bg } else { p.muted };
    let icon_color = if active { p.bg } else { accent };
    let mut button = row()
        .key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .size(width, 22.0)
        .min_h(22.0)
        .shrink_by(0.0)
        .center()
        .px(4.0)
        .gap(3.0)
        .radius(HARDWARE_RADIUS)
        .cursor(Cursor::Pointer)
        .fill(if active { accent } else { p.panel })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.panel_hi })
        .hover_border(if active { accent } else { accent.alpha(0.75) });
    if let Some(g) = glyph {
        button = button.child(icon(g, ICON_LG).color(icon_color));
    }
    if glyph.is_none() || width > 30.0 {
        button = button.child(crate::theme::label(caption, 9.0, 750.0, text_color));
    }
    button
}

/// Top-right workspace toggle (`LIBRARY`, `CONSOLE`, `MIC`, `SAMPLER`): inactive sits in a dark
/// `p.well` recess with an accent perimeter, accent icon and accent label; active fills solid
/// accent with dark ink. The caption hides on narrow icon-only toggles (`width <= 30`).
pub fn workspace_toggle(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: &'static Icon,
    active: bool,
    accent: Color,
    width: f32,
) -> El {
    let ink = if active { p.bg } else { accent };
    let mut button = row()
        .key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .size(width, 22.0)
        .min_h(22.0)
        .shrink_by(0.0)
        .center()
        .px(4.0)
        .gap(3.0)
        .radius(HARDWARE_RADIUS)
        .cursor(Cursor::Pointer)
        .fill(if active { accent } else { p.well })
        .border(1.0, if active { accent } else { accent.alpha(0.62) })
        .hover_fill(if active { accent } else { p.panel_hi })
        .hover_border(accent);
    button = button.child(icon(glyph, ICON_LG).color(ink));
    if width > 30.0 {
        button = button.child(crate::theme::label(caption, 9.0, 750.0, ink));
    }
    button
}

/// Compact `18 x 22` header chevron trigger that opens a popover. The caller adds tooltip and
/// press handlers.
pub fn popover_trigger_face(
    p: &Palette,
    key: impl Into<String>,
    label: &'static str,
    open: bool,
    accent: Color,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .checked(open)
        .focusable(true)
        .size(18.0, 22.0)
        .min_h(22.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if open { p.control_hover } else { p.panel_hi })
        .border(1.0, if open { accent } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .child(down_chevron(ICON_XS, if open { accent } else { p.dim }))
}

/// Square power switch face with the lit/unlit power glyph. The caller binds the parameter,
/// tooltip, press handler and MIDI Learn.
pub fn power_button_face(
    p: &Palette,
    key: impl Into<String>,
    label: &str,
    enabled: bool,
    accent: Color,
) -> El {
    button_face(p, key, label, enabled, accent)
        .role("switch")
        .checked(enabled)
        .size(18.0, 18.0)
        .min_w(18.0)
        .center()
        .child(
            icon(if enabled { &POWER_ON } else { &POWER_OFF }, ICON_MD).color(if enabled {
                p.bg
            } else {
                p.muted
            }),
        )
}

/// Momentary FX HOLD paddle face with its top LED lamp bar and `HOLD` legend. `held` presses the
/// lamp and legend down by one point. The caller adds the drag handler, tooltip and MIDI Learn
/// face.
pub fn fx_hold_paddle_face(
    p: &Palette,
    key: impl Into<String>,
    label: &str,
    held: bool,
    accent: Color,
) -> El {
    let width = 27.0;
    let height = 20.0;
    let font = 6.5;
    let travel = if held { 1.0 } else { 0.0 };
    let lamp = el()
        .absolute((width - 14.0) / 2.0, 2.5 + travel)
        .size(14.0, 4.0)
        .fill(if held { accent } else { p.dim.alpha(0.35) })
        .border(1.0, p.well);
    let caption = el()
        .absolute(0.0, 9.5 + travel)
        .size(width, font)
        .center()
        .child(
            text("HOLD")
                .font(TextStyle::new(font, 800.0).lh(font))
                .color(if held { p.ink } else { p.muted }),
        );
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .size(width, height)
        .shrink_by(0.0)
        .fill(if held { p.panel_hi } else { p.control_hover })
        .border(1.0, p.control_hover_line)
        .radius(HARDWARE_RADIUS)
        .cursor(Cursor::Pointer)
        .child(lamp)
        .child(caption)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeId, palette};

    #[test]
    fn button_and_deck_state_colors_stay_consistent_across_palettes() {
        for theme in ThemeId::ALL {
            let p = palette(theme);
            let accent = p.amber;

            let rest = button_colors(p, false, accent);
            assert_eq!(rest.fill, p.panel_hi);
            assert_eq!(rest.border, p.line);
            assert_eq!(rest.ink, p.muted);
            assert_eq!(rest.hover_fill, p.control_hover);
            assert_eq!(rest.hover_border, p.control_hover_line);

            let latched = button_colors(p, true, accent);
            assert_eq!(latched.fill, accent);
            assert_eq!(latched.border, accent);
            assert_eq!(latched.ink, p.bg);
            assert_eq!(latched.hover_fill, accent);
            assert_eq!(latched.hover_border, accent);

            let available = deck_button_colors(p, accent, false, false);
            assert_eq!(available.fill, p.panel_hi);
            assert_eq!(available.border, accent);
            assert_eq!(available.ink, accent);
            assert_eq!(available.hover_border, accent);
            assert_ne!(available.hover_fill, available.fill);
            assert!(available.hover_fill.luminance() > available.fill.luminance());

            let active = deck_button_colors(p, accent, true, false);
            assert_eq!(active.fill, accent);
            assert_eq!(active.border, accent);
            assert_eq!(active.ink, p.bg);
            assert_eq!(active.hover_fill, accent);
            assert_eq!(active.hover_border, accent);

            let disabled = deck_button_colors(p, accent, false, true);
            assert_eq!(disabled.fill, p.panel);
            assert_eq!(disabled.border, p.line);
            assert_eq!(disabled.ink, p.dim);
            assert_eq!(disabled.hover_fill, disabled.fill);
            assert_eq!(disabled.hover_border, disabled.border);
        }
    }
}
