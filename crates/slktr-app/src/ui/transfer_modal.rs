//! The IMPORT AND EXPORT window. What it does is in [`crate::transfer`].

use super::export_modal::{
    NAME_W, PAD, Tone, WIDTH, button, file_row, footer_note, line, rule, spacer,
};
use super::settings::SettingsTab;
use super::smart_crate_modal::editor_overlay;
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META, TYPE_PANEL_TITLE, label,
    mono,
};
use super::tooltip::{TooltipExt, tr};
use crate::State;
use crate::library_care::day_and_time;
use crate::recording::local_time;
use crate::transfer::words::{self, number, pick, program};
use crate::transfer::{
    CrateId, CueCounts, Exported, Failure, Import, Imported, ListKind, Listing, Plan, Review,
    Setup, Source, Tab, Transfer, View,
};
use rune::{Color, Cursor, El, GrowthSpec, ScrollSpec, Tx, col, el, row};
use slktr_core::exchange::{
    ExchangeFormat, ExportTarget, ImportMode, MarkOutcome, MarkResult, RemovalBlock, SourceStatus,
    TrackAction, Warnings,
};
use slktr_core::i18n::TextKey;
use slktr_core::i18n::reason;
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_ui::badge::{Badge, badge};
use slktr_ui::button::{TextButton, TextButtonColors, text_button};
use slktr_ui::scrollbar::{ScrollBarState, with_scroll_bar_keyed};
use std::borrow::Cow;
use std::path::Path;

#[path = "transfer_usb.rs"]
mod usb_ui;

use crate::transfer::usb::ExportTo;

const SOURCE_H: f32 = 43.0;
const TRACK_H: f32 = 37.0;
const TRACKS_SHOWN: f32 = 8.0;
const NOTE_H: f32 = 19.0;
const CRATE_H: f32 = 26.0;
const CRATES_SHOWN: f32 = 5.0;
/// The card without its body, and the space around it.
const AROUND: f32 = 170.0;
/// Notes on the page itself. More are behind a link.
const NOTES_SHOWN: usize = 2;

/// The palette and language of one frame.
#[derive(Clone, Copy)]
struct Look<'a> {
    p: &'a Palette,
    locale: Locale,
}

impl Look<'_> {
    fn t<'t>(&self, en: &'t str, es: &'t str) -> &'t str {
        pick(self.locale, en, es)
    }

    fn n(&self, count: usize) -> String {
        number(self.locale, count)
    }

    fn text(&self, text: &str, color: Color) -> El {
        label(text, TYPE_BUTTON_SMALL, 500.0, color)
            .wrap()
            .w_full()
            .shrink_by(0.0)
    }
}

// ── Parts ─────────────────────────────────────────────────────────────────────────────────

/// A title over a line, with something at its end.
fn heading(p: &Palette, title: &str, end: Option<El>) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .child(
            row()
                .w_full()
                .h(28.0)
                .items_center()
                .justify_between()
                .child(label(title, TYPE_META, 750.0, p.muted))
                .children(end),
        )
        .child(rule(p))
}

fn small_button(p: &Palette, key: String, caption: &str, tone: Tone) -> El {
    button(p, "transfer-small", caption, tone)
        .key(key)
        .h(22.0)
        .min_h(22.0)
}

/// One choice of a row.
fn choice(p: &Palette, key: String, caption: &str, name: &str, on: bool, disabled: bool) -> El {
    text_button(
        TextButton {
            label: format!("{name}: {caption}"),
            height: Some(22.0),
            min_height: Some(22.0),
            pad_x: 9.0,
            font: TYPE_META,
            weight: 750.0,
            checked: Some(on),
            shrink: false,
            press_on_return: true,
            disabled,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: if on { p.control_hover } else { p.well },
            border: Some(if on { p.muted } else { p.line }),
            ink: if on { p.ink } else { p.muted },
            hover_fill: Some(if on { p.control_hover } else { p.panel_hi }),
            hover_border: Some(p.control_hover_line),
            press_fill: None,
        },
    )
}

fn choices(items: impl IntoIterator<Item = El>) -> El {
    row().shrink_by(0.0).gap(3.0).children(items)
}

fn amber_box(p: &Palette, key: &'static str, text: &str, control: Option<El>) -> El {
    row()
        .key(key)
        .role("alert")
        .w_full()
        .mt(8.0)
        .px(10.0)
        .py(7.0)
        .gap(10.0)
        .items_center()
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.amber.alpha(0.12))
        .border(1.0, p.amber.alpha(0.55))
        .child(
            label(text, TYPE_BUTTON_SMALL, 700.0, p.amber)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
        .children(control)
}

/// Underlined words with an arrow, for what opens a list.
fn link(p: &Palette, key: String, text: &str, color: Color, name: String) -> El {
    row()
        .key(key)
        .role("button")
        .label(name)
        .focusable(true)
        .press_on_return()
        .focus_border(p.focus_ring)
        .hover_group()
        .cursor(Cursor::Pointer)
        .shrink_by(0.0)
        .items_center()
        .gap(5.0)
        .child(
            col()
                .child(label(text, TYPE_BUTTON_SMALL, 500.0, p.ink))
                .child(el().w_full().h(1.0).fill(p.control_hover_line)),
        )
        .child(label("›", TYPE_BUTTON_SMALL, 700.0, color).group_color(p.ink))
}

/// A body that scrolls when the window is too low for it.
fn tall(state: &State, scroll: &ScrollBarState, height: f32, content: El) -> El {
    let room = (state.window_size()[1] - AROUND).max(200.0);
    if height <= room {
        return content;
    }
    let p = &state.active_palette;
    with_scroll_bar_keyed::<State>(
        "transfer-page",
        p,
        scroll,
        "transfer-page",
        TextKey::UiImportAndExportScrollBar.text(state.settings.locale),
        col()
            .key("transfer-page")
            .w_full()
            .h(room)
            .min_h(0.0)
            .pr(12.0)
            .scroll(ScrollSpec::default())
            .child(content),
    )
}

// ── Import page ───────────────────────────────────────────────────────────────────────────

fn day(unix_ms: Option<u64>) -> Option<String> {
    let stamp = local_time::stamp(unix_ms? / 1000)?;
    Some(stamp.split_once(' ')?.0.to_owned())
}

fn source_row(look: Look, name: &str, detail: &str, end: impl IntoIterator<Item = El>) -> El {
    let p = look.p;
    col()
        .w_full()
        .h(SOURCE_H)
        .shrink_by(0.0)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .items_center()
                .gap(8.0)
                .child(
                    col()
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0)
                        .child(label(name, TYPE_BUTTON_SMALL, 700.0, p.ink).truncate())
                        .child(
                            label(detail, TYPE_META, 500.0, p.muted)
                                .truncate()
                                .w_full()
                                .dynamic_tooltip(detail.to_owned(), None),
                        ),
                )
                .children(end),
        )
        .child(rule(p))
}

fn review_button(look: Look, key: String, format: ExchangeFormat, path: &Path, tone: Tone) -> El {
    let locale = look.locale;
    let path = path.to_owned();
    small_button(look.p, key, TextKey::TransferReview.text(look.locale), tone)
        .label(TextKey::UiReview.with(
            locale,
            &[(program(look.locale, format)), &path.display().to_string()],
        ))
        .tooltip(TooltipId::TransferReview)
        .on_press(move |state: &mut State| state.import_source(format, path.clone(), false))
}

fn status_badge(look: Look, status: SourceStatus) -> El {
    let p = look.p;
    let (caption, color) = match status {
        SourceStatus::Updated => (TextKey::TransferSourceUpdated.text(look.locale), p.green),
        SourceStatus::Unchanged => (TextKey::TransferNoChanges.text(look.locale), p.muted),
        SourceStatus::NotFound => (TextKey::TransferNotFound.text(look.locale), p.amber),
        SourceStatus::NotChecked => (TextKey::TransferNotChecked.text(look.locale), p.muted),
    };
    badge(
        p,
        Badge {
            weight: 700.0,
            pad_x: 6.0,
            pad_y: 2.0,
            shrink: false,
            ..Badge::tinted(caption, color, 0.14, 0.0)
        },
    )
}

fn import_page(state: &State, look: Look) -> El {
    let p = look.p;
    let transfer = &state.transfer;
    let mut page = col().w_full().shrink_by(0.0);
    let mut height = 28.0;
    let before = &transfer.sources;
    if !before.is_empty() {
        let checked = if transfer.searching {
            TextKey::TransferChecking.text(look.locale)
        } else {
            TextKey::TransferCheckedJustNow.text(look.locale)
        };
        page = page.child(heading(
            p,
            TextKey::TransferImportedBefore.text(look.locale),
            Some(label(checked, TYPE_META, 500.0, p.muted)),
        ));
        height += 28.0 + SOURCE_H * before.len() as f32;
    }
    for (index, source) in before.iter().enumerate() {
        let status = source.status;
        let mut detail = source.path.display().to_string();
        if let Some(day) = day(source.imported) {
            detail.push_str(&format!(
                " · {} {day}",
                TextKey::TransferImported.text(look.locale)
            ));
        }
        let (format, path) = (source.format, source.path.clone());
        let updated = status == Some(SourceStatus::Updated);
        let mut end: Vec<El> = status
            .map(|status| status_badge(look, status))
            .into_iter()
            .collect();
        if status.is_some_and(|status| status != SourceStatus::NotFound) {
            end.push(review_button(
                look,
                format!("transfer-review-{index}"),
                format,
                &path,
                Tone::Plain,
            ));
        }
        if updated {
            end.push(
                small_button(
                    p,
                    format!("transfer-reimport-{index}"),
                    TextKey::TransferReImport.text(look.locale),
                    Tone::Primary,
                )
                .tooltip(TooltipId::TransferReimport)
                .on_press(move |state: &mut State| {
                    state.import_source(format, path.clone(), true);
                }),
            );
        }
        page = page.child(source_row(look, program(look.locale, format), &detail, end));
    }
    let again = small_button(
        p,
        "transfer-search".into(),
        TextKey::TransferSearchAgain.text(look.locale),
        Tone::Plain,
    )
    .tooltip(TooltipId::TransferSearch);
    let again = if transfer.searching {
        again.disabled(true).opacity(0.4)
    } else {
        again.on_press(State::search_libraries)
    };
    page = page.child(heading(
        p,
        TextKey::TransferFoundOnThisComputer.text(look.locale),
        Some(again),
    ));
    let found = transfer.new_libraries();
    height += SOURCE_H * found.len() as f32;
    for (index, library) in found.iter().enumerate() {
        let mut detail = library.path.display().to_string();
        if let Some(day) = day(library.modified_unix_ms) {
            detail.push_str(&format!(
                " · {} {day}",
                TextKey::TransferChanged.text(look.locale)
            ));
        }
        let end = match library.blocked {
            Some(reason) => label(
                words::blocked(look.locale, reason),
                TYPE_META,
                600.0,
                p.amber,
            )
            .shrink_by(0.0),
            None => review_button(
                look,
                format!("transfer-found-{index}"),
                library.format,
                &library.path,
                Tone::Primary,
            ),
        };
        page = page.child(source_row(
            look,
            program(look.locale, library.format),
            &detail,
            [end],
        ));
    }
    if found.is_empty() {
        height += 90.0;
        let (title, detail) = if transfer.searching || transfer.detection.is_none() {
            (TextKey::TransferSearching.text(look.locale), "")
        } else {
            (
                TextKey::TransferNoOtherLibrariesFound.text(look.locale),
                TextKey::TransferChooseTheFileOrFolderOfYour.text(look.locale),
            )
        };
        page = page.child(
            col()
                .w_full()
                .h(90.0)
                .shrink_by(0.0)
                .center()
                .gap(6.0)
                .child(label(title, TYPE_BUTTON, 700.0, p.ink))
                .child(label(detail, TYPE_META, 500.0, p.muted)),
        );
    }
    let mut notes = Vec::new();
    if let Some(detection) = &transfer.detection {
        let drives: Vec<_> = detection
            .unanswered
            .iter()
            .map(|drive| drive.display().to_string())
            .collect();
        if !drives.is_empty() {
            let list = drives.join(", ");
            notes.push(pick(
                look.locale,
                format!("No answer from {list}."),
                format!("Sin respuesta de {list}."),
            ));
        }
        if detection.drives_unknown {
            notes.push(
                TextKey::TransferSlktrCouldNotSeeWhichDrivesThere
                    .text(look.locale)
                    .into(),
            );
        }
    }
    notes.extend(
        transfer
            .notice
            .iter()
            .map(|notice| words::notice(look.locale, notice)),
    );
    for note in notes {
        height += 32.0;
        page = page.child(look.text(&note, p.amber).key("transfer-note").pt(9.0));
    }
    tall(state, &transfer.page_scroll, height, page)
}

fn close_button(look: Look) -> El {
    button(
        look.p,
        "transfer-close",
        TextKey::TransferClose.text(look.locale),
        Tone::Plain,
    )
    .tooltip(TooltipId::TransferClose)
    .on_press(State::close_editor)
}

fn import_page_footer(look: Look) -> El {
    let p = look.p;
    bar()
        .child(footer_note(
            TextKey::TransferAnotherPlace.text(look.locale),
            p.muted,
        ))
        .child(
            button(
                p,
                "transfer-file",
                TextKey::TransferChooseFile.text(look.locale),
                Tone::Plain,
            )
            .tooltip(TooltipId::TransferFile)
            .on_press(|state: &mut State, tx: &mut Tx| state.choose_import_file(tx)),
        )
        .child(
            button(
                p,
                "transfer-folder",
                TextKey::TransferChooseFolder.text(look.locale),
                Tone::Plain,
            )
            .tooltip(TooltipId::TransferFolder)
            .on_press(|state: &mut State, tx: &mut Tx| state.choose_import_folder(tx)),
        )
        .child(close_button(look))
}

fn bar() -> El {
    row().w_full().items_center().gap(8.0)
}

// ── Review ────────────────────────────────────────────────────────────────────────────────

/// One number of the review. It opens its list when there is something in it.
fn figure(look: Look, count: usize, name: &str, color: Color, list: Option<ListKind>) -> El {
    let locale = look.locale;
    let p = look.p;
    let color = if count == 0 { p.muted } else { color };
    let cell = row()
        .w_frac(1.0 / 3.0)
        .h(22.0)
        .items_center()
        .gap(6.0)
        .child(label(&look.n(count), TYPE_BUTTON_SMALL, 700.0, color).shrink_by(0.0));
    match list.filter(|_| count > 0) {
        Some(kind) => cell.child(
            link(
                p,
                format!("transfer-list-{kind:?}"),
                name,
                color,
                TextKey::LibraryShowCount.with(locale, &[&count.to_string(), name]),
            )
            .on_press(move |state: &mut State| state.show_import_tracks(kind)),
        ),
        None => cell.child(label(name, TYPE_BUTTON_SMALL, 500.0, p.muted).truncate()),
    }
}

fn figures(items: Vec<El>) -> El {
    row()
        .w_full()
        .shrink_by(0.0)
        .flex_wrap()
        .pt(6.0)
        .pb(3.0)
        .children(items)
}

fn removal_box(look: Look, review: &Review, name: &str) -> El {
    let p = look.p;
    let summary = &review.summary;
    let big = |count: usize, of: String| {
        col()
            .child(label(&look.n(count), 17.0, 750.0, p.red))
            .child(label(&of, TYPE_META, 500.0, p.muted))
    };
    let of = |all: usize, en: &str, es: &str| {
        format!(
            "{} {} {}",
            TextKey::TransferOf.text(look.locale),
            look.n(all),
            look.t(en, es)
        )
    };
    let see = small_button(
        p,
        "transfer-list-Gone".into(),
        TextKey::TransferSeeTracks.text(look.locale),
        Tone::Plain,
    )
    .on_press(|state: &mut State| state.show_import_tracks(ListKind::Gone));
    col()
        .key("transfer-removes")
        .w_full()
        .mt(6.0)
        .px(12.0)
        .py(8.0)
        .gap(5.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.red.alpha(0.10))
        .border(1.0, p.red.alpha(0.55))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(label(
                    TextKey::TransferRemovesFromSlktr.text(look.locale),
                    TYPE_BUTTON_SMALL,
                    750.0,
                    p.red,
                ))
                .child(see),
        )
        .child(
            row()
                .gap(28.0)
                .child(big(
                    summary.removed,
                    of(summary.owned_tracks, "tracks", "pistas"),
                ))
                .child(big(
                    summary.entries_removed,
                    of(
                        summary.owned_entries,
                        "playlist entries",
                        "entradas de listas",
                    ),
                ))
                .child(big(
                    summary.playlists_removed,
                    TextKey::TransferPlaylists.text(look.locale).into(),
                )),
        )
        .child(look.text(
            &pick(
                look.locale,
                format!("Of what came from {name}. Your music files stay on your disk."),
                format!("De lo que vino de {name}. Tus archivos de música se quedan en el disco."),
            ),
            p.muted,
        ))
}

/// The first notes, and a link to the others.
fn notes(look: Look, warnings: &Warnings) -> Option<El> {
    if warnings.is_empty() {
        return None;
    }
    let p = look.p;
    let all: Vec<_> = warnings.iter().collect();
    let mut list = col()
        .w_full()
        .shrink_by(0.0)
        .child(heading(p, TextKey::TransferNotes.text(look.locale), None).mb(5.0));
    // A link to a single note would take the same line.
    let shown = if all.len() == NOTES_SHOWN + 1 {
        all.len()
    } else {
        NOTES_SHOWN
    };
    for note in all.iter().take(shown) {
        list = list.child(note_line(look, note));
    }
    let more = all.len().saturating_sub(shown);
    if more > 0 {
        let text = pick(
            look.locale,
            format!("{more} more notes"),
            format!("{more} notas más"),
        );
        list = list.child(
            row().h(NOTE_H).items_center().child(
                link(p, "transfer-notes".into(), &text, p.amber, text.clone())
                    .on_press(|state: &mut State| state.show_import_notes()),
            ),
        );
    }
    Some(list)
}

fn note_line(look: Look, warning: &slktr_core::exchange::Warning) -> El {
    row()
        .w_full()
        .h(NOTE_H)
        .shrink_by(0.0)
        .items_center()
        .child(
            label(
                &words::warning(look.locale, warning),
                TYPE_BUTTON_SMALL,
                500.0,
                look.p.amber,
            )
            .truncate()
            .min_w(0.0)
            .dynamic_tooltip(words::whole_warning(look.locale, warning), None),
        )
}

fn review_page(state: &State, look: Look, import: &Import, review: &Review) -> El {
    let p = look.p;
    let summary = &review.summary;
    let format = import.source.as_ref().map(|source| source.format);
    let name = format.map_or("", |format| words::source(look.locale, format));
    let mirror = import.mode == ImportMode::Mirror;
    let mode = |caption, mode| {
        let disabled = mode == ImportMode::Mirror && !review.complete;
        let face = choice(
            p,
            format!("transfer-{mode:?}"),
            caption,
            TextKey::TransferMode.text(look.locale),
            import.mode == mode,
            disabled,
        )
        .tooltip(if mode == ImportMode::Merge {
            TooltipId::TransferMerge
        } else {
            TooltipId::TransferMirror
        });
        if disabled || import.mode == mode {
            face
        } else {
            face.on_press(move |state: &mut State| state.set_import_mode(mode))
        }
    };
    let explain = if mirror {
        pick(
            look.locale,
            format!("Also removes what {name} no longer has."),
            format!("También quita lo que ya no está en {name}."),
        )
    } else {
        TextKey::TransferAddsAndUpdatesRemovesNothing
            .text(look.locale)
            .into()
    };
    let mut height = 290.0;
    let mut page = col().w_full().shrink_by(0.0).pt(4.0).child(line(
        p,
        TextKey::TransferMode.text(look.locale),
        choices([
            mode("MERGE", ImportMode::Merge),
            mode("MIRROR", ImportMode::Mirror),
        ]),
        Some((&explain, p.muted)),
    ));
    if let Some((hosts, count)) = &import.network {
        let answer = |caption, open: bool| {
            choice(
                p,
                format!("transfer-network-{open}"),
                caption,
                TextKey::TransferNetwork.text(look.locale),
                import.open_network == open,
                false,
            )
            .tooltip(TooltipId::TransferNetwork)
            .on_press(move |state: &mut State| state.set_open_network(open))
        };
        let list = hosts.join(", ");
        let tracks = words::tracks(look.locale, *count);
        let one = *count == 1;
        let text = pick(
            look.locale,
            format!(
                "{tracks} {} on the network: {list}.",
                if one { "is" } else { "are" }
            ),
            format!(
                "{tracks} {} en la red: {list}.",
                if one { "está" } else { "están" }
            ),
        );
        height += 46.0;
        page = page.child(amber_box(
            p,
            "transfer-network",
            &text,
            Some(choices([
                answer(TextKey::TransferLeaveOut.text(look.locale), false),
                answer(TextKey::TransferOpenThem.text(look.locale), true),
            ])),
        ));
    }
    let problem = if !review.complete {
        Some(TextKey::TransferPartOfThisLibraryCouldNotBe.text(look.locale))
    } else if review.block == Some(RemovalBlock::EmptySource) {
        Some(TextKey::TransferTheSourceIsEmptyNowMirrorIs.text(look.locale))
    } else {
        None
    };
    if let Some(problem) = problem {
        height += 40.0;
        page = page.child(amber_box(p, "transfer-incomplete", problem, None));
    }
    if review.removes() {
        height += 105.0;
        page = page.child(removal_box(look, review, name));
    }
    let more = [
        (
            summary.duplicates,
            TextKey::TransferDuplicates.text(look.locale),
            p.muted,
            ListKind::Duplicates,
        ),
        (
            summary.missing,
            TextKey::TransferMissingFiles.text(look.locale),
            p.amber,
            ListKind::Missing,
        ),
        (
            summary.unsupported,
            TextKey::TransferNotSupported.text(look.locale),
            p.amber,
            ListKind::Unsupported,
        ),
        (
            summary.kept_details,
            TextKey::TransferKeepYourOwnEdits.text(look.locale),
            p.muted,
            ListKind::OwnEdits,
        ),
    ];
    let list = |count, name, color, kind| figure(look, count, name, color, Some(kind));
    let mut tracks = vec![
        list(
            summary.added,
            TextKey::TransferNew.text(look.locale),
            p.green,
            ListKind::New,
        ),
        list(
            summary.updated,
            TextKey::TransferUpdated.text(look.locale),
            p.green,
            ListKind::Updated,
        ),
        list(
            summary.unchanged,
            TextKey::TransferUnchanged.text(look.locale),
            p.muted,
            ListKind::Unchanged,
        ),
    ];
    tracks.extend(more.map(|(count, name, color, kind)| list(count, name, color, kind)));
    page = page
        .child(heading(p, TextKey::TransferTracks.text(look.locale), None))
        .child(figures(tracks))
        .child(heading(
            p,
            TextKey::TransferPlaylists2.text(look.locale),
            None,
        ))
        .child(figures(vec![
            figure(
                look,
                summary.playlists_added,
                TextKey::TransferNew.text(look.locale),
                p.green,
                None,
            ),
            figure(
                look,
                summary.playlists_changed,
                TextKey::TransferUpdated.text(look.locale),
                p.green,
                None,
            ),
        ]))
        .children(notes(look, &review.warnings));
    if let Some(notice) = &import.notice {
        height += 40.0;
        page = page.child(amber_box(
            p,
            "transfer-notice",
            &words::notice(look.locale, notice),
            None,
        ));
    }
    tall(state, &state.transfer.page_scroll, height, page)
}

fn review_footer(look: Look, import: &Import, review: &Review) -> El {
    let p = look.p;
    let summary = &review.summary;
    let go = if !review.removes() {
        button(
            p,
            "transfer-import",
            TextKey::TransferImport.text(look.locale),
            Tone::Primary,
        )
    } else {
        let start = TextKey::TransferImportAndRemove.text(look.locale);
        let caption = if review.large {
            format!("{start}...")
        } else if summary.removed > 0 {
            format!("{start} {}", look.n(summary.removed))
        } else if summary.entries_removed > 0 {
            let what = words::entries(look.locale, summary.entries_removed);
            format!("{start} {}", what.to_uppercase())
        } else {
            let what = words::playlists(look.locale, summary.playlists_removed);
            format!("{start} {}", what.to_uppercase())
        };
        button(p, "transfer-import", &caption, Tone::Danger)
    }
    .tooltip(TooltipId::TransferImport);
    let wait = import.checking || review.block.is_some();
    let go = if wait {
        go.disabled(true).opacity(0.4)
    } else {
        go.on_press(State::confirm_import)
    };
    let note = if import.checking {
        TextKey::TransferChecking2.text(look.locale)
    } else {
        TextKey::TransferSlktrSavesABackupFirst.text(look.locale)
    };
    bar()
        .child(footer_note(note, p.muted))
        .child(cancel_button(look).on_press(State::leave_transfer_view))
        .child(go)
}

fn cancel_button(look: Look) -> El {
    button(
        look.p,
        "transfer-cancel",
        TextKey::TransferCancel.text(look.locale),
        Tone::Plain,
    )
    .tooltip(TooltipId::TransferCancel)
}

fn back_button(look: Look) -> El {
    button(
        look.p,
        "transfer-back",
        TextKey::TransferBack.text(look.locale),
        Tone::Primary,
    )
    .autofocus()
    .on_press(|state: &mut State| {
        state.transfer_back();
    })
}

/// A source can have tens of thousands of tracks, so only visible rows are built.
fn track_list(state: &State, look: Look, list: &Listing) -> El {
    let p = look.p;
    let height = (list.rows.len() as f32).min(TRACKS_SHOWN) * TRACK_H;
    let rows = col()
        .key("transfer-tracks")
        .label(TextKey::TransferTracksAccessible.text(look.locale))
        .focusable(true)
        .focus_border(p.focus_ring)
        .w_full()
        .h(height)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .key("transfer-tracks-rows")
                .w_full()
                .min_w(0.0)
                .growth(GrowthSpec::default())
                .virtual_rows::<State>(
                    list.rows.len(),
                    TRACK_H,
                    |_, index| Cow::Owned(format!("transfer-track-{index}")),
                    track_row,
                )
                .virtual_rows_version(list.rows.len() as u64),
        );
    col()
        .w_full()
        .shrink_by(0.0)
        .child(
            row()
                .w_full()
                .h(27.0)
                .items_center()
                .child(
                    label(
                        TextKey::TransferTrack.text(look.locale),
                        TYPE_META,
                        750.0,
                        p.muted,
                    )
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(
                    label(
                        TextKey::TransferWhatHappens.text(look.locale),
                        TYPE_META,
                        750.0,
                        p.muted,
                    )
                    .w(OUTCOME_W),
                ),
        )
        .child(rule(p))
        .child(with_scroll_bar_keyed::<State>(
            "transfer-tracks",
            p,
            &state.transfer.list_scroll,
            "transfer-tracks",
            TextKey::CareTrackScrollbar.text(state.settings.locale),
            rows,
        ))
}

const OUTCOME_W: f32 = 222.0;

fn track_row(state: &State, index: usize) -> El {
    let p = &state.active_palette;
    let empty = || el().h(TRACK_H);
    let View::Tracks(list) = &state.transfer.view else {
        return empty();
    };
    let review = state
        .transfer
        .import
        .as_ref()
        .and_then(|import| import.review.as_ref());
    let Some(change) = review.and_then(|review| review.changes.get(*list.rows.get(index)?)) else {
        return empty();
    };
    let folder = change
        .path
        .parent()
        .map(|folder| folder.display().to_string())
        .unwrap_or_default();
    let color = match change.action {
        TrackAction::Remove => p.red,
        TrackAction::Keep(_) | TrackAction::Add => p.green,
        _ if change.missing => p.amber,
        _ => p.muted,
    };
    let what = words::outcome(state.settings.locale, list.kind, change);
    col()
        .w_full()
        .h(TRACK_H)
        .pr(14.0)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0)
                        .pr(12.0)
                        .child(label(&change.title, TYPE_BUTTON_SMALL, 700.0, p.ink).truncate())
                        .child(label(&folder, TYPE_META, 500.0, p.muted).truncate()),
                )
                .child(
                    label(&what, TYPE_META, 500.0, color)
                        .w(OUTCOME_W - 14.0)
                        .truncate()
                        .dynamic_tooltip(what.clone(), None),
                ),
        )
        .child(rule(p))
}

fn notes_page(look: Look, warnings: &Warnings) -> El {
    col().w_full().shrink_by(0.0).pt(9.0).gap(7.0).children(
        warnings
            .iter()
            .map(|warning| look.text(&words::whole_warning(look.locale, warning), look.p.amber)),
    )
}

// ── Running ───────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Waiting,
    Now,
    Done,
}

fn step(look: Look, at: Step, name: &str, note: &str) -> El {
    let p = look.p;
    let (mark, color) = match at {
        Step::Waiting => ("", p.muted),
        Step::Now => ("•", p.amber),
        Step::Done => ("✓", p.green),
    };
    file_row(p, name, mark, color, at != Step::Waiting, note)
}

fn step_at(current: usize, index: usize) -> Step {
    match index.cmp(&current) {
        std::cmp::Ordering::Less => Step::Done,
        std::cmp::Ordering::Equal => Step::Now,
        std::cmp::Ordering::Greater => Step::Waiting,
    }
}

fn running_page(look: Look, transfer: &Transfer) -> El {
    let p = look.p;
    let shown = transfer.shown();
    let of = format!(
        "{} {} {}",
        look.n(shown.done),
        TextKey::TransferOf.text(look.locale),
        look.n(shown.total)
    );
    let mut page = col().w_full().shrink_by(0.0).pt(3.0);
    let (caption, after) = if matches!(transfer.view, View::Exporting) {
        page = page.child(step(
            look,
            step_at(shown.step, 0),
            TextKey::TransferWriteTheLists.text(look.locale),
            if shown.step > 0 {
                TextKey::TransferChecked.text(look.locale)
            } else {
                ""
            },
        ));
        if transfer.export.has_cues() {
            page = page.child(step(
                look,
                step_at(shown.step, 1),
                TextKey::TransferWriteCuesIntoMusicFiles.text(look.locale),
                if shown.step == 1 { &of } else { "" },
            ));
            page = page.child(step(look, Step::Waiting, &shown.name, ""));
        }
        (
            TextKey::TransferExporting.text(look.locale),
            TextKey::TransferIfYouCancelFinishedFilesKeepTheir.text(look.locale),
        )
    } else {
        page = page.child(step(
            look,
            step_at(shown.step, 0),
            TextKey::TransferReadTheLibrary.text(look.locale),
            "",
        ));
        let in_files = transfer
            .source()
            .is_some_and(|source| source.format.cues_in_files());
        if in_files || shown.total > 0 {
            page = page.child(step(
                look,
                step_at(shown.step, 1),
                TextKey::TransferReadCuesInMusicFiles.text(look.locale),
                if shown.step == 1 { &of } else { "" },
            ));
        }
        page = page.child(step(
            look,
            step_at(shown.step, 2),
            TextKey::TransferCompareWithSlktr.text(look.locale),
            "",
        ));
        (
            TextKey::TransferReading.text(look.locale),
            TextKey::TransferNothingChangesBeforeYouPressImport.text(look.locale),
        )
    };
    if let Some(percent) = transfer.percent() {
        page = page
            .child(
                row()
                    .w_full()
                    .pt(14.0)
                    .pb(7.0)
                    .justify_between()
                    .child(label(caption, TYPE_BUTTON, 750.0, p.ink))
                    .child(mono(format!("{percent}%"), TYPE_BUTTON, 750.0, p.green)),
            )
            .child(
                el().key("transfer-progress")
                    .role("progressbar")
                    .label(format!("{caption} {percent}%"))
                    .w_full()
                    .h(8.0)
                    .shrink_by(0.0)
                    .fill(p.well)
                    .border(1.0, p.line)
                    .child(el().h_full().w_frac(percent as f32 / 100.0).fill(p.green)),
            );
    }
    let lists_only = matches!(transfer.view, View::Exporting) && !transfer.export.has_cues();
    page.children((!lists_only).then(|| look.text(after, p.muted).pt(11.0)))
}

fn running_footer(look: Look, transfer: &Transfer) -> El {
    let p = look.p;
    let stopping = transfer.cancelling();
    let note = if stopping {
        TextKey::TransferFinishingThisFile.text(look.locale)
    } else {
        TextKey::TransferHideLetsYouKeepMixing.text(look.locale)
    };
    let cancel = cancel_button(look);
    let cancel = if stopping {
        cancel.disabled(true).opacity(0.4)
    } else {
        cancel.on_press(State::cancel_transfer)
    };
    bar()
        .child(footer_note(note, p.muted))
        .child(cancel)
        .child(hide_button(look))
}

fn hide_button(look: Look) -> El {
    button(
        look.p,
        "transfer-hide",
        TextKey::TransferHide.text(look.locale),
        Tone::Primary,
    )
    .autofocus()
    .tooltip(TooltipId::TransferHide)
    .on_press(State::close_editor)
}

fn importing_page(look: Look, transfer: &Transfer) -> El {
    let summary = transfer
        .import
        .as_ref()
        .and_then(|import| import.review.as_ref())
        .map(|review| review.summary.clone())
        .unwrap_or_default();
    let changes = format!(
        "{}, {}",
        words::tracks(
            look.locale,
            summary.added + summary.updated + summary.removed
        ),
        words::playlists(
            look.locale,
            summary.playlists_added + summary.playlists_changed + summary.playlists_removed
        )
    );
    col()
        .w_full()
        .shrink_by(0.0)
        .pt(3.0)
        .child(step(
            look,
            Step::Now,
            TextKey::TransferBackUpSlktrAndWriteTheChanges.text(look.locale),
            &changes,
        ))
        .child(
            look.text(
                TextKey::TransferTheMusicKeepsPlayingTheLibraryWaits.text(look.locale),
                look.p.muted,
            )
            .pt(11.0),
        )
}

// ── Results ───────────────────────────────────────────────────────────────────────────────

fn done_button(look: Look) -> El {
    button(
        look.p,
        "transfer-done",
        TextKey::TransferDone.text(look.locale),
        Tone::Primary,
    )
    .autofocus()
    .tooltip(TooltipId::TransferClose)
    .on_press(State::close_editor)
}

fn imported_page(look: Look, done: &Imported) -> El {
    let p = look.p;
    let summary = &done.summary;
    let pair = |new: usize, updated: usize, removed: usize| {
        let mut text = format!(
            "{} {}, {} {}",
            look.n(new),
            TextKey::TransferNew.text(look.locale),
            look.n(updated),
            TextKey::TransferUpdated.text(look.locale)
        );
        if removed > 0 {
            let gone = TextKey::TransferRemoved.text(look.locale);
            text.push_str(&format!(", {} {gone}", look.n(removed)));
        }
        text
    };
    let saved = day_and_time(look.locale, &done.saved);
    let saved = match saved.strip_prefix("today, ") {
        Some(time) => format!("{}, {time}", TextKey::TransferToday.text(look.locale)),
        None if saved.is_empty() => TextKey::TransferSaved.text(look.locale).into(),
        None => saved,
    };
    let mut page = col()
        .w_full()
        .shrink_by(0.0)
        .pt(3.0)
        .child(step(
            look,
            Step::Done,
            TextKey::TransferTracks2.text(look.locale),
            &pair(summary.added, summary.updated, summary.removed),
        ))
        .child(step(
            look,
            Step::Done,
            TextKey::TransferPlaylists3.text(look.locale),
            &pair(
                summary.playlists_added,
                summary.playlists_changed,
                summary.playlists_removed,
            ),
        ))
        .child(step(
            look,
            Step::Done,
            TextKey::TransferBackup.text(look.locale),
            &saved,
        ));
    if summary.missing > 0 {
        page = page.child(file_row(
            p,
            TextKey::TransferMissingFiles2.text(look.locale),
            "!",
            p.amber,
            true,
            &look.n(summary.missing),
        ));
    }
    let warnings: Vec<_> = done.warnings.iter().collect();
    let mut notes = col().w_full().shrink_by(0.0).pt(8.0);
    for warning in warnings.iter().take(NOTES_SHOWN + 1) {
        notes = notes.child(note_line(look, warning));
    }
    page.children((!warnings.is_empty()).then_some(notes))
}

fn imported_footer(look: Look, done: &Imported) -> El {
    let p = look.p;
    let find = (done.summary.missing > 0).then(|| {
        button(
            p,
            "transfer-relink",
            TextKey::TransferFindMissingFiles.text(look.locale),
            Tone::Plain,
        )
        .tooltip(TooltipId::CareRelink)
        .on_press(|state: &mut State, tx: &mut Tx| {
            state.close_editor();
            state.open_settings(SettingsTab::Library);
            state.care_relink(tx);
        })
    });
    bar()
        .child(
            button(
                p,
                "transfer-backups",
                TextKey::TransferOpenBackups.text(look.locale),
                Tone::Plain,
            )
            .text_tooltip(
                tr("See and restore backups", "Ver y restaurar copias"),
                None,
            )
            .on_press(|state: &mut State| {
                state.close_editor();
                state.open_settings(SettingsTab::Backup);
            }),
        )
        .child(spacer())
        .children(find)
        .child(done_button(look))
}

fn failed_page(look: Look, failure: &Failure) -> El {
    let p = look.p;
    let headline = match failure.tab {
        Tab::Import => TextKey::TransferNothingWasImported.text(look.locale),
        Tab::Export => TextKey::TransferTheExportStopped.text(look.locale),
    };
    let reason = words::failure(look.locale, &failure.reason);
    let safe = failure.tab == Tab::Import && !failure.reason.contains("Restart SLKTR");
    col()
        .w_full()
        .shrink_by(0.0)
        .pt(12.0)
        .gap(7.0)
        .child(label(headline, TYPE_BUTTON, 750.0, p.red).wrap().w_full())
        .child(look.text(&reason, p.ink))
        .children(safe.then(|| {
            look.text(
                TextKey::TransferYourSlktrLibraryDidNotChange.text(look.locale),
                p.muted,
            )
        }))
}

fn failed_footer(look: Look) -> El {
    bar().child(spacer()).child(close_button(look)).child(
        button(
            look.p,
            "transfer-retry",
            TextKey::TransferTryAgain.text(look.locale),
            Tone::Primary,
        )
        .autofocus()
        .on_press(State::retry_transfer),
    )
}

type ResultLine = (String, String, Color);

/// Files that were never tried, one line for each reason.
fn left_alone(look: Look, cues: &CueCounts) -> Vec<ResultLine> {
    let line = |count: usize, reason: String| {
        let text = pick(
            look.locale,
            format!("Not changed: {reason}"),
            format!("Sin cambios: {reason}"),
        );
        (words::music_files(look.locale, count), text, look.p.amber)
    };
    let mut lines: Vec<_> = cues
        .unsupported
        .iter()
        .map(|(kind, count)| {
            let not = TextKey::TransferIsNotSupported.text(look.locale);
            line(*count, format!("{kind} {not}"))
        })
        .collect();
    if cues.on_deck > 0 {
        lines.push(line(
            cues.on_deck,
            TextKey::TransferOnADeck.text(look.locale).into(),
        ));
    }
    if cues.missing > 0 {
        lines.push(line(
            cues.missing,
            TextKey::TransferNotFound2.text(look.locale).into(),
        ));
    }
    lines
}

fn file_result(look: Look, outcome: &MarkOutcome) -> ResultLine {
    let p = look.p;
    let (text, color) = match &outcome.result {
        MarkResult::Written { .. } => (TextKey::TransferWritten.text(look.locale).into(), p.green),
        MarkResult::UpToDate => (
            TextKey::TransferAlreadyUpToDate.text(look.locale).into(),
            p.muted,
        ),
        MarkResult::NotChanged(reason) => (words::not_changed(look.locale, reason), p.amber),
    };
    let name = outcome.path.file_name().unwrap_or_default();
    (name.to_string_lossy().into_owned(), text, color)
}

fn exported_page(state: &State, look: Look, done: &Exported) -> El {
    let p = look.p;
    let report = &done.report;
    let what = if done.format == ExchangeFormat::Serato {
        words::crates(look.locale, report.playlists)
    } else {
        format!(
            "{}, {}",
            words::tracks(look.locale, report.tracks),
            words::playlists(look.locale, report.playlists)
        )
    };
    let mut page = col().w_full().shrink_by(0.0).pt(3.0).child(step(
        look,
        Step::Done,
        &what,
        TextKey::TransferWrittenAndChecked.text(look.locale),
    ));
    if report.copies.is_some() {
        page = page.child(
            row().w_full().h(26.0).items_center().child(
                link(
                    p,
                    "transfer-copies".into(),
                    TextKey::TransferCopiesOfTheReplacedCrates.text(look.locale),
                    p.muted,
                    TextKey::UiOpenTheFolderWithTheCopies
                        .text(state.settings.locale)
                        .into(),
                )
                .on_press(|state: &mut State| state.open_transfer_folder(true)),
            ),
        );
    }
    if done.cues.is_none() {
        return page;
    }
    let [written, same, other] = done.counts();
    let total = pick(
        look.locale,
        format!(
            "{} written · {} up to date · {} not changed",
            look.n(written),
            look.n(same),
            look.n(other)
        ),
        format!(
            "{} escritos · {} al día · {} sin cambios",
            look.n(written),
            look.n(same),
            look.n(other)
        ),
    );
    page = page.child(heading(
        p,
        TextKey::TransferCuesInMusicFiles.text(look.locale),
        Some(label(&total, TYPE_META, 500.0, p.muted)),
    ));
    if done.stopped {
        page = page.child(amber_box(
            p,
            "transfer-stopped",
            TextKey::TransferYouStoppedItTheOtherFilesAre.text(look.locale),
            None,
        ));
    }
    let alone = done.cues.as_ref().map(|cues| left_alone(look, cues));
    let rows = done.outcomes.len() + alone.map_or(0, |lines| lines.len());
    if rows == 0 {
        return page;
    }
    let list = col()
        .key("transfer-results")
        .label(TextKey::TransferMusicFilesAccessible.text(look.locale))
        .focusable(true)
        .focus_border(p.focus_ring)
        .w_full()
        .h(rows.min(7) as f32 * RESULT_H)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .key("transfer-results-rows")
                .w_full()
                .min_w(0.0)
                .growth(GrowthSpec::default())
                .virtual_rows::<State>(
                    rows,
                    RESULT_H,
                    |_, index| Cow::Owned(format!("transfer-result-{index}")),
                    result_row,
                )
                .virtual_rows_version(rows as u64),
        );
    page.child(with_scroll_bar_keyed::<State>(
        "transfer-results",
        p,
        &state.transfer.list_scroll,
        "transfer-results",
        TextKey::UiResultScrollBar.text(state.settings.locale),
        list,
    ))
}

const RESULT_H: f32 = 27.0;

fn result_row(state: &State, index: usize) -> El {
    let look = Look {
        p: &state.active_palette,
        locale: state.settings.locale,
    };
    let empty = || el().h(RESULT_H);
    let View::Exported(done) = &state.transfer.view else {
        return empty();
    };
    let mut lines = done
        .cues
        .as_ref()
        .map(|cues| left_alone(look, cues))
        .unwrap_or_default();
    let (name, text, color) = if index < lines.len() {
        lines.swap_remove(index)
    } else {
        match done.outcomes.get(index - lines.len()) {
            Some(outcome) => file_result(look, outcome),
            None => return empty(),
        }
    };
    col()
        .w_full()
        .h(RESULT_H)
        .pr(14.0)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .items_center()
                .gap(12.0)
                .child(
                    label(&name, TYPE_BUTTON_SMALL, 500.0, look.p.ink)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    label(&text, TYPE_META, 500.0, color)
                        .max_w(330.0)
                        .truncate(),
                ),
        )
        .child(rule(look.p))
}

// ── Export page ───────────────────────────────────────────────────────────────────────────

fn crate_list(state: &State, look: Look, setup: &Setup) -> El {
    let p = look.p;
    let own = state.library.custom_crates.iter().map(|list| {
        (
            CrateId::Crate(list.name.clone()),
            list.name.clone(),
            Some(list.tracks.len()),
        )
    });
    let imported = state.library.virtual_crates.iter().map(|list| {
        let name = format!("{} · {}", list.source.label(), list.name);
        (CrateId::Imported(list.id.clone()), name, None)
    });
    let rows: Vec<_> = own.chain(imported).collect();
    if rows.is_empty() {
        return row().w_full().pl(NAME_W).pb(6.0).child(label(
            TextKey::TransferThereAreNoCratesYet.text(look.locale),
            TYPE_META,
            500.0,
            p.muted,
        ));
    }
    let height = (rows.len() as f32).min(CRATES_SHOWN) * CRATE_H;
    let rows = rows
        .into_iter()
        .enumerate()
        .map(|(index, (id, name, count))| {
            let on = setup.chosen.contains(&id);
            row()
                .key(format!("transfer-crate-{index}"))
                .role("checkbox")
                .label(name.clone())
                .checked(on)
                .focusable(true)
                .press_on_return()
                .focus_border(p.focus_ring)
                .cursor(Cursor::Pointer)
                .hover_fill(p.control_hover)
                .w_full()
                .h(CRATE_H)
                .shrink_by(0.0)
                .px(10.0)
                .gap(9.0)
                .items_center()
                .on_press(move |state: &mut State| {
                    let id = id.clone();
                    state.change_export(|export| {
                        if !export.chosen.remove(&id) {
                            export.chosen.insert(id);
                        }
                    });
                })
                .child(
                    el().size(12.0, 12.0)
                        .shrink_by(0.0)
                        .border(1.0, if on { p.green } else { p.control_hover_line })
                        .fill(if on { p.green } else { p.well }),
                )
                .child(
                    label(
                        &name,
                        TYPE_BUTTON_SMALL,
                        500.0,
                        if on { p.ink } else { p.muted },
                    )
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
                )
                .children(count.map(|count| label(&look.n(count), TYPE_META, 500.0, p.muted)))
        });
    let list = col()
        .key("transfer-crates")
        .w_full()
        .h(height)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .children(rows);
    el().w_full()
        .pl(NAME_W)
        .pb(6.0)
        .shrink_by(0.0)
        .child(
            el().w_full()
                .border(1.0, p.line)
                .child(with_scroll_bar_keyed::<State>(
                    "transfer-crates",
                    p,
                    &state.transfer.crate_scroll,
                    "transfer-crates",
                    TextKey::UiCrateListScrollBar.text(state.settings.locale),
                    list,
                )),
        )
}

/// COMPUTER or USB DRIVE, over the rest of the export page.
fn export_to_line(state: &State, look: Look) -> El {
    let p = look.p;
    let to = state.transfer.export.to;
    let option = |caption: &str, value: ExportTo, key: &str| {
        choice(
            p,
            format!("transfer-to-{key}"),
            caption,
            TextKey::TransferExportTo.text(look.locale),
            to == value,
            false,
        )
        .on_press(move |state: &mut State| state.set_export_to(value))
    };
    line(
        p,
        TextKey::TransferExportTo.text(look.locale),
        choices([
            option(
                TextKey::TransferComputer.text(look.locale),
                ExportTo::Computer,
                "computer",
            ),
            option(
                TextKey::TransferUsbDrive.text(look.locale),
                ExportTo::Usb,
                "usb",
            ),
        ]),
        None,
    )
}

fn export_page(state: &State, look: Look) -> El {
    let p = look.p;
    let setup = &state.transfer.export;
    let planned = setup.planned();
    let mut height = 242.0;
    let what = |caption, everything: bool| {
        choice(
            p,
            format!("transfer-everything-{everything}"),
            caption,
            TextKey::TransferWhatToExport.text(look.locale),
            setup.everything == everything,
            false,
        )
        .on_press(move |state: &mut State| {
            state.change_export(|export| export.everything = everything);
        })
    };
    let all = state.library.custom_crates.len() + state.library.virtual_crates.len();
    let amount = if setup.everything {
        planned
            .map(|planned| {
                format!(
                    "{}, {}",
                    words::tracks(look.locale, planned.report.tracks),
                    if setup.format == ExchangeFormat::Serato {
                        words::crates(look.locale, planned.report.playlists)
                    } else {
                        words::playlists(look.locale, planned.report.playlists)
                    }
                )
            })
            .unwrap_or_default()
    } else {
        let chosen = look.n(setup.chosen.len());
        pick(
            look.locale,
            format!("{chosen} of {} chosen", look.n(all)),
            format!("{chosen} de {}", look.n(all)),
        )
    };
    let mut page = col()
        .w_full()
        .shrink_by(0.0)
        .pt(4.0)
        .child(export_to_line(state, look))
        .child(line(
            p,
            TextKey::TransferWhatToExport.text(look.locale),
            choices([
                what(TextKey::TransferEverything.text(look.locale), true),
                what(TextKey::TransferChooseCrates.text(look.locale), false),
            ])
            .tooltip(TooltipId::TransferWhat),
            Some((&amount, p.muted)),
        ));
    if !setup.everything {
        height += 26.0 + (all as f32).min(CRATES_SHOWN) * CRATE_H;
        page = page.child(crate_list(state, look, setup));
    }
    let formats = ["REKORDBOX XML", "SERATO", "TRAKTOR NML", "M3U8"];
    page = page.child(line(
        p,
        TextKey::TransferFormat.text(look.locale),
        choices(
            ExportTarget::FORMATS
                .into_iter()
                .zip(formats)
                .map(|(format, caption)| {
                    choice(
                        p,
                        format!("transfer-format-{}", format.id()),
                        caption,
                        TextKey::TransferFormat.text(look.locale),
                        setup.format == format,
                        false,
                    )
                    .on_press(move |state: &mut State| {
                        state.change_export(|export| {
                            export.format = format;
                            export.cues = false;
                        });
                    })
                }),
        )
        .tooltip(TooltipId::TransferFormat),
        None,
    ));
    page = page.child(place_line(look, setup));
    if setup.format == ExchangeFormat::M3u8 {
        let paths = |caption, relative: bool| {
            choice(
                p,
                format!("transfer-relative-{relative}"),
                caption,
                TextKey::TransferPaths.text(look.locale),
                setup.relative == relative,
                false,
            )
            .on_press(move |state: &mut State| {
                state.change_export(|export| export.relative = relative);
            })
        };
        page = page.child(line(
            p,
            TextKey::TransferPaths.text(look.locale),
            choices([
                paths(TextKey::TransferFull.text(look.locale), false),
                paths(TextKey::TransferRelative.text(look.locale), true),
            ])
            .tooltip(TooltipId::TransferPaths),
            Some((
                TextKey::TransferRelativeForMovingMusicAndListsTogether.text(look.locale),
                p.muted,
            )),
        ));
    }
    if setup.format == ExchangeFormat::Serato {
        height += 80.0;
        page = page.child(cues_line(look, setup)).child(amber_box(
            p,
            "transfer-close-serato",
            TextKey::TransferCloseSeratoFirstOrItCanUndo.text(look.locale),
            None,
        ));
    }
    if let Some(planned) = planned.filter(|planned| !planned.report.warnings.is_empty()) {
        page = page.child(heading(p, TextKey::TransferLeftOut.text(look.locale), None).mb(5.0));
        for warning in planned.report.warnings.iter() {
            height += NOTE_H;
            let text = words::warning(look.locale, warning);
            page = page.child(
                row()
                    .w_full()
                    .h(NOTE_H)
                    .shrink_by(0.0)
                    .items_center()
                    .child(
                        label(&text, TYPE_BUTTON_SMALL, 500.0, p.muted)
                            .truncate()
                            .min_w(0.0)
                            .dynamic_tooltip(words::whole_warning(look.locale, warning), None),
                    ),
            );
        }
    }
    tall(state, &state.transfer.page_scroll, height, page)
}

fn place_line(look: Look, setup: &Setup) -> El {
    let p = look.p;
    let name = if setup.format.export_extension().is_some() {
        TextKey::TransferFile.text(look.locale)
    } else {
        TextKey::TransferFolder.text(look.locale)
    };
    let path = setup
        .path()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    line(
        p,
        name,
        row()
            .grow(1.0)
            .min_w(0.0)
            .gap(6.0)
            .items_center()
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .h(24.0)
                    .px(6.0)
                    .items_center()
                    .radius(HARDWARE_RADIUS)
                    .fill(p.well)
                    .border(1.0, p.line)
                    .child(
                        mono(path.clone(), TYPE_BUTTON_SMALL, 500.0, p.muted)
                            .truncate()
                            .min_w(0.0)
                            .dynamic_tooltip(path, None),
                    ),
            )
            .child(
                button(
                    p,
                    "transfer-place",
                    TextKey::TransferChange.text(look.locale),
                    Tone::Plain,
                )
                .h(24.0)
                .min_h(24.0)
                .on_press(|state: &mut State, tx: &mut Tx| state.choose_export_place(tx)),
            ),
        None,
    )
}

fn cues_line(look: Look, setup: &Setup) -> El {
    let p = look.p;
    let answer = |caption, on: bool| {
        choice(
            p,
            format!("transfer-cues-{on}"),
            caption,
            TextKey::TransferCuesInMusicFiles2.text(look.locale),
            setup.cues == on,
            false,
        )
        .on_press(move |state: &mut State| state.change_export(|export| export.cues = on))
    };
    let files = setup
        .planned()
        .and_then(|planned| planned.cues.as_ref())
        .map(|cues| {
            format!(
                "{} {}",
                TextKey::TransferChanges.text(look.locale),
                words::music_files(look.locale, cues.files)
            )
        });
    line(
        p,
        TextKey::TransferCuesInMusicFiles2.text(look.locale),
        choices([
            answer(TextKey::TransferOff.text(look.locale), false),
            answer(TextKey::TransferOn.text(look.locale), true),
        ])
        .tooltip(TooltipId::TransferCues),
        files.as_deref().map(|text| (text, p.muted)),
    )
}

fn export_footer(look: Look, setup: &Setup) -> El {
    let p = look.p;
    let replaced = setup.planned().map_or(&[][..], |planned| &planned.replaces);
    let many = replaced.len();
    let (note, color) = if let Some(notice) = &setup.notice {
        (words::notice(look.locale, notice), p.amber)
    } else if setup.path().is_none() {
        let text = TextKey::TransferChooseWhereToSaveIt.text(look.locale);
        (text.into(), p.amber)
    } else if setup.nothing_chosen() {
        let text = TextKey::TransferChooseAtLeastOneCrate.text(look.locale);
        (text.into(), p.amber)
    } else if let Plan::Failed(error) = &setup.plan {
        (reason(error).get(look.locale).to_owned(), p.amber)
    } else if many > 0 {
        let what = replaced_name(look, setup, many);
        let text = pick(
            look.locale,
            if many == 1 {
                format!("{what} with this name already exists.")
            } else {
                format!("{what} with these names already exist.")
            },
            if many == 1 {
                format!("Ya existe {what} con este nombre.")
            } else {
                format!("Ya existen {what} con estos nombres.")
            },
        );
        (text, p.amber)
    } else if setup.planned().is_none() {
        (TextKey::TransferChecking2.text(look.locale).into(), p.muted)
    } else {
        (String::new(), p.muted)
    };
    let go = if many == 0 {
        button(
            p,
            "transfer-export",
            TextKey::TransferExport.text(look.locale),
            Tone::Primary,
        )
    } else {
        let what = replaced_name(look, setup, many).to_uppercase();
        let caption = format!("{} {what}", TextKey::TransferReplace.text(look.locale));
        button(p, "transfer-export", &caption, Tone::Warning)
    }
    .tooltip(TooltipId::TransferExport);
    let ready = setup
        .planned()
        .is_some_and(|planned| planned.report.tracks > 0);
    let go = if ready {
        go.on_press(State::confirm_export)
    } else {
        go.disabled(true).opacity(0.4)
    };
    bar()
        .child(footer_note(&note, color))
        .child(cancel_button(look).on_press(State::close_editor))
        .child(go)
}

fn replaced_name(look: Look, setup: &Setup, many: usize) -> String {
    if setup.format == ExchangeFormat::Serato {
        words::crates(look.locale, many)
    } else {
        words::count(
            look.locale,
            many,
            ("file", "archivo"),
            ("files", "archivos"),
        )
    }
}

// ── The two questions ─────────────────────────────────────────────────────────────────────

/// Title, text and button of the question before a large removal.
pub(super) fn removal_question(state: &State) -> (String, String, String) {
    let locale = state.settings.locale;
    let import = state.transfer.import.as_ref();
    let summary = import
        .and_then(|import| import.review.as_ref())
        .map(|review| review.summary.clone())
        .unwrap_or_default();
    let name = state
        .transfer
        .source()
        .map_or("", |source| words::source(locale, source.format));
    let removed = words::tracks(locale, summary.removed);
    let lists = words::playlists(locale, summary.playlists_removed);
    let entries = words::entries(locale, summary.entries_removed);
    // The larger loss is the one in the title.
    let (gone, before, also, what) = if summary.removed > 0 {
        let what = pick(locale, "TRACKS", "PISTAS");
        (summary.removed, summary.owned_tracks, entries, what)
    } else {
        let what = pick(locale, "PLAYLIST ENTRIES", "ENTRADAS DE LISTAS");
        (
            summary.entries_removed,
            summary.owned_entries,
            removed,
            what,
        )
    };
    let (gone, before) = (number(locale, gone), number(locale, before));
    let text = pick(
        locale,
        format!(
            "Also {also} and {lists}. {name} no longer has them, or its file is not complete. \
             SLKTR saves a backup first."
        ),
        format!(
            "También {also} y {lists}. Ya no están en {name}, o su archivo no está completo. \
             SLKTR guarda antes una copia."
        ),
    );
    (
        pick(
            locale,
            format!("REMOVE {gone} OF {before} {what}?"),
            format!("¿QUITAR {gone} DE {before} {what}?"),
        ),
        text,
        pick(
            locale,
            format!("REMOVE {gone} {what}"),
            format!("QUITAR {gone} {what}"),
        ),
    )
}

/// Title, text and button of the question before music files change.
pub(super) fn cues_question(state: &State) -> (String, String, String) {
    let locale = state.settings.locale;
    let cues = state
        .transfer
        .export
        .planned()
        .and_then(|planned| planned.cues.clone())
        .unwrap_or_default();
    let CueCounts {
        files,
        unsupported,
        on_deck,
        missing,
    } = cues;
    let mut alone: Vec<String> = unsupported
        .iter()
        .map(|(kind, count)| format!("{} {kind}", number(locale, *count)))
        .collect();
    if on_deck > 0 {
        alone.push(format!(
            "{} {}",
            number(locale, on_deck),
            pick(locale, "on a deck", "en un plato")
        ));
    }
    if missing > 0 {
        alone.push(format!(
            "{} {}",
            number(locale, missing),
            pick(locale, "not found", "sin encontrar")
        ));
    }
    let mut text = pick(
        locale,
        "SLKTR writes hot cues and loops into them. A cue in the same slot is replaced. Sound and \
         other tags stay the same. There is no undo.",
        "SLKTR escribe en ellos hot cues y loops. Un cue con el mismo número se reemplaza. El sonido \
         y las demás etiquetas no cambian. No se puede deshacer.",
    )
    .to_owned();
    if !alone.is_empty() {
        text.push_str(&format!(
            " {}: {}.",
            pick(locale, "Left alone", "Sin tocar"),
            alone.join(", ")
        ));
    }
    let what = words::music_files(locale, files).to_uppercase();
    (
        pick(
            locale,
            format!("CHANGE {what}?"),
            format!("¿CAMBIAR {what}?"),
        ),
        text,
        pick(
            locale,
            format!(
                "CHANGE {} {}",
                number(locale, files),
                if files == 1 { "FILE" } else { "FILES" }
            ),
            format!(
                "CAMBIAR {} {}",
                number(locale, files),
                if files == 1 { "ARCHIVO" } else { "ARCHIVOS" }
            ),
        ),
    )
}

/// Title, text and button of the question before replacing lists on a USB drive.
pub(super) fn usb_lists_question(state: &State) -> (String, String, String) {
    let locale = state.settings.locale;
    let Some(ready) = state.transfer.usb.ready() else {
        return (String::new(), String::new(), String::new());
    };
    words::replace_lists_question(locale, &ready.shown.changed_lists)
}

/// Title, text and button of the question before replacing copies on a USB drive.
pub(super) fn usb_tracks_question(state: &State) -> (String, String, String) {
    let locale = state.settings.locale;
    let count = state
        .transfer
        .usb
        .ready()
        .map_or(0, |ready| ready.shown.changed);
    let s = if count == 1 { "" } else { "S" };
    let title = pick(
        locale,
        format!("REPLACE {count} TRACK{s} ON THE DRIVE?"),
        format!("¿REEMPLAZAR {count} PISTA{s} EN LA UNIDAD?"),
    );
    let detail = pick(
        locale,
        "Changes another program made to these copies are lost. The music on this computer stays as it is."
            .to_owned(),
        "Se pierden los cambios que otro programa hizo en estas copias. La música de esta computadora sigue igual."
            .to_owned(),
    );
    let caption = pick(
        locale,
        format!("REPLACE {count} TRACK{s}"),
        format!("REEMPLAZAR {count} PISTA{s}"),
    );
    (title, detail, caption)
}

// ── Bottom line ───────────────────────────────────────────────────────────────────────────

/// A run, or a result that waits, while the window is hidden. A click opens the window.
pub(super) fn footer_chip(state: &State) -> Option<El> {
    let transfer = &state.transfer;
    if state.transfer_open() || !transfer.in_footer() {
        return None;
    }
    let look = Look {
        p: &state.active_palette,
        locale: state.settings.locale,
    };
    let p = look.p;
    let (text, color) = match &transfer.view {
        View::Reading => (TextKey::TransferReading2.text(look.locale), p.green),
        View::Importing => (TextKey::TransferImporting.text(look.locale), p.green),
        View::Exporting => (TextKey::TransferExporting2.text(look.locale), p.green),
        View::Failed(failure) if failure.tab == Tab::Export => {
            (TextKey::TransferExportStopped.text(look.locale), p.amber)
        }
        View::Failed(_) => (TextKey::TransferImportStopped.text(look.locale), p.amber),
        View::Imported(_) => (TextKey::TransferImportDone.text(look.locale), p.green),
        View::Exported(_) => (TextKey::TransferExportDone.text(look.locale), p.green),
        View::UsbCopying => (TextKey::TransferCopying.text(look.locale), p.green),
        View::UsbDone(_) => (TextKey::TransferCopyComplete.text(look.locale), p.green),
        View::UsbStopped(_) => (TextKey::TransferCopyStopped.text(look.locale), p.amber),
        View::UsbList(_) => (TextKey::TransferUsbExport.text(look.locale), p.amber),
        _ => (TextKey::TransferReviewImport.text(look.locale), p.amber),
    };
    let percent = if matches!(transfer.view, View::UsbCopying) {
        let progress = &transfer.usb.progress;
        match progress.step {
            slktr_core::usb_export::UsbStep::Music if progress.all_bytes > 0 => {
                Some((progress.bytes.min(progress.all_bytes) * 100 / progress.all_bytes) as usize)
            }
            slktr_core::usb_export::UsbStep::Lists => Some(100),
            _ => None,
        }
    } else {
        transfer.percent().filter(|_| transfer.running())
    };
    let text = match percent {
        Some(percent) => format!("{text} {percent}%"),
        None => text.to_owned(),
    };
    let bar = percent.map(|percent| {
        el().w(48.0)
            .min_w(48.0)
            .h(6.0)
            .fill(p.well)
            .border(1.0, p.line)
            .child(el().h_full().w_frac(percent as f32 / 100.0).fill(color))
    });
    Some(
        row()
            .key("transfer-footer")
            .role("button")
            .label(
                TextKey::UiOpenTheImportAndExportWindow
                    .with(state.settings.locale, &[&text.to_string()]),
            )
            .focusable(true)
            .press_on_return()
            .h(22.0)
            .px(8.0)
            .gap(7.0)
            .shrink_by(0.0)
            .items_center()
            .radius(HARDWARE_RADIUS)
            .fill(p.panel_hi)
            .border(1.0, p.line)
            .hover_fill(p.control_hover)
            .hover_border(p.control_hover_line)
            .cursor(Cursor::Pointer)
            .on_press(|state: &mut State| state.open_transfer(Tab::Import))
            .children(bar)
            .child(mono(text, TYPE_META, 700.0, color))
            .tooltip(TooltipId::TransferOpen),
    )
}

// ── The card ──────────────────────────────────────────────────────────────────────────────

fn tab_button(look: Look, transfer: &Transfer, tab: Tab) -> El {
    let p = look.p;
    let on = transfer.tab == tab;
    let (key, caption) = match tab {
        Tab::Import => (
            "transfer-tab-import",
            TextKey::TransferImport.text(look.locale),
        ),
        Tab::Export => (
            "transfer-tab-export",
            TextKey::TransferExport.text(look.locale),
        ),
    };
    el().key(key)
        .role("tab")
        .label(caption)
        .checked(on)
        .focusable(true)
        .press_on_return()
        .h(24.0)
        .px(12.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if on { p.deck_a.alpha(0.14) } else { p.bg })
        .border(1.0, if on { p.deck_a.alpha(0.5) } else { p.line })
        .hover_fill(if on {
            p.deck_a.alpha(0.18)
        } else {
            p.control_hover
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            if state.transfer.tab != tab {
                state.show_transfer_page(tab);
            }
        })
        .child(label(
            caption,
            TYPE_BUTTON_SMALL,
            750.0,
            if on { p.deck_a } else { p.muted },
        ))
}

/// `Rekordbox · D:\Music\rekordbox.xml · changed 2026-12-31 18:20`
fn about(look: Look, source: &Source, changed: bool) -> String {
    let mut text = format!(
        "{} · {}",
        program(look.locale, source.format),
        source.path.display()
    );
    let stamp = source.modified.and_then(|at| local_time::stamp(at / 1000));
    if let Some(stamp) = stamp.filter(|_| changed) {
        text.push_str(&format!(
            " · {} {stamp}",
            TextKey::TransferChanged.text(look.locale)
        ));
    }
    text
}

pub(crate) fn transfer_modal(state: &State, window_controls: El) -> Option<El> {
    if !state.transfer_open() {
        return None;
    }
    let look = Look {
        p: &state.active_palette,
        locale: state.settings.locale,
    };
    let p = look.p;
    let transfer = &state.transfer;
    let import = transfer.import.as_ref();
    let review = import.and_then(|import| Some((import, import.review.as_ref()?)));
    let source = |changed| {
        transfer
            .source()
            .map(|source| about(look, source, changed))
            .unwrap_or_default()
    };
    let export = || {
        let setup = &transfer.export;
        let path = setup.path().map(|path| path.display().to_string());
        format!(
            "{} · {}",
            program(look.locale, setup.format),
            path.unwrap_or_default()
        )
    };
    let empty = || (String::new(), String::new(), el(), el());
    let (title, about, body, footer) = match &transfer.view {
        View::Page => {
            let to_usb = transfer.tab == Tab::Export && transfer.export.to == ExportTo::Usb;
            (
                TextKey::TransferImportAndExport.text(look.locale).into(),
                String::new(),
                match transfer.tab {
                    Tab::Import => import_page(state, look),
                    Tab::Export if to_usb => usb_ui::export_page(state, look),
                    Tab::Export => export_page(state, look),
                },
                match transfer.tab {
                    Tab::Import => import_page_footer(look),
                    Tab::Export if to_usb => usb_ui::export_footer(state, look),
                    Tab::Export => export_footer(look, &transfer.export),
                },
            )
        }
        View::Reading => (
            TextKey::TransferReading2.text(look.locale).into(),
            source(false),
            running_page(look, transfer),
            running_footer(look, transfer),
        ),
        View::Review => review.map_or_else(empty, |(import, review)| {
            (
                TextKey::TransferReviewImport.text(look.locale).into(),
                source(true),
                review_page(state, look, import, review),
                review_footer(look, import, review),
            )
        }),
        View::Tracks(list) => review.map_or_else(empty, |(_, review)| {
            let format = transfer
                .source()
                .map_or(ExchangeFormat::M3u8, |source| source.format);
            let note = if list.kind == ListKind::Gone {
                TextKey::TransferYourMusicFilesStayOnYourDisk.text(look.locale)
            } else {
                ""
            };
            (
                words::list_title(look.locale, list.kind, format),
                words::list_note(look.locale, list.kind, list.rows.len(), &review.summary),
                track_list(state, look, list),
                bar()
                    .child(footer_note(note, p.muted))
                    .child(back_button(look)),
            )
        }),
        View::Notes => review.map_or_else(empty, |(_, review)| {
            (
                TextKey::TransferNotes.text(look.locale).into(),
                source(false),
                notes_page(look, &review.warnings),
                bar().child(spacer()).child(back_button(look)),
            )
        }),
        View::Importing => (
            TextKey::TransferImporting.text(look.locale).into(),
            source(false),
            importing_page(look, transfer),
            bar().child(spacer()).child(hide_button(look)),
        ),
        View::Imported(done) => (
            TextKey::TransferImportComplete.text(look.locale).into(),
            format!("{} · {:?}", source(false), done.mode),
            imported_page(look, done),
            imported_footer(look, done),
        ),
        View::Exporting => (
            TextKey::TransferExporting2.text(look.locale).into(),
            export(),
            running_page(look, transfer),
            running_footer(look, transfer),
        ),
        View::Exported(done) => (
            TextKey::TransferExportComplete.text(look.locale).into(),
            export(),
            exported_page(state, look, done),
            bar()
                .child(
                    button(
                        p,
                        "transfer-open-folder",
                        TextKey::TransferOpenFolder.text(look.locale),
                        Tone::Plain,
                    )
                    .on_press(|state: &mut State| state.open_transfer_folder(false)),
                )
                .child(spacer())
                .child(done_button(look)),
        ),
        View::UsbList(page) => {
            let ready = transfer.usb.ready();
            let about = ready.map_or(String::new(), |ready| {
                usb_ui::list_note(look, *page, &ready.shown)
            });
            (
                usb_ui::list_title(look, *page),
                about,
                usb_ui::list_page(state, look, *page),
                usb_ui::list_footer(look, *page),
            )
        }
        View::UsbCopying => {
            let ready = transfer.usb.ready();
            let (title, about) = match ready {
                Some(ready) => (
                    usb_ui::copying_title(look, &ready.shown.drive),
                    usb_ui::copying_about(look, &ready.shown),
                ),
                None => (
                    TextKey::TransferCopying.text(look.locale).to_owned(),
                    String::new(),
                ),
            };
            (
                title,
                about,
                usb_ui::copying_page(state, look),
                usb_ui::copying_footer(state, look),
            )
        }
        View::UsbDone(done) => (
            usb_ui::done_title(look),
            usb_ui::done_about(look, done),
            usb_ui::done_page(state, look, done),
            usb_ui::done_footer(look),
        ),
        View::UsbStopped(stopped) => (
            usb_ui::stopped_title(look),
            words::drive_title(&stopped.drive),
            usb_ui::stopped_page(look, stopped),
            usb_ui::stopped_footer(look),
        ),
        View::Failed(failure) => (
            match failure.tab {
                Tab::Import => TextKey::TransferImportStopped.text(look.locale),
                Tab::Export => TextKey::TransferExportStopped.text(look.locale),
            }
            .into(),
            match failure.tab {
                Tab::Import => source(false),
                Tab::Export => export(),
            },
            failed_page(look, failure),
            failed_footer(look),
        ),
    };
    let close = el()
        .key("transfer-x")
        .role("button")
        .label(TextKey::TransferCloseAccessible.text(state.settings.locale))
        .focusable(true)
        .press_on_return()
        .size(24.0, 24.0)
        .min_w(24.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(State::close_editor)
        .child(label("×", 15.0, 800.0, p.ink))
        .tooltip(TooltipId::TransferClose);
    let mut card = col()
        .key("transfer-card")
        .w(WIDTH)
        .min_w(WIDTH)
        .px(PAD)
        .py(12.0)
        .items_start()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel)
        .border(1.0, p.control_hover_line)
        .shadow(6.0, 24.0, Color::BLACK.alpha(0.55))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(label(&title, TYPE_PANEL_TITLE, 800.0, p.ink))
                .child(close),
        );
    card = if matches!(transfer.view, View::Page) {
        card.child(
            row()
                .w_full()
                .pt(5.0)
                .gap(4.0)
                .child(tab_button(look, transfer, Tab::Import))
                .child(tab_button(look, transfer, Tab::Export)),
        )
    } else {
        card.child(
            label(&about, TYPE_BUTTON_SMALL, 500.0, p.muted)
                .truncate()
                .w_full()
                .pb(9.0)
                .dynamic_tooltip(about.clone(), None),
        )
    };
    let card = card
        .child(rule(p))
        .child(body)
        .child(rule(p).mt(10.0).mb(10.0))
        .child(footer);
    Some(editor_overlay(
        "transfer-overlay",
        TextKey::UiImportAndExport.text(state.settings.locale),
        card,
        window_controls,
    ))
}
