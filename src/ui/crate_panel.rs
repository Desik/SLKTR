//! DJ crate drawer: track list, selection, loading and crate actions.

use super::actions::{choose_crate_files, choose_crate_folder};
use super::controls::{chip_tx, tiny_button, tiny_button_tx};
use super::theme::{
    AMBER, BLUE, DIM, GREEN, INK, LINE, MUTED, PANEL_HI, RED, label, mono, panel_col,
};
use crate::State;
use crate::crate_list::CrateEntry;
use rune::{Color, Cursor, El, ScrollSpec, col, el, row};

pub(crate) fn crate_toggle(state: &State) -> El {
    chip_tx(
        "crate-toggle",
        "CRATE",
        state.crate_open,
        BLUE,
        |state, tx| {
            state.toggle_crate();
            if state.crate_open {
                tx.scroll_into_view(format!("crate-row-{}", state.crate_list.selected));
            }
        },
    )
}

fn duration_text(entry: &CrateEntry) -> String {
    match entry.duration {
        Some(seconds) if seconds.is_finite() && seconds >= 0.0 => {
            format!("{:.0}:{:02.0}", (seconds / 60.0).floor(), seconds % 60.0)
        }
        _ => entry.format.clone(),
    }
}

fn crate_row(state: &State, index: usize, entry: &CrateEntry) -> El {
    let selected = state.crate_list.selected == index;
    let loaded = state.crate_list.loaded == Some(index);
    let accent = if loaded {
        GREEN
    } else if selected {
        BLUE
    } else {
        LINE
    };
    let fill = if selected {
        Color { a: 0.16, ..BLUE }
    } else if loaded {
        Color { a: 0.10, ..GREEN }
    } else {
        PANEL_HI
    };

    el().key(format!("crate-row-{index}"))
        .role("button")
        .label(entry.title.clone())
        .focusable(true)
        .w_full()
        .h(34.0)
        .radius(5.0)
        .padding(6.0)
        .fill(fill)
        .border(if selected || loaded { 1.5 } else { 1.0 }, accent)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.select_crate(index))
        .on_double_press(move |state: &mut State| state.load_crate_index(index))
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .gap(6.0)
                .child(
                    row()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(6.0)
                        .items_center()
                        .child(mono(format!("{:02}", index + 1), 8.0, 700.0, accent))
                        .child(
                            label(&entry.title, 9.5, 550.0, if loaded { INK } else { MUTED })
                                .truncate()
                                .max_w(250.0),
                        ),
                )
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(mono(duration_text(entry), 8.0, 600.0, DIM))
                        .child(if loaded {
                            label("LOADED", 7.0, 750.0, GREEN)
                        } else {
                            el().size(0.0, 0.0)
                        }),
                ),
        )
}

pub(crate) fn crate_panel(state: &State) -> El {
    let entries = &state.crate_list.entries;
    let count = entries.len();

    let list = if entries.is_empty() {
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .items_center()
            .justify_center()
            .child(label("Add a folder or audio files", 10.0, 550.0, DIM))
    } else {
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(2.0)
            .scroll(ScrollSpec::default())
            .children(
                entries
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| crate_row(state, index, entry)),
            )
    };

    panel_col()
        .w(430.0)
        .min_w(430.0)
        .min_h(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    row()
                        .gap(8.0)
                        .items_center()
                        .child(label("CRATE", 13.0, 800.0, INK))
                        .child(mono(format!("{count} TRACKS"), 8.5, 600.0, MUTED))
                        .child(if state.crate_scanning {
                            label("SCANNING…", 8.5, 700.0, AMBER)
                        } else {
                            el().size(0.0, 0.0)
                        }),
                )
                .child(tiny_button("crate-close", "CLOSE", false, BLUE, |state| {
                    state.close_crate()
                })),
        )
        .child(
            row()
                .w_full()
                .gap(4.0)
                .items_center()
                .child(tiny_button_tx(
                    "crate-add-folder",
                    "ADD FOLDER",
                    false,
                    BLUE,
                    |_, tx| choose_crate_folder(tx),
                ))
                .child(tiny_button_tx(
                    "crate-add-files",
                    "ADD FILES",
                    false,
                    BLUE,
                    |_, tx| choose_crate_files(tx),
                ))
                .child(tiny_button("crate-clear", "CLEAR", false, RED, |state| {
                    state.clear_crate()
                }))
                .child(tiny_button(
                    "crate-auto-next",
                    "AUTO-NEXT",
                    state.crate_list.auto_next,
                    GREEN,
                    |state| state.toggle_crate_auto_next(),
                )),
        )
        .child(list)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    row()
                        .gap(4.0)
                        .items_center()
                        .child(tiny_button_tx(
                            "crate-prev",
                            "PREV",
                            false,
                            BLUE,
                            |state, tx| state.crate_step(-1, tx),
                        ))
                        .child(tiny_button_tx(
                            "crate-next",
                            "NEXT",
                            false,
                            BLUE,
                            |state, tx| state.crate_step(1, tx),
                        ))
                        .child(tiny_button("crate-load", "LOAD", false, GREEN, |state| {
                            state.load_crate_selected()
                        })),
                )
                .child(label("ENTER load · TAB close", 8.0, 600.0, DIM)),
        )
}
