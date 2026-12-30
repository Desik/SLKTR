//! Thin adapter over [`slktr_ui::theme`] that bridges `slktr_core::preset::Theme`
//! to `slktr_ui::theme::ThemeId`.

use crate::preset::Theme;
pub(crate) use slktr_ui::theme::{
    CONTROL_H_SMALL, DROPDOWN_MAX_ROWS, DROPDOWN_PAD, DROPDOWN_ROW_H, FOOTER_H, HARDWARE_RADIUS,
    HEADER_H, ICON_LG, ICON_MD, ICON_SM, ICON_XS, Palette, TYPE_BRAND, TYPE_BUTTON,
    TYPE_BUTTON_SMALL, TYPE_FOOTER, TYPE_KNOB, TYPE_META, TYPE_PANEL_TITLE, TYPE_SECTION_TITLE,
    TYPE_TRACK, TYPE_VALUE, ThemeId, divider, label, mono, panel_col,
};

/// Proportional text for music names and prose. Controls keep the app's OpenMono face.
pub(super) fn reading_style(size: f32, weight: f32) -> rune::TextStyle {
    rune::TextStyle::new(size, weight).family(rune::Family::Named("Inter"))
}

pub(super) fn reading_label(value: &str, size: f32, weight: f32, color: rune::Color) -> rune::El {
    rune::text(value.to_owned())
        .font(reading_style(size, weight))
        .color(color)
}

/// Maps the core preset [`Theme`] enum onto the UI kit's [`ThemeId`].
pub(crate) const fn theme_id(theme: Theme) -> ThemeId {
    match theme {
        Theme::Matte => ThemeId::Matte,
        Theme::Reggae => ThemeId::Reggae,
        Theme::Preamp => ThemeId::Preamp,
        Theme::Roots => ThemeId::Roots,
    }
}

/// Returns the active hardware palette.
pub(crate) fn palette(theme: Theme) -> &'static Palette {
    slktr_ui::theme::palette(theme_id(theme))
}
