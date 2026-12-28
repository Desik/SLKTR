//! Small status badges and tags.

use crate::theme::{HARDWARE_RADIUS, Palette, TYPE_META, label};
use rune::{Color, El, el};

/// Visual treatment of one small status badge.
#[derive(Clone, Copy, Debug)]
pub enum BadgeStyle {
    /// Solid colour fill with dark `p.bg` text.
    Solid,
    /// Translucent colour fill and colour-tinted border with `color` text.
    Tinted { fill_alpha: f32, border_alpha: f32 },
    /// Recessed `p.well` surface with a hairline border and `color` text.
    Well,
    /// Raised `p.panel_hi` surface with a hairline border and `color` text.
    Outline,
}

/// Text, colour and layout of one compact status badge.
#[derive(Clone, Debug)]
pub struct Badge {
    pub caption: String,
    pub color: Color,
    pub style: BadgeStyle,
    pub font: f32,
    pub weight: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    /// Fixed height; when set, also sets `min_h` to the same value.
    pub height: Option<f32>,
    pub mono: bool,
    pub centered: bool,
    pub shrink: bool,
}

impl Badge {
    /// Solid colour fill with dark `p.bg` text.
    pub fn solid(caption: impl Into<String>, color: Color) -> Self {
        Self {
            caption: caption.into(),
            color,
            style: BadgeStyle::Solid,
            font: TYPE_META,
            weight: 800.0,
            pad_x: 5.0,
            pad_y: 1.0,
            height: None,
            mono: false,
            centered: true,
            shrink: true,
        }
    }

    /// Translucent colour fill and colour border with `color` text.
    pub fn tinted(
        caption: impl Into<String>,
        color: Color,
        fill_alpha: f32,
        border_alpha: f32,
    ) -> Self {
        Self {
            caption: caption.into(),
            color,
            style: BadgeStyle::Tinted {
                fill_alpha,
                border_alpha,
            },
            font: TYPE_META,
            weight: 800.0,
            pad_x: 5.0,
            pad_y: 1.0,
            height: None,
            mono: false,
            centered: false,
            shrink: true,
        }
    }

    /// Recessed `p.well` readout with a hairline border and mono text.
    pub fn well(caption: impl Into<String>, color: Color) -> Self {
        Self {
            caption: caption.into(),
            color,
            style: BadgeStyle::Well,
            font: TYPE_META,
            weight: 700.0,
            pad_x: 6.0,
            pad_y: 0.0,
            height: Some(18.0),
            mono: true,
            centered: true,
            shrink: true,
        }
    }

    /// Raised `p.panel_hi` badge with a hairline border and `color` text.
    pub fn outline(caption: impl Into<String>, color: Color) -> Self {
        Self {
            caption: caption.into(),
            color,
            style: BadgeStyle::Outline,
            font: TYPE_META,
            weight: 800.0,
            pad_x: 5.0,
            pad_y: 1.0,
            height: None,
            mono: false,
            centered: false,
            shrink: true,
        }
    }
}

/// Draws one compact status badge face. The caller adds any pulse opacity, tooltip or key.
pub fn badge(p: &Palette, spec: Badge) -> El {
    let (fill, border, ink) = match spec.style {
        BadgeStyle::Solid => (spec.color, None, p.bg),
        BadgeStyle::Tinted {
            fill_alpha,
            border_alpha,
        } => (
            spec.color.alpha(fill_alpha),
            Some(spec.color.alpha(border_alpha)),
            spec.color,
        ),
        BadgeStyle::Well => (p.well, Some(p.line), spec.color),
        BadgeStyle::Outline => (p.panel_hi, Some(p.line), spec.color),
    };
    let mut face = el().px(spec.pad_x).py(spec.pad_y);
    if let Some(height) = spec.height {
        face = face.h(height).min_h(height);
    }
    if spec.shrink {
        face = face.shrink_by(0.0);
    }
    face = face.radius(HARDWARE_RADIUS).fill(fill);
    if let Some(border) = border {
        face = face.border(1.0, border);
    }
    if spec.centered {
        face = face.center();
    }
    let text = if spec.mono {
        crate::theme::mono(spec.caption, spec.font, spec.weight, ink)
    } else {
        label(&spec.caption, spec.font, spec.weight, ink)
    };
    face.child(text)
}

/// Small status badge with caller-supplied fill and ink.
pub fn deck_tag(caption: &'static str, fill: Color, color: Color) -> El {
    el().px(5.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(fill)
        .border(1.0, color.alpha(0.6))
        .child(label(caption, TYPE_META, 800.0, color))
}

/// Fixed-height status badge used by the DVS scope and calibration panel.
pub fn status_tag(caption: &str, accessible: String, color: Color) -> El {
    el().role("status")
        .label(accessible)
        .h(20.0)
        .min_h(20.0)
        .px(7.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(color.alpha(0.14))
        .border(1.0, color.alpha(0.7))
        .child(label(caption, TYPE_META, 800.0, color))
}
