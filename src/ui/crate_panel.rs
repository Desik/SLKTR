//! DJ crate drawer: per-deck track lists, selection, loading and crate actions.

use super::actions::{choose_crate_files, choose_crate_folder, import_crate};
use super::controls::{tiny_button, tiny_button_tx};
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, TYPE_PANEL_TITLE, label, mono, palette,
    panel_col,
};
use crate::State;
use crate::crate_list::{CrateEntry, CrateList, CrateRow, CrateRowKind};
use crate::drop_files::{DropTarget, accepts_folder_or_audio};
use crate::preset::LayoutMode;
use crate::track_meta::{BpmMultiplier, KeyNotation};
use rune::{Cursor, El, Icon, ScrollSpec, col, el, icon, row};

// The crate tree uses the same 12 pt / 1.6 pt selectors as the preset steppers, so folder
// disclosure reads as one more piece of rack hardware instead of an ASCII glyph.
static CRATE_CHEVRON_DOWN: Icon = Icon {
    name: "slktr-crate-chevron-down",
    view: 12.0,
    body: r#"<path d="M3 4.5L6 7.5L9 4.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static CRATE_CHEVRON_RIGHT: Icon = Icon {
    name: "slktr-crate-chevron-right",
    view: 12.0,
    body: r#"<path d="M4.5 3L7.5 6L4.5 9" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static CRATE_FOLDER: Icon = Icon {
    name: "slktr-crate-folder",
    view: 12.0,
    body: r#"<path d="M2.5 3.5H5L6.2 5H9.5V9H2.5Z" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"/>"#,
};

/// One tree row. 30 pt keeps a folder and its children readable without stealing the list
/// height the drawer needs at 860 pt.
const CRATE_ROW_H: f32 = 30.0;
/// Per-level indent, clamped so a deeply nested path never pushes the title out of the 420 pt
/// drawer. Six levels still leave roughly half the row for the label at max depth.
const CRATE_INDENT: f32 = 12.0;
const CRATE_INDENT_MAX_DEPTH: usize = 6;

fn row_indent(depth: usize) -> f32 {
    depth.min(CRATE_INDENT_MAX_DEPTH) as f32 * CRATE_INDENT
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
            let selected = state.crate_for(0).selected_row;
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
                let selected = state.crate_for(1).selected_row;
                tx.scroll_into_view(format!("crate-row-1-{selected}"));
            },
        ));
    }
    tabs
}

fn format_duration(seconds: Option<f64>) -> Option<String> {
    seconds
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .map(|seconds| format!("{:.0}:{:02.0}", (seconds / 60.0).floor(), seconds % 60.0))
}

fn duration_text(entry: &CrateEntry) -> String {
    format_duration(entry.duration).unwrap_or_else(|| entry.format.clone())
}

/// Compact `BPM · KEY` readout for a track row. Pure: the analysis cache lookup is in-memory.
fn analysis_label(state: &State, crate_list: &CrateList, row: &CrateRow) -> Option<String> {
    let analysis = state.analysis_for_row(crate_list, row)?;
    let bpm = analysis.bpm_text();
    let key = analysis.key_text(state.settings.key_notation);
    match (bpm.as_str(), key.as_str()) {
        ("—", "—") => None,
        ("—", key) => Some(key.to_owned()),
        (bpm, "—") => Some(bpm.to_owned()),
        (bpm, key) => Some(format!("{bpm} · {key}")),
    }
}

fn folder_row(state: &State, deck: usize, row_index: usize, node: &CrateRow) -> El {
    let p = palette(state.settings.theme);
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let selected = state.active_crate().selected_row == row_index;
    let fill = if selected {
        accent.alpha(0.14)
    } else {
        p.panel_hi
    };
    let chevron = if node.expanded {
        &CRATE_CHEVRON_DOWN
    } else {
        &CRATE_CHEVRON_RIGHT
    };

    row()
        .key(format!("crate-row-{deck}-{row_index}"))
        .role("button")
        .label(format!(
            "Folder {} ({} tracks)",
            node.label, node.track_count
        ))
        .focusable(true)
        .w_full()
        .h(CRATE_ROW_H)
        .min_h(CRATE_ROW_H)
        .px(6.0)
        .gap(5.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(fill)
        .border(1.0, if selected { accent } else { p.line })
        .hover_fill(if selected {
            accent.alpha(0.20)
        } else {
            p.control_hover
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            state.select_crate_row(row_index);
            state.activate_crate_row(deck, row_index);
        })
        .child(el().w(row_indent(node.depth)).shrink_by(0.0))
        .child(
            icon(chevron, 10.0)
                .color(if selected { accent } else { p.muted })
                .shrink_by(0.0),
        )
        .child(icon(&CRATE_FOLDER, 11.0).color(p.amber).shrink_by(0.0))
        .child(
            label(
                &node.label,
                TYPE_BUTTON_SMALL,
                600.0,
                if selected { p.ink } else { p.muted },
            )
            .truncate()
            .grow(1.0)
            .min_w(0.0),
        )
        .child(
            mono(
                format!("{} TRK", node.track_count),
                TYPE_META,
                600.0,
                if selected { accent } else { p.dim },
            )
            .shrink_by(0.0),
        )
}

fn track_row_visual(
    state: &State,
    deck: usize,
    row_index: usize,
    node: &CrateRow,
    title: &str,
    number: &str,
    duration: Option<String>,
    analysis: Option<String>,
    loaded: bool,
    missing: bool,
) -> El {
    let p = palette(state.settings.theme);
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let crate_list = state.active_crate();
    let selected = crate_list.selected_row == row_index;
    let marker = if missing {
        p.red
    } else if loaded {
        p.green
    } else if selected {
        accent
    } else {
        p.dim
    };
    let fill = if selected {
        accent.alpha(0.14)
    } else if loaded {
        p.green.alpha(0.10)
    } else {
        p.panel_hi
    };
    let number = mono(number.to_owned(), TYPE_META, 700.0, marker).shrink_by(0.0);
    let analysis = analysis.map_or_else(
        || el().size(0.0, 0.0),
        |text| {
            mono(
                text,
                TYPE_META,
                600.0,
                if selected { p.ink } else { p.muted },
            )
            .shrink_by(0.0)
        },
    );
    let duration = duration.map_or_else(
        || el().size(0.0, 0.0),
        |text| {
            mono(
                text,
                TYPE_META,
                600.0,
                if selected { p.muted } else { p.dim },
            )
            .shrink_by(0.0)
        },
    );

    row()
        .key(format!("crate-row-{deck}-{row_index}"))
        .role("button")
        .label(title)
        .focusable(true)
        .w_full()
        .h(CRATE_ROW_H)
        .min_h(CRATE_ROW_H)
        .px(6.0)
        .gap(6.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(fill)
        .border(
            1.0,
            if selected {
                accent
            } else if missing {
                p.red
            } else if loaded {
                p.green
            } else {
                p.line
            },
        )
        .hover_fill(if selected {
            accent.alpha(0.20)
        } else if loaded {
            p.green.alpha(0.14)
        } else {
            p.control_hover
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.select_crate_row(row_index))
        .on_double_press(move |state: &mut State| {
            state.activate_crate_row(deck, row_index);
        })
        .child(el().w(row_indent(node.depth)).shrink_by(0.0))
        .child(el().w(2.0).h(12.0).fill(marker).shrink_by(0.0))
        .child(number)
        .child(
            label(
                title,
                TYPE_BUTTON_SMALL,
                550.0,
                if selected || loaded { p.ink } else { p.muted },
            )
            .truncate()
            .grow(1.0)
            .min_w(0.0),
        )
        .child(analysis)
        .child(duration)
        .child(if missing {
            el().px(4.0)
                .py(1.0)
                .radius(HARDWARE_RADIUS)
                .fill(p.red.alpha(0.12))
                .border(1.0, p.red.alpha(0.75))
                .shrink_by(0.0)
                .child(label("MISSING", TYPE_META, 750.0, p.red))
        } else if loaded {
            el().px(4.0)
                .py(1.0)
                .radius(HARDWARE_RADIUS)
                .fill(p.green.alpha(0.12))
                .border(1.0, p.green.alpha(0.75))
                .shrink_by(0.0)
                .child(label("LOADED", TYPE_META, 750.0, p.green))
        } else {
            el().size(0.0, 0.0)
        })
}

fn track_row(
    state: &State,
    deck: usize,
    row_index: usize,
    node: &CrateRow,
    entry_index: usize,
) -> El {
    let crate_list = state.active_crate();
    let entry = crate_list.entries.get(entry_index);
    let loaded = crate_list.loaded == Some(entry_index);
    let title = entry.map_or(node.label.as_str(), |entry| entry.title.as_str());
    let number = format!("{:02}", entry_index + 1);
    let duration = entry.map(duration_text);
    let analysis = analysis_label(state, crate_list, node);
    track_row_visual(
        state, deck, row_index, node, title, &number, duration, analysis, loaded, false,
    )
}

fn virtual_track_row(state: &State, deck: usize, row_index: usize, node: &CrateRow) -> El {
    let crate_list = state.active_crate();
    let id = node.virtual_track_id();
    let track = id.and_then(|id| crate_list.virtual_track(id));
    let loaded = id.is_some_and(|id| crate_list.loaded_virtual.as_ref() == Some(id));
    let title = track.map_or(node.label.as_str(), |track| {
        if track.title.is_empty() {
            node.label.as_str()
        } else {
            track.title.as_str()
        }
    });
    let number = id.map_or_else(|| "—".to_owned(), |id| format!("{:02}", id.track + 1));
    let duration = track.and_then(|track| format_duration(track.duration));
    let analysis = analysis_label(state, crate_list, node);
    track_row_visual(
        state,
        deck,
        row_index,
        node,
        title,
        &number,
        duration,
        analysis,
        loaded,
        node.missing,
    )
}

fn crate_tree(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let rows = state.active_crate().visible_rows();
    if rows.is_empty() {
        return col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .items_center()
            .justify_center()
            .child(label(
                "Add a folder, audio files or import a crate",
                TYPE_BUTTON_SMALL,
                550.0,
                p.dim,
            ));
    }
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(3.0)
        .scroll(ScrollSpec::default())
        .children(
            rows.iter()
                .enumerate()
                .map(|(row_index, row)| match &row.kind {
                    CrateRowKind::Track { index } => track_row(state, deck, row_index, row, *index),
                    CrateRowKind::VirtualTrack { .. } => {
                        virtual_track_row(state, deck, row_index, row)
                    }
                    _ => folder_row(state, deck, row_index, row),
                }),
        )
}

pub(crate) fn crate_panel(state: &State) -> El {
    let p = palette(state.settings.theme);
    let deck = state.active_crate_deck();
    let crate_list = state.active_crate();
    let track_count = crate_list.entries.len();
    let folder_count = crate_list.folders.len();
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let title = if deck == 0 { "CRATE A" } else { "CRATE B" };
    let imported_count = crate_list.virtual_crates.len();
    let mut count_line = if folder_count > 0 {
        format!(
            "{track_count} TRACK{} · {folder_count} FOLDER{}",
            if track_count == 1 { "" } else { "S" },
            if folder_count == 1 { "" } else { "S" },
        )
    } else {
        format!(
            "{track_count} TRACK{}",
            if track_count == 1 { "" } else { "S" }
        )
    };
    if imported_count > 0 {
        count_line.push_str(&format!(
            " · {imported_count} IMPORT{}",
            if imported_count == 1 { "" } else { "S" }
        ));
    }
    let analysis_status = state.analysis_status_text();
    let drop_hover = state.drag_hover_target(DropTarget::Crate(deck));

    panel_col(p)
        .w(420.0)
        .min_w(420.0)
        .min_h(0.0)
        .gap(6.0)
        .fill(if drop_hover { p.control_hover } else { p.panel })
        .border(
            if drop_hover { 2.0 } else { 1.0 },
            if drop_hover { accent } else { p.line },
        )
        .accepts_drag(|_: &State, paths: &[std::path::PathBuf]| {
            paths.iter().any(|path| accepts_folder_or_audio(path))
        })
        .on_drop_files(
            move |state: &mut State, paths: &[std::path::PathBuf], _: &mut rune::Tx| {
                state.handle_file_drop(DropTarget::Crate(deck), paths);
            },
        )
        .on_drop_rejected(
            move |state: &mut State, paths: &[std::path::PathBuf], _: &mut rune::Tx| {
                state.handle_rejected_drop(DropTarget::Crate(deck), paths);
            },
        )
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut rune::Tx| {
            state.set_drag_hover(DropTarget::Crate(deck), over);
        })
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
                        .child(
                            mono(count_line, TYPE_META, 600.0, p.muted)
                                .truncate()
                                .max_w(170.0),
                        )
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
                    accent,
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
                    accent,
                    |_, tx| choose_crate_folder(tx),
                ))
                .child(tiny_button_tx(
                    p,
                    "crate-add-files",
                    "ADD FILES",
                    false,
                    accent,
                    |_, tx| choose_crate_files(tx),
                ))
                .child(tiny_button_tx(
                    p,
                    "crate-import",
                    "IMPORT",
                    state.crate_import_busy(),
                    accent,
                    |_, tx| import_crate(tx),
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
        .child(
            row()
                .w_full()
                .gap(5.0)
                .items_center()
                .child(tiny_button(
                    p,
                    "crate-key-notation",
                    "KEY",
                    state.settings.key_notation != KeyNotation::Standard,
                    accent,
                    |state| state.cycle_key_notation(),
                ))
                .child(
                    mono(
                        state.settings.key_notation.short_label().to_owned(),
                        TYPE_META,
                        700.0,
                        p.muted,
                    )
                    .shrink_by(0.0),
                )
                .child(tiny_button(
                    p,
                    "crate-bpm-multiplier",
                    "BPM",
                    state.selected_bpm_multiplier(deck) != BpmMultiplier::Normal,
                    p.amber,
                    move |state| state.cycle_selected_bpm_multiplier(deck),
                ))
                .child(
                    mono(
                        state.selected_bpm_multiplier(deck).label().to_owned(),
                        TYPE_META,
                        700.0,
                        p.muted,
                    )
                    .shrink_by(0.0),
                )
                .child(el().grow(1.0))
                .child(if analysis_status.is_empty() {
                    el().size(0.0, 0.0)
                } else {
                    mono(analysis_status, TYPE_META, 700.0, p.amber).shrink_by(0.0)
                }),
        )
        .child(crate_tree(state, deck))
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
                            accent,
                            |state, tx| state.crate_step(-1, tx),
                        ))
                        .child(tiny_button_tx(
                            p,
                            "crate-next",
                            "NEXT",
                            false,
                            accent,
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
