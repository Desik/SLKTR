//! Unified Library track table: fixed sortable column headers over a natively virtualized
//! Rune row list (`El::virtual_rows`), with status badges, harmonic key dots, flat row
//! actions for loading decks, toggling Queue and relinking missing tracks. Also renders the
//! right-click context menu overlay shared by the sidebar and track table.

use super::actions::{choose_crate_folder, import_crate};
use super::library_sidebar::CRATE_EDIT_INPUT_KEY;
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META, label, mono, palette,
    panel_col,
};
use super::tooltip::TooltipExt;
use crate::drop_files::{DropTarget, TrackDragPayload, accepts_folder_or_audio};
use crate::track_meta::{
    BpmMultiplier, HarmonicMatch, LibrarySidebarSelection, LibrarySortColumn, LibraryTrackStatus,
    SortDirection,
};
use crate::{AnalysisScope, LibraryAction, LibraryMenu, State};
use rune::{Color, Cursor, El, GrowthSpec, ScrollSpec, Tx, col, el, row};
use slktr_core::tooltips::TooltipId;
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
/// Responsive breakpoints, measured on the row content width. Below `COMPACT_TABLE_W` the table
/// hides TIME and compacts its fixed columns; below `NARROW_TABLE_W` it also hides KEY so Title
/// and Artist keep usable widths on `1280x720` and `1360x720` single-deck windows.
const COMPACT_TABLE_W: f32 = 700.0;
const NARROW_TABLE_W: f32 = 600.0;
const COMPACT_STATUS_W: f32 = 56.0;
const COMPACT_BPM_W: f32 = 56.0;
const COMPACT_KEY_W: f32 = 56.0;
const COMPACT_LOAD_W: f32 = 80.0;
const COMPACT_DUAL_LOAD_W: f32 = 88.0;
const COMPACT_GAP: f32 = 5.0;
const COMPACT_SINGLE_LOAD_BTN_W: f32 = 44.0;
const TITLE_MIN_W: f32 = 170.0;
const ARTIST_MIN_W: f32 = 110.0;
/// `panel_col` border + padding on both sides plus the row's shared horizontal inset.
const TABLE_CHROME_W: f32 = 2.0 * (1.0 + 14.0 + TABLE_PX);
/// Compact row action button height.
const ACTION_H: f32 = 18.0;
/// Trimmed vertical panel inset so the Library keeps visible, cleanly scrollable rows while the
/// deck bay above grows; horizontal padding keeps the shared `TABLE_CHROME_W` width math.
const TABLE_PY: f32 = 8.0;

/// Context menu geometry (shared with the hit-testing anchor clamp in `library_menu`).
const MENU_W: f32 = 196.0;
const MENU_ROW_H: f32 = 26.0;
const MENU_HEADER_H: f32 = 20.0;
const MENU_PAD: f32 = 4.0;
const MENU_GAP: f32 = 1.0;
const MENU_MARGIN: f32 = 6.0;

const SCROLL_KEY: &str = "library-table-scroll";

/// Where the track list is scrolled to and the live thumb that follows it, so scrolling never
/// rebuilds the view.
pub(crate) use slktr_ui::scrollbar::ScrollBarState as TableScroll;
#[cfg(test)]
use slktr_ui::scrollbar::{SCROLL_THUMB_MIN_H, scroll_grab, scroll_offset_at, scroll_thumb};

/// Puts the flat hardware scroll bar over the right edge of the track list.
fn with_scroll_bar(p: &Palette, scroll: &TableScroll, viewport: El) -> El {
    slktr_ui::scrollbar::with_scroll_bar::<State>(
        p,
        scroll,
        SCROLL_KEY,
        "Scroll track list",
        viewport,
    )
}

fn fixed_cell(width: f32) -> El {
    row().w(width).min_w(width).shrink_by(0.0).items_center()
}

/// Responsive column geometry shared by the fixed header and every virtual row so both stay
/// pixel-aligned at every width breakpoint.
#[derive(Clone, Copy)]
struct TableColumns {
    status_w: f32,
    bpm_w: f32,
    key_w: Option<f32>,
    time_w: Option<f32>,
    load_w: f32,
    gap: f32,
    title_min_w: f32,
    artist_min_w: f32,
    single: bool,
    compact: bool,
}

impl TableColumns {
    fn for_state(state: &State) -> Self {
        let available = table_content_width(state);
        let single = state.settings.layout == crate::LayoutMode::SingleDeck;
        if available < COMPACT_TABLE_W {
            let show_key = available >= NARROW_TABLE_W;
            Self {
                status_w: COMPACT_STATUS_W,
                bpm_w: COMPACT_BPM_W,
                key_w: show_key.then_some(COMPACT_KEY_W),
                time_w: None,
                load_w: if single {
                    COMPACT_LOAD_W
                } else {
                    COMPACT_DUAL_LOAD_W
                },
                gap: COMPACT_GAP,
                title_min_w: TITLE_MIN_W,
                artist_min_w: ARTIST_MIN_W,
                single,
                compact: true,
            }
        } else {
            Self {
                status_w: STATUS_W,
                bpm_w: BPM_W,
                key_w: Some(KEY_W),
                time_w: Some(TIME_W),
                load_w: LOAD_W,
                gap: TABLE_GAP,
                title_min_w: 0.0,
                artist_min_w: 0.0,
                single,
                compact: false,
            }
        }
    }
}

/// Width available to the table's column track: the library area minus the sidebar, both
/// splitters, the optional queue rail, and the table panel's border, padding and row inset.
fn table_content_width(state: &State) -> f32 {
    let mut width = state.library_window_width() - state.effective_sidebar_width() - 6.0;
    if state.queue_panel_open {
        width -= state.effective_queue_width() + 6.0;
    }
    (width - TABLE_CHROME_W).max(0.0)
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
        .tooltip_with_note(TooltipId::LibrarySortColumn, caption)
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
    let cols = TableColumns::for_state(state);
    let mut header = row()
        .key("library-table-header")
        .w_full()
        .h(HEADER_H)
        .min_h(HEADER_H)
        .shrink_by(0.0)
        .px(TABLE_PX)
        .gap(cols.gap)
        .items_center()
        .fill(p.panel_hi)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.line)
        .child(sort_header(
            state,
            p,
            fixed_cell(cols.status_w),
            "STATUS",
            LibrarySortColumn::Status,
        ))
        .child(sort_header(
            state,
            p,
            row().grow(3.0).min_w(cols.title_min_w),
            "TITLE",
            LibrarySortColumn::Title,
        ))
        .child(sort_header(
            state,
            p,
            row().grow(2.0).min_w(cols.artist_min_w),
            "ARTIST",
            LibrarySortColumn::Artist,
        ))
        .child(sort_header(
            state,
            p,
            fixed_cell(cols.bpm_w).justify_end(),
            "BPM",
            LibrarySortColumn::Bpm,
        ));
    if let Some(key_w) = cols.key_w {
        header = header.child(sort_header(
            state,
            p,
            fixed_cell(key_w),
            "KEY",
            LibrarySortColumn::Key,
        ));
    }
    if let Some(time_w) = cols.time_w {
        header = header.child(sort_header(
            state,
            p,
            fixed_cell(time_w).justify_end(),
            "TIME",
            LibrarySortColumn::Time,
        ));
    }
    let load_cell = fixed_cell(cols.load_w).justify_center().h(22.0).min_h(22.0);
    let load_cell = if cols.single {
        load_cell.child(label("LOAD", TYPE_META, 750.0, p.dim))
    } else {
        let deck = state.active_crate_deck();
        let (letter, color, accessible) = if deck == 0 {
            ("A", p.deck_a, "Enter loads on Deck A")
        } else {
            ("B", p.deck_b, "Enter loads on Deck B")
        };
        let caption = format!("ENTER {letter}");
        load_cell.child(
            el().key("library-enter-target")
                .role("button")
                .label(accessible)
                .tooltip(TooltipId::LibraryEnterTarget)
                .focusable(true)
                .h(22.0)
                .min_h(22.0)
                .px(4.0)
                .shrink_by(0.0)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(p.well)
                .border(1.0, color.alpha(0.65))
                .hover_fill(color.alpha(0.16))
                .hover_border(color)
                .cursor(Cursor::Pointer)
                .on_press(move |state: &mut State| state.select_crate_deck(1 - deck))
                .child(label(&caption, TYPE_META, 750.0, color).nowrap()),
        )
    };
    header.child(load_cell)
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

fn relink_button(p: &Palette, index: usize, width: f32) -> El {
    el().key(format!("library-row-{index}-relink"))
        .role("button")
        .label("Relink missing track")
        .dynamic_tooltip(
            "Relink missing track",
            Some("Point to where the file is now.".to_owned()),
        )
        .focusable(true)
        .w(width)
        .min_w(width)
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

    let cols = TableColumns::for_state(state);
    let single = cols.single;
    let enter_deck = state.active_crate_deck();
    let single_b = single && enter_deck == 1;
    let status_cell = fixed_cell(cols.status_w).child(status_badge(p, view.status));
    let title = label(&title_text, TYPE_BUTTON_SMALL, 600.0, p.ink)
        .truncate()
        .grow(3.0)
        .min_w(cols.title_min_w);
    let artist = label(&artist_text, TYPE_META, 550.0, p.muted)
        .truncate()
        .grow(2.0)
        .min_w(cols.artist_min_w);
    let bpm = fixed_cell(cols.bpm_w)
        .justify_end()
        .child(mono(bpm_text, TYPE_META, 650.0, data_color).shrink_by(0.0));
    let key_cell = cols.key_w.map(|key_w| {
        fixed_cell(key_w)
            .gap(4.0)
            .child(
                el().size(6.0, 6.0)
                    .radius(3.0)
                    .fill(harmonic_dot_color(p, view.harmonic))
                    .shrink_by(0.0),
            )
            .child(mono(key_text, TYPE_META, 700.0, data_color).shrink_by(0.0))
    });
    let time_cell = cols.time_w.map(|time_w| {
        fixed_cell(time_w)
            .justify_end()
            .child(mono(time_text, TYPE_META, 600.0, data_color).shrink_by(0.0))
    });
    let load = if missing {
        fixed_cell(cols.load_w)
            .justify_center()
            .child(relink_button(p, index, cols.load_w))
    } else {
        let load_a_path = path.clone();
        let load_b_path = path.clone();
        let load_a_caption = if single {
            if single_b { "LOAD B" } else { "LOAD A" }
        } else {
            "A"
        };
        let load_a_label = if single {
            if single_b {
                "Load track to Deck B"
            } else {
                "Load track to Deck A"
            }
        } else {
            "Load track to Deck A"
        };
        let load_a_accent = if single_b { p.deck_b } else { p.deck_a };
        let load_a_w = if single {
            if cols.compact {
                COMPACT_SINGLE_LOAD_BTN_W
            } else {
                51.0
            }
        } else {
            24.0
        };
        let load_a_deck = if single_b { 1 } else { 0 };
        let load_a_active = primary && enter_deck == load_a_deck;
        fixed_cell(cols.load_w)
            .justify_center()
            .gap(3.0)
            .child(
                row_action_button(
                    p,
                    format!("library-row-{index}-load-a"),
                    load_a_caption,
                    load_a_label,
                    load_a_accent,
                    load_a_active,
                    move |state| {
                        let target = if state.settings.layout == crate::LayoutMode::SingleDeck {
                            state.visible_single_deck.min(1)
                        } else {
                            0
                        };
                        state.load_track(target, load_a_path.clone());
                    },
                )
                .w(load_a_w)
                .min_w(24.)
                .tooltip_with_note(TooltipId::DeckLoadTrack, load_a_label),
            )
            .children((!single).then(|| {
                row_action_button(
                    p,
                    format!("library-row-{index}-load-b"),
                    "B",
                    "Load track to Deck B",
                    p.deck_b,
                    primary && enter_deck == 1,
                    move |state| state.load_track(1, load_b_path.clone()),
                )
                .w(24.0)
                .min_w(24.0)
                .tooltip_with_note(TooltipId::DeckLoadTrack, "Load track to Deck B")
            }))
            .child(
                row_action_button(
                    p,
                    format!("library-row-{index}-prepare"),
                    "+Q",
                    "Toggle track in Queue",
                    p.amber,
                    view.in_prepare,
                    move |state| state.library_toggle_row_prepare(index),
                )
                .w(32.0)
                .min_w(32.0)
                .dynamic_tooltip(
                    "Queue",
                    Some("Add this track to Queue, or remove it.".to_owned()),
                ),
            )
    };
    let accessible = if artist_text.trim().is_empty() {
        title_text
    } else {
        format!("{} — {}", title_text, artist_text)
    };
    let press_path = path.clone();
    let double_path = path.clone();

    let mut built = row()
        .role("button")
        .label(accessible)
        .focusable(true)
        .w_full()
        .h(ROW_H)
        .min_h(ROW_H)
        .shrink_by(0.0)
        .px(TABLE_PX)
        .gap(cols.gap)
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
                state.open_library_menu(LibraryMenu::Track(press_path.clone()), press.x, press.y);
            },
        )
        .on_double_press(move |state: &mut State| {
            if !missing {
                state.load_library_double_click(double_path.clone());
            }
        })
        .child(status_cell)
        .child(title)
        .child(artist)
        .child(bpm);
    if let Some(key_cell) = key_cell {
        built = built.child(key_cell);
    }
    if let Some(time_cell) = time_cell {
        built = built.child(time_cell);
    }
    let built = built.child(load);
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
    match state.settings.layout {
        crate::LayoutMode::SingleDeck => {
            let target = state.visible_single_deck.min(1);
            let load = path.to_path_buf();
            let key = if target == 1 {
                "library-menu-load-deck-b"
            } else {
                "library-menu-load-deck-a"
            };
            let caption = if target == 1 {
                "Load to Deck B"
            } else {
                "Load to Deck A"
            };
            rows.push(menu_item(
                p,
                key.to_owned(),
                caption,
                false,
                move |state, _| {
                    state.load_track(target, load.clone());
                },
            ));
        }
        crate::LayoutMode::DualDeck => {
            let load_a = path.to_path_buf();
            rows.push(menu_item(
                p,
                "library-menu-load-deck-a".to_owned(),
                "Load to Deck A",
                false,
                move |state, _| state.load_track(0, load_a.clone()),
            ));
            let load_b = path.to_path_buf();
            rows.push(menu_item(
                p,
                "library-menu-load-deck-b".to_owned(),
                "Load to Deck B",
                false,
                move |state, _| state.load_track(1, load_b.clone()),
            ));
        }
    }
    let prepare = path.to_path_buf();
    rows.push(menu_item(
        p,
        "library-menu-add-prepare".to_owned(),
        "Add to Queue",
        false,
        move |state, _| {
            let paths = state.menu_paths(&prepare);
            state.library_action(LibraryAction::AddToPrepare(paths));
        },
    ));
    let bpm_path = path.to_path_buf();
    let current_bpm = state.library_bpm_multiplier(path);
    let bpm_known = current_bpm.is_some();
    let bpm_buttons = [
        (
            "library-menu-bpm-half",
            "×0.5",
            "BPM ×0.5",
            BpmMultiplier::Half,
        ),
        (
            "library-menu-bpm-normal",
            "×1",
            "BPM ×1",
            BpmMultiplier::Normal,
        ),
        (
            "library-menu-bpm-double",
            "×2",
            "BPM ×2",
            BpmMultiplier::Double,
        ),
    ]
    .into_iter()
    .map(|(key, caption, accessible, multiplier)| {
        let target = bpm_path.clone();
        let mut button = super::controls::popover_segmented_button(
            p,
            key,
            caption,
            current_bpm == Some(multiplier),
            p.amber,
            move |state: &mut State| {
                let paths = state.menu_paths(&target);
                state.library_set_bpm_multiplier(&paths, multiplier);
            },
        )
        .h(20.0)
        .min_h(20.0)
        .px(5.0)
        .label(accessible);
        if bpm_known {
            button = button.tooltip(TooltipId::LibraryBpmMultiplier);
        } else {
            button = button
                .disabled(true)
                .opacity(0.42)
                .tooltip_with_note(TooltipId::LibraryBpmMultiplier, "Analyze the track first.");
        }
        button
    });
    rows.push(
        row()
            .key("library-menu-bpm")
            .role("group")
            .label("BPM")
            .w_full()
            .h(MENU_ROW_H)
            .min_h(MENU_ROW_H)
            .px(8.0)
            .gap(4.0)
            .items_center()
            .child(label("BPM", TYPE_META, 750.0, p.muted).grow(1.0).min_w(0.0))
            .children(bpm_buttons),
    );
    let submenu = path.to_path_buf();
    rows.push(
        menu_item(
            p,
            "library-menu-add-to-crate".to_owned(),
            "Add to Crate",
            false,
            move |state, _| {
                state.open_library_menu(
                    LibraryMenu::AddToCrate(submenu.clone()),
                    anchor[0],
                    anchor[1],
                );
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
    let tag_path = path.to_path_buf();
    rows.push(menu_item(
        p,
        "library-menu-edit-tags".to_owned(),
        "Edit Tags / Riddim...",
        false,
        move |state, tx| {
            state.open_track_tag_modal(tag_path.clone());
            tx.focus(super::smart_crate_modal::TRACK_TAG_GENRE_KEY, true);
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

fn smart_crate_menu(p: &Palette, id: &str, rows: &mut Vec<El>) {
    let edit_id = id.to_owned();
    rows.push(menu_item(
        p,
        "library-menu-edit-smart-crate".to_owned(),
        "Edit Smart Crate...",
        false,
        move |state, tx| {
            state.open_smart_crate_modal_edit(&edit_id);
            tx.focus(super::smart_crate_modal::SMART_CRATE_NAME_KEY, true);
        },
    ));
    let delete_id = id.to_owned();
    rows.push(menu_item(
        p,
        "library-menu-delete-smart-crate".to_owned(),
        "Delete Smart Crate",
        true,
        move |state, _| {
            state.delete_smart_crate(&delete_id);
        },
    ));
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
/// a library menu is open; the transparent scrim closes the menu on an outside click.
pub(crate) fn library_menu(state: &State) -> El {
    let Some((menu, anchor_x, anchor_y)) = state.library_menu() else {
        return el();
    };
    let p = palette(state.settings.theme);
    let anchor_x = if anchor_x.is_finite() {
        anchor_x
    } else {
        MENU_MARGIN
    };
    let anchor_y = if anchor_y.is_finite() {
        anchor_y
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
        LibraryMenu::SmartCrate(id) => smart_crate_menu(p, id, &mut rows),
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
        .on_background_press(|state: &mut State| state.close_library_menu())
        .on_secondary_press(
            |state: &mut State, _press: rune::PointerPress, _tx: &mut Tx| {
                state.close_library_menu();
            },
        );

    el().key("library-menu-overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(scrim)
        .child(card.absolute(x, y))
}

#[allow(clippy::too_many_arguments)]
fn empty_action_button(
    p: &Palette,
    key: &'static str,
    glyph: &'static rune::Icon,
    caption: &'static str,
    accessible: &'static str,
    accent: Color,
    compact: bool,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let height = if compact { 20.0 } else { 24.0 };
    row()
        .key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .h(height)
        .min_h(height)
        .px(if compact { 8.0 } else { 12.0 })
        .gap(if compact { 4.0 } else { 5.0 })
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, accent)
        .hover_fill(accent.alpha(0.16))
        .hover_border(accent)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut Tx| on_press(state, tx))
        .child(
            rune::icon(
                glyph,
                if compact {
                    super::theme::ICON_SM
                } else {
                    super::theme::ICON_MD
                },
            )
            .color(accent)
            .shrink_by(0.0),
        )
        .child(label(caption, TYPE_BUTTON_SMALL, 750.0, accent))
}

fn first_run_empty_state(state: &State, p: &Palette) -> El {
    let compact = state.window_size()[1] < 720.0;
    let add_folder = |compact: bool| {
        empty_action_button(
            p,
            "library-empty-add-folder",
            &super::icons::FOLDER_PLUS,
            "ADD FOLDER",
            "Add folder to library",
            p.deck_a,
            compact,
            |_, tx| choose_crate_folder(tx),
        )
        .tooltip(TooltipId::LibraryAddFolder)
    };
    let import_crates = |compact: bool| {
        empty_action_button(
            p,
            "library-empty-import-crates",
            &super::icons::IMPORT,
            "IMPORT CRATES",
            "Import crates into library",
            p.deck_b,
            compact,
            |_, tx| import_crate(tx),
        )
        .dynamic_tooltip("Import crates into library", None)
    };
    if compact {
        // Tight 680 pt windows leave only one button row below the fixed header, so hide the
        // empty-state copy and center the two actions in the remaining table body.
        return row()
            .key("library-first-run")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(8.0)
            .items_center()
            .justify_center()
            .px(8.0)
            .clip_y()
            .child(add_folder(true))
            .child(import_crates(true));
    }
    col()
        .key("library-first-run")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .justify_center()
        .gap(4.0)
        .px(16.0)
        .clip_y()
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
                .child(add_folder(false))
                .child(import_crates(false)),
        )
}

/// The shared drop-target highlight: a full-perimeter 2 px accent border over a light tint, with an
/// optional centered caption. It is pinned over its parent, so it never moves the layout, and
/// inert, so drags and presses reach the elements under it. Add it as the parent's last child.
pub(super) fn drop_highlight(
    p: &Palette,
    key: impl Into<String>,
    accent: Color,
    caption: Option<&str>,
) -> El {
    el().key(key.into())
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(accent.alpha(0.10))
        .border(2.0, accent)
        .radius(HARDWARE_RADIUS)
        .inert()
        .children(caption.map(|caption| {
            el().px(12.0)
                .py(6.0)
                .shrink_by(0.0)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(p.bg.alpha(0.94))
                .border(1.0, accent)
                .child(label(caption, TYPE_BUTTON, 800.0, accent).nowrap())
        }))
}

pub(crate) fn library_table(state: &State) -> El {
    let p = palette(state.settings.theme);
    let count = state.library_view_cache.rows.len();
    let body = if count == 0 {
        let first_run = state.library_selection == LibrarySidebarSelection::AllTracks
            && state.library_all_tracks_count() == 0;
        if first_run {
            first_run_empty_state(state, p)
        } else {
            col()
                .key("library-table-empty")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .justify_center()
                .px(16.0)
                .clip_y()
                .child(label(
                    "No tracks match the current view. Add a folder or clear search filters.",
                    TYPE_BUTTON_SMALL,
                    550.0,
                    p.muted,
                ))
        }
    } else {
        let selected_key = state.library_selected_row_key();
        let rows = col()
            .key(SCROLL_KEY)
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
                    .virtual_rows_version({
                        let mut version = state.library_view_cache.version;
                        if state.settings.layout == crate::LayoutMode::SingleDeck {
                            version ^=
                                (1u64 << 63) | ((state.visible_single_deck.min(1) as u64) << 62);
                        }
                        version
                    })
                    .reveal_selected(true)
                    .virtual_selected_row(selected_key.as_deref()),
            );
        with_scroll_bar(p, &state.library_scroll, rows)
    };
    let body = col()
        .key("library-table-body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .clip_y()
        .child(body);
    panel_col(p)
        .key("library-table")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .px(14.0)
        .py(TABLE_PY)
        .gap(0.0)
        .accepts_drag(|_: &State, paths: &[std::path::PathBuf]| {
            paths.iter().any(|path| accepts_folder_or_audio(path))
        })
        .on_drop_files(
            |state: &mut State, paths: &[std::path::PathBuf], _: &mut Tx| {
                state.handle_file_drop(DropTarget::LibraryTable, paths);
            },
        )
        .on_drop_rejected(
            |state: &mut State, paths: &[std::path::PathBuf], _: &mut Tx| {
                state.handle_rejected_drop(DropTarget::LibraryTable, paths);
            },
        )
        .on_drop_hover(|state: &mut State, over: bool, _: &mut Tx| {
            state.set_drag_hover(DropTarget::LibraryTable, over);
        })
        .child(table_header(state, p))
        .child(body)
        .children(state.is_library_table_drag_hovered().then(|| {
            drop_highlight(
                p,
                "library-table-drop-highlight",
                p.deck_a,
                Some("DROP AUDIO OR FOLDER TO IMPORT"),
            )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crate_list::CrateEntry;

    const FRAME: f64 = 1.0 / 60.0;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.5
    }

    #[test]
    fn scroll_thumb_matches_the_visible_share_and_clamps() {
        // A quarter of the content is visible, so the thumb is a quarter of the track.
        assert_eq!(
            scroll_thumb([0.0, 600.0, 200.0, 0.0], 200.0),
            Some([0.0, 50.0])
        );
        assert_eq!(
            scroll_thumb([600.0, 600.0, 200.0, 0.0], 200.0),
            Some([150.0, 50.0])
        );
        // Overscroll at either end keeps the thumb on the track.
        for (offset, top) in [(-80.0, 0.0), (900.0, 150.0)] {
            assert_eq!(
                scroll_thumb([offset, 600.0, 200.0, 0.0], 200.0),
                Some([top, 50.0])
            );
        }
        // A huge library keeps a thumb big enough to grab; a tiny track never overflows.
        assert_eq!(
            scroll_thumb([1.0e6, 1.0e6, 200.0, 0.0], 200.0),
            Some([200.0 - SCROLL_THUMB_MIN_H, SCROLL_THUMB_MIN_H])
        );
        assert_eq!(
            scroll_thumb([5.0, 10.0, 10.0, 0.0], 10.0),
            Some([0.0, 10.0])
        );
        assert_eq!(scroll_offset_at(4.0, 10.0, 10.0, 10.0), 0.0);
        assert_eq!(scroll_thumb([0.0, 0.0, 200.0, 0.0], 200.0), None);

        // Dragging past an end stops there.
        assert_eq!(scroll_offset_at(-40.0, 50.0, 600.0, 200.0), 0.0);
        assert_eq!(scroll_offset_at(75.0, 50.0, 600.0, 200.0), 300.0);
        assert_eq!(scroll_offset_at(999.0, 50.0, 600.0, 200.0), 600.0);
        // Pressing the thumb keeps its grip; pressing the track holds the middle.
        assert_eq!(scroll_grab(90.0, [75.0, 50.0]), 15.0);
        assert_eq!(scroll_grab(10.0, [75.0, 50.0]), 25.0);
    }

    fn show_tracks(state: &mut State, count: usize) {
        state.library = crate::library::LibraryState::new();
        state.library.entries = (0..count)
            .map(|i| CrateEntry::from_path(format!("C:/none/{i:03}.wav").into()).unwrap())
            .collect();
        state.rebuild_library_cache();
    }

    /// Drives the real view, so it also proves the bar can find the list it scrolls.
    #[test]
    fn scroll_bar_jumps_drags_and_passes_the_wheel_on() {
        let mut rt = crate::app().headless_runtime((1600.0, 960.0), rune::Env::default());
        rt.update(|state, _| {
            state.library_visible = true;
            show_tracks(state, 400);
        });
        rt.frame(FRAME);
        rt.frame(FRAME);
        let bar = rt
            .elements()
            .iter()
            .find(|element| element.key.as_deref() == Some("library-table-scrollbar"))
            .expect("the list has a scroll bar")
            .rect;
        let [x, y, w, h] = bar;
        let x = x + w * 0.5;
        let [_, max, viewport, _] = rt.state.library_scroll.view.get();
        assert!(max > 0.0);
        assert!(near(h, viewport), "the track spans the list");
        assert_eq!(rt.state.library_scroll.shown.get(), 1.0);

        // Click the middle of the track: the list jumps to its middle.
        rt.pointer_move(x, y + h * 0.5);
        rt.pointer_down(x, y + h * 0.5);
        rt.frame(FRAME);
        let offset = |rt: &rune::Runtime<State>| rt.state.library_scroll.view.get()[0];
        assert!(
            (offset(&rt) - max * 0.5).abs() < 2.0,
            "{} of {max}",
            offset(&rt)
        );
        // Hold and drag far past the end, then far past the start.
        rt.pointer_move(x, y + h * 3.0);
        rt.frame(FRAME);
        assert!(near(offset(&rt), max));
        rt.pointer_move(x, y - h * 3.0);
        rt.frame(FRAME);
        assert!(near(offset(&rt), 0.0));
        rt.pointer_up(x, y - h * 3.0);
        rt.frame(FRAME);

        rt.pointer_move(x, y + h * 0.5);
        rt.wheel_event(
            rune::WheelEvent::new(0.0, -100.0)
                .at(x, y + h * 0.5)
                .precise(true),
        );
        rt.frame(FRAME);
        assert!(offset(&rt) > 50.0, "a wheel over the bar scrolls the list");

        // With everything on screen the bar goes away.
        rt.update(|state, _| show_tracks(state, 2));
        rt.frame(FRAME);
        rt.frame(FRAME);
        assert_eq!(rt.state.library_scroll.shown.get(), 0.0);
    }
}
