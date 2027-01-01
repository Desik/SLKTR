//! Unified Library left sidebar: collection, crates, imported trees, folders and drop targets.

use super::actions::choose_crate_folder;
use super::icons::{
    CHEVRON_DOWN, CHEVRON_RIGHT, FOLDER, FOLDER_PLUS, NEW_CRATE, PLUS, SMART_CRATE,
};
use super::learn::KeyModeControl;
use super::theme::{
    HARDWARE_RADIUS, ICON_MD, ICON_SM, Palette, TYPE_BUTTON_SMALL, TYPE_META, divider, label, mono,
    panel_col,
};
use super::tooltip::TooltipExt;
use crate::drop_files::{DropTarget, TrackDragPayload, TrackDropTarget, accepts_folder_or_audio};
use crate::track_meta::{LibrarySidebarItem, LibrarySidebarSelection};
use crate::{LibraryMenu, State};
use rune::{Color, Cursor, Drag, El, Icon, Phase, ScrollSpec, Tx, col, el, icon, row, text_input};
use slktr_core::actions::ActionId;
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::Locale;
use slktr_core::tooltips::TooltipId;

/// Shared focus target for the inline new-crate / rename-crate text field.
pub(crate) const CRATE_EDIT_INPUT_KEY: &str = "library-new-crate-input";

/// Compact sidebar row height; keeps dense trees readable at 720 pt.
const SIDEBAR_ROW_H: f32 = 26.0;
/// Shorter rows for sub-720 pt windows where the FX rack leaves only ~66 pt for the sidebar.
const SIDEBAR_ROW_H_TIGHT: f32 = 18.0;
/// At or below this window height the sidebar tightens its vertical chrome so `ALL TRACKS`,
/// `QUEUE` and the whole `SMART CRATES` header stay visible above the fold, with the next
/// section starting cleanly below it instead of peeking out sliced.
const SIDEBAR_TIGHT_MAX_H: f32 = 720.0;
/// Vertical space between rows of one section.
const SIDEBAR_ROW_GAP: f32 = 2.0;
/// Per-level tree indent for imported playlists and nested folders.
const TREE_INDENT: f32 = 10.0;
const TREE_INDENT_MAX_DEPTH: usize = 8;
/// Disclosure chevron button width; leaves reserve the same slot so labels line up.
const TREE_CHEVRON_W: f32 = 14.0;

fn sidebar_tight(state: &State) -> bool {
    state.window_size()[1] <= SIDEBAR_TIGHT_MAX_H
}

fn sidebar_row_h(state: &State) -> f32 {
    if sidebar_tight(state) {
        SIDEBAR_ROW_H_TIGHT
    } else {
        SIDEBAR_ROW_H
    }
}

fn tree_indent(depth: usize) -> f32 {
    depth.min(TREE_INDENT_MAX_DEPTH) as f32 * TREE_INDENT
}

fn sidebar_key(selection: &LibrarySidebarSelection) -> String {
    match selection {
        LibrarySidebarSelection::AllTracks => "library-sidebar-all-tracks".to_owned(),
        LibrarySidebarSelection::Prepare => "library-sidebar-prepare".to_owned(),
        LibrarySidebarSelection::CustomCrate(name) => format!("library-sidebar-crate-{name}"),
        LibrarySidebarSelection::SmartCrate(id) => {
            format!("library-sidebar-smart-crate-{id}")
        }
        LibrarySidebarSelection::ImportedCrate { crate_id, playlist } => {
            use std::fmt::Write as _;
            let mut key = format!("library-sidebar-imported-{crate_id}");
            for index in playlist {
                let _ = write!(key, "-{index}");
            }
            key
        }
        LibrarySidebarSelection::Folder(path) => {
            format!("library-sidebar-folder-{}", path.display())
        }
    }
}

fn section_header(p: &Palette, title: &str) -> El {
    label(title, TYPE_META, 750.0, p.muted).px(6.0)
}

fn empty_hint(p: &Palette, text: &str) -> El {
    super::theme::reading_label(text, TYPE_META, 550.0, p.dim)
        .px(6.0)
        .py(2.0)
}

fn sidebar_row_shell(
    p: &Palette,
    key: String,
    accessible: String,
    selected: bool,
    row_h: f32,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .w_full()
        .h(row_h)
        .min_h(row_h)
        .gap(5.0)
        .items_center()
        .px(6.0)
        .radius(HARDWARE_RADIUS)
        .fill(if selected {
            p.deck_a.alpha(0.14)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if selected {
            p.deck_a.alpha(0.20)
        } else {
            p.control_hover
        })
        .cursor(Cursor::Pointer)
}

fn count_text(p: &Palette, count: usize, selected: bool) -> El {
    mono(
        count.to_string(),
        TYPE_META,
        if selected { 700.0 } else { 600.0 },
        if selected { p.deck_a } else { p.dim },
    )
    .shrink_by(0.0)
}

fn selection_menu(selection: &LibrarySidebarSelection) -> Option<LibraryMenu> {
    match selection {
        LibrarySidebarSelection::CustomCrate(name) => Some(LibraryMenu::Crate(name.clone())),
        LibrarySidebarSelection::SmartCrate(id) => Some(LibraryMenu::SmartCrate(id.clone())),
        LibrarySidebarSelection::Folder(path) => Some(LibraryMenu::Folder(path.clone())),
        _ => None,
    }
}

fn nav_row(
    state: &State,
    p: &Palette,
    selection: LibrarySidebarSelection,
    caption: &str,
    count: usize,
    tip: Option<TooltipId>,
    row_h: f32,
) -> El {
    let selected = state.library_selection == selection;
    let key = sidebar_key(&selection);
    let accessible = say::LibraryTracksText {
        name: caption,
        count,
    }
    .with(state.settings.locale);
    let selection_for_press = selection.clone();
    let mut shell = sidebar_row_shell(p, key, accessible, selected, row_h).on_press(
        move |state: &mut State| {
            state.library_select_sidebar(selection_for_press.clone());
        },
    );
    if let Some(menu) = selection_menu(&selection) {
        shell = shell.on_secondary_press(
            move |state: &mut State, press: rune::PointerPress, _tx: &mut Tx| {
                state.open_library_menu(menu.clone(), press.x, press.y);
            },
        );
    }
    shell = match tip {
        Some(tip) => shell.tooltip_with_note(
            tip,
            say::LibraryTracksText {
                name: caption,
                count,
            }
            .with(state.settings.locale),
        ),
        None => shell.dynamic_tooltip(
            caption,
            Some(say::RecordingExportTracks { count }.with(state.settings.locale)),
        ),
    };
    let caption_label = match selection {
        LibrarySidebarSelection::AllTracks | LibrarySidebarSelection::Prepare => label,
        _ => super::theme::reading_label,
    };
    shell
        .child(
            caption_label(
                caption,
                TYPE_BUTTON_SMALL,
                if selected { 750.0 } else { 600.0 },
                if selected { p.ink } else { p.muted },
            )
            .truncate()
            .grow(1.0)
            .min_w(0.0),
        )
        .child(count_text(p, count, selected))
}

fn expand_button(
    locale: Locale,
    p: &Palette,
    row_key: &str,
    item: &LibrarySidebarItem,
    selected: bool,
) -> El {
    let chevron = if item.expanded {
        &CHEVRON_DOWN
    } else {
        &CHEVRON_RIGHT
    };
    let selection_for_toggle = item.selection.clone();
    el().key(format!("{row_key}-expand"))
        .role("button")
        .label(format!(
            "{} {}",
            if item.expanded {
                TextKey::LibraryCollapse.text(locale)
            } else {
                TextKey::LibraryExpand.text(locale)
            },
            item.label
        ))
        .focusable(true)
        .size(TREE_CHEVRON_W, 18.0)
        .min_w(TREE_CHEVRON_W)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            state.library_toggle_sidebar_expand(&selection_for_toggle);
        })
        .child(icon(chevron, ICON_SM).color(if selected { p.deck_a } else { p.muted }))
}

enum TreeRowKind {
    Imported,
    Folder,
}

fn tree_row(
    state: &State,
    p: &Palette,
    item: &LibrarySidebarItem,
    kind: TreeRowKind,
    row_h: f32,
) -> El {
    let selected = state.library_selection == item.selection;
    let key = sidebar_key(&item.selection);
    let accessible = say::LibraryTracksText {
        name: &item.label,
        count: item.count,
    }
    .with(state.settings.locale);
    let selection_for_press = item.selection.clone();
    let mut row_el = sidebar_row_shell(p, key.clone(), accessible, selected, row_h)
        .on_press(move |state: &mut State| {
            state.library_select_sidebar(selection_for_press.clone());
        })
        .child(el().w(tree_indent(item.depth)).shrink_by(0.0));
    if let Some(menu) = selection_menu(&item.selection) {
        row_el = row_el.on_secondary_press(
            move |state: &mut State, press: rune::PointerPress, _tx: &mut Tx| {
                state.open_library_menu(menu.clone(), press.x, press.y);
            },
        );
    }

    match kind {
        TreeRowKind::Imported => {
            if item.expandable {
                row_el = row_el.child(expand_button(
                    state.settings.locale,
                    p,
                    &key,
                    item,
                    selected,
                ));
            } else {
                row_el = row_el.child(el().w(TREE_CHEVRON_W).shrink_by(0.0));
            }
        }
        TreeRowKind::Folder => {
            if item.expandable {
                row_el = row_el.child(expand_button(
                    state.settings.locale,
                    p,
                    &key,
                    item,
                    selected,
                ));
            }
            row_el = row_el.child(icon(&FOLDER, ICON_MD).color(p.amber).shrink_by(0.0));
        }
    }

    row_el
        .dynamic_tooltip(
            item.label.clone(),
            Some(say::RecordingExportTracks { count: item.count }.with(state.settings.locale)),
        )
        .child(
            super::theme::reading_label(
                &item.label,
                TYPE_BUTTON_SMALL,
                if selected { 750.0 } else { 600.0 },
                if selected { p.ink } else { p.muted },
            )
            .truncate()
            .grow(1.0)
            .min_w(0.0),
        )
        .child(count_text(p, item.count, selected))
}

/// Inline crate name editor shared by "+ CRATE" creation and context-menu rename. Main owns
/// Enter/Esc (commit/cancel) while this field only binds the text model and focus key.
fn crate_edit_row(state: &State, p: &Palette, renaming: bool, row_h: f32) -> El {
    let locale = state.settings.locale;
    let style = super::theme::reading_style(TYPE_BUTTON_SMALL, 600.0);
    let edit_h = row_h.min(24.0);
    let input = text_input(&state.library_new_crate_edit, style)
        .key(CRATE_EDIT_INPUT_KEY)
        .label(if renaming {
            TextKey::LibraryRenameCrate.text(locale)
        } else {
            TextKey::LibraryNewCrateName.text(locale)
        })
        .single_line()
        .select_all_on_focus(true)
        .placeholder(TextKey::LibraryCrateName.text(locale), p.dim)
        .color(p.ink)
        .caret_color(p.deck_a)
        .selection_color(p.deck_a.alpha(0.30))
        .grow(1.0)
        .min_w(0.0)
        .h(edit_h - 4.0)
        .px(2.0)
        .py(1.0)
        .fill(p.well)
        .on_edit(|state: &mut State| &mut state.library_new_crate_edit);

    row()
        .key(if renaming {
            "library-rename-crate-row"
        } else {
            "library-new-crate-row"
        })
        .w_full()
        .h(edit_h)
        .min_h(edit_h)
        .items_center()
        .px(3.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.deck_a)
        .child(input)
}

fn collection_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let row_h = sidebar_row_h(state);
    col()
        .w_full()
        .gap(SIDEBAR_ROW_GAP)
        .child(nav_row(
            state,
            p,
            LibrarySidebarSelection::AllTracks,
            TextKey::LibraryAllTracks.text(locale),
            state.library_all_tracks_count(),
            None,
            row_h,
        ))
        .child(
            nav_row(
                state,
                p,
                LibrarySidebarSelection::Prepare,
                TextKey::LibraryQueue.text(locale),
                state.library_prepare_count(),
                None,
                row_h,
            )
            .on_press(|state: &mut State| state.library_select_prepare()),
        )
}

/// One custom crate row as a drop target for desktop files and in-app track drags. `gap` is the
/// space below the row. It belongs to the target, so a drag moving between adjacent crates never
/// crosses a strip that would hand the drop to the sidebar behind them.
fn crate_drop_row(
    state: &State,
    p: &Palette,
    item: &LibrarySidebarItem,
    gap: f32,
    row_h: f32,
) -> El {
    let mut row = nav_row(
        state,
        p,
        item.selection.clone(),
        &item.label,
        item.count,
        Some(TooltipId::LibraryCrateItem),
        row_h,
    );
    if state.is_user_crate_drag_hovered(&item.label) {
        row = row
            .fill(p.deck_a.alpha(0.22))
            .hover_fill(p.deck_a.alpha(0.22))
            .border(2.0, p.deck_a);
    }
    let files_name = item.label.clone();
    let rejected_name = item.label.clone();
    let file_hover_name = item.label.clone();
    let track_hover_name = item.label.clone();
    let track_name = item.label.clone();
    col()
        .key(format!("library-sidebar-crate-drop-{}", item.label))
        .w_full()
        .h(row_h + gap)
        .min_h(row_h + gap)
        .accepts_drag(|_: &State, paths: &[std::path::PathBuf]| {
            paths.iter().any(|path| accepts_folder_or_audio(path))
        })
        .on_drop_files(
            move |state: &mut State, paths: &[std::path::PathBuf], _: &mut Tx| {
                state.handle_file_drop(DropTarget::UserCrate(files_name.clone()), paths);
            },
        )
        .on_drop_rejected(
            move |state: &mut State, paths: &[std::path::PathBuf], _: &mut Tx| {
                state.handle_rejected_drop(DropTarget::UserCrate(rejected_name.clone()), paths);
            },
        )
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut Tx| {
            state.set_drag_hover(DropTarget::UserCrate(file_hover_name.clone()), over);
        })
        .accepts_payload(|_: &State, payload: &rune::DragPayload| payload.is::<TrackDragPayload>())
        .on_payload_hover(
            move |state: &mut State, hover: &rune::PayloadHover, _: &mut Tx| {
                if hover.over() {
                    state.set_track_drag_hover(Some(TrackDropTarget::UserCrate(
                        track_hover_name.clone(),
                    )));
                } else if state.is_user_crate_track_drag_hovered(&track_hover_name) {
                    state.set_track_drag_hover(None);
                }
            },
        )
        .on_payload_drop_as(
            move |state: &mut State, payload: &TrackDragPayload, _, _: &mut Tx| {
                state.handle_track_drop(
                    payload.clone(),
                    TrackDropTarget::UserCrate(track_name.clone()),
                );
            },
        )
        .child(row)
}

fn crates_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let crates = state.library_custom_crates();
    let creating = state.library_creating_crate;
    let renaming = state.library_renaming.as_deref();
    let row_h = sidebar_row_h(state);
    let mut section = col()
        .w_full()
        .gap(SIDEBAR_ROW_GAP)
        .child(section_header(p, TextKey::LibraryCratesLabel.text(locale)));
    if creating && renaming.is_none() {
        section = section.child(crate_edit_row(state, p, false, row_h));
    }
    let mut renamed_inline = false;
    if crates.is_empty() {
        if !creating {
            section = section.child(empty_hint(p, TextKey::LibraryCratesEmpty.text(locale)));
        }
    } else {
        // Each row carries the gap below it, so the list itself has none.
        let mut rows = col().key("library-sidebar-crate-rows").w_full();
        for (index, item) in crates.iter().enumerate() {
            let gap = if index + 1 < crates.len() {
                SIDEBAR_ROW_GAP
            } else {
                0.0
            };
            if creating && renaming == Some(item.label.as_str()) {
                rows = rows
                    .child(crate_edit_row(state, p, true, row_h))
                    .child(el().h(gap).min_h(gap));
                renamed_inline = true;
            } else {
                rows = rows.child(crate_drop_row(state, p, item, gap, row_h));
            }
        }
        section = section.child(rows);
    }
    if creating && renaming.is_some() && !renamed_inline {
        section = section.child(crate_edit_row(state, p, true, row_h));
    }
    section
}

fn smart_crates_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let tight = sidebar_tight(state);
    let row_h = sidebar_row_h(state);
    let mut section = col().w_full().gap(2.0).child(
        row()
            .key("library-sidebar-smart-crates-header")
            .w_full()
            .items_center()
            .gap(4.0)
            .child(
                section_header(p, TextKey::LibrarySmartCrates.text(locale))
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(header_icon_button(
                p,
                "library-sidebar-new-smart-crate",
                &PLUS,
                TextKey::LibraryCreateSmartCrate.text(locale),
                TooltipId::LibraryNewSmartCrate,
                tight,
                |state, tx| {
                    state.open_smart_crate_modal_create();
                    tx.focus(super::smart_crate_modal::SMART_CRATE_NAME_KEY, true);
                },
            )),
    );
    if state.library.smart_crates.is_empty() {
        section = section.child(empty_hint(p, TextKey::LibrarySmartCratesEmpty.text(locale)));
    } else {
        for smart_crate in &state.library.smart_crates {
            let selection = LibrarySidebarSelection::SmartCrate(smart_crate.id.clone());
            let selected = state.library_selection == selection;
            let key = sidebar_key(&selection);
            let count = state.smart_crate_count(&smart_crate.id);
            let accessible = say::LibraryTracksText {
                name: &smart_crate.name,
                count,
            }
            .with(locale);
            let selection_for_press = selection.clone();
            let menu = LibraryMenu::SmartCrate(smart_crate.id.clone());
            section = section.child(
                sidebar_row_shell(p, key, accessible, selected, row_h)
                    .tooltip_with_note(
                        TooltipId::LibraryCrateItem,
                        say::LibraryTracksText {
                            name: &smart_crate.name,
                            count,
                        }
                        .with(locale),
                    )
                    .on_press(move |state: &mut State| {
                        state.library_select_sidebar(selection_for_press.clone());
                    })
                    .on_secondary_press(
                        move |state: &mut State, press: rune::PointerPress, _tx: &mut Tx| {
                            state.open_library_menu(menu.clone(), press.x, press.y);
                        },
                    )
                    .child(
                        icon(&SMART_CRATE, ICON_SM)
                            .color(if selected { p.deck_a } else { p.muted })
                            .shrink_by(0.0),
                    )
                    .child(
                        super::theme::reading_label(
                            &smart_crate.name,
                            TYPE_BUTTON_SMALL,
                            if selected { 750.0 } else { 600.0 },
                            if selected { p.ink } else { p.muted },
                        )
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(count_text(p, count, selected)),
            );
        }
    }
    section
}

fn imported_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let items = state.library_imported_items();
    let row_h = sidebar_row_h(state);
    let mut section = col()
        .w_full()
        .gap(2.0)
        .child(section_header(p, TextKey::LibraryImported.text(locale)));
    if items.is_empty() {
        section = section.child(empty_hint(p, TextKey::LibraryImportedEmpty.text(locale)));
    } else {
        section = section.children(
            items
                .iter()
                .map(|item| tree_row(state, p, item, TreeRowKind::Imported, row_h)),
        );
    }
    section
}

fn folders_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let items = state.library_folder_items();
    let row_h = sidebar_row_h(state);
    let mut section = col()
        .w_full()
        .gap(2.0)
        .child(section_header(p, TextKey::LibraryFolderList.text(locale)));
    if items.is_empty() {
        section = section.child(empty_hint(p, TextKey::LibraryDropFolders.text(locale)));
    } else {
        section = section.children(
            items
                .iter()
                .map(|item| tree_row(state, p, item, TreeRowKind::Folder, row_h)),
        );
    }
    section
}

#[allow(clippy::too_many_arguments)]
fn header_icon_button(
    p: &Palette,
    key: &'static str,
    glyph: &'static Icon,
    accessible: &'static str,
    tip: TooltipId,
    tight: bool,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let size = if tight { 16.0 } else { 20.0 };
    el().key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .size(size, size)
        .min_w(size)
        .min_h(size)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut Tx| on_press(state, tx))
        .child(icon(glyph, if tight { ICON_SM } else { ICON_MD }).color(p.muted))
        .tooltip(tip)
}

/// Makes `target` import desktop files and folders into the library. The sidebar and its splitter
/// share it, so the strip between the sidebar and the table is no dead zone.
fn library_drop_target(target: El) -> El {
    target
        .accepts_drag(|_: &State, paths: &[std::path::PathBuf]| {
            paths.iter().any(|path| accepts_folder_or_audio(path))
        })
        .on_drop_files(
            |state: &mut State, paths: &[std::path::PathBuf], _: &mut Tx| {
                state.handle_file_drop(DropTarget::Crate(0), paths);
            },
        )
        .on_drop_rejected(
            |state: &mut State, paths: &[std::path::PathBuf], _: &mut Tx| {
                state.handle_rejected_drop(DropTarget::Crate(0), paths);
            },
        )
        .on_drop_hover(|state: &mut State, over: bool, _: &mut Tx| {
            state.set_drag_hover(DropTarget::Crate(0), over);
        })
}

pub(crate) fn library_sidebar(state: &State) -> El {
    let p = &state.active_palette;
    // A hovered crate row shows its own highlight, so the sidebar behind it stays plain.
    let drop_hover = state.drag_hover_target(DropTarget::Crate(0))
        && !state
            .library_custom_crates()
            .iter()
            .any(|item| state.is_user_crate_drag_hovered(&item.label));
    let width = state.effective_sidebar_width();
    let tight = sidebar_tight(state);

    let header = row()
        .key("library-sidebar-header")
        .w_full()
        .h(if tight { 16.0 } else { 20.0 })
        .min_h(if tight { 16.0 } else { 20.0 })
        .items_center()
        .gap(if tight { 3.0 } else { 4.0 })
        .child(
            mono(
                TextKey::LibraryCollections
                    .text(state.settings.locale)
                    .to_owned(),
                TYPE_META,
                800.0,
                p.ink,
            )
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        )
        .child(header_icon_button(
            p,
            "library-sidebar-new-crate",
            &NEW_CRATE,
            TextKey::LibraryCreateNewCrate.text(state.settings.locale),
            TooltipId::LibraryNewCrate,
            tight,
            |state, tx| {
                state.begin_crate_edit(None, Vec::new());
                tx.focus(CRATE_EDIT_INPUT_KEY, true);
            },
        ))
        .child(
            header_icon_button(
                p,
                "library-sidebar-add-folder",
                &FOLDER_PLUS,
                TextKey::LibraryAddFolderAction.text(state.settings.locale),
                TooltipId::LibraryAddFolder,
                tight,
                |state, tx| choose_crate_folder(state.settings.locale, tx),
            )
            .key_mode_press(state, ActionId::LibraryAddFolder),
        );

    library_drop_target(panel_col(p))
        .key("library-sidebar")
        .w(width)
        .min_w(f32::from(crate::preset::SIDEBAR_WIDTH_MIN))
        .shrink_by(0.0)
        .h_full()
        .min_h(0.0)
        .px(14.0)
        .py(if tight { 1.0 } else { 3.0 })
        .gap(if tight { 2.0 } else { 4.0 })
        .fill(if drop_hover { p.control_hover } else { p.panel })
        .border(
            if drop_hover { 2.0 } else { 1.0 },
            if drop_hover { p.deck_a } else { p.line },
        )
        .child(header)
        .child(divider(p))
        .child(
            col()
                .key("library-sidebar-sections")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(if tight { 6.0 } else { 10.0 })
                .scroll(ScrollSpec::default())
                .child(collection_section(state, p))
                .child(smart_crates_section(state, p))
                .child(crates_section(state, p))
                .child(imported_section(state, p))
                .child(folders_section(state, p)),
        )
}

pub(crate) fn sidebar_splitter(state: &State) -> El {
    let locale = state.settings.locale;
    let p = &state.active_palette;
    library_drop_target(el())
        .key("library-sidebar-splitter")
        .role("separator")
        .label(TextKey::LibraryResizeSidebar.text(locale))
        .w(6.0)
        .min_w(6.0)
        .shrink_by(0.0)
        .h_full()
        .center()
        .fill(Color::TRANSPARENT)
        .hover_fill(p.deck_a.alpha(0.22))
        .cursor(Cursor::ResizeColumn)
        .on_drag(|state: &mut State, drag: &mut Drag, _| match drag.phase {
            Phase::Down => {
                drag.data = state.effective_sidebar_width();
            }
            Phase::Move => {
                state.set_sidebar_width_live(drag.data + drag.dx);
            }
            Phase::Up => {
                state.set_sidebar_width_live(drag.data + drag.dx);
                state.commit_sidebar_width();
            }
        })
        .on_double_press(State::reset_sidebar_width)
        .child(el().w(2.0).h(36.0).radius(1.0).fill(p.line).inert())
}

#[cfg(test)]
mod tests {}
