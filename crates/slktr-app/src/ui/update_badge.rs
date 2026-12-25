//! Update notice: the compact header pill and the hamburger menu's `CHECK FOR UPDATES` rows.

#![forbid(unsafe_code)]

use super::controls::{popover_segmented_button, tiny_button};
use super::icons::MENU_UP;
use super::theme::{HARDWARE_RADIUS, ICON_XS, Palette, TYPE_BUTTON, TYPE_META, label};
use super::tooltip::TooltipExt;
use crate::State;
use rune::{Cursor, El, col, icon, row};
use slktr_core::tooltips::TooltipId;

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
pub(super) fn update_available_pill(p: &Palette, latest_version: &str, release_url: &str) -> El {
    let version = display_version(latest_version);
    row()
        .key("header-update-available")
        .role("button")
        .label(format!("Update available: SLKTR {version}"))
        .tooltip_with_note(
            TooltipId::FooterUpdateBadge,
            format!("SLKTR {version} is available · {release_url}"),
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

/// Two rows for the menu's GENERAL section: the on/off setting with `CHECK NOW`, and the result
/// of the last check with `VIEW` when a newer release exists.
pub(super) fn general_menu_update_section(
    p: &Palette,
    check_enabled: bool,
    checking: bool,
    latest_version: Option<&str>,
    update_available: bool,
) -> El {
    let (status, color) = match latest_version {
        _ if checking => ("Checking…".to_owned(), p.muted),
        Some(latest) if update_available => {
            (format!("{} is available", display_version(latest)), p.green)
        }
        Some(_) => ("SLKTR is up to date".to_owned(), p.muted),
        None => ("No update information yet".to_owned(), p.dim),
    };
    let setting = row()
        .w_full()
        .h(26.0)
        .min_h(26.0)
        .gap(6.0)
        .items_center()
        .child(
            label("CHECK FOR UPDATES", TYPE_BUTTON, 700.0, p.ink)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            popover_segmented_button(
                p,
                "hamburger-update-toggle",
                if check_enabled { "ON" } else { "OFF" },
                check_enabled,
                p.green,
                move |state| state.set_check_for_updates(!check_enabled),
            )
            .label("Check for updates automatically")
            .tooltip_with_note(TooltipId::CheckUpdatesToggle, "Checks once a day.")
            .min_w(36.0),
        )
        .child(
            popover_segmented_button(
                p,
                "hamburger-update-check-now",
                "CHECK NOW",
                false,
                p.green,
                State::check_updates_now,
            )
            .opacity(if checking { 0.45 } else { 1.0 })
            .tooltip_with_note(TooltipId::CheckUpdatesToggle, "Check now."),
        );
    let result = row()
        .key("hamburger-update-status")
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
                "hamburger-update-view",
                "VIEW",
                false,
                p.green,
                State::open_update_release_url,
            )
            .label("Open the release page")
            .tooltip(TooltipId::FooterUpdateBadge)
        }));
    col().w_full().gap(2.0).child(setting).child(result)
}
