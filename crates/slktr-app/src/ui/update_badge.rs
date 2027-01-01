//! Update notice: the compact header pill and the `CHECK FOR UPDATES` rows in Settings.

#![forbid(unsafe_code)]

use super::controls::{popover_segmented_button, tiny_button};
use super::icons::MENU_UP;
use super::theme::{HARDWARE_RADIUS, ICON_XS, Palette, TYPE_BUTTON, TYPE_META, label};
use super::tooltip::TooltipExt;
use crate::State;
use rune::{Cursor, El, col, icon, row};
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::{Locale, TooltipId};

/// Same height as the version badge's neighbours in the header wing.
const PILL_H: f32 = 22.0;
/// All the dual-deck header wing can spare at 1360 px. Longer tags are cut off and shown in full
/// in the tooltip.
const PILL_MAX_W: f32 = 62.0;

/// Release tags may or may not start with `v`; the UI always shows one.
fn display_version(tag: &str) -> String {
    format!("v{}", tag.trim_start_matches(['v', 'V']))
}

/// Outlined `↑ v0.3.0` pill that opens the release page. Show it in place of the version badge,
/// so the header wing keeps nearly the same width.
pub(super) fn update_available_pill(
    locale: Locale,
    p: &Palette,
    latest_version: &str,
    release_url: &str,
) -> El {
    let version = display_version(latest_version);
    row()
        .key("header-update-available")
        .role("button")
        .label(say::UpdateAvailableLabel { version: &version }.with(locale))
        .tooltip_with_note(
            TooltipId::FooterUpdateBadge,
            say::UpdateAvailableLink {
                version: &version,
                url: release_url,
            }
            .with(locale),
        )
        .focusable(true)
        .h(PILL_H)
        .min_h(PILL_H)
        .max_w(PILL_MAX_W)
        .shrink_by(0.0)
        .items_center()
        .px(4.0)
        .gap(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.green.alpha(0.12))
        .border(1.0, p.green.alpha(0.6))
        .hover_fill(p.green.alpha(0.22))
        .hover_border(p.green)
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.open_update_release_url())
        .child(icon(&MENU_UP, ICON_XS).color(p.green))
        .child(
            label(&version, TYPE_META, 800.0, p.green)
                .min_w(0.0)
                .truncate(),
        )
}

/// Two rows for Settings / About: the on/off setting with `CHECK NOW`, and the result
/// of the last check with `VIEW` when a newer release exists.
pub(super) fn update_section(
    locale: Locale,
    p: &Palette,
    check_enabled: bool,
    checking: bool,
    latest_version: Option<&str>,
    update_available: bool,
) -> El {
    let (status, color) = match latest_version {
        _ if checking => (TextKey::UpdateChecking.text(locale).to_owned(), p.muted),
        Some(latest) if update_available => (
            say::UpdateAvailableStatus {
                version: display_version(latest),
            }
            .with(locale),
            p.green,
        ),
        Some(_) => (TextKey::UpdateCurrent.text(locale).to_owned(), p.muted),
        None => (TextKey::UpdateUnknown.text(locale).to_owned(), p.dim),
    };
    let setting = row()
        .w_full()
        .h(26.0)
        .min_h(26.0)
        .gap(6.0)
        .items_center()
        .child(
            label(
                TextKey::UpdateAutomatic.text(locale),
                TYPE_BUTTON,
                700.0,
                p.ink,
            )
            .grow(1.0)
            .min_w(0.0),
        )
        .child(
            popover_segmented_button(
                p,
                "settings-update-toggle",
                if check_enabled {
                    TextKey::CommonSwitchOn
                } else {
                    TextKey::CommonSwitchOff
                }
                .text(locale),
                check_enabled,
                p.green,
                move |state| state.set_check_for_updates(!check_enabled),
            )
            .label(TextKey::UpdateAutomaticLabel.text(locale))
            .tooltip_with_note(
                TooltipId::CheckUpdatesToggle,
                TextKey::UpdateDaily.text(locale),
            )
            .min_w(36.0),
        );
    let result = row()
        .key("settings-update-status")
        .w_full()
        .h(20.0)
        .min_h(20.0)
        .gap(6.0)
        .items_center()
        .child(
            label(&status, TYPE_META, 700.0, color)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .children((update_available && !checking).then(|| {
            tiny_button(
                p,
                "settings-update-view",
                TextKey::UpdateView.text(locale),
                false,
                p.green,
                State::open_update_release_url,
            )
            .label(TextKey::UpdateOpenRelease.text(locale))
            .tooltip(TooltipId::FooterUpdateBadge)
        }));
    col().w_full().gap(2.0).child(setting).child(result)
}
