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
use rune::{Cx, El, col, el, row};

fn with_crate(state: &State, area: El) -> El {
    if state.crate_open {
        area.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(theme::palette(state.settings.theme).bg.alpha(0.72))
                .on_press(|state: &mut State| state.close_crate()),
        )
        .child(crate_panel::crate_panel(state).pin(None, Some(0.0), Some(0.0), Some(0.0)))
    } else {
        area
    }
}

pub fn view(state: &State, _: &mut Cx<State>) -> El {
    let p = theme::palette(state.settings.theme);
    let body = match state.settings.layout {
        LayoutMode::SingleDeck => {
            let main = row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(10.0)
                .child(panels::deck_isolator(state, 0))
                .child(panels::effects_rack_vertical(state))
                .child(master::master_strip(state));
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

    col()
        .w_full()
        .h_full()
        .fill(p.bg)
        .padding(10.0)
        .gap(8.0)
        .child(header::header(state))
        .child(body)
        .child(sampler::sampler_panel(state))
        .child(footer::footer(state))
}
