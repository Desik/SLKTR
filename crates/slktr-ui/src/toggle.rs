//! Segmented toggles and warning pills: deck `GAIN | VOL` halves, row toggles, header icon
//! tiles, switches, chips and the yellow hidden-fader warning pill.
//!
//! Every function returns the complete face. The app adds the key press, tooltip and MIDI Learn.

use crate::button::{button_face, button_label, deck_button_colors};
use crate::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label,
};
use rune::{Color, Cursor, El, Live, el};

/// Which part of a segmented deck switch is lit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentTone {
    /// Neither half is selected; the face stays neutral.
    Idle,
    /// This half is selected and wears the deck accent.
    Active,
    /// This half needs attention and wears the palette amber.
    Warning,
}

/// One half of a two-part segmented switch such as `GAIN | VOL`.
pub struct SegmentSpec<'a> {
    pub key: String,
    pub caption: &'static str,
    pub accessible: String,
    pub tone: SegmentTone,
    pub accent: Color,
    /// Checked state reported to accessibility tools; independent of `tone`.
    pub checked: bool,
    /// Optional live pulse binding chosen by the app.
    pub pulse: Option<&'a Live<f32>>,
}

/// Segmented toggle face: an equal-width half of a 20 pt switch. `Active` uses `accent`,
/// `Warning` uses the palette amber, and `Idle` stays on the neutral raised face.
pub fn segment_face(p: &Palette, spec: SegmentSpec<'_>) -> El {
    let lit = spec.tone != SegmentTone::Idle;
    let color = match spec.tone {
        SegmentTone::Idle => spec.accent,
        SegmentTone::Active => spec.accent,
        SegmentTone::Warning => p.amber,
    };
    let button = el()
        .key(spec.key)
        .role("button")
        .label(spec.accessible)
        .checked(spec.checked)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(20.0)
        .min_h(20.0)
        .px(0.0)
        .py(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if lit { color } else { p.panel_hi })
        .border(1.0, if lit { color } else { p.line })
        .hover_fill(if lit { color } else { p.control_hover })
        .hover_border(if lit { color } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .child(
            label(spec.caption, 8.5, 800.0, if lit { p.bg } else { p.muted })
                .nowrap()
                .shrink_by(0.0),
        );
    match spec.pulse {
        Some(pulse) => button.live_opacity(pulse),
        None => button,
    }
}

/// Yellow warning pill shown in place of a missing channel fader.
pub struct WarningPillSpec<'a> {
    pub key: String,
    pub caption: &'static str,
    pub accessible: String,
    /// Optional live pulse binding chosen by the app.
    pub pulse: Option<&'a Live<f32>>,
}

/// Amber warning pill with dark ink and a full-perimeter border.
pub fn warning_pill(p: &Palette, spec: WarningPillSpec<'_>) -> El {
    let pill = el()
        .key(spec.key)
        .role("button")
        .label(spec.accessible)
        .focusable(true)
        .h(11.0)
        .px(3.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.amber)
        .border(1.0, p.amber)
        .hover_border(p.ink)
        .cursor(Cursor::Pointer)
        .child(label(spec.caption, 7.0, 800.0, p.bg).nowrap());
    match spec.pulse {
        Some(pulse) => pill.live_opacity(pulse),
        None => pill,
    }
}

/// Independent three-state row toggle such as `Q`, `SYNC` or `MASTER`.
pub struct ToggleSpec {
    pub key: String,
    pub caption: &'static str,
    pub active: bool,
    pub accent: Color,
    pub disabled: bool,
    pub pad: f32,
}

/// Compact deck toggle face with the shared three-state deck colors: accent outline when
/// available, solid accent when active, recessed muted when disabled.
pub fn toggle_face(p: &Palette, spec: ToggleSpec) -> El {
    let colors = deck_button_colors(p, spec.accent, spec.active, spec.disabled);
    let button = el()
        .key(spec.key)
        .role("button")
        .label(spec.caption)
        .checked(spec.active)
        .focusable(true)
        .h(20.0)
        .min_h(20.0)
        .px(spec.pad)
        .py(0.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(colors.fill)
        .border(1.0, colors.border)
        .hover_fill(colors.hover_fill)
        .hover_border(colors.hover_border)
        .disabled(spec.disabled)
        .child(label(spec.caption, TYPE_BUTTON_SMALL, 750.0, colors.ink));
    if spec.disabled {
        button
    } else {
        button.cursor(Cursor::Pointer)
    }
}

/// Fixed-size header icon tile: handoff, swap and Instant Double controls.
pub struct IconTileSpec<'a> {
    pub key: String,
    pub accessible: String,
    pub checked: Option<bool>,
    pub focusable: bool,
    pub width: f32,
    pub height: f32,
    pub fill: Color,
    pub border: Color,
    pub hover_fill: Color,
    pub hover_border: Color,
    pub disabled: bool,
    /// Static opacity; ignored when `pulse` is set.
    pub opacity: Option<f32>,
    /// Optional live opacity binding chosen by the app.
    pub pulse: Option<&'a Live<f32>>,
}

/// Flat icon-tile face with a hover lift and pointer cursor while enabled. The app adds the
/// glyph child, tooltip and press handler.
pub fn icon_tile_face(spec: IconTileSpec<'_>) -> El {
    let mut button = el().key(spec.key).role("button").label(spec.accessible);
    if let Some(checked) = spec.checked {
        button = button.checked(checked);
    }
    button = button
        .focusable(spec.focusable)
        .size(spec.width, spec.height)
        .px(0.0)
        .py(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(spec.fill)
        .border(1.0, spec.border)
        .hover_fill(spec.hover_fill)
        .hover_border(spec.hover_border)
        .disabled(spec.disabled);
    if let Some(pulse) = spec.pulse {
        button = button.live_opacity(pulse);
    } else if let Some(opacity) = spec.opacity {
        button = button.opacity(opacity);
    }
    if spec.disabled {
        button
    } else {
        button.cursor(Cursor::Pointer)
    }
}

/// Compact switch face such as the LIVE `RIAA` toggle.
pub struct SwitchSpec {
    pub key: String,
    pub caption: &'static str,
    pub active: bool,
    pub accent: Color,
    pub width: f32,
    pub height: f32,
}

/// Switch face with the shared tiny-button colors and square corners. The app sets the
/// accessible label, tooltip and press handler.
pub fn switch_face(p: &Palette, spec: SwitchSpec) -> El {
    button_face(p, spec.key, spec.caption, spec.active, spec.accent)
        .role("switch")
        .checked(spec.active)
        .focusable(true)
        .px(0.0)
        .py(0.0)
        .shrink_by(0.0)
        .size(spec.width, spec.height)
        .center()
        .child(button_label(
            p,
            spec.caption,
            spec.active,
            TYPE_BUTTON_SMALL,
        ))
}

/// Paint-only chip face for the DVS scope. `active` is `None` for an action chip, or the
/// checked state for a choice chip.
pub fn chip_face(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    accessible: impl Into<String>,
    active: Option<bool>,
    accent: Color,
) -> El {
    let lit = active == Some(true);
    let ink = match active {
        Some(true) => p.bg,
        Some(false) => p.muted,
        None => p.ink,
    };
    el().key(key)
        .role("button")
        .label(accessible)
        .h(CONTROL_H_SMALL)
        .min_h(CONTROL_H_SMALL)
        .px(8.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if lit { accent } else { p.panel_hi })
        .border(1.0, if lit { accent } else { p.line })
        .child(label(caption, TYPE_META, 750.0, ink))
}

/// Interactive chip face with focus ring, press feedback, hover lift and pointer cursor. The
/// app adds the press handler and tooltip.
pub fn chip(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    accessible: impl Into<String>,
    active: Option<bool>,
    accent: Color,
) -> El {
    let lit = active == Some(true);
    let face = chip_face(p, key, caption, accessible, active, accent)
        .focusable(true)
        .press_on_return()
        .hover_fill(if lit { accent } else { p.control_hover })
        .hover_border(if lit { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer);
    match active {
        Some(active) => face.checked(active),
        None => face,
    }
}

/// Action chip face: enabled chips keep the interactive hover and normal opacity, disabled chips
/// stay on the plain face at 42% opacity. The app adds the press handler when enabled.
pub fn action_chip(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    accessible: impl Into<String>,
    enabled: bool,
) -> El {
    if enabled {
        chip(p, key, caption, accessible, None, p.ink)
            .disabled(false)
            .opacity(1.0)
    } else {
        chip_face(p, key, caption, accessible, None, p.ink)
            .disabled(true)
            .opacity(0.42)
    }
}
