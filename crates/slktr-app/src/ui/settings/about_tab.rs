//! About: logo, version, links, updates and the artwork notice.

#![forbid(unsafe_code)]

use super::{SettingsTab, hairline, pane};
use crate::State;
use crate::ui::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label};
use crate::ui::tooltip::TooltipExt;
use rune::{Color, Cursor, El, Icon, col, el, icon, row};
use slktr_core::tooltips::TooltipId;

/// The three dub stripes in one colour, without the badge behind them.
static STRIPES: Icon = Icon {
    name: "slktr-stripes",
    view: 256.0,
    body: r#"<path fill="none" stroke="currentColor" stroke-width="35" stroke-linecap="round" d="M77 109C107 89 128 61 157 43M88 161C118 141 139 113 168 95M99 213C129 193 150 165 179 147"/>"#,
};

fn link(p: &Palette, key: &'static str, caption: &'static str, color: Color) -> El {
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .h(24.0)
        .min_h(24.0)
        .px(7.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .child(label(caption, TYPE_BUTTON_SMALL, 700.0, color))
}

fn centered(p: &Palette, text: &str, size: f32, weight: f32, color: Option<Color>) -> El {
    label(text, size, weight, color.unwrap_or(p.muted)).shrink_by(0.0)
}

fn identity(p: &Palette) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .items_center()
        .gap(10.0)
        .pt(36.0)
        .child(
            icon(&STRIPES, 72.0)
                .color(p.ink)
                .label("SLKTR logo")
                .shrink_by(0.0),
        )
        .child(centered(p, "SLKTR", 52.0, 900.0, Some(p.ink)))
        .child(
            centered(
                p,
                &format!("Version {}", env!("CARGO_PKG_VERSION")),
                13.0,
                800.0,
                Some(p.ink),
            )
            .pt(10.0),
        )
        .child(centered(p, "Made by Desik", TYPE_BUTTON_SMALL, 500.0, None).pt(8.0))
        .child(centered(
            p,
            "Source code licensed under the MIT License",
            TYPE_BUTTON_SMALL,
            500.0,
            None,
        ))
}

fn links(p: &Palette) -> El {
    row()
        .w_full()
        .shrink_by(0.0)
        .justify_center()
        .items_center()
        .gap(6.0)
        .child(
            link(p, "settings-about-website", "slktr.app", p.green)
                .on_press(|state: &mut State| state.open_external_url("https://slktr.app/"))
                .dynamic_tooltip("Open the SLKTR website", None),
        )
        .child(
            link(p, "settings-help-manual", "Manual ↗", p.green)
                .on_press(State::open_manual)
                .tooltip(TooltipId::HelpManual),
        )
        .child(
            link(
                p,
                "settings-about-check-updates",
                "Check for Updates",
                p.ink,
            )
            .on_press(State::check_updates_now)
            .tooltip_with_note(TooltipId::CheckUpdatesToggle, "Check now."),
        )
}

fn artwork(p: &Palette) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .items_center()
        .gap(8.0)
        .pt(10.0)
        .child(centered(
            p,
            "SLKTR logo and brand artwork",
            TYPE_BUTTON_SMALL,
            500.0,
            None,
        ))
        .child(centered(p, "© 2026 Eclecty", TYPE_META, 500.0, None))
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let shows = |words| state.settings_shows(SettingsTab::About, words);
    let mut body = pane();
    if shows("about version") {
        body = body.child(identity(p));
    }
    body = body.child(
        col()
            .w_full()
            .shrink_by(0.0)
            .px(40.0)
            .pt(14.0)
            .gap(8.0)
            .child(hairline(p))
            .child(links(p))
            .child(hairline(p)),
    );
    // Shown once there is something to report, or so automatic checks can be turned back on.
    let update = &state.update;
    let report =
        update.checking || update.latest_version.is_some() || !state.settings.check_for_updates;
    if report || (state.settings_ui.search.text.trim() != "" && shows("updates")) {
        body = body.child(crate::ui::update_badge::update_section(
            p,
            state.settings.check_for_updates,
            update.checking,
            update.latest_version.as_deref(),
            update.update_available,
        ));
    }
    body.child(artwork(p))
}
