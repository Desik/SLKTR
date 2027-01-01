//! Library: folders, analysis, health, loading and maintenance.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::{SettingsTab, hairline, pane, section_title, setting_line};
use crate::library_care::{ListKind, day_and_time};
use crate::transfer::Tab;
use crate::ui::actions::choose_crate_folder;
use crate::ui::controls::{tiny_button, tiny_button_tx};
use crate::ui::theme::{Palette, TYPE_BUTTON_SMALL, TYPE_META, label};
use crate::ui::tooltip::TooltipExt;
use crate::{PendingModal, State};
use rune::{Color, Cursor, El, col, el, row};
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_ui::button::button_face;

const FOLDER_WORDS: &str = "folders add folder remove analysis analyze";
const LOADING_WORDS: &str = "loading double-click track deck";
const HEALTH_WORDS: &str = "library health run scan last scan missing files empty unreadable \
    duplicate groups orphaned records stale artwork entries smart relink merge duplicates deep audio audit bandwidth";
const TRANSFER_WORDS: &str = "other dj programs import export rekordbox serato traktor engine dj \
    virtualdj apple music itunes m3u8 crates mirror merge";
const PLAYED_WORDS: &str = "clear played tracks library maintenance";
const RESET_WORDS: &str = "reset library maintenance";
pub(super) const KEYWORDS: &[&str] = &[
    FOLDER_WORDS,
    HEALTH_WORDS,
    TRANSFER_WORDS,
    LOADING_WORDS,
    PLAYED_WORDS,
    RESET_WORDS,
];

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

pub(super) fn heading(p: &Palette, title: &str) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(4.0)
        .child(heading_row(p, title, 17.0))
        .child(hairline(p))
}

pub(super) fn heading_row(p: &Palette, title: &str, height: f32) -> El {
    row()
        .w_full()
        .min_h(height)
        .items_center()
        .child(section_title(p, title))
}

fn compact_button(button: El) -> El {
    button
        .h(20.0)
        .px(8.0)
        .py(0.0)
        .shrink_by(0.0)
        .press_on_return()
}

/// Tinted before it is pressed: amber for actions that need care, red for ones that wipe data.
pub(super) fn warning_button(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    accent: Color,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    tinted_button(p, key, caption, accent).on_press(on_press)
}

/// A button that shows its accent before it is pressed. The caller adds the action.
pub(super) fn tinted_button(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    accent: Color,
) -> El {
    compact_button(button_face(p, key, caption, false, accent))
        .center()
        .fill(accent.alpha(0.14))
        .border(1.0, accent.alpha(0.7))
        .hover_fill(accent.alpha(0.28))
        .hover_border(accent)
        .child(label(caption, TYPE_BUTTON_SMALL, 750.0, accent).group_color(p.ink))
}

pub(super) fn disabled_during_job(button: El, busy: bool) -> El {
    if busy {
        button.disabled(true).focusable(false).opacity(0.5)
    } else {
        button
    }
}

pub(super) fn note(p: &Palette, message: &str) -> El {
    label(message, TYPE_META, 500.0, p.dim)
        .w_full()
        .shrink_by(0.0)
        .wrap()
}

fn folders_heading(locale: Locale, p: &Palette, paused: bool) -> El {
    let add = compact_button(tiny_button_tx(
        p,
        "settings-add-folder",
        TextKey::LibraryAddFolder.text(locale),
        false,
        p.green,
        |state, tx| choose_crate_folder(state.settings.locale, tx),
    ))
    .tooltip(TooltipId::LibraryAddFolder);
    col()
        .w_full()
        .gap(3.0)
        .child(
            heading_row(p, TextKey::LibraryFoldersAnalysis.text(locale), 20.0)
                .justify_between()
                .child(disabled_during_job(add, paused)),
        )
        .child(hairline(p))
}

fn folder_row(
    locale: Locale,
    p: &Palette,
    index: usize,
    folder: PathBuf,
    tracks: usize,
    paused: bool,
) -> El {
    let path = folder.display().to_string();
    let noun = if tracks == 1 {
        TextKey::LibraryTrack.text(locale)
    } else {
        TextKey::LibraryTracks.text(locale)
    };
    let remove = warning_button(
        p,
        format!("settings-folder-remove-{index}"),
        TextKey::LibraryRemoveFolderButton.text(locale),
        p.amber,
        move |state: &mut State| {
            state.ask(PendingModal::RemoveFolder(folder.clone()));
        },
    )
    .label(say::LibraryRemoveFolder { path: &path }.with(locale))
    .text_tooltip(
        TextKey::SettingsLibraryRemoveThisFolderFromTheLibrary.say(),
        Some(TextKey::SettingsLibraryTheFilesStayOnYourDisk.say()),
    );
    row()
        .key(format!("settings-folder-{index}"))
        .w_full()
        .min_h(31.0)
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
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
        .child(disabled_during_job(remove, paused))
}

fn folders_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let paused = state.library_writes_paused();
    let mut section = col()
        .w_full()
        .shrink_by(0.0)
        .child(folders_heading(locale, p, paused).mb(2.0));
    if state.library.folders.is_empty() {
        section = section.child(note(p, TextKey::LibraryFoldersEmpty.text(locale)).py(6.0));
    }
    let counts = folder_counts(state);
    for (index, (folder, tracks)) in state.library.folders.iter().zip(counts).enumerate() {
        section = section
            .child(folder_row(locale, p, index, folder.clone(), tracks, paused))
            .child(hairline(p));
    }
    let analyzing = state.bulk_analysis_active();
    section.child(
        setting_line(
            p,
            TextKey::LibraryAnalyzeHint.text(locale),
            disabled_during_job(
                compact_button(tiny_button(
                    p,
                    "settings-analyze",
                    if analyzing {
                        TextKey::CommonCancelButton.text(locale)
                    } else {
                        TextKey::LibraryAnalyze.text(locale)
                    },
                    analyzing,
                    p.green,
                    State::toggle_analysis,
                ))
                .tooltip(TooltipId::LibraryAnalyze),
                paused && !analyzing,
            ),
        )
        // Stays the same element when a removed folder shifts it up.
        .min_h(24.0)
        .key("settings-analyze-row"),
    )
}

pub(super) fn care_button(button: El, tooltip: TooltipId, busy: bool) -> El {
    disabled_during_job(compact_button(button).tooltip(tooltip), busy)
}

/// One result. It opens its list when there is something in it.
fn health_count(state: &State, p: &Palette, kind: ListKind, name: &'static str) -> El {
    let locale = state.settings.locale;
    let count = state.care_count(kind);
    let number = count.map_or_else(|| "–".into(), |count| count.to_string());
    let found = count.is_some_and(|count| count > 0);
    // Audit results are advice, so they stay neutral.
    let accent = if found && kind != ListKind::Audio {
        p.amber
    } else {
        p.muted
    };
    let cell = row()
        .min_h(18.0)
        .min_w(0.0)
        .items_center()
        .gap(6.0)
        .child(label(&number, TYPE_META, 700.0, accent).shrink_by(0.0));
    if !found {
        return cell.child(label(name, TYPE_META, 500.0, p.muted).min_w(0.0).truncate());
    }
    let link = row()
        .key(format!("settings-care-list-{kind:?}"))
        .role("button")
        .label(
            say::LibraryShowCount {
                count: number,
                name,
            }
            .with(locale),
        )
        .focusable(true)
        .press_on_return()
        .focus_border(p.focus_ring)
        .hover_group()
        .cursor(Cursor::Pointer)
        .shrink_by(0.0)
        .items_center()
        .gap(5.0)
        .on_press(move |state: &mut State| state.care_open_list(kind))
        .child(
            col()
                .child(label(name, TYPE_META, 500.0, p.ink))
                .child(el().w_full().h(1.0).fill(p.control_hover_line)),
        )
        .child(label("›", TYPE_BUTTON_SMALL, 700.0, accent).group_color(p.ink));
    cell.child(disabled_during_job(link, state.library_writes_paused()))
}

fn health_counts(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let duplicates = if state.care_count(ListKind::Duplicates) == Some(1) {
        TextKey::LibraryDuplicateGroup.text(locale)
    } else {
        TextKey::LibraryDuplicateGroups.text(locale)
    };
    let count = |kind, name| health_count(state, p, kind, name);
    col()
        .w_full()
        .mt(6.0)
        .child(
            row()
                .w_full()
                .child(count(ListKind::Missing, TextKey::LibraryMissingFiles.text(locale)).w(138.0))
                .child(
                    count(
                        ListKind::Unreadable,
                        TextKey::LibraryUnreadableFiles.text(locale),
                    )
                    .w(152.0),
                )
                .child(count(ListKind::Duplicates, duplicates).grow(1.0)),
        )
        .child(
            row()
                .w_full()
                .child(count(ListKind::Orphans, TextKey::LibraryOrphans.text(locale)).w(138.0))
                .child(
                    count(ListKind::Artwork, TextKey::LibraryStaleArtwork.text(locale)).grow(1.0),
                ),
        )
}

/// What the last audit found, or what an audit is for before the first one.
fn audit_line(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    match state.last_audit() {
        None => note(p, TextKey::LibraryAuditHint.text(locale)),
        Some(time) => {
            let name = if state.care_count(ListKind::Audio) == Some(1) {
                TextKey::LibraryBandwidthLimit.text(locale)
            } else {
                TextKey::LibraryBandwidthLimits.text(locale)
            };
            row()
                .w_full()
                .items_center()
                .child(health_count(state, p, ListKind::Audio, name).grow(1.0))
                .child(
                    label(
                        &say::LibraryLastAudit {
                            time: day_and_time(locale, time),
                        }
                        .with(locale),
                        TYPE_META,
                        500.0,
                        p.dim,
                    )
                    .shrink_by(0.0),
                )
        }
    }
}

fn health_section(state: &State, p: &Palette, busy: bool) -> El {
    let locale = state.settings.locale;
    let last_scan = match state.care.last_scan.as_str() {
        "" => TextKey::LibraryNeverScanned.text(locale).to_owned(),
        time => say::LibraryLastScan {
            time: day_and_time(locale, time),
        }
        .with(locale),
    };
    col()
        .key("settings-library-health")
        .w_full()
        .shrink_by(0.0)
        .child(
            heading_row(p, TextKey::LibraryHealth.text(locale), 20.0)
                .gap(8.0)
                .child(el().grow(1.0))
                .child(
                    label(&last_scan, TYPE_META, 500.0, p.dim)
                        .min_w(0.0)
                        .truncate()
                        .mr(14.0),
                )
                .child(care_button(
                    tiny_button(
                        p,
                        "settings-care-scan",
                        TextKey::LibraryRunScan.text(locale),
                        false,
                        p.green,
                        State::care_scan,
                    ),
                    TooltipId::CareScan,
                    busy,
                )),
        )
        .child(hairline(p).mt(3.0))
        .child(health_counts(state, p))
        .child(
            row()
                .w_full()
                .mt(6.0)
                .gap(6.0)
                .flex_wrap()
                .justify_end()
                .child(care_button(
                    tiny_button_tx(
                        p,
                        "settings-care-relink",
                        TextKey::LibrarySmartRelink.text(locale),
                        false,
                        p.green,
                        State::care_relink,
                    ),
                    TooltipId::CareRelink,
                    busy,
                ))
                .child(care_button(
                    tiny_button(
                        p,
                        "settings-care-merge",
                        TextKey::LibraryMergeDuplicates.text(locale),
                        false,
                        p.amber,
                        State::care_merge,
                    ),
                    TooltipId::CareMerge,
                    busy,
                ))
                .child(care_button(
                    tiny_button(
                        p,
                        "settings-care-audit",
                        if state.care.auditing {
                            TextKey::LibraryStopAudit.text(locale)
                        } else {
                            TextKey::LibraryDeepAudit.text(locale)
                        },
                        state.care.auditing,
                        p.green,
                        State::care_audit,
                    ),
                    TooltipId::CareAudit,
                    busy && !state.care.auditing,
                )),
        )
        .child(audit_line(state, p).mt(3.0))
}

fn transfer_section(locale: Locale, p: &Palette) -> El {
    let open = |key, caption, tab, tooltip| {
        compact_button(tiny_button(p, key, caption, false, p.green, move |state| {
            state.open_transfer(tab);
        }))
        .tooltip(tooltip)
    };
    col()
        .w_full()
        .shrink_by(0.0)
        .child(heading(p, TextKey::LibraryOtherPrograms.text(locale)))
        .child(
            setting_line(
                p,
                TextKey::LibraryTransferHint.text(locale),
                row()
                    .gap(6.0)
                    .child(open(
                        "settings-import",
                        TextKey::LibraryImportDialogButton.text(locale),
                        Tab::Import,
                        TooltipId::TransferOpen,
                    ))
                    .child(open(
                        "settings-export",
                        TextKey::LibraryExportDialogButton.text(locale),
                        Tab::Export,
                        TooltipId::TransferExport,
                    )),
            )
            .min_h(30.0),
        )
}

fn loading_section(locale: Locale, p: &Palette) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .child(heading(p, TextKey::LibraryLoading.text(locale)))
        .child(
            setting_line(
                p,
                TextKey::LibraryDoubleClick.text(locale),
                label(
                    TextKey::LibraryLoadIdle.text(locale),
                    TYPE_BUTTON_SMALL,
                    500.0,
                    p.muted,
                ),
            )
            .min_h(24.0),
        )
}

fn played_row(locale: Locale, p: &Palette, paused: bool) -> El {
    setting_line(
        p,
        TextKey::LibraryPlayedTracks.text(locale),
        disabled_during_job(
            warning_button(
                p,
                "settings-clear-played",
                TextKey::LibraryClearPlayed.text(locale),
                p.red,
                |state: &mut State| state.ask(PendingModal::ClearPlayed),
            )
            .tooltip(TooltipId::QueueClearPlayed),
            paused,
        ),
    )
    .min_h(36.0)
}

fn reset_row(locale: Locale, p: &Palette, busy: bool) -> El {
    row()
        .w_full()
        .min_h(36.0)
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(label(
                    TextKey::LibraryReset.text(locale),
                    TYPE_BUTTON_SMALL,
                    500.0,
                    p.muted,
                ))
                .child(note(p, TextKey::LibraryBackupBeforeReset.text(locale))),
        )
        .child(disabled_during_job(
            warning_button(
                p,
                "settings-reset-library",
                TextKey::LibraryResetButton.text(locale),
                p.red,
                |state: &mut State| state.ask(PendingModal::ResetLibrary),
            )
            .tooltip(TooltipId::ResetLibrary),
            busy,
        ))
}

/// What the last library job did. Both pages show it, since one job pauses the buttons on each.
pub(super) fn care_status(state: &State, p: &Palette) -> Option<El> {
    (!state.care.status.is_empty()).then(|| {
        label(
            state.care.status.get(state.settings.locale),
            TYPE_META,
            500.0,
            if state.care.failed { p.red } else { p.muted },
        )
        .w_full()
        .shrink_by(0.0)
        .wrap()
        .key("settings-care-status")
    })
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let shows = |words| state.settings_shows(SettingsTab::Library, words);
    let busy = state.library_job_busy();
    let health = shows(HEALTH_WORDS);
    let mut body = pane().gap(12.0);
    if shows(FOLDER_WORDS) {
        body = body.child(folders_section(state, p));
    }
    if health {
        body = body.child(health_section(state, p, busy));
    }
    if health {
        body = body.children(care_status(state, p));
    }
    if shows(TRANSFER_WORDS) {
        body = body.child(transfer_section(locale, p));
    }
    if shows(LOADING_WORDS) {
        body = body.child(loading_section(locale, p));
    }
    let played = shows(PLAYED_WORDS);
    let reset = shows(RESET_WORDS);
    if played || reset {
        body = body.child(
            col()
                .w_full()
                .shrink_by(0.0)
                .child(heading(p, TextKey::LibraryMaintenance.text(locale)))
                .children(played.then(|| played_row(locale, p, state.library_writes_paused())))
                .children(reset.then(|| reset_row(locale, p, busy))),
        );
    }
    body
}
