//! SLKTR's Rune UI. `view` chooses the single-deck preamp or dual-deck DJ console and composes
//! the global header, deck bay, FX rack, master strip, sampler and footer.

pub(crate) mod actions;
mod controls;
mod crate_panel;
mod deck;
mod dj_deck;
mod dj_master;
mod exit_modal;
mod footer;
mod header;
mod icons;
mod learn;
mod library_sidebar;
mod library_table;
mod master;
mod panels;
mod presets;
mod sampler;
mod theme;
mod toolbar_strip;

use crate::preset::LayoutMode;
use crate::{MIN_WINDOW_SIZE, State};
use rune::{Color, Cx, El, col, el, row};

fn with_crate(state: &State, area: El) -> El {
    if state.crate_open {
        // The scrim dims the console but stays inert, so deck and pad drop targets underneath
        // still receive a desktop drag while the drawer is open. Presses on the empty console
        // still close the drawer.
        let p = theme::palette(state.settings.theme);
        area.on_background_press(|state: &mut State| state.close_crate())
            .child(
                el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(p.bg.alpha(0.72))
                    .inert(),
            )
            .child(if state.active_crate_deck() == 0 {
                crate_panel::crate_panel(state).pin(Some(0.0), Some(0.0), None, Some(0.0))
            } else {
                crate_panel::crate_panel(state).pin(None, Some(0.0), Some(0.0), Some(0.0))
            })
    } else {
        area
    }
}

fn dropdown_position(
    [x, y, _w, h]: [f32; 4],
    [menu_w, menu_h]: [f32; 2],
    [window_w, window_h]: [f32; 2],
) -> [f32; 2] {
    let gap = 2.0;
    let margin = 6.0;
    let below = y + h + gap;
    let above = y - menu_h - gap;
    let flip = y + h * 0.5 >= window_h * 0.5 || below + menu_h > window_h - margin;
    let menu_y =
        if flip { above } else { below }.clamp(margin, (window_h - menu_h - margin).max(margin));
    let menu_x = x.clamp(margin, (window_w - menu_w - margin).max(margin));
    [menu_x, menu_y]
}

fn dropdown_overlay(state: &State) -> Option<El> {
    let menu = controls::dropdown_menu(state)?;
    let id = state.dropdown_open()?;
    let [menu_x, menu_y] = dropdown_position(
        state.dropdown_anchor(id),
        [menu.width, menu.height],
        state.window_size(),
    );
    let scrim = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::TRANSPARENT)
        .on_background_press(|state: &mut State| state.close_dropdown());
    Some(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(scrim)
            .child(menu.el.absolute(menu_x, menu_y)),
    )
}

pub(crate) const INLINE_SAMPLER_HEIGHT: f32 = 860.0;

/// Width of the sampler's centre edit bay: the wide Dub Filter card in the dual rack, and a
/// balanced centre column in single-deck mode, growing smoothly on wide displays.
pub(crate) fn edit_bay_width(layout: LayoutMode, window_width: f32) -> f32 {
    match layout {
        LayoutMode::DualDeck => {
            if window_width > 1_920.0 {
                (430.0 + (window_width - 1_920.0) * 0.14).min(600.0)
            } else {
                let column = (window_width - 20.0 - 12.0 - 8.0 * 4.0 - 4.0) / 5.0;
                (column + 124.0).clamp(384.0, 430.0)
            }
        }
        LayoutMode::SingleDeck => {
            (420.0 + (window_width - MIN_WINDOW_SIZE.0).max(0.0) * 0.10).clamp(420.0, 600.0)
        }
    }
}

/// Opt-in layout telemetry for headless verification: prints each probed element's window rect
/// when `SLKTR_LAYOUT_PROBE` is set. Debug builds only.
#[cfg(debug_assertions)]
pub(crate) fn probe(el: El, name: &'static str) -> El {
    if std::env::var_os("SLKTR_LAYOUT_PROBE").is_none() {
        return el;
    }
    el.on_layout(move |_: &mut State, r: [f32; 4]| {
        eprintln!(
            "layout {name}: w={:.1} h={:.1} x={:.1} y={:.1}",
            r[2], r[3], r[0], r[1]
        );
    })
}

/// Layout probing is compiled out of release builds.
#[cfg(not(debug_assertions))]
pub(crate) fn probe(el: El, _name: &'static str) -> El {
    el
}

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    let p = theme::palette(state.settings.theme);
    let (width, height) = cx.window_size();
    let layout = state.settings.layout;
    let edit_width = edit_bay_width(layout, width);
    let short = height < INLINE_SAMPLER_HEIGHT;
    let show_sampler = !short && !state.settings.sampler_hidden;
    let drawer = short && state.sampler_drawer;
    let extra_width = (width - MIN_WINDOW_SIZE.0).max(0.0);
    let extra_height = (height - INLINE_SAMPLER_HEIGHT).max(0.0);
    let gap = if short { 4.0 } else { 8.0 };
    // Toolbars keep their intrinsic heights. The two sampler rows take 20% of the extra height
    // (capped on very tall displays), and the remaining height — including the freed sampler slot
    // when hidden — flows into the console body.
    let sampler_extra = if show_sampler {
        (extra_height * 0.20).min(180.0)
    } else {
        0.0
    };
    let body_baseline = if show_sampler {
        INLINE_SAMPLER_HEIGHT
    } else {
        INLINE_SAMPLER_HEIGHT - sampler::SAMPLER_HEIGHT - 8.0
    };
    let body_extra_height = ((height - body_baseline).max(0.0) - sampler_extra).max(0.0);
    let body = match layout {
        LayoutMode::SingleDeck => {
            let wave_extra = (body_extra_height * 0.12).min(64.0);
            let main_extra_height = (body_extra_height - wave_extra).max(0.0);
            // One balanced console row: tall isolator, a 3-row effects rack, and the master
            // strip. Grow weights keep the 32 / 46 / 22 split across supported window sizes.
            let main = row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .child(
                    panels::deck_isolator(state, 0)
                        .grow(32.0)
                        .min_w(340.0)
                        .min_h(0.0),
                )
                .child(
                    panels::effects_rack_vertical(state, extra_width, main_extra_height)
                        .grow(46.0)
                        .min_w(520.0)
                        .min_h(0.0),
                )
                .child(
                    master::master_strip(state, extra_width, main_extra_height)
                        .grow(22.0)
                        .min_w(280.0)
                        .min_h(0.0),
                );
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(gap)
                .child(deck::single_deck_strip(state, wave_extra))
                .child(with_crate(state, main))
        }
        LayoutMode::DualDeck => {
            let rack_extra = (body_extra_height * 0.26).min(190.0);
            let bay_extra = (body_extra_height - rack_extra).max(0.0);
            let main = col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(gap)
                .child(deck::dual_console_bay(state, extra_width, bay_extra))
                .child(panels::effects_rack_horizontal(
                    state,
                    extra_width,
                    rack_extra,
                ));
            with_crate(state, main)
        }
    };

    // Overlay the lower rack without taking space from the faders or changing
    // the saved inline preference. Block presses through gaps between pads.
    let body = probe(body, "body");
    let body = if drawer {
        body.child(
            el().key("sampler-scrim")
                .pin(Some(0.0), None, Some(0.0), Some(0.0))
                .h(sampler::SAMPLER_HEIGHT + 8.0)
                .fill(Color::p3a(0.0, 0.0, 0.0, 0.55))
                .on_press(|_: &mut State| {}),
        )
        .child(
            sampler::sampler_panel(state, 0.0, edit_width)
                .key("sampler-drawer")
                .pin(Some(0.0), None, Some(0.0), Some(0.0)),
        )
    } else {
        body
    };
    let mut content = col()
        .w_full()
        .h_full()
        .px(10.0)
        .py(if short { 4.0 } else { 10.0 })
        .gap(gap)
        .child(probe(header::header(state), "header"))
        .child(body);
    if show_sampler {
        content = content.child(
            probe(
                sampler::sampler_panel(state, sampler_extra, edit_width),
                "sampler-panel",
            )
            .key("sampler-panel"),
        );
    }
    let content = content.child(probe(
        footer::footer(state, show_sampler || drawer, short),
        "footer",
    ));

    let mut root = col()
        .w_full()
        .h_full()
        .fill(p.bg)
        .on_layout(|state: &mut State, rect: [f32; 4]| state.set_window_rect(rect))
        .child(content);
    if state.learn.selected().is_some() {
        root = root.on_background_press(|state: &mut State| {
            state.learn.clear_armed();
            state.status = "MIDI learn: click a control.".into();
        });
    }
    if let Some(overlay) = dropdown_overlay(state) {
        root = root.child(overlay);
    }
    if let Some(modal) = exit_modal::exit_confirm_modal(state) {
        root = root.child(modal);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::dropdown_position;

    #[test]
    fn dropdowns_flip_and_clamp_inside_the_window() {
        // Near the bottom half, open above the trigger without leaving the top edge.
        let anchor = [100.0, 700.0, 160.0, 28.0];
        let menu = [220.0, 150.0];
        let window = [1360.0, 860.0];
        let [x, y] = dropdown_position(anchor, menu, window);
        assert_eq!(x, 100.0, "flipped menu keeps the trigger's left edge");
        assert!(
            y + menu[1] <= anchor[1],
            "menu near the bottom should open above the trigger, got y={y}"
        );
        assert!(
            y >= 6.0,
            "flipped menu must stay below the top margin, got y={y}"
        );

        // In the top half, open below and clamp the right edge inside the window.
        let anchor = [1_280.0, 200.0, 160.0, 28.0];
        let menu = [220.0, 120.0];
        let [x, y] = dropdown_position(anchor, menu, window);
        assert_eq!(y, 230.0, "menu in the top half opens below the trigger");
        assert_eq!(
            x,
            1_360.0 - 220.0 - 6.0,
            "menu clamps to the right window margin"
        );

        // A tall menu near the bottom stays contained inside a short window.
        let anchor = [40.0, 760.0, 120.0, 24.0];
        let menu = [220.0, 190.0];
        let [_, y] = dropdown_position(anchor, menu, window);
        assert!(
            y >= 6.0,
            "short-window menu must not cross the top margin, got y={y}"
        );
        assert!(
            y + menu[1] <= window[1] - 6.0,
            "short-window menu must not cross the bottom margin: y={y}, height={}",
            menu[1]
        );
    }
}
