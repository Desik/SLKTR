//! Unified Library track table: fixed sortable column headers over a natively virtualized
//! Rune row list (`El::virtual_rows`), with status badges, harmonic key dots and flat row
//! actions for loading decks, toggling Prepare and relinking missing tracks.

use super::actions::{choose_crate_folder, import_crate};
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META, label, mono, palette,
    panel_col,
};
use crate::track_meta::{
    HarmonicMatch, LibrarySidebarSelection, LibrarySortColumn, LibraryTrackStatus, SortDirection,
};
use crate::State;
use rune::{Color, Cursor, El, GrowthSpec, ScrollSpec, Tx, col, el, row};
use std::borrow::Cow;

/// Fixed header and row height so the header stays pixel-aligned with every virtual row.
const ROW_H: f32 = 26.0;
const HEADER_H: f32 = 26.0;
/// Shared horizontal inset and column gap for the header and each row.
const TABLE_PX: f32 = 8.0;
const TABLE_GAP: f32 = 8.0;
/// Shared column widths. Title and Artist split the remaining width 3:2.
const STATUS_W: f32 = 68.0;
const TITLE_MIN_W: f32 = 140.0;
const ARTIST_MIN_W: f32 = 110.0;
const BPM_W: f32 = 68.0;
const KEY_W: f32 = 64.0;
const TIME_W: f32 = 56.0;
const LOAD_W: f32 = 94.0;
/// Compact row action button height.
const ACTION_H: f32 = 18.0;

fn fixed_cell(width: f32) -> El {
    row().w(width).min_w(width).shrink_by(0.0).items_center()
}

fn sort_slug(column: LibrarySortColumn) -> &'static str {
    match column {
        LibrarySortColumn::Default => "default",
        LibrarySortColumn::Status => "status",
        LibrarySortColumn::Title => "title",
        LibrarySortColumn::Artist => "artist",
        LibrarySortColumn::Bpm => "bpm",
        LibrarySortColumn::Key => "key",
        LibrarySortColumn::Time => "time",
    }
}

fn sort_header(
    state: &State,
    p: &Palette,
    cell: El,
    caption: &'static str,
    column: LibrarySortColumn,
) -> El {
    let active = state.library_sort_column == column;
    let indicator = active.then_some(match state.library_sort_direction {
        SortDirection::Asc => "▲",
        SortDirection::Desc => "▼",
    });
    let mut header = cell
        .key(format!("library-sort-{}", sort_slug(column)))
        .role("button")
        .label(format!("Sort by {caption}"))
        .focusable(true)
        .h(22.0)
        .min_h(22.0)
        .gap(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { p.well } else { Color::TRANSPARENT })
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.library_sort_by(column))
        .child(
            label(
                caption,
                TYPE_META,
                750.0,
                if active { p.ink } else { p.muted },
            )
            .shrink_by(0.0),
        );
    if let Some(indicator) = indicator {
        header = header.child(label(indicator, 8.5, 700.0, p.amber).shrink_by(0.0));
    }
    header
}

fn table_header(state: &State, p: &Palette) -> El {
    row()
        .key("library-table-header")
        .w_full()
        .h(HEADER_H)
        .min_h(HEADER_H)
        .shrink_by(0.0)
        .px(TABLE_PX)
        .gap(TABLE_GAP)
        .items_center()
        .fill(p.panel_hi)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(sort_header(
            state,
            p,
            fixed_cell(STATUS_W),
            "STATUS",
            LibrarySortColumn::Status,
        ))
        .child(sort_header(
            state,
            p,
            row().grow(3.0).min_w(TITLE_MIN_W),
            "TITLE",
            LibrarySortColumn::Title,
        ))
        .child(sort_header(
            state,
            p,
            row().grow(2.0).min_w(ARTIST_MIN_W),
            "ARTIST",
            LibrarySortColumn::Artist,
        ))
        .child(sort_header(
            state,
            p,
            fixed_cell(BPM_W).justify_end(),
            "BPM",
            LibrarySortColumn::Bpm,
        ))
        .child(sort_header(
            state,
            p,
            fixed_cell(KEY_W),
            "KEY",
            LibrarySortColumn::Key,
        ))
        .child(sort_header(
            state,
            p,
            fixed_cell(TIME_W).justify_end(),
            "TIME",
            LibrarySortColumn::Time,
        ))
        .child(
            fixed_cell(LOAD_W)
                .justify_center()
                .h(22.0)
                .min_h(22.0)
                .child(label("LOAD", TYPE_META, 750.0, p.dim)),
        )
}

fn status_badge(p: &Palette, status: LibraryTrackStatus) -> El {
    let solid = |caption: &'static str, fill: Color| {
        el().px(5.0)
            .py(1.0)
            .radius(HARDWARE_RADIUS)
            .fill(fill)
            .shrink_by(0.0)
            .center()
            .child(label(caption, TYPE_META, 800.0, p.bg))
    };
    match status {
        LibraryTrackStatus::DeckA => solid("DECK A", p.deck_a),
        LibraryTrackStatus::DeckB => solid("DECK B", p.deck_b),
        LibraryTrackStatus::BothDecks => solid("A + B", p.amber),
        LibraryTrackStatus::Missing => solid("MISSING", p.red),
        LibraryTrackStatus::Played => el()
            .px(5.0)
            .py(1.0)
            .radius(HARDWARE_RADIUS)
            .fill(p.green.alpha(0.18))
            .border(1.0, p.green.alpha(0.5))
            .shrink_by(0.0)
            .center()
            .child(label("PLAYED", TYPE_META, 800.0, p.green)),
        LibraryTrackStatus::None => el().size(0.0, 0.0),
    }
}

fn harmonic_dot_color(p: &Palette, harmonic: HarmonicMatch) -> Color {
    match harmonic {
        HarmonicMatch::Exact | HarmonicMatch::Relative => p.green,
        HarmonicMatch::Adjacent => p.amber,
        HarmonicMatch::None => p.dim.alpha(0.4),
    }
}

fn row_action_button(
    p: &Palette,
    key: String,
    caption: &'static str,
    accessible: &'static str,
    accent: Color,
    active: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .h(ACTION_H)
        .min_h(ACTION_H)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(label(
            caption,
            9.0,
            800.0,
            if active { p.bg } else { accent },
        ))
}

fn relink_button(p: &Palette, index: usize) -> El {
    el().key(format!("library-row-{index}-relink"))
        .role("button")
        .label("Relink missing track")
        .focusable(true)
        .w(LOAD_W)
        .min_w(LOAD_W)
        .h(ACTION_H)
        .min_h(ACTION_H)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.red.alpha(0.12))
        .border(1.0, p.red)
        .hover_fill(p.red.alpha(0.22))
        .hover_border(p.red)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            state.library_relink_row(index, tx);
        })
        .child(label("RELINK", 9.0, 800.0, p.red))
}

fn render_row(state: &State, index: usize) -> El {
    let Some(view) = state.library_row_view(index) else {
        return row().w_full().h(ROW_H).min_h(ROW_H).shrink_by(0.0);
    };
    let p = palette(state.settings.theme);
    let accent = p.amber;
    let primary = state.library_selected_row == Some(index);
    let selected = primary || state.library_selected_paths.contains(&view.path);
    let fill = if selected {
        accent.alpha(if primary { 0.16 } else { 0.10 })
    } else if index % 2 == 1 {
        p.panel_hi.alpha(0.55)
    } else {
        Color::TRANSPARENT
    };
    let hover_fill = if selected {
        accent.alpha(0.20)
    } else {
        p.control_hover
    };
    let border = if primary {
        accent
    } else if selected {
        accent.alpha(0.45)
    } else {
        Color::TRANSPARENT
    };
    let data_color = if selected { p.ink } else { p.muted };
    let title_text = view.title;
    let artist_text = view.artist;
    let bpm_text = view.bpm_text;
    let key_text = view.key_text;
    let time_text = view.time_text;
    let missing = view.missing;
    let path = view.path;

    let status_cell = fixed_cell(STATUS_W).child(status_badge(p, view.status));
    let title = label(&title_text, TYPE_BUTTON_SMALL, 600.0, p.ink)
        .truncate()
        .grow(3.0)
        .min_w(0.0);
    let artist = label(&artist_text, TYPE_META, 550.0, p.muted)
        .truncate()
        .grow(2.0)
        .min_w(0.0);
    let bpm = fixed_cell(BPM_W)
        .justify_end()
        .child(mono(bpm_text, TYPE_META, 650.0, data_color).shrink_by(0.0));
    let key_cell = fixed_cell(KEY_W)
        .gap(4.0)
        .child(
            el().size(6.0, 6.0)
                .radius(3.0)
                .fill(harmonic_dot_color(p, view.harmonic))
                .shrink_by(0.0),
        )
        .child(mono(key_text, TYPE_META, 700.0, data_color).shrink_by(0.0));
    let time = fixed_cell(TIME_W)
        .justify_end()
        .child(mono(time_text, TYPE_META, 600.0, data_color).shrink_by(0.0));
    let load = if missing {
        fixed_cell(LOAD_W)
            .justify_center()
            .child(relink_button(p, index))
    } else {
        let load_a_path = path.clone();
        let load_b_path = path.clone();
        fixed_cell(LOAD_W)
            .justify_center()
            .gap(3.0)
            .child(
                row_action_button(
                    p,
                    format!("library-row-{index}-load-a"),
                    "A",
                    "Load track to Deck A",
                    p.deck_a,
                    false,
                    move |state| state.load_library_path(0, load_a_path.clone()),
                )
                .w(24.0)
                .min_w(24.0),
            )
            .child(
                row_action_button(
                    p,
                    format!("library-row-{index}-load-b"),
                    "B",
                    "Load track to Deck B",
                    p.deck_b,
                    false,
                    move |state| state.load_library_path(1, load_b_path.clone()),
                )
                .w(24.0)
                .min_w(24.0),
            )
            .child(
                row_action_button(
                    p,
                    format!("library-row-{index}-prepare"),
                    "+P",
                    "Toggle track in Prepare",
                    p.amber,
                    view.in_prepare,
                    move |state| state.library_toggle_row_prepare(index),
                )
                .w(32.0)
                .min_w(32.0),
            )
    };
    let accessible = if artist_text.trim().is_empty() {
        title_text
    } else {
        format!("{} — {}", title_text, artist_text)
    };
    let double_path = path.clone();

    row()
        .role("button")
        .label(accessible)
        .focusable(true)
        .w_full()
        .h(ROW_H)
        .min_h(ROW_H)
        .shrink_by(0.0)
        .px(TABLE_PX)
        .gap(TABLE_GAP)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(fill)
        .border(1.0, border)
        .hover_fill(hover_fill)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            let mods = tx.mods();
            state.select_library_row(index, mods.shift, mods.ctrl);
        })
        .on_double_press(move |state: &mut State| {
            if !missing {
                state.load_library_path(0, double_path.clone());
            }
        })
        .child(status_cell)
        .child(title)
        .child(artist)
        .child(bpm)
        .child(key_cell)
        .child(time)
        .child(load)
}

fn empty_action_button(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    accessible: &'static str,
    accent: Color,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .h(28.0)
        .min_h(28.0)
        .px(12.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, accent)
        .hover_fill(accent.alpha(0.16))
        .hover_border(accent)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut Tx| on_press(state, tx))
        .child(label(caption, TYPE_BUTTON_SMALL, 750.0, accent))
}

fn first_run_empty_state(p: &Palette) -> El {
    col()
        .key("library-first-run")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .justify_center()
        .gap(8.0)
        .px(16.0)
        .child(label("YOUR LIBRARY IS EMPTY", TYPE_BUTTON, 750.0, p.muted))
        .child(label(
            "Add a folder of tracks or import a crate to get started.",
            TYPE_META,
            550.0,
            p.dim,
        ))
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(empty_action_button(
                    p,
                    "library-empty-add-folder",
                    "+ ADD FOLDER",
                    "Add folder to library",
                    p.deck_a,
                    |_, tx| choose_crate_folder(tx),
                ))
                .child(empty_action_button(
                    p,
                    "library-empty-import-crates",
                    "IMPORT CRATES",
                    "Import crates into library",
                    p.deck_b,
                    |_, tx| import_crate(tx),
                )),
        )
}

pub(crate) fn library_table(state: &State) -> El {
    let p = palette(state.settings.theme);
    let count = state.library_view_cache.rows.len();
    let body = if count == 0 {
        let first_run = state.library_selection == LibrarySidebarSelection::AllTracks
            && state.library_all_tracks_count() == 0;
        if first_run {
            first_run_empty_state(p)
        } else {
            col()
                .key("library-table-empty")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .justify_center()
                .px(16.0)
                .child(label(
                    "No tracks match the current view. Add a folder or clear search filters.",
                    TYPE_BUTTON_SMALL,
                    550.0,
                    p.muted,
                ))
        }
    } else {
        let selected_key = state.library_selected_row_key();
        col()
            .key("library-table-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .min_w(0.0)
            .scroll(ScrollSpec::default())
            .child(
                col()
                    .key("library-table-rows")
                    .w_full()
                    .min_w(0.0)
                    .growth(GrowthSpec::default())
                    .virtual_rows::<State>(
                        count,
                        ROW_H,
                        |state, index| Cow::Owned(state.library_row_key(index)),
                        render_row,
                    )
                    .virtual_rows_version(state.library_view_cache.version)
                    .reveal_selected(true)
                    .virtual_selected_row(selected_key.as_deref()),
            )
    };
    panel_col(p)
        .key("library-table")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(0.0)
        .child(table_header(state, p))
        .child(body)
}
