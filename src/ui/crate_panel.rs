//! DJ crate drawer: track list, selection, loading and crate actions.

use super::actions::{choose_crate_files, choose_crate_folder};
use super::controls::{chip_tx, tiny_button, tiny_button_tx};
use super::theme::{
    HARDWARE_RADIUS, TYPE_BUTTON_SMALL, TYPE_META, TYPE_PANEL_TITLE, label, mono, palette,
    panel_col,
};
use crate::State;
use crate::crate_list::CrateEntry;
use rune::{Cursor, El, ScrollSpec, col, el, row};

pub(crate) fn crate_toggle(state: &State) -> El {
    let p = palette(state.settings.theme);
    chip_tx(
        p,
        "crate-toggle",
        "CRATE",
        state.crate_open,
        p.blue,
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
    let p = palette(state.settings.theme);
    let selected = state.crate_list.selected == index;
    let loaded = state.crate_list.loaded == Some(index);
    let accent = if loaded {
        p.green
    } else if selected {
        p.blue
    } else {
        p.line
    };
    let fill = if selected {
        p.blue.alpha(0.16)
    } else if loaded {
        p.green.alpha(0.10)
    } else {
        p.panel_hi
    };

    el().key(format!("crate-row-{index}"))
        .role("button")
        .label(entry.title.clone())
        .focusable(true)
        .w_full()
        .h(32.0)
        .radius(HARDWARE_RADIUS)
        .padding(6.0)
        .fill(fill)
        .border(1.0, accent)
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
                        .child(mono(format!("{:02}", index + 1), TYPE_META, 700.0, accent))
                        .child(
                            label(
                                &entry.title,
                                TYPE_BUTTON_SMALL,
                                550.0,
                                if loaded { p.ink } else { p.muted },
                            )
                            .truncate()
                            .max_w(250.0),
                        ),
                )
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(mono(duration_text(entry), TYPE_META, 600.0, p.dim))
                        .child(if loaded {
                            label("LOADED", TYPE_META, 750.0, p.green)
                        } else {
                            el().size(0.0, 0.0)
                        }),
                ),
        )
}

pub(crate) fn crate_panel(state: &State) -> El {
    let p = palette(state.settings.theme);
    let entries = &state.crate_list.entries;
    let count = entries.len();

    let list = if entries.is_empty() {
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .items_center()
            .justify_center()
            .child(label(
                "Add a folder or audio files",
                TYPE_BUTTON_SMALL,
                550.0,
                p.dim,
            ))
    } else {
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(3.0)
            .scroll(ScrollSpec::default())
            .children(
                entries
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| crate_row(state, index, entry)),
            )
    };

    panel_col(p)
        .w(420.0)
        .min_w(420.0)
        .min_h(0.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    row()
                        .gap(8.0)
                        .items_center()
                        .child(label("CRATE", TYPE_PANEL_TITLE, 800.0, p.ink))
                        .child(mono(format!("{count} TRACKS"), TYPE_META, 600.0, p.muted))
                        .child(if state.crate_scanning {
                            label("SCANNING…", TYPE_META, 700.0, p.amber)
                        } else {
                            el().size(0.0, 0.0)
                        }),
                )
                .child(tiny_button(
                    p,
                    "crate-close",
                    "CLOSE",
                    false,
                    p.blue,
                    |state| state.close_crate(),
                )),
        )
        .child(
            row()
                .w_full()
                .gap(4.0)
                .items_center()
                .child(tiny_button_tx(
                    p,
                    "crate-add-folder",
                    "ADD FOLDER",
                    false,
                    p.blue,
                    |_, tx| choose_crate_folder(tx),
                ))
                .child(tiny_button_tx(
                    p,
                    "crate-add-files",
                    "ADD FILES",
                    false,
                    p.blue,
                    |_, tx| choose_crate_files(tx),
                ))
                .child(tiny_button(
                    p,
                    "crate-clear",
                    "CLEAR",
                    false,
                    p.red,
                    |state| state.clear_crate(),
                ))
                .child(tiny_button(
                    p,
                    "crate-auto-next",
                    "AUTO-NEXT",
                    state.crate_list.auto_next,
                    p.green,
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
                            p,
                            "crate-prev",
                            "PREV",
                            false,
                            p.blue,
                            |state, tx| state.crate_step(-1, tx),
                        ))
                        .child(tiny_button_tx(
                            p,
                            "crate-next",
                            "NEXT",
                            false,
                            p.blue,
                            |state, tx| state.crate_step(1, tx),
                        ))
                        .child(tiny_button(
                            p,
                            "crate-load",
                            "LOAD",
                            false,
                            p.green,
                            |state| state.load_crate_selected(),
                        )),
                )
                .child(label("ENTER load · TAB close", TYPE_META, 600.0, p.dim)),
        )
}
