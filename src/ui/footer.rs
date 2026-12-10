//! Status and licensing footer.

use super::actions::choose_track;
use super::controls::chip;
use super::learn;
use super::theme::{BLUE, DIM, INK, LINE, MUTED, PANEL_HI, label};
use crate::State;
use rune::{Cursor, El, TextStyle, el, row, text};

pub(crate) fn footer(state: &State) -> El {
    let load_button = el()
        .key("load-real")
        .role("button")
        .label("Load an audio track")
        .focusable(true)
        .px(12.0)
        .py(6.0)
        .radius(6.0)
        .fill(PANEL_HI)
        .border(1.0, LINE)
        .cursor(Cursor::Pointer)
        .on_press(|_: &mut State, tx: &mut rune::Tx| choose_track(tx))
        .child(label("LOAD AUDIO", 10.0, 700.0, INK));

    row()
        .w_full()
        .justify_between()
        .items_center()
        .child(
            row()
                .gap(10.0)
                .items_center()
                .child(
                    text(state.status.as_str())
                        .key("status")
                        .font(TextStyle::new(10.5, 500.0))
                        .color(MUTED)
                        .truncate()
                        .max_w(600.0),
                )
                .child(load_button),
        )
        .child(if state.learn.active() {
            learn::learn_bar(state)
        } else {
            row()
                .gap(8.0)
                .items_center()
                .child(
                    text(state.midi.status())
                        .font(TextStyle::new(8.5, 500.0))
                        .color(DIM)
                        .truncate()
                        .max_w(180.0),
                )
                .child(learn::learn_toggle(state))
                .child(chip("midi-rescan", "RESCAN", false, BLUE, |state| {
                    state.rescan_midi()
                }))
                .child(label(&state.output_status, 9.0, 500.0, DIM))
        })
}
