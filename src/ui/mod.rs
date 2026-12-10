//! SLKTR's Rune UI. `view` is a composition root; controls, panels, theme and
//! file-dialog actions live in focused submodules.

mod actions;
mod controls;
mod crate_panel;
mod footer;
mod header;
mod learn;
mod panels;
mod presets;
mod sampler;
mod sources;
mod theme;

use crate::State;
use rune::{Cx, El, col, el, row};

pub fn view(state: &State, _: &mut Cx<State>) -> El {
    let main = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(panels::isolator(state))
        .child(panels::effects_rack(state));
    let main_area = el().w_full().grow(1.0).min_h(0.0).child(main);
    let main_area = if state.crate_open {
        main_area
            .child(
                el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(theme::BG.alpha(0.62))
                    .on_press(|state: &mut State| state.close_crate()),
            )
            .child(crate_panel::crate_panel(state).pin(None, Some(0.0), Some(0.0), Some(0.0)))
    } else {
        main_area
    };

    col()
        .w_full()
        .h_full()
        .fill(theme::BG)
        .padding(18.0)
        .gap(12.0)
        .child(header::header(state))
        .child(sources::source_bar(state))
        .child(main_area)
        .child(sampler::sampler_panel(state))
        .child(footer::footer(state))
}
