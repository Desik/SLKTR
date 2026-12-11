//! SLKTR's Rune UI. `view` chooses the single-deck preamp or dual-deck DJ console and composes
//! the global header, deck bay, FX rack, master strip, sampler and footer.

mod actions;
mod controls;
mod crate_panel;
mod deck;
mod footer;
mod header;
mod learn;
mod master;
mod panels;
mod presets;
mod sampler;
mod theme;

use crate::State;
use crate::preset::LayoutMode;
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
            .child(crate_panel::crate_panel(state).pin(None, Some(0.0), Some(0.0), Some(0.0)))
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

pub fn view(state: &State, _: &mut Cx<State>) -> El {
    let p = theme::palette(state.settings.theme);
    let body = match state.settings.layout {
        LayoutMode::SingleDeck => {
            // One balanced console row: tall isolator, a 3-row effects rack, and the master
            // strip. Grow weights keep the 32 / 46 / 22 split at both supported window sizes.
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
                    panels::effects_rack_vertical(state)
                        .grow(46.0)
                        .min_w(520.0)
                        .min_h(0.0),
                )
                .child(
                    master::master_strip(state)
                        .grow(22.0)
                        .min_w(280.0)
                        .min_h(0.0),
                );
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(8.0)
                .child(deck::single_deck_strip(state))
                .child(with_crate(state, main))
        }
        LayoutMode::DualDeck => {
            let main = col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(8.0)
                .child(deck::dual_console_bay(state))
                .child(panels::effects_rack_horizontal(state));
            with_crate(state, main)
        }
    };

    let content = col()
        .w_full()
        .h_full()
        .padding(10.0)
        .gap(8.0)
        .child(header::header(state))
        .child(body)
        .child(sampler::sampler_panel(state))
        .child(footer::footer(state));

    let mut root = col()
        .w_full()
        .h_full()
        .fill(p.bg)
        .on_layout(|state: &mut State, rect: [f32; 4]| state.set_window_rect(rect))
        .child(content);
    if let Some(overlay) = dropdown_overlay(state) {
        root = root.child(overlay);
    }
    root
}

#[cfg(test)]
mod tests {
    use super::dropdown_position;

    #[test]
    fn dropdowns_flip_up_near_the_bottom_half() {
        let anchor = [100.0, 700.0, 160.0, 28.0];
        let menu = [220.0, 150.0];
        let window = [1360.0, 860.0];
        let [x, y] = dropdown_position(anchor, menu, window);
        assert_eq!(x, 100.0);
        assert!(
            y + menu[1] <= anchor[1],
            "menu should open above the trigger"
        );
        assert!(y >= 6.0);
    }

    #[test]
    fn dropdowns_open_below_and_clamp_to_the_window() {
        let anchor = [1_280.0, 200.0, 160.0, 28.0];
        let menu = [220.0, 120.0];
        let window = [1360.0, 860.0];
        let [x, y] = dropdown_position(anchor, menu, window);
        assert_eq!(y, 230.0);
        assert_eq!(x, 1_360.0 - 220.0 - 6.0);
    }

    #[test]
    fn dropdowns_never_draw_past_a_short_window() {
        let anchor = [40.0, 760.0, 120.0, 24.0];
        let menu = [220.0, 190.0];
        let window = [1360.0, 860.0];
        let [_, y] = dropdown_position(anchor, menu, window);
        assert!(y >= 6.0);
        assert!(y + menu[1] <= window[1] - 6.0);
    }
}
