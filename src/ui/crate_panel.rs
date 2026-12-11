//! DJ crate drawer: per-deck track lists, selection, loading and crate actions.

use super::actions::{choose_crate_files, choose_crate_folder};
use super::controls::{chip_tx, tiny_button, tiny_button_tx};
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, TYPE_PANEL_TITLE, label, mono, palette,
    panel_col,
};
use crate::State;
use crate::crate_list::CrateEntry;
use crate::preset::LayoutMode;
use rune::{Cursor, El, ScrollSpec, col, el, row};

pub(crate) fn crate_toggle(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let active = state.crate_open && state.active_crate_deck() == deck;
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    chip_tx(
        p,
        format!("crate-toggle-{deck}"),
        "CRATE",
        active,
        accent,
        move |state, tx| {
            state.toggle_crate(deck);
            if state.crate_open && state.active_crate_deck() == deck {
                tx.scroll_into_view(format!(
                    "crate-row-{deck}-{}",
                    state.crate_for(deck).selected
                ));
            }
        },
    )
}

fn crate_tabs(state: &State, p: &Palette, deck: usize) -> El {
    let mut tabs = row().w_full().gap(4.0).items_center().child(tiny_button_tx(
        p,
        "crate-tab-a",
        "DECK A",
        deck == 0,
        p.deck_a,
        |state, tx| {
            state.select_crate_deck(0);
            let selected = state.crate_for(0).selected;
            tx.scroll_into_view(format!("crate-row-0-{selected}"));
        },
    ));
    if state.settings.layout != LayoutMode::SingleDeck {
        tabs = tabs.child(tiny_button_tx(
            p,
            "crate-tab-b",
            "DECK B",
            deck == 1,
            p.deck_b,
            |state, tx| {
                state.select_crate_deck(1);
                let selected = state.crate_for(1).selected;
                tx.scroll_into_view(format!("crate-row-1-{selected}"));
            },
        ));
    }
    tabs
}

fn duration_text(entry: &CrateEntry) -> String {
    match entry.duration {
        Some(seconds) if seconds.is_finite() && seconds >= 0.0 => {
            format!("{:.0}:{:02.0}", (seconds / 60.0).floor(), seconds % 60.0)
        }
        _ => entry.format.clone(),
    }
}

fn crate_row(state: &State, deck: usize, index: usize, entry: &CrateEntry) -> El {
    let p = palette(state.settings.theme);
    let crate_list = state.crate_for(deck);
    let selected = crate_list.selected == index;
    let loaded = crate_list.loaded == Some(index);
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

    el().key(format!("crate-row-{deck}-{index}"))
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
        .on_press(move |state: &mut State| {
            state.select_crate_deck(deck);
            state.select_crate(index);
        })
        .on_double_press(move |state: &mut State| {
            state.select_crate_deck(deck);
            state.load_crate_index(index);
        })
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
    let deck = state.active_crate_deck();
    let crate_list = state.active_crate();
    let entries = &crate_list.entries;
    let count = entries.len();
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let title = if deck == 0 { "CRATE A" } else { "CRATE B" };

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
                    .map(|(index, entry)| crate_row(state, deck, index, entry)),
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
                        .child(el().w(3.0).h(16.0).fill(accent))
                        .child(label(title, TYPE_PANEL_TITLE, 800.0, p.ink))
                        .child(mono(format!("{count} TRACKS"), TYPE_META, 600.0, p.muted))
                        .child(if state.crate_scanning_deck(deck) {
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
        .child(crate_tabs(state, p, deck))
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
                    crate_list.auto_next,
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
