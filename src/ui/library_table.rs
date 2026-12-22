//! Unified Library track table: fixed sortable column headers over a natively virtualized
//! Rune row list (`El::virtual_rows`), with status badges, harmonic key dots, flat row
//! actions for loading decks, toggling Prepare and relinking missing tracks. Also renders the
//! right-click context menu overlay shared by the sidebar and track table.

use super::actions::{choose_crate_folder, import_crate};
use super::library_sidebar::CRATE_EDIT_INPUT_KEY;
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META, label, mono, palette,
    panel_col,
};
use crate::drop_files::TrackDragPayload;
use crate::track_meta::{
    HarmonicMatch, LibrarySidebarSelection, LibrarySortColumn, LibraryTrackStatus, SortDirection,
};
use crate::{AnalysisScope, LibraryAction, LibraryMenu, State};
use rune::{Color, Cursor, El, GrowthSpec, ScrollSpec, Tx, col, el, row};
use rune_kit::{ScrollBar, ScrollBarStyle};
use std::borrow::Cow;

/// Fixed header and row height so the header stays pixel-aligned with every virtual row.
const ROW_H: f32 = 26.0;
const HEADER_H: f32 = 26.0;
/// Shared horizontal inset and column gap for the header and each row.
const TABLE_PX: f32 = 8.0;
const TABLE_GAP: f32 = 8.0;
/// Shared column widths. Title and Artist split the remaining width 3:2.
const STATUS_W: f32 = 68.0;
const BPM_W: f32 = 68.0;
const KEY_W: f32 = 64.0;
const TIME_W: f32 = 56.0;
const LOAD_W: f32 = 94.0;
/// Compact row action button height.
const ACTION_H: f32 = 18.0;

/// Context menu geometry (shared with the hit-testing anchor clamp in `library_menu`).
const MENU_W: f32 = 196.0;
const MENU_ROW_H: f32 = 26.0;
const MENU_HEADER_H: f32 = 20.0;
const MENU_PAD: f32 = 4.0;
const MENU_GAP: f32 = 1.0;
const MENU_MARGIN: f32 = 6.0;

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
        SortDirection::Asc => &super::icons::MENU_UP,
        SortDirection::Desc => &super::icons::MENU_DOWN,
    });
    let mut header = cell
        .items_center()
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
        header = header.child(
            rune::icon(indicator, super::theme::ICON_SM)
                .color(p.amber)
                .shrink_by(0.0),
        );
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
            row().grow(3.0).min_w(0.),
            "TITLE",
            LibrarySortColumn::Title,
        ))
        .child(sort_header(
            state,
            p,
            row().grow(2.0).min_w(0.),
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
    let drag_title = title_text.clone();
    let artist_text = view.artist;
    let bpm_text = view.bpm_text;
    let key_text = view.key_text;
    let time_text = view.time_text;
    let missing = view.missing;
    let path = view.path;

    let single = state.settings.layout == crate::LayoutMode::SingleDeck;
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
                    if single { "LOAD A" } else { "A" },
                    "Load track to Deck A",
                    p.deck_a,
                    false,
                    move |state| {
                        let target = if state.settings.layout == crate::LayoutMode::SingleDeck {
                            state.visible_single_deck
                        } else {
                            0
                        };
                        state.load_library_path(target, load_a_path.clone());
                    },
                )
                .w(if single { 51. } else { 24. })
                .min_w(24.),
            )
            .children((!single).then(|| {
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
                .min_w(24.0)
            }))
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
    let press_path = path.clone();
    let double_path = path.clone();

    let built = row()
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
        .on_secondary_press(
            move |state: &mut State, press: rune::PointerPress, _tx: &mut Tx| {
                if !state.library_selected_paths.contains(&press_path) {
                    state.select_library_row(index, false, false);
                }
                state.library_menu =
                    Some((LibraryMenu::Track(press_path.clone()), press.x, press.y));
            },
        )
        .on_double_press(move |state: &mut State| {
            if !missing {
                let target = if state.settings.layout == crate::LayoutMode::SingleDeck {
                    state.visible_single_deck
                } else {
                    0
                };
                state.load_library_path(target, double_path.clone());
            }
        })
        .child(status_cell)
        .child(title)
        .child(artist)
        .child(bpm)
        .child(key_cell)
        .child(time)
        .child(load);
    if missing {
        built
    } else {
        built
            .drag_payload(TrackDragPayload::LibraryTrack {
                path,
                title: drag_title.clone(),
            })
            .drag_preview_label(drag_title)
            .on_payload_drag_end(
                |state: &mut State, _: rune::PayloadDragOutcome, _: &mut Tx| {
                    state.set_track_drag_hover(None)
                },
            )
    }
}

fn menu_header(p: &Palette, caption: &str) -> El {
    row()
        .w_full()
        .h(MENU_HEADER_H)
        .min_h(MENU_HEADER_H)
        .px(6.0)
        .items_center()
        .child(label(caption, 8.5, 800.0, p.dim))
}

fn menu_item<F>(p: &Palette, key: String, caption: &str, danger: bool, on_press: F) -> El
where
    F: Fn(&mut State, &mut Tx) + 'static,
{
    let color = if danger { p.red } else { p.ink };
    row()
        .key(key)
        .role("button")
        .label(caption.to_owned())
        .focusable(true)
        .w_full()
        .h(MENU_ROW_H)
        .min_h(MENU_ROW_H)
        .px(8.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(if danger {
            p.red.alpha(0.12)
        } else {
            p.control_hover
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut Tx| on_press(state, tx))
        .child(
            label(caption, TYPE_BUTTON_SMALL, 650.0, color)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
}

fn menu_hint(p: &Palette, caption: &str) -> El {
    row()
        .w_full()
        .h(MENU_ROW_H)
        .min_h(MENU_ROW_H)
        .px(8.0)
        .items_center()
        .child(label(caption, TYPE_META, 550.0, p.dim))
}

fn crate_menu(p: &Palette, name: &str, rows: &mut Vec<El>) {
    let rename = name.to_owned();
    rows.push(menu_item(
        p,
        "library-menu-rename-crate".to_owned(),
        "Rename",
        false,
        move |state, tx| {
            state.begin_crate_edit(Some(rename.clone()), Vec::new());
            tx.focus(CRATE_EDIT_INPUT_KEY, true);
        },
    ));
    let analyze = name.to_owned();
    rows.push(menu_item(
        p,
        "library-menu-analyze-crate".to_owned(),
        "Analyze Crate",
        false,
        move |state, _| {
            state.library_action(LibraryAction::AnalyzeSelection(AnalysisScope::Source(
                LibrarySidebarSelection::CustomCrate(analyze.clone()),
            )));
        },
    ));
    let delete = name.to_owned();
    rows.push(menu_item(
        p,
        "library-menu-delete-crate".to_owned(),
        "Delete Crate",
        true,
        move |state, _| {
            state.library_action(LibraryAction::DeleteCrate(delete.clone()));
        },
    ));
}

fn folder_menu(p: &Palette, path: &std::path::Path, rows: &mut Vec<El>) {
    let rescan = path.to_path_buf();
    rows.push(menu_item(
        p,
        "library-menu-rescan-folder".to_owned(),
        "Rescan Folder",
        false,
        move |state, _| {
            state.library_action(LibraryAction::RescanFolder(rescan.clone()));
        },
    ));
    let analyze = path.to_path_buf();
    rows.push(menu_item(
        p,
        "library-menu-analyze-folder".to_owned(),
        "Analyze Folder",
        false,
        move |state, _| {
            state.library_action(LibraryAction::AnalyzeSelection(AnalysisScope::Source(
                LibrarySidebarSelection::Folder(analyze.clone()),
            )));
        },
    ));
    let remove = path.to_path_buf();
    rows.push(menu_item(
        p,
        "library-menu-remove-folder".to_owned(),
        "Remove Folder",
        true,
        move |state, _| {
            state.library_action(LibraryAction::RemoveFolder(remove.clone()));
        },
    ));
}

fn track_menu(
    state: &State,
    p: &Palette,
    path: &std::path::Path,
    anchor: [f32; 2],
    rows: &mut Vec<El>,
) {
    let load_a = path.to_path_buf();
    rows.push(menu_item(
        p,
        "library-menu-load-deck-a".to_owned(),
        "Load to Deck A",
        false,
        move |state, _| state.load_library_path(0, load_a.clone()),
    ));
    if state.settings.layout == crate::LayoutMode::DualDeck {
        let load_b = path.to_path_buf();
        rows.push(menu_item(
            p,
            "library-menu-load-deck-b".to_owned(),
            "Load to Deck B",
            false,
            move |state, _| state.load_library_path(1, load_b.clone()),
        ));
    }
    let prepare = path.to_path_buf();
    rows.push(menu_item(
        p,
        "library-menu-add-prepare".to_owned(),
        "Add to Prepare",
        false,
        move |state, _| {
            let paths = state.menu_paths(&prepare);
            state.library_action(LibraryAction::AddToPrepare(paths));
        },
    ));
    let submenu = path.to_path_buf();
    rows.push(
        menu_item(
            p,
            "library-menu-add-to-crate".to_owned(),
            "Add to Crate",
            false,
            move |state, _| {
                state.library_menu = Some((
                    LibraryMenu::AddToCrate(submenu.clone()),
                    anchor[0],
                    anchor[1],
                ));
            },
        )
        .child(
            rune::icon(&super::icons::CHEVRON_RIGHT, super::theme::ICON_SM)
                .color(p.muted)
                .shrink_by(0.0),
        ),
    );
    let analyze = path.to_path_buf();
    rows.push(menu_item(
        p,
        "library-menu-analyze-track".to_owned(),
        "Analyze Track",
        false,
        move |state, _| {
            let paths = state.menu_paths(&analyze);
            state.library_action(LibraryAction::AnalyzeSelection(AnalysisScope::Paths(paths)));
        },
    ));
    if let LibrarySidebarSelection::CustomCrate(crate_name) = &state.library_selection {
        let crate_name = crate_name.clone();
        let remove_path = path.to_path_buf();
        rows.push(menu_item(
            p,
            "library-menu-remove-from-crate".to_owned(),
            "Remove from Crate",
            true,
            move |state, _| {
                let paths = state.menu_paths(&remove_path);
                state.library_action(LibraryAction::RemoveTracksFromCrate(
                    crate_name.clone(),
                    paths,
                ));
            },
        ));
    }
}

fn add_to_crate_menu(state: &State, p: &Palette, path: &std::path::Path, rows: &mut Vec<El>) -> El {
    let crates = state.library_custom_crates();
    for (index, item) in crates.iter().enumerate() {
        let crate_name = item.label.clone();
        let target = path.to_path_buf();
        rows.push(menu_item(
            p,
            format!("library-menu-add-to-crate-{index}"),
            &item.label,
            false,
            move |state, _| {
                let paths = state.menu_paths(&target);
                state.library_action(LibraryAction::AddTracksToCrate(crate_name.clone(), paths));
            },
        ));
    }
    if crates.is_empty() {
        rows.push(menu_hint(p, "No crates yet"));
    }
    let target = path.to_path_buf();
    rows.push(menu_item(
        p,
        "library-menu-new-crate".to_owned(),
        "New Crate",
        false,
        move |state, tx| {
            let paths = state.menu_paths(&target);
            state.begin_crate_edit(None, paths);
            tx.focus(CRATE_EDIT_INPUT_KEY, true);
        },
    ));
    menu_header(p, "ADD TO CRATE")
}

/// Full-window context menu overlay for the Unified Library. The root UI mounts this whenever
/// `state.library_menu` is set; the transparent scrim closes the menu on an outside click.
pub(crate) fn library_menu(state: &State) -> El {
    let Some((menu, anchor_x, anchor_y)) = state.library_menu.as_ref() else {
        return el();
    };
    let p = palette(state.settings.theme);
    let anchor_x = if anchor_x.is_finite() {
        *anchor_x
    } else {
        MENU_MARGIN
    };
    let anchor_y = if anchor_y.is_finite() {
        *anchor_y
    } else {
        MENU_MARGIN
    };
    let mut rows = Vec::new();
    let mut header = None;
    match menu {
        LibraryMenu::Crate(name) => crate_menu(p, name, &mut rows),
        LibraryMenu::Folder(path) => folder_menu(p, path, &mut rows),
        LibraryMenu::Track(path) => track_menu(state, p, path, [anchor_x, anchor_y], &mut rows),
        LibraryMenu::AddToCrate(path) => {
            header = Some(add_to_crate_menu(state, p, path, &mut rows));
        }
    }

    let header_h = if header.is_some() { MENU_HEADER_H } else { 0.0 };
    let rows_h = rows.len() as f32 * MENU_ROW_H;
    let gaps_h = rows.len().saturating_sub(1) as f32 * MENU_GAP;
    let height = MENU_PAD * 2.0 + header_h + rows_h + gaps_h;
    let [window_w, window_h] = state.window_size();
    let x = anchor_x.clamp(
        MENU_MARGIN,
        (window_w - MENU_W - MENU_MARGIN).max(MENU_MARGIN),
    );
    let y = anchor_y.clamp(
        MENU_MARGIN,
        (window_h - height - MENU_MARGIN).max(MENU_MARGIN),
    );

    let mut card = col()
        .key("library-context-menu")
        .w(MENU_W)
        .min_w(MENU_W)
        .padding(MENU_PAD)
        .gap(MENU_GAP)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS);
    if let Some(header) = header {
        card = card.child(header);
    }
    if height > window_h - 2.0 * MENU_MARGIN {
        card = card
            .h((window_h - 2.0 * MENU_MARGIN).max(MENU_ROW_H))
            .scroll(ScrollSpec::default());
    }
    let card = card.children(rows);

    let scrim = el()
        .key("library-menu-scrim")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::TRANSPARENT)
        .on_background_press(|state: &mut State| state.library_menu = None)
        .on_secondary_press(
            |state: &mut State, _press: rune::PointerPress, _tx: &mut Tx| {
                state.library_menu = None;
            },
        );

    el().key("library-menu-overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(scrim)
        .child(card.absolute(x, y))
}

fn empty_action_button(
    p: &Palette,
    key: &'static str,
    glyph: &'static rune::Icon,
    caption: &'static str,
    accessible: &'static str,
    accent: Color,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .h(28.0)
        .min_h(28.0)
        .px(12.0)
        .gap(5.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, accent)
        .hover_fill(accent.alpha(0.16))
        .hover_border(accent)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut Tx| on_press(state, tx))
        .child(
            rune::icon(glyph, super::theme::ICON_MD)
                .color(accent)
                .shrink_by(0.0),
        )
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
                    &super::icons::FOLDER_PLUS,
                    "ADD FOLDER",
                    "Add folder to library",
                    p.deck_a,
                    |_, tx| choose_crate_folder(tx),
                ))
                .child(empty_action_button(
                    p,
                    "library-empty-import-crates",
                    &super::icons::IMPORT,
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
            .scroll_bar_styled(
                ScrollBarStyle::native(p.dim, p.muted)
                    .inside()
                    .always_visible()
                    .min_thumb(24.0)
                    .track(p.well),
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
