//! Shared elevated popover chrome: shell, section headers, dividers, segmented buttons and
//! palette swatches.

use crate::theme::{self, HARDWARE_RADIUS, Palette, ThemeId};
use rune::{Color, Cursor, El, col, el, row};

/// Shared popover section header typography and segmented control height.
pub const POPOVER_SECTION_FONT: f32 = 10.0;
pub const POPOVER_SEGMENT_H: f32 = 24.0;
pub const POPOVER_DROPDOWN_H: f32 = 26.0;

/// Unified shell for header popovers (`AUTO`, `MIX`, `Settings`).
/// Flat hardware with no shadow: `p.panel`, a crisp visible outer border
/// (`p.control_hover_line`), uniform `12 px` outer padding, and `10 px` section spacing.
pub fn popover_shell<S: 'static>(key: &'static str, p: &Palette, width: f32) -> El {
    col()
        .key(key)
        .w(width)
        .min_w(width)
        .padding(12.0)
        .gap(10.0)
        .fill(p.panel)
        .border(1.0, p.control_hover_line)
        .radius(HARDWARE_RADIUS)
        .on_press(|_: &mut S| {})
}

/// Uniform uppercase muted section header (`10 px`, bold, `p.muted`) for header popovers.
pub fn popover_section_header(p: &Palette, caption: &str) -> El {
    theme::label(
        &caption.to_uppercase(),
        POPOVER_SECTION_FONT,
        800.0,
        p.muted,
    )
}

/// Uniform `1 px` full-width divider for header popovers.
pub fn popover_divider(p: &Palette) -> El {
    theme::divider(p)
}

/// Unified segmented choice button (`24 px` tall) shared by `STYLE`, `LENGTH`, `BPM MATCH`,
/// `CROSSFADER`, and popover toggle pills: recessed dark well when inactive, subtle tinted
/// surface + crisp accent border + bright `p.ink` text when active.
pub fn popover_segmented_button<S: 'static, F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut S) + 'static,
{
    segmented_button(p, key, caption, active, accent, on_press, 800.0)
}

/// A settings choice uses bold text only while selected.
pub fn settings_segmented_button<S: 'static, F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut S) + 'static,
{
    segmented_button(
        p,
        key,
        caption,
        active,
        accent,
        on_press,
        if active { 700.0 } else { 500.0 },
    )
}

fn segmented_button<S: 'static, F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    active: bool,
    accent: Color,
    on_press: F,
    weight: f32,
) -> El
where
    F: Fn(&mut S) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .h(POPOVER_SEGMENT_H)
        .min_h(POPOVER_SEGMENT_H)
        .px(7.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent.alpha(0.18) } else { p.well })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active {
            accent.alpha(0.24)
        } else {
            p.control_hover
        })
        .hover_border(if active { accent } else { p.control_hover_line })
        .hover_group()
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut S| on_press(state))
        .child(
            theme::label(caption, 10.0, weight, if active { p.ink } else { p.muted })
                .group_color(p.ink),
        )
}

/// Five representative colours for one skin: the faceplate background plus the four isolator
/// LED accents.
pub fn skin_palette_preview(theme: ThemeId) -> [Color; 5] {
    let p = theme::palette(theme);
    [
        p.bg,
        p.band_colors[0],
        p.band_colors[1],
        p.band_colors[2],
        p.band_colors[3],
    ]
}

/// A compact five-chip palette preview. The border keeps the dark background chip visible
/// against the menu surface.
pub fn palette_swatches(p: &Palette, colors: impl AsRef<[Color]>, size: f32, gap: f32) -> El {
    row()
        .items_center()
        .gap(gap)
        .children(colors.as_ref().iter().copied().map(move |color| {
            el().size(size, size)
                .radius(1.0)
                .fill(color)
                .border(1.0, p.line)
        }))
}

/// A palette preview for one [`ThemeId`], using its background and band LEDs as the five chips.
pub fn theme_palette_swatches(p: &Palette, theme: ThemeId, size: f32, gap: f32) -> El {
    palette_swatches(p, skin_palette_preview(theme), size, gap)
}
