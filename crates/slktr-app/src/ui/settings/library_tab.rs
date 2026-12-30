//! Library: folders, analysis, loading and maintenance.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::{SettingsTab, hairline, pane, section_title, setting_line};
use crate::ui::actions::choose_crate_folder;
use crate::ui::controls::{tiny_button, tiny_button_tx};
use crate::ui::theme::{Palette, TYPE_BUTTON_SMALL, TYPE_META, label};
use crate::ui::tooltip::{TooltipExt, tr};
use crate::{LibraryAction, State};
use rune::{El, col, row};
use slktr_core::tooltips::TooltipId;

const FOLDER_WORDS: &str = "folders add folder remove analysis analyze";
const LOADING_WORDS: &str = "loading double-click track deck";
const PLAYED_WORDS: &str = "clear played tracks library maintenance";
const RESET_WORDS: &str = "reset library maintenance";
pub(super) const KEYWORDS: &[&str] = &[FOLDER_WORDS, LOADING_WORDS, PLAYED_WORDS, RESET_WORDS];

/// How long folder track counts are kept before the library is counted again.
const RECOUNT_EVERY: Duration = Duration::from_secs(1);

/// When the counts were made, the library size and folders then, and one count per folder.
type Counts = (Instant, usize, Vec<PathBuf>, Vec<usize>);

thread_local! {
    static COUNTS: RefCell<Option<Counts>> = const { RefCell::new(None) };
}

/// Tracks under each library folder, in folder order.
fn folder_counts(state: &State) -> Vec<usize> {
    let library = &state.library;
    COUNTS.with_borrow_mut(|cache| {
        if let Some((at, total, folders, counts)) = cache
            && at.elapsed() < RECOUNT_EVERY
            && *total == library.entries.len()
            && *folders == library.folders
        {
            return counts.clone();
        }
        let counts: Vec<usize> = library
            .folders
            .iter()
            .map(|root| {
                library
                    .entries
                    .iter()
                    .filter(|entry| library.folder_includes(root, &entry.path))
                    .count()
            })
            .collect();
        *cache = Some((
            Instant::now(),
            library.entries.len(),
            library.folders.clone(),
            counts.clone(),
        ));
        counts
    })
}

fn heading(p: &Palette, title: &str) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(section_title(p, title))
        .child(hairline(p))
}

fn add_folder_row(p: &Palette) -> El {
    row().w_full().shrink_by(0.0).justify_end().child(
        tiny_button_tx(
            p,
            "settings-add-folder",
            "+ ADD FOLDER",
            false,
            p.green,
            |_, tx| choose_crate_folder(tx),
        )
        .px(8.0)
        .tooltip(TooltipId::LibraryAddFolder),
    )
}

fn folder_row(p: &Palette, index: usize, folder: PathBuf, tracks: usize) -> El {
    let path = folder.display().to_string();
    let noun = if tracks == 1 { "track" } else { "tracks" };
    row()
        .key(format!("settings-folder-{index}"))
        .w_full()
        .min_h(34.0)
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    label(&path, TYPE_BUTTON_SMALL, 500.0, p.muted)
                        .truncate()
                        .w_full(),
                )
                .child(label(
                    &format!("{tracks} {noun}"),
                    TYPE_META,
                    500.0,
                    p.muted,
                )),
        )
        .child(
            tiny_button(
                p,
                format!("settings-folder-remove-{index}"),
                "REMOVE",
                false,
                p.red,
                move |state| state.library_action(LibraryAction::RemoveFolder(folder.clone())),
            )
            .px(8.0)
            .label(format!("Remove folder {path}"))
            .text_tooltip(
                tr(
                    "Remove this folder from the library",
                    "Quitar esta carpeta de la biblioteca",
                ),
                Some(tr(
                    "The files stay on your disk.",
                    "Los archivos siguen en tu disco.",
                )),
            ),
        )
}

fn folders_section(state: &State, p: &Palette) -> El {
    let mut section = col()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(heading(p, "FOLDERS AND ANALYSIS"));
    if state.library.folders.is_empty() {
        section = section.child(label(
            "No folders yet. Press + ADD FOLDER.",
            TYPE_BUTTON_SMALL,
            500.0,
            p.muted,
        ));
    }
    let counts = folder_counts(state);
    for (index, (folder, tracks)) in state.library.folders.iter().zip(counts).enumerate() {
        section = section
            .child(folder_row(p, index, folder.clone(), tracks))
            .child(hairline(p));
    }
    let analyzing = state.bulk_analysis_active();
    section.child(
        setting_line(
            p,
            "Analyze the tracks in the library view",
            tiny_button(
                p,
                "settings-analyze",
                if analyzing { "CANCEL" } else { "ANALYZE" },
                analyzing,
                p.green,
                State::toggle_analysis,
            )
            .px(8.0)
            .tooltip(TooltipId::LibraryAnalyze),
        )
        // Stays the same element when a removed folder shifts it up.
        .key("settings-analyze-row"),
    )
}

fn loading_section(p: &Palette) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(heading(p, "LOADING"))
        .child(setting_line(
            p,
            "Double-click a track",
            label(
                "Loads an empty or paused deck",
                TYPE_BUTTON_SMALL,
                500.0,
                p.muted,
            ),
        ))
}

fn played_row(p: &Palette) -> El {
    setting_line(
        p,
        "Played tracks",
        tiny_button(
            p,
            "settings-clear-played",
            "CLEAR PLAYED",
            false,
            p.amber,
            State::clear_played,
        )
        .px(8.0)
        .tooltip(TooltipId::QueueClearPlayed),
    )
}

fn reset_row(state: &State, p: &Palette) -> El {
    if !state.settings_ui.reset_library_armed {
        return setting_line(
            p,
            "Reset library",
            tiny_button(
                p,
                "settings-reset-library",
                "RESET LIBRARY",
                false,
                p.red,
                |state| state.settings_ui.reset_library_armed = true,
            )
            .px(8.0)
            .tooltip(TooltipId::ResetLibrary),
        );
    }
    row()
        .w_full()
        .min_h(32.0)
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(
            label("RESET ALL LIBRARY DATA?", TYPE_META, 800.0, p.red)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            tiny_button(
                p,
                "settings-reset-library-confirm",
                "CONFIRM",
                true,
                p.red,
                |state| {
                    state.reset_library();
                    state.settings_ui.reset_library_armed = false;
                },
            )
            .px(6.0)
            .tooltip(TooltipId::ResetLibrary),
        )
        .child(
            tiny_button(
                p,
                "settings-reset-library-cancel",
                "CANCEL",
                false,
                p.muted,
                |state| state.settings_ui.reset_library_armed = false,
            )
            .px(5.0)
            .text_tooltip(tr("Keep the library", "Conservar la biblioteca"), None),
        )
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let shows = |words| state.settings_shows(SettingsTab::Library, words);
    let mut body = pane();
    if shows(FOLDER_WORDS) {
        body = body
            .child(add_folder_row(p))
            .child(folders_section(state, p));
    }
    if shows(LOADING_WORDS) {
        body = body.child(loading_section(p));
    }
    let played = shows(PLAYED_WORDS);
    let reset = shows(RESET_WORDS);
    if played || reset {
        body = body.child(heading(p, "LIBRARY MAINTENANCE"));
    }
    if played {
        body = body.child(played_row(p));
    }
    if reset {
        body = body.child(reset_row(state, p));
    }
    body
}
