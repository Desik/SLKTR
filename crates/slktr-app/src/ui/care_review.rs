//! Library Care review dialogs, shown above Settings.

use super::icons::CLOSE;
use super::theme::{HARDWARE_RADIUS, Palette, label};
use crate::State;
use crate::library_care::{Kind, ListKind, Review, ReviewRow};
use rune::{Anim, Color, Cursor, El, GrowthSpec, ScrollSpec, Tx, col, el, icon, row};
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::Locale;
use slktr_ui::button::{TextButton, TextButtonColors, text_button};
use slktr_ui::scrollbar::with_scroll_bar_keyed;
use std::borrow::Cow;

const CARD_WIDTH: f32 = 586.0;
const CARD_HEIGHT: f32 = 340.0;
const CARD_PADDING: f32 = 13.0;
const WINDOW_MARGIN: f32 = 16.0;
const COPY: f32 = 11.0;
const META: f32 = 10.0;

fn rule(p: &Palette) -> El {
    el().w_full().h(1.0).shrink_by(0.0).fill(p.line)
}

fn button(
    p: &Palette,
    key: &'static str,
    caption: &str,
    height: f32,
    accent: Option<Color>,
    disabled: bool,
) -> El {
    text_button(
        TextButton {
            height: Some(height),
            pad_x: 7.0,
            font: META,
            press_on_return: true,
            disabled,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: accent.map_or(p.panel_hi, |color| p.bg.mix(color, 0.03)),
            border: Some(accent.map_or(p.line, |color| p.line.mix(color, 0.32))),
            ink: accent.unwrap_or(p.muted),
            hover_fill: Some(accent.map_or(p.control_hover, |color| p.bg.mix(color, 0.07))),
            hover_border: Some(accent.unwrap_or(p.control_hover_line)),
            press_fill: Some(p.well),
        },
    )
    .focus_border(p.focus_ring)
}

fn close_button(locale: Locale, p: &Palette) -> El {
    el().key("care-review-close")
        .role("button")
        .label(TextKey::LibraryHealthCloseReview.text(locale))
        .focusable(true)
        .press_on_return()
        .size(24.0, 24.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .focus_border(p.focus_ring)
        .cursor(Cursor::Pointer)
        .on_press(State::close_editor)
        .child(icon(&CLOSE, 11.0).color(p.ink))
}

fn heading(p: &Palette, caption: &str) -> El {
    label(caption, META, 750.0, p.muted).shrink_by(0.0)
}

fn row_choice(
    locale: Locale,
    p: &Palette,
    face: El,
    index: usize,
    item: &ReviewRow,
    kind: Kind,
    busy: bool,
) -> El {
    let enabled = item.enabled && !busy;
    let role = if kind == Kind::Merge {
        "radio"
    } else {
        "checkbox"
    };
    let face = face
        .key(format!("care-review-row-{index}"))
        .role(role)
        .label(item.name.get(locale))
        .checked(item.selected);
    if enabled {
        face.focusable(true)
            .press_on_return()
            .focus_border(p.focus_ring)
            .hover_fill(p.control_hover)
            .cursor(Cursor::Pointer)
            .on_press(move |state: &mut State| state.care_select(index))
    } else {
        face.disabled(true)
    }
}

fn file_lines(name: &str, detail: &str, ink: Color, secondary: Color) -> El {
    col()
        .min_w(0.0)
        .child(label(name, COPY, 500.0, ink).w_full().truncate())
        .children(
            (!detail.is_empty()).then(|| label(detail, META, 500.0, secondary).w_full().truncate()),
        )
}

fn relink_body(locale: Locale, p: &Palette, review: &Review, busy: bool, current_width: f32) -> El {
    let folder = row()
        .w_full()
        .h(24.0)
        .items_center()
        .gap(8.0)
        .child(heading(p, TextKey::LibraryHealthSearchFolder.text(locale)).w(112.0))
        .child(
            label(&review.path, COPY, 500.0, p.ink)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            button(
                p,
                "care-review-change-folder",
                TextKey::LibraryHealthChangeFolder.text(locale),
                20.0,
                None,
                busy,
            )
            .on_press(State::care_relink),
        );
    let columns = row()
        .w_full()
        .h(24.0)
        .items_center()
        .gap(8.0)
        .pl(22.0)
        .child(heading(p, TextKey::LibraryHealthCurrentFile.text(locale)).w(current_width))
        .child(heading(p, TextKey::LibraryHealthProposedFile.text(locale)));
    let mut body = col().w_full().child(folder).child(columns).child(rule(p));

    for (index, item) in review.rows.iter().enumerate() {
        let check = el()
            .size(13.0, 13.0)
            .shrink_by(0.0)
            .center()
            .radius(HARDWARE_RADIUS)
            .fill(if item.selected {
                p.bg.mix(p.green, 0.05)
            } else {
                p.panel_hi
            })
            .border(
                1.0,
                if item.selected {
                    p.green
                } else {
                    p.control_hover_line
                },
            )
            .children(item.selected.then(|| label("✓", META, 750.0, p.green)));
        let note_color = if item.enabled && !item.unsure {
            p.green
        } else {
            p.amber
        };
        let face = row()
            .w_full()
            .h(42.0)
            .shrink_by(0.0)
            .pl(1.0)
            .gap(8.0)
            .items_center()
            .child(check)
            .child(
                file_lines(
                    item.name.get(locale),
                    item.detail.get(locale),
                    p.ink,
                    p.muted,
                )
                .w(current_width),
            )
            .child(
                file_lines(
                    item.target.get(locale),
                    item.note.get(locale),
                    p.ink,
                    note_color,
                )
                .grow(1.0),
            );
        body = body
            .child(row_choice(locale, p, face, index, item, review.kind, busy))
            .child(rule(p));
    }

    body.child(review_notes(locale, p, review))
}

fn merge_body(locale: Locale, p: &Palette, review: &Review, busy: bool) -> El {
    let group = row()
        .w_full()
        .h(32.0)
        .gap(8.0)
        .items_center()
        .child(
            label(&review.path, COPY, 750.0, p.ink)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(heading(
            p,
            &format!(
                "{}{}",
                if review.detail.is_empty() {
                    String::new()
                } else {
                    format!("{}  ·  ", review.detail)
                },
                say::LibraryHealthEntries {
                    count: review.rows.len().to_string()
                }
                .with(locale)
            ),
        ));
    let mut entries = col()
        .w_full()
        .gap(3.0)
        .role("radiogroup")
        .label(TextKey::LibraryHealthKeepEntry.text(locale));
    for (index, item) in review.rows.iter().enumerate() {
        let outline = if item.selected {
            p.green
        } else {
            p.control_hover_line
        };
        let radio = el()
            .size(11.0, 11.0)
            .shrink_by(0.0)
            .center()
            .radius(6.0)
            .border(1.0, outline)
            .children(
                item.selected
                    .then(|| el().size(5.0, 5.0).radius(3.0).fill(p.green)),
            );
        let (status, color) = if item.selected {
            (TextKey::LibraryHealthKeep.text(locale), p.green)
        } else {
            (TextKey::LibraryHealthMergeIntoEntry.text(locale), p.muted)
        };
        let face = row()
            .w_full()
            .h(41.0)
            .shrink_by(0.0)
            .px(8.0)
            .gap(8.0)
            .items_center()
            .radius(HARDWARE_RADIUS)
            .fill(if item.selected {
                p.bg.mix(p.green, 0.015)
            } else {
                p.panel_hi
            })
            .border(
                1.0,
                if item.selected {
                    p.line.mix(p.green, 0.32)
                } else {
                    p.line
                },
            )
            .child(radio)
            .child(
                file_lines(
                    item.name.get(locale),
                    item.detail.get(locale),
                    p.ink,
                    p.muted,
                )
                .grow(1.0),
            )
            .child(label(status, META, 750.0, color).shrink_by(0.0));
        entries = entries.child(row_choice(locale, p, face, index, item, review.kind, busy));
    }

    col()
        .w_full()
        .child(group)
        .child(entries)
        .child(review_notes(locale, p, review))
}

fn restore_body(locale: Locale, p: &Palette, review: &Review, busy: bool) -> El {
    let (directory, file) = review
        .path
        .rsplit_once(['/', '\\'])
        .unwrap_or(("", &review.path));
    let saved = crate::library_care::day_and_time(locale, &review.detail);
    let place = [directory, &saved]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("  ·  ");
    let zipped = file.to_ascii_lowercase().ends_with(".zip");
    let format = if review.summary.is_empty() {
        if zipped {
            TextKey::BackupZip.text(locale).to_owned()
        } else {
            TextKey::LibraryHealthBackupFolder.text(locale).to_owned()
        }
    } else {
        review.summary.get(locale).to_uppercase()
    };
    let backup = col()
        .w_full()
        .min_h(58.0)
        .px(10.0)
        .py(8.0)
        .gap(5.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    label(file, COPY, 750.0, p.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(heading(p, &format)),
        )
        .children(
            (!place.is_empty()).then(|| label(&place, META, 500.0, p.muted).w_full().truncate()),
        );
    let mut body = col()
        .w_full()
        .child(
            row()
                .w_full()
                .h(29.0)
                .items_center()
                .justify_between()
                .child(heading(
                    p,
                    TextKey::LibraryHealthSelectedBackup.text(locale),
                ))
                .child(
                    button(
                        p,
                        "care-review-choose-backup",
                        TextKey::LibraryHealthChooseBackup.text(locale),
                        20.0,
                        None,
                        busy,
                    )
                    .on_press(move |state: &mut State, tx: &mut rune::Tx| {
                        state.care_restore(zipped, tx)
                    }),
                ),
        )
        .child(backup)
        .child(
            heading(p, TextKey::LibraryHealthInBackup.text(locale))
                .pt(12.0)
                .pb(4.0),
        );

    for (index, item) in review.rows.iter().enumerate() {
        if index > 0 {
            body = body.child(rule(p));
        }
        body = body.child(
            row()
                .w_full()
                .min_h(25.0)
                .gap(8.0)
                .items_center()
                .justify_between()
                .key(format!("care-review-row-{index}"))
                .child(
                    label(item.name.get(locale), COPY, 500.0, p.ink)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(
                    label(item.target.get(locale), COPY, 500.0, p.muted)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }

    body.child(review_notes(locale, p, review))
}

const LIST_ROW_H: f32 = 37.0;

/// Tracks behind a result. A lost drive can list thousands, so only visible rows are built.
fn list_body(state: &State, p: &Palette, review: &Review, reason_x: f32) -> El {
    let locale = state.settings.locale;
    if review.rows.is_empty() {
        let (title, detail) = match review.kind {
            Kind::List(ListKind::Missing) => (
                TextKey::LibraryHealthNoMissing.text(locale),
                TextKey::LibraryHealthAllFound.text(locale),
            ),
            _ => (
                TextKey::LibraryHealthEmpty.text(locale),
                TextKey::LibraryHealthTracksRemoved.text(locale),
            ),
        };
        return col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .center()
            .gap(6.0)
            .child(label(title, COPY, 500.0, p.ink))
            .child(label(detail, META, 500.0, p.muted));
    }
    let rows = col()
        .key("care-review-list")
        .label(TextKey::TransferTracksAccessible.text(locale))
        .focusable(true)
        .focus_border(p.focus_ring)
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .key("care-review-list-rows")
                .w_full()
                .min_w(0.0)
                .growth(GrowthSpec::default())
                .virtual_rows::<State>(
                    review.rows.len(),
                    LIST_ROW_H,
                    |_, index| Cow::Owned(format!("care-review-row-{index}")),
                    move |state, index| list_row(state, index, reason_x),
                )
                .virtual_rows_version(review.rows.len() as u64),
        );
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
            row()
                .w_full()
                .h(27.0)
                .shrink_by(0.0)
                .items_center()
                .child(heading(p, TextKey::LibraryHealthTrackHeading.text(locale)).w(reason_x))
                .child(heading(p, TextKey::LibraryHealthReasonHeading.text(locale))),
        )
        .child(rule(p))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(with_scroll_bar_keyed::<State>(
                    "care-review-list",
                    p,
                    &state.care.list_scroll,
                    "care-review-list",
                    TextKey::LibraryHealthTrackScrollbar.text(locale),
                    rows,
                )),
        )
        .children((!review.summary.is_empty()).then(|| {
            label(review.summary.get(locale), COPY, 500.0, p.muted)
                .w_full()
                .wrap()
                .shrink_by(0.0)
                .pb(8.0)
        }))
}

fn list_row(state: &State, index: usize, reason_x: f32) -> El {
    let locale = state.settings.locale;
    let p = &state.active_palette;
    let review = state.care.review();
    let Some(item) = review.rows.get(index) else {
        return el().h(LIST_ROW_H);
    };
    // An audit result is advice, not a fault.
    let color = if review.kind == Kind::List(ListKind::Audio) {
        p.muted
    } else {
        p.amber
    };
    col()
        .w_full()
        .h(LIST_ROW_H)
        .pr(14.0)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .items_center()
                .child(
                    file_lines(
                        item.name.get(locale),
                        item.detail.get(locale),
                        p.ink,
                        p.muted,
                    )
                    .w(reason_x)
                    .pr(12.0),
                )
                .child(
                    label(item.note.get(locale), META, 500.0, color)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        )
        .child(rule(p))
}

fn review_notes(locale: Locale, p: &Palette, review: &Review) -> El {
    let mut notes = col().w_full().pt(10.0).gap(6.0);
    if review.kind != Kind::Restore && !review.summary.is_empty() {
        if review.kind == Kind::Merge {
            notes = notes.child(heading(p, TextKey::LibraryHealthAfterMerge.text(locale)));
        }
        notes = notes.child(
            label(review.summary.get(locale), COPY, 500.0, p.muted)
                .w_full()
                .wrap(),
        );
    }
    if !review.warning.is_empty() {
        let warning = label(review.warning.get(locale), COPY, 500.0, p.amber)
            .w_full()
            .wrap();
        notes = notes.child(if review.kind == Kind::Restore {
            col()
                .w_full()
                .px(10.0)
                .py(6.0)
                .radius(HARDWARE_RADIUS)
                .fill(p.bg.mix(p.amber, 0.02))
                .border(1.0, p.line.mix(p.amber, 0.24))
                .child(warning)
        } else {
            warning
        });
    }
    notes
}

pub(crate) fn overlay(state: &State) -> Option<El> {
    let locale = state.settings.locale;
    let review = state.care_review()?;
    let p = &state.active_palette;
    let busy = state.library_job_busy();
    let [window_w, window_h] = state.window_size();
    // Rune lays out the window and the card in logical points at the current DPI.
    let width = CARD_WIDTH.min((window_w - 2.0 * WINDOW_MARGIN).max(0.0));
    let height = CARD_HEIGHT.min((window_h - 2.0 * WINDOW_MARGIN).max(0.0));
    let (kind_key, accent, body) = match review.kind {
        Kind::Relink => {
            let current_width = (width - 2.0 * CARD_PADDING) * 0.39 - 8.0;
            (
                "relink",
                p.green,
                relink_body(locale, p, review, busy, current_width.max(0.0)),
            )
        }
        Kind::Merge => ("merge", p.amber, merge_body(locale, p, review, busy)),
        Kind::Restore => (
            "restore",
            p.red,
            restore_body(state.settings.locale, p, review, busy),
        ),
        Kind::List(kind) => {
            let reason_x = ((width - 2.0 * CARD_PADDING) * 0.535).max(0.0);
            let accent = if kind == ListKind::Duplicates {
                p.amber
            } else {
                p.green
            };
            ("list", accent, list_body(state, p, review, reason_x))
        }
    };
    let is_list = matches!(review.kind, Kind::List(_));
    let title = review.title.get(locale).to_uppercase();
    let header = col()
        .w_full()
        .shrink_by(0.0)
        .gap(3.0)
        .pb(8.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    label(&title, 13.0, 800.0, p.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(close_button(locale, p)),
        )
        .child(
            label(review.subtitle.get(locale), COPY, 500.0, p.muted)
                .w_full()
                .wrap(),
        );
    let footer = row()
        .w_full()
        .shrink_by(0.0)
        .items_center()
        .gap(8.0)
        .pt(11.0)
        .child(
            label(review.footer.get(locale), META, 500.0, p.muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            button(
                p,
                "care-review-cancel",
                if review.apply.is_empty() {
                    TextKey::RecordingExportCloseButton.text(locale)
                } else {
                    TextKey::CommonCancelButton.text(locale)
                },
                24.0,
                None,
                false,
            )
            .autofocus()
            .on_press(State::close_editor),
        )
        .children((!review.apply.is_empty()).then(|| {
            let apply = button(
                p,
                "care-review-apply",
                &review.apply.get(locale).to_uppercase(),
                24.0,
                Some(accent),
                busy || !review.enabled,
            );
            if is_list {
                apply.on_press(|state: &mut State, tx: &mut Tx| state.care_fix_list(tx))
            } else {
                apply.on_press(State::care_apply)
            }
        }));
    // A list scrolls its own rows under fixed column names.
    let body = if is_list {
        body
    } else {
        col()
            .key(format!("care-review-scroll-{kind_key}"))
            .label(TextKey::LibraryHealthReviewDetails.text(locale))
            .focusable(true)
            .focus_border(p.focus_ring)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .py(7.0)
            .scroll(ScrollSpec::default())
            .child(body.shrink_by(0.0))
    };
    let card = col()
        .key("care-review-card")
        .role("dialog")
        .label(review.title.get(locale))
        .size(width, height)
        .px(CARD_PADDING)
        .pt(8.0)
        .pb(12.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.bg)
        .border(1.0, p.control_hover_line)
        .modal(false, State::close_editor)
        .child(header)
        .child(rule(p))
        .child(body)
        .child(rule(p))
        .child(footer);

    Some(
        el().key("care-review-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .w_full()
            .h_full()
            .center()
            .fill(Color::BLACK.alpha(0.47))
            .transition_motion(Anim::INSTANT, Anim::INSTANT)
            .instant_entrances()
            .on_background_press(|_: &mut State| {})
            .child(card),
    )
}
