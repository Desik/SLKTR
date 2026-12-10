//! Thin status footer.

use super::controls::tiny_button;
use super::learn;
use super::theme::{label, palette};
use crate::State;
use rune::{El, TextStyle, row, text};

pub(crate) fn footer(state: &State) -> El {
    let p = palette(state.settings.theme);
    row()
        .w_full()
        .h(24.0)
        .items_center()
        .justify_between()
        .gap(10.0)
        .child(
            text(state.status.as_str())
                .key("status")
                .font(TextStyle::new(9.0, 500.0))
                .color(p.muted)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(if state.learn.active() {
            learn::learn_bar(state)
        } else {
            row()
                .gap(6.0)
                .items_center()
                .child(
                    text(state.midi.status())
                        .font(TextStyle::new(7.2, 500.0))
                        .color(p.dim)
                        .truncate()
                        .max_w(160.0),
                )
                .child(tiny_button(
                    p,
                    "midi-rescan",
                    "RESCAN",
                    false,
                    p.blue,
                    |state| state.rescan_midi(),
                ))
                .child(label(&state.output_status, 7.2, 500.0, p.dim))
        })
}
