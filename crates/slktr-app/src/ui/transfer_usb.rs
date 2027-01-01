//! The USB DRIVE page of the IMPORT AND EXPORT window, its lists, and the copy around it.

use super::*;
use crate::transfer::usb::{DriveList, UsbDone, UsbPage, UsbPlanState, UsbShown, UsbStopped};
use slktr_core::i18n::TextKey;
use slktr_core::usb_export::{UsbDrive, UsbList as CoreList, UsbStep, UsbStop};

const USB_LINE_H: f32 = 32.0;
const USB_ROW_H: f32 = 37.0;
const USB_ROWS_SHOWN: f32 = 8.0;
const USB_RIGHT_W: f32 = 250.0;

fn centered(look: Look, title: &str, detail: &str) -> El {
    let p = look.p;
    let mut block = col()
        .w_full()
        .items_center()
        .pt(30.0)
        .pb(26.0)
        .gap(7.0)
        .child(label(title, TYPE_BUTTON, 750.0, p.ink));
    if !detail.is_empty() {
        block = block.child(label(detail, TYPE_BUTTON_SMALL, 500.0, p.muted).wrap());
    }
    block
}

/// A line of the USB page: a label and its controls.
fn usb_line(p: &Palette, name: &str, control: El, note: Option<(&str, Color)>) -> El {
    row()
        .w_full()
        .h(USB_LINE_H)
        .min_h(USB_LINE_H)
        .shrink_by(0.0)
        .items_center()
        .child(
            label(name, TYPE_BUTTON_SMALL, 500.0, p.muted)
                .w(NAME_W)
                .min_w(NAME_W)
                .shrink_by(0.0),
        )
        .child(control)
        .children(note.map(|(note, color)| {
            label(note, TYPE_META, 500.0, color)
                .ml(10.0)
                .min_w(0.0)
                .truncate()
        }))
}

/// One number of CHECK with its link, which opens its list.
fn count_link(look: Look, key: &str, count: usize, name: &str, color: Color, page: UsbPage) -> El {
    let locale = look.locale;
    let p = look.p;
    let color = if count == 0 { p.muted } else { color };
    let number = label(&look.n(count), TYPE_BUTTON_SMALL, 700.0, color).shrink_by(0.0);
    let cell = row().shrink_by(0.0).items_center().gap(6.0).child(number);
    if count == 0 {
        cell.child(label(name, TYPE_BUTTON_SMALL, 500.0, p.muted))
    } else {
        cell.child(
            link(
                p,
                key.to_owned(),
                name,
                color,
                TextKey::LibraryShowCount.with(locale, &[&count.to_string(), name]),
            )
            .on_press(move |state: &mut State| state.usb_show_page(page)),
        )
    }
}

/// `Serato changed 2 of these crates.`, or the other lists that changed outside SLKTR.
fn changed_lists_text(locale: Locale, shown: &UsbShown) -> String {
    let crates = shown
        .changed_lists
        .iter()
        .filter(|path| path.to_ascii_lowercase().starts_with("_serato_/"))
        .count();
    let all = shown.changed_lists.len();
    if crates == all && crates > 0 {
        if locale == Locale::En {
            format!("Serato changed {crates} of these crates.")
        } else {
            format!("Serato cambió {crates} de estos crates.")
        }
    } else if locale == Locale::En {
        format!("{all} lists on the drive changed outside SLKTR.")
    } else {
        format!("{all} listas de la unidad cambiaron fuera de SLKTR.")
    }
}

fn changed_box(state: &State, look: Look, shown: &UsbShown) -> El {
    let p = look.p;
    let usb = &state.transfer.usb;
    let keep = choice(
        p,
        "usb-keep-lists".into(),
        TextKey::TransferKeepThem.text(look.locale),
        TextKey::TransferListsOnTheDrive.text(look.locale),
        !usb.replace_lists,
        false,
    )
    .on_press(|state: &mut State| state.keep_usb_lists());
    let replace = choice(
        p,
        "usb-replace-lists".into(),
        TextKey::TransferReplace.text(look.locale),
        TextKey::TransferListsOnTheDrive.text(look.locale),
        usb.replace_lists,
        false,
    )
    .on_press(|state: &mut State| state.ask_usb_replace_lists());
    amber_box(
        p,
        "usb-changed-lists",
        &changed_lists_text(look.locale, shown),
        Some(choices([keep, replace])),
    )
}

fn space_block(look: Look, shown: &UsbShown) -> El {
    let p = look.p;
    let more = shown.needed.saturating_sub(shown.free);
    let (left, color) = if shown.fits {
        (
            format!(
                "{} {}",
                TextKey::TransferNeeds.text(look.locale),
                words::bytes(look.locale, shown.needed)
            ),
            p.green,
        )
    } else {
        (
            pick(
                look.locale,
                format!(
                    "Not enough space: {} more needed.",
                    words::bytes(look.locale, more)
                ),
                format!("Falta espacio: {} más.", words::bytes(look.locale, more)),
            ),
            p.red,
        )
    };
    let right = format!(
        "{} {}",
        words::bytes(look.locale, shown.free),
        TextKey::TransferFree.text(look.locale)
    );
    let size = shown.drive.size.max(1) as f32;
    let used = (shown.drive.size.saturating_sub(shown.drive.free) as f32 / size).clamp(0.0, 1.0);
    let used_pct = used * 100.0;
    let new_pct = if shown.fits {
        (shown.needed as f32 / size * 100.0).clamp(0.0, 100.0 - used_pct)
    } else {
        100.0 - used_pct
    };
    let fill = if shown.fits { p.green } else { p.red };
    let mut bar_el = row()
        .w_full()
        .h(8.0)
        .shrink_by(0.0)
        .fill(p.well)
        .border(1.0, p.line);
    if used_pct > 0.0 {
        bar_el = bar_el.child(
            el().h_full()
                .w_frac(used_pct / 100.0)
                .shrink_by(0.0)
                .fill(p.control_hover_line),
        );
    }
    if new_pct > 0.0 {
        bar_el = bar_el.child(
            el().h_full()
                .w_frac(new_pct / 100.0)
                .shrink_by(0.0)
                .fill(fill),
        );
    }
    col()
        .w_full()
        .shrink_by(0.0)
        .child(
            row()
                .w_full()
                .pt(8.0)
                .pb(6.0)
                .items_center()
                .child(label(&left, TYPE_BUTTON_SMALL, 700.0, color))
                .child(spacer())
                .child(label(&right, TYPE_META, 500.0, p.muted)),
        )
        .child(bar_el)
}

fn checks(state: &State, look: Look) -> (El, f32) {
    let p = look.p;
    let usb = &state.transfer.usb;
    let mut height = 29.0;
    let mut page = col().w_full().shrink_by(0.0).child(heading(
        p,
        TextKey::TransferCheck.text(look.locale),
        None,
    ));
    match &usb.plan {
        UsbPlanState::Waiting => {
            height += 22.0;
            page = page.child(
                label(
                    TextKey::TransferChecking2.text(look.locale),
                    TYPE_BUTTON_SMALL,
                    500.0,
                    p.muted,
                )
                .pt(7.0),
            );
        }
        UsbPlanState::Failed(error) => {
            height += 30.0;
            page = page.child(
                label(
                    reason(error).get(look.locale),
                    TYPE_BUTTON_SMALL,
                    500.0,
                    p.amber,
                )
                .wrap()
                .w_full()
                .pt(7.0),
            );
        }
        UsbPlanState::Ready(ready) => {
            let shown = &ready.shown;
            height += 52.0;
            let mut first = vec![count_link(
                look,
                "usb-open-new",
                shown.new,
                TextKey::TransferNew.text(look.locale),
                p.green,
                UsbPage::New,
            )];
            if shown.unchanged > 0 {
                first.push(count_link(
                    look,
                    "usb-open-unchanged",
                    shown.unchanged,
                    TextKey::TransferUnchanged.text(look.locale),
                    p.muted,
                    UsbPage::Unchanged,
                ));
            }
            if shown.renamed > 0 {
                first.push(count_link(
                    look,
                    "usb-open-names",
                    shown.renamed,
                    TextKey::TransferNamesChanged.text(look.locale),
                    p.ink,
                    UsbPage::Names,
                ));
            }
            let first = row().w_full().shrink_by(0.0).gap(28.0).children(first);
            let mut second = Vec::new();
            if shown.changed > 0 {
                second.push(count_link(
                    look,
                    "usb-open-changed",
                    shown.changed,
                    TextKey::TransferChangedOnTheDrive.text(look.locale),
                    p.amber,
                    UsbPage::Changed,
                ));
            }
            if shown.newer > 0 {
                second.push(count_link(
                    look,
                    "usb-open-newer",
                    shown.newer,
                    TextKey::TransferForNewerPlayersOnly.text(look.locale),
                    p.amber,
                    UsbPage::Newer,
                ));
            }
            if shown.missing_total() > 0 {
                second.push(count_link(
                    look,
                    "usb-open-missing",
                    shown.missing_total(),
                    TextKey::TransferMissingFiles.text(look.locale),
                    p.amber,
                    UsbPage::Missing,
                ));
            }
            height += if second.is_empty() { 0.0 } else { 26.0 };
            page = page.child(
                col()
                    .w_full()
                    .shrink_by(0.0)
                    .pt(7.0)
                    .gap(5.0)
                    .child(first)
                    .children(
                        (!second.is_empty())
                            .then(|| row().w_full().shrink_by(0.0).gap(28.0).children(second)),
                    ),
            );
            height += 44.0;
            page = page.child(space_block(look, shown));
        }
    }
    (page, height)
}

pub(super) fn export_page(state: &State, look: Look) -> El {
    let p = look.p;
    let export = &state.transfer.export;
    let usb = &state.transfer.usb;
    let mut page = col()
        .w_full()
        .shrink_by(0.0)
        .pt(4.0)
        .child(super::export_to_line(state, look));
    let drives = match &usb.drives {
        DriveList::Loading => {
            let body = page.child(rule(p).mt(5.0)).child(centered(
                look,
                TextKey::TransferLookingForDrives.text(look.locale),
                "",
            ));
            return tall(state, &state.transfer.page_scroll, 120.0, body);
        }
        DriveList::Failed(error) => {
            let body = page.child(rule(p).mt(5.0)).child(centered(
                look,
                TextKey::TransferCouldNotAskTheSystemForIts.text(look.locale),
                reason(error).get(look.locale),
            ));
            return tall(state, &state.transfer.page_scroll, 120.0, body);
        }
        DriveList::Ready(drives) if drives.is_empty() => {
            let body = page.child(rule(p).mt(5.0)).child(centered(
                look,
                TextKey::TransferNoUsbDriveFound.text(look.locale),
                TextKey::TransferConnectOneAndSearchAgain.text(look.locale),
            ));
            return tall(state, &state.transfer.page_scroll, 120.0, body);
        }
        DriveList::Ready(drives) => drives,
    };
    let ready = usb.ready();
    let mut height = 32.0;

    // What to export.
    let all = state.library.custom_crates.len() + state.library.virtual_crates.len();
    let amount = if export.everything {
        ready
            .map(|ready| {
                format!(
                    "{}, {}",
                    words::tracks(look.locale, ready.shown.total),
                    words::crates(look.locale, ready.shown.playlists)
                )
            })
            .unwrap_or_default()
    } else {
        pick(
            look.locale,
            format!("{} of {} chosen", look.n(export.chosen.len()), look.n(all)),
            format!(
                "{} de {} elegidos",
                look.n(export.chosen.len()),
                look.n(all)
            ),
        )
    };
    let what = |caption, everything: bool| {
        choice(
            p,
            format!("transfer-everything-{everything}"),
            caption,
            TextKey::TransferWhatToExport.text(look.locale),
            export.everything == everything,
            false,
        )
        .on_press(move |state: &mut State| {
            state.change_export(|export| export.everything = everything);
        })
    };
    page = page.child(usb_line(
        p,
        TextKey::TransferWhatToExport.text(look.locale),
        choices([
            what(TextKey::TransferEverything.text(look.locale), true),
            what(TextKey::TransferChooseCrates.text(look.locale), false),
        ])
        .tooltip(TooltipId::TransferWhat),
        Some((&amount, p.muted)),
    ));
    height += 32.0;
    if !export.everything {
        let rows = all as f32;
        height += 26.0 + rows.min(CRATES_SHOWN) * CRATE_H;
        page = page.child(crate_list(state, look, export));
    }

    // Drive.
    let selected = usb.drive.as_ref();
    let options: Vec<El> = drives
        .iter()
        .enumerate()
        .map(|(index, drive)| {
            let on = selected == Some(&drive.root);
            let root = drive.root.clone();
            let caption = words::drive_title(drive);
            choice(
                p,
                format!("usb-drive-{index}"),
                &caption,
                TextKey::TransferDrive.text(look.locale),
                on,
                false,
            )
            .on_press(move |state: &mut State| state.usb_select_drive(root.clone()))
        })
        .collect();
    let format = usb
        .selected_drive()
        .map(|drive| drive.format.clone())
        .unwrap_or_default();
    let search = small_button(
        p,
        "usb-search".into(),
        TextKey::TransferSearchAgain.text(look.locale),
        Tone::Plain,
    )
    .on_press(|state: &mut State| state.usb_refresh_drives());
    page = page.child(
        row()
            .w_full()
            .h(USB_LINE_H)
            .min_h(USB_LINE_H)
            .shrink_by(0.0)
            .items_center()
            .child(
                label(
                    TextKey::TransferDrive.text(look.locale),
                    TYPE_BUTTON_SMALL,
                    500.0,
                    p.muted,
                )
                .w(NAME_W)
                .min_w(NAME_W)
                .shrink_by(0.0),
            )
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .gap(3.0)
                    .children(options)
                    .child(
                        label(&format, TYPE_META, 500.0, p.muted)
                            .ml(10.0)
                            .shrink_by(0.0),
                    )
                    .child(spacer())
                    .child(search),
            ),
    );
    height += 32.0;

    // Lists.
    let list_choice = |list: CoreList, caption: &str, key: &str| {
        let blocked = ready.is_some_and(|r| r.shown.blocks(list));
        let on = !blocked && usb.lists.has(list);
        let item = row()
            .key(format!("usb-list-{key}"))
            .role("checkbox")
            .disabled(blocked)
            .label(caption.to_string())
            .checked(on)
            .focusable(!blocked)
            .h(22.0)
            .px(9.0)
            .gap(7.0)
            .items_center()
            .shrink_by(0.0)
            .child(
                el().size(12.0, 12.0)
                    .border(
                        1.0,
                        if blocked {
                            p.line
                        } else if on {
                            p.green
                        } else {
                            p.control_hover_line
                        },
                    )
                    .fill(if on { p.green } else { p.well }),
            )
            .child(label(
                caption,
                TYPE_META,
                750.0,
                if blocked { p.line } else { p.ink },
            ));
        if blocked {
            item
        } else {
            item.press_on_return()
                .focus_border(p.focus_ring)
                .cursor(Cursor::Pointer)
                .hover_fill(p.control_hover)
                .on_press(move |state: &mut State| state.toggle_usb_list(list))
        }
    };
    page = page.child(usb_line(
        p,
        TextKey::TransferListsFor.text(look.locale),
        choices([
            list_choice(CoreList::Rekordbox, "REKORDBOX XML", "rekordbox"),
            list_choice(CoreList::Serato, "SERATO", "serato"),
            list_choice(CoreList::EngineDj, "ENGINE DJ", "engine-dj"),
        ]),
        Some((
            TextKey::TransferM3U8IsAlwaysIncluded.text(look.locale),
            p.muted,
        )),
    ));
    height += 32.0;
    if usb.lists.engine_dj && !ready.is_some_and(|r| r.shown.blocks(CoreList::EngineDj)) {
        height += 39.0;
        page = page.child(amber_box(
            p,
            "usb-engine-trial",
            TextKey::UsbEngineTrial.text(look.locale),
            None,
        ));
    }

    // What the drive keeps for itself.
    if let Some(ready) = ready {
        let shown = &ready.shown;
        for (list, reason) in &shown.left_out {
            height += 39.0;
            page = page.child(amber_box(
                p,
                match list {
                    CoreList::EngineDj => "usb-engine-left-out",
                    _ => "usb-left-out",
                },
                &words::left_out(look.locale, *list, *reason),
                None,
            ));
        }
        if shown.has_pioneer {
            height += 39.0;
            page = page.child(amber_box(
                p,
                "usb-pioneer",
                TextKey::TransferRekordboxUsbLibraryFoundItStaysAs.text(look.locale),
                None,
            ));
        }
        if !shown.changed_lists.is_empty() {
            height += 44.0;
            page = page.child(changed_box(state, look, shown));
        }
    }

    // CHECK.
    let (check_page, check_height) = checks(state, look);
    height += check_height;
    page = page.child(check_page);
    tall(state, &state.transfer.page_scroll, height, page)
}

pub(super) fn export_footer(state: &State, look: Look) -> El {
    let p = look.p;
    let usb = &state.transfer.usb;
    let export = &state.transfer.export;
    let drives_ready = matches!(&usb.drives, DriveList::Ready(drives) if !drives.is_empty());
    if !drives_ready {
        let loading = matches!(usb.drives, DriveList::Loading);
        let search = button(
            p,
            "usb-search-footer",
            TextKey::TransferSearchAgain.text(look.locale),
            Tone::Primary,
        )
        .autofocus()
        .on_press(|state: &mut State| state.usb_refresh_drives());
        let search = if loading {
            search.disabled(true).opacity(0.4)
        } else {
            search
        };
        return bar()
            .child(spacer())
            .child(cancel_button(look).on_press(State::close_editor))
            .child(search);
    }
    let ready = usb.ready();
    let (note, color) = if let Some(notice) = &usb.notice {
        (notice.clone(), p.amber)
    } else if export.nothing_chosen() {
        (
            TextKey::TransferChooseAtLeastOneCrate
                .text(look.locale)
                .to_owned(),
            p.amber,
        )
    } else if let UsbPlanState::Failed(error) = &usb.plan {
        (reason(error).get(look.locale).to_owned(), p.amber)
    } else if ready.is_some_and(|ready| !ready.shown.fits) {
        (
            TextKey::TransferChooseFewerCratesOrAnotherDrive
                .text(look.locale)
                .to_owned(),
            p.amber,
        )
    } else if ready.is_none() {
        (
            TextKey::TransferChecking2.text(look.locale).to_owned(),
            p.muted,
        )
    } else {
        (
            TextKey::TransferSlktrDeletesNothingOnTheDrive
                .text(look.locale)
                .to_owned(),
            p.muted,
        )
    };
    let place = usb
        .selected_drive()
        .map(words::drive_place)
        .unwrap_or_default();
    let caption = format!("{} {place}", TextKey::TransferCopyTo.text(look.locale));
    let can = ready.is_some_and(|ready| ready.shown.fits && (ready.plan.is_some() || ready.staged));
    let go = button(p, "usb-copy", &caption, Tone::Primary).tooltip(TooltipId::TransferExport);
    let go = if can {
        go.on_press(State::confirm_usb_copy)
    } else {
        go.disabled(true).opacity(0.4)
    };
    bar()
        .child(footer_note(&note, color))
        .child(cancel_button(look).on_press(State::close_editor))
        .child(go)
}

// ── Lists behind CHECK ────────────────────────────────────────────────────────────────────

fn rows_of(shown: &UsbShown, page: UsbPage) -> usize {
    match page {
        UsbPage::New => shown.rows_new.len(),
        UsbPage::Unchanged => shown.rows_unchanged.len(),
        UsbPage::Names => shown.rows_names.len(),
        UsbPage::Newer => shown.rows_newer.len(),
        UsbPage::Missing => shown.rows_missing.len(),
        UsbPage::Changed => shown.rows_changed.len(),
        UsbPage::Main => 0,
    }
}

pub(super) fn list_title(look: Look, page: UsbPage) -> String {
    match page {
        UsbPage::New => TextKey::TransferNewTracks.text(look.locale),
        UsbPage::Unchanged => TextKey::TransferUnchangedTracks.text(look.locale),
        UsbPage::Names => TextKey::TransferNamesChangedOnTheDrive.text(look.locale),
        UsbPage::Newer => TextKey::TransferForNewerPlayersOnly2.text(look.locale),
        UsbPage::Missing => TextKey::TransferMissingFiles3.text(look.locale),
        UsbPage::Changed => TextKey::TransferChangedOnTheDrive2.text(look.locale),
        UsbPage::Main => TextKey::TransferUsbDrive.text(look.locale),
    }
    .to_owned()
}

pub(super) fn list_note(look: Look, page: UsbPage, shown: &UsbShown) -> String {
    match page {
        UsbPage::New => look
            .t(
                "These files are copied to the drive.",
                "Estos archivos se copian a la unidad.",
            )
            .to_owned(),
        UsbPage::Unchanged => look
            .t(
                "These files are already on the drive and have not changed.",
                "Estos archivos ya están en la unidad y no han cambiado.",
            )
            .to_owned(),
        UsbPage::Names => look
            .t(
                "Only the copies get another name.",
                "Solo las copias reciben otro nombre.",
            )
            .to_owned(),
        UsbPage::Newer => {
            let n = shown.newer;
            if look.locale == Locale::En {
                if n == 1 {
                    "Older players may not play this track. It is copied as it is.".to_owned()
                } else {
                    format!(
                        "Older players may not play these {} tracks. They are copied as they are.",
                        look.n(n)
                    )
                }
            } else if n == 1 {
                "Los reproductores antiguos pueden no reproducir esta pista. Se copia tal cual."
                    .to_owned()
            } else {
                format!(
                    "Los reproductores antiguos pueden no reproducir estas {} pistas. Se copian tal cual.",
                    look.n(n)
                )
            }
        }
        UsbPage::Missing => look
            .t(
                "These files are not on this computer, or are too large for the drive.",
                "Estos archivos no están en esta computadora, o son demasiado grandes para la unidad.",
            )
            .to_owned(),
        UsbPage::Changed => look
            .t(
                "Another program changed these copies after SLKTR copied them.",
                "Otro programa cambió estas copias después de que SLKTR las copiara.",
            )
            .to_owned(),
        UsbPage::Main => String::new(),
    }
}

fn page_key(page: UsbPage) -> &'static str {
    match page {
        UsbPage::New => "usb-list-new",
        UsbPage::Unchanged => "usb-list-unchanged",
        UsbPage::Names => "usb-list-names",
        UsbPage::Newer => "usb-list-newer",
        UsbPage::Missing => "usb-list-missing",
        UsbPage::Changed => "usb-list-changed",
        UsbPage::Main => "usb-list-main",
    }
}

fn right_heading(look: Look, page: UsbPage) -> &'static str {
    match page {
        UsbPage::Names => TextKey::TransferNameOnTheDrive.text(look.locale),
        UsbPage::Newer | UsbPage::Missing => TextKey::TransferWhy.text(look.locale),
        _ => TextKey::TransferFileOnTheDrive.text(look.locale),
    }
}

fn usb_row(state: &State, index: usize) -> El {
    let p = &state.active_palette;
    let empty = || el().h(USB_ROW_H);
    let View::UsbList(page) = &state.transfer.view else {
        return empty();
    };
    let Some(ready) = state.transfer.usb.ready() else {
        return empty();
    };
    let shown = &ready.shown;
    let (title, detail, right, color, right_color) = match page {
        UsbPage::New => shown.rows_new.get(index).map_or_else(
            || (String::new(), String::new(), String::new(), p.ink, p.muted),
            |row| {
                (
                    row.title.clone(),
                    row.file.clone(),
                    row.file.clone(),
                    p.ink,
                    p.muted,
                )
            },
        ),
        UsbPage::Unchanged => shown.rows_unchanged.get(index).map_or_else(
            || (String::new(), String::new(), String::new(), p.ink, p.muted),
            |row| {
                (
                    row.title.clone(),
                    row.file.clone(),
                    row.file.clone(),
                    p.ink,
                    p.muted,
                )
            },
        ),
        UsbPage::Names => shown.rows_names.get(index).map_or_else(
            || (String::new(), String::new(), String::new(), p.ink, p.muted),
            |row| {
                (
                    row.title.clone(),
                    words::rename_reason(state.settings.locale, row.reason).to_owned(),
                    row.file.clone(),
                    p.ink,
                    p.muted,
                )
            },
        ),
        UsbPage::Newer => shown.rows_newer.get(index).map_or_else(
            || (String::new(), String::new(), String::new(), p.ink, p.muted),
            |row| {
                (
                    row.title.clone(),
                    row.file.clone(),
                    words::player_note(state.settings.locale, &row.note),
                    p.ink,
                    p.amber,
                )
            },
        ),
        UsbPage::Missing => shown.rows_missing.get(index).map_or_else(
            || (String::new(), String::new(), String::new(), p.ink, p.muted),
            |row| {
                (
                    row.title.clone(),
                    row.file.clone(),
                    words::missing_reason(state.settings.locale, row.reason).to_owned(),
                    p.ink,
                    p.amber,
                )
            },
        ),
        UsbPage::Changed => shown.rows_changed.get(index).map_or_else(
            || (String::new(), String::new(), String::new(), p.ink, p.muted),
            |row| {
                (
                    row.title.clone(),
                    row.file.clone(),
                    row.file.clone(),
                    p.ink,
                    p.muted,
                )
            },
        ),
        UsbPage::Main => (String::new(), String::new(), String::new(), p.ink, p.muted),
    };
    if title.is_empty() {
        return empty();
    }
    col()
        .w_full()
        .h(USB_ROW_H)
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
                        .child(label(&title, TYPE_BUTTON_SMALL, 700.0, color).truncate())
                        .child(
                            label(&detail, TYPE_META, 500.0, p.muted)
                                .truncate()
                                .w_full()
                                .dynamic_tooltip(detail.clone(), None),
                        ),
                )
                .child(
                    label(&right, TYPE_BUTTON_SMALL, 500.0, right_color)
                        .w(USB_RIGHT_W - 14.0)
                        .truncate()
                        .dynamic_tooltip(right.clone(), None),
                ),
        )
        .child(rule(p))
}

pub(super) fn list_page(state: &State, look: Look, page: UsbPage) -> El {
    let p = look.p;
    let Some(ready) = state.transfer.usb.ready() else {
        return el();
    };
    let shown = &ready.shown;
    let count = rows_of(shown, page);
    if count == 0 {
        return col()
            .w_full()
            .pt(9.0)
            .child(look.text(TextKey::TransferNothingHereNow.text(look.locale), p.muted));
    }
    let height = (count as f32).min(USB_ROWS_SHOWN) * USB_ROW_H;
    let list_key = page_key(page);
    let rows = col()
        .key(list_key)
        .label(TextKey::TransferTracksAccessible.text(look.locale))
        .focusable(true)
        .focus_border(p.focus_ring)
        .w_full()
        .h(height)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(
            col()
                .key(format!("{list_key}-rows"))
                .w_full()
                .min_w(0.0)
                .growth(GrowthSpec::default())
                .virtual_rows::<State>(
                    count,
                    USB_ROW_H,
                    move |_, index| Cow::Owned(format!("{list_key}-row-{index}")),
                    usb_row,
                )
                .virtual_rows_version(count as u64),
        );
    let mut body = col()
        .w_full()
        .shrink_by(0.0)
        .child(
            row()
                .w_full()
                .h(28.0)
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
                    label(right_heading(look, page), TYPE_META, 750.0, p.muted)
                        .w(USB_RIGHT_W - 14.0),
                ),
        )
        .child(rule(p))
        .child(with_scroll_bar_keyed::<State>(
            page_key(page),
            p,
            &state.transfer.usb.scroll,
            page_key(page),
            TextKey::CareTrackScrollbar.text(state.settings.locale),
            rows,
        ));
    if page == UsbPage::Changed {
        let usb = &state.transfer.usb;
        let keep = choice(
            p,
            "usb-keep-tracks".into(),
            TextKey::TransferKeepThem.text(look.locale),
            TextKey::TransferCopiesOnTheDrive.text(look.locale),
            !usb.replace_tracks,
            false,
        )
        .on_press(|state: &mut State| state.keep_usb_tracks());
        let replace = choice(
            p,
            "usb-replace-tracks".into(),
            TextKey::TransferReplace.text(look.locale),
            TextKey::TransferCopiesOnTheDrive.text(look.locale),
            usb.replace_tracks,
            false,
        )
        .on_press(|state: &mut State| state.ask_usb_replace_tracks());
        body = body.child(amber_box(
            p,
            "usb-changed-tracks",
            TextKey::TransferAnotherProgramChangedTheseCopiesOnThe.text(look.locale),
            Some(choices([keep, replace])),
        ));
    }
    body
}

pub(super) fn list_footer(look: Look, page: UsbPage) -> El {
    let note = if page == UsbPage::Newer {
        TextKey::TransferCheckTheManualOfYourPlayer.text(look.locale)
    } else {
        ""
    };
    bar()
        .child(footer_note(note, look.p.muted))
        .child(back_button(look))
}

// ── Copying ───────────────────────────────────────────────────────────────────────────────

fn drive_subtitle(drive: &UsbDrive) -> String {
    let label = drive.label.trim();
    if label.is_empty() {
        words::drive_title(drive)
    } else {
        label.to_owned()
    }
}

pub(super) fn copying_title(look: Look, drive: &UsbDrive) -> String {
    let place = words::drive_place(drive);
    pick(
        look.locale,
        format!("COPYING TO {place}"),
        format!("COPIANDO A {place}"),
    )
}

pub(super) fn copying_about(look: Look, shown: &UsbShown) -> String {
    format!(
        "{} · {} · {}",
        drive_subtitle(&shown.drive),
        words::count(
            look.locale,
            shown.new,
            ("new track", "pista nueva"),
            ("new tracks", "pistas nuevas"),
        ),
        words::bytes(look.locale, shown.needed),
    )
}

fn copy_step(look: Look, mark: &str, color: Color, name: &str, right: &str, strong: bool) -> El {
    let p = look.p;
    col()
        .w_full()
        .shrink_by(0.0)
        .child(
            row()
                .w_full()
                .h(27.0)
                .items_center()
                .gap(8.0)
                .child(
                    label(mark, TYPE_BUTTON, 800.0, color)
                        .w(12.0)
                        .shrink_by(0.0),
                )
                .child(
                    label(
                        name,
                        TYPE_BUTTON_SMALL,
                        600.0,
                        if strong { p.ink } else { p.muted },
                    )
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(label(right, TYPE_META, 600.0, p.muted).shrink_by(0.0)),
        )
        .child(rule(p))
}

pub(super) fn copying_page(state: &State, look: Look) -> El {
    let p = look.p;
    let usb = &state.transfer.usb;
    let progress = &usb.progress;
    let music_done = match progress.step {
        UsbStep::Lists => true,
        UsbStep::Music => progress.total > 0 && progress.done >= progress.total,
        UsbStep::Checking => false,
    };
    let music_now = matches!(progress.step, UsbStep::Music) && !music_done;
    let lists_now = matches!(progress.step, UsbStep::Lists);
    let (m_mark, m_color, m_strong) = if music_done {
        ("✓", p.green, false)
    } else if music_now {
        ("•", p.amber, true)
    } else {
        ("", p.muted, false)
    };
    let music_right = if progress.step == UsbStep::Checking {
        String::new()
    } else {
        format!(
            "{} {} {}",
            look.n(progress.done.min(progress.total)),
            TextKey::TransferOf.text(look.locale),
            look.n(progress.total)
        )
    };
    let (l_mark, l_color, l_strong) = if lists_now {
        ("•", p.amber, true)
    } else {
        ("", p.muted, false)
    };
    let mut body = col().w_full().shrink_by(0.0).pt(3.0).child(copy_step(
        look,
        m_mark,
        m_color,
        TextKey::TransferCopyTheMusic.text(look.locale),
        &music_right,
        m_strong,
    ));
    if music_now && !progress.name.is_empty() {
        body = body.child(
            row().w_full().h(24.0).items_center().pl(20.0).child(
                label(&progress.name, TYPE_META, 500.0, p.muted)
                    .truncate()
                    .min_w(0.0),
            ),
        );
    }
    let percent = match progress.step {
        UsbStep::Music if progress.all_bytes > 0 => {
            (progress.bytes.min(progress.all_bytes) * 100 / progress.all_bytes) as usize
        }
        UsbStep::Lists => 100,
        _ => 0,
    };
    let percent = percent.min(100);
    body = body
        .child(copy_step(
            look,
            l_mark,
            l_color,
            TextKey::TransferWriteTheLists.text(look.locale),
            "",
            l_strong,
        ))
        .child(
            row()
                .w_full()
                .pt(14.0)
                .pb(7.0)
                .items_center()
                .child(label(
                    TextKey::TransferCopying2.text(look.locale),
                    TYPE_BUTTON,
                    750.0,
                    p.ink,
                ))
                .child(spacer())
                .child(mono(format!("{percent}%"), TYPE_BUTTON, 750.0, p.green)),
        )
        .child(
            el().key("usb-progress")
                .role("progressbar")
                .label(TextKey::UiCopy.with(state.settings.locale, &[&percent.to_string()]))
                .w_full()
                .h(8.0)
                .shrink_by(0.0)
                .fill(p.well)
                .border(1.0, p.line)
                .children(
                    (percent > 0)
                        .then(|| el().h_full().w_frac(percent as f32 / 100.0).fill(p.green)),
                ),
        )
        .child(
            label(
                TextKey::TransferDoNotRemoveTheDrive.text(look.locale),
                TYPE_BUTTON_SMALL,
                600.0,
                p.amber,
            )
            .pt(13.0),
        );
    body
}

pub(super) fn copying_footer(state: &State, look: Look) -> El {
    let p = look.p;
    let stopping = state.transfer.cancelling();
    let (note, color) = if stopping {
        (
            TextKey::TransferFinishingThisFile.text(look.locale),
            p.muted,
        )
    } else {
        (
            TextKey::TransferHideLetsYouKeepMixing.text(look.locale),
            p.muted,
        )
    };
    let cancel = cancel_button(look);
    let cancel = if stopping {
        cancel.disabled(true).opacity(0.4)
    } else {
        cancel.on_press(State::cancel_transfer)
    };
    bar()
        .child(footer_note(note, color))
        .child(cancel)
        .child(hide_button(look))
}

// ── Results ───────────────────────────────────────────────────────────────────────────────

pub(super) fn done_title(look: Look) -> String {
    TextKey::TransferCopyComplete.text(look.locale).to_owned()
}

pub(super) fn done_about(look: Look, done: &UsbDone) -> String {
    format!(
        "{} · {} · {}",
        words::drive_title(&done.drive),
        words::tracks(look.locale, done.tracks),
        words::crates(look.locale, done.crates),
    )
}

pub(super) fn done_page(_state: &State, look: Look, done: &UsbDone) -> El {
    let p = look.p;
    let mut page = col().w_full().shrink_by(0.0).pt(3.0);
    let music_note = pick(
        look.locale,
        format!(
            "{} copied, {} unchanged",
            look.n(done.copied),
            look.n(done.unchanged)
        ),
        format!(
            "{} copiadas, {} sin cambios",
            look.n(done.copied),
            look.n(done.unchanged)
        ),
    );
    page = page.child(file_row(
        p,
        TextKey::TransferMusic.text(look.locale),
        "✓",
        p.green,
        true,
        &music_note,
    ));
    if !done.failed.is_empty() {
        page = page.child(file_row(
            p,
            TextKey::TransferNotCopied.text(look.locale),
            "!",
            p.amber,
            true,
            &look.n(done.failed.len()),
        ));
    }
    let mut list_parts = Vec::new();
    if done.m3u8 > 0 {
        list_parts.push(format!("{} M3U8", look.n(done.m3u8)));
    }
    for list in &done.list_kinds {
        list_parts.push(words::list_name(look.locale, *list).to_owned());
    }
    if !list_parts.is_empty() {
        page = page.child(file_row(
            p,
            TextKey::TransferLists.text(look.locale),
            "✓",
            p.green,
            true,
            &list_parts.join(", "),
        ));
    }
    if done.missing > 0 {
        page = page.child(file_row(
            p,
            TextKey::TransferMissingFiles2.text(look.locale),
            "!",
            p.amber,
            true,
            &look.n(done.missing),
        ));
    }
    let mut notes = col().w_full().shrink_by(0.0).pt(9.0).gap(5.0);
    for (title, reason) in done.failed.iter().take(3) {
        notes = notes.child(
            label(&format!("{title}: {reason}"), TYPE_META, 500.0, p.muted)
                .wrap()
                .w_full(),
        );
    }
    if done.kept > 0 {
        notes = notes.child(
            label(
                &pick(
                    look.locale,
                    format!(
                        "{} changed on the drive stay as they are.",
                        look.n(done.kept)
                    ),
                    format!(
                        "{} cambiadas en la unidad se quedan como están.",
                        look.n(done.kept)
                    ),
                ),
                TYPE_BUTTON_SMALL,
                500.0,
                p.muted,
            )
            .wrap()
            .w_full(),
        );
    }
    if done.earlier > 0 {
        notes = notes.child(
            label(
                &pick(
                    look.locale,
                    format!(
                        "{} from earlier exports stay on the drive.",
                        words::tracks(look.locale, done.earlier)
                    ),
                    format!(
                        "{} de exportaciones anteriores se quedan en la unidad.",
                        words::tracks(look.locale, done.earlier)
                    ),
                ),
                TYPE_BUTTON_SMALL,
                500.0,
                p.ink,
            )
            .wrap()
            .w_full(),
        );
    }
    if !done.kept_lists.is_empty() {
        notes = notes.child(
            label(
                &pick(
                    look.locale,
                    format!("Kept on the drive: {}.", done.kept_lists.join(", ")),
                    format!("Se conservan en la unidad: {}.", done.kept_lists.join(", ")),
                ),
                TYPE_BUTTON_SMALL,
                500.0,
                p.muted,
            )
            .wrap()
            .w_full(),
        );
    }
    if done.wrote(CoreList::Rekordbox) {
        notes = notes.child(
            label(
                TextKey::TransferInRekordboxImportSlktrRekordboxXmlFirst.text(look.locale),
                TYPE_BUTTON_SMALL,
                600.0,
                p.amber,
            )
            .wrap()
            .w_full(),
        );
    }
    for warning in done.warnings.iter().take(4) {
        notes = notes.child(
            label(
                &words::warning(look.locale, warning),
                TYPE_META,
                500.0,
                p.muted,
            )
            .truncate()
            .w_full()
            .dynamic_tooltip(words::whole_warning(look.locale, warning), None),
        );
    }
    page = page.child(notes);
    if done.copies.is_some() {
        page = page.child(
            row().w_full().h(26.0).items_center().child(
                link(
                    p,
                    "usb-copies".into(),
                    TextKey::TransferCopiesOfTheReplacedLists.text(look.locale),
                    p.muted,
                    TextKey::UiOpenTheFolderWithTheCopies2
                        .text(look.locale)
                        .into(),
                )
                .on_press(|state: &mut State| state.open_usb_copies()),
            ),
        );
    }
    page
}

pub(super) fn done_footer(look: Look) -> El {
    let p = look.p;
    bar()
        .child(
            button(
                p,
                "usb-open-folder",
                TextKey::TransferOpenFolder.text(look.locale),
                Tone::Plain,
            )
            .on_press(State::open_usb_folder),
        )
        .child(spacer())
        .child(
            label(
                TextKey::TransferEjectTheDriveBeforeYouRemoveIt.text(look.locale),
                TYPE_META,
                500.0,
                p.muted,
            )
            .shrink_by(0.0),
        )
        .child(done_button(look))
}

pub(super) fn stopped_title(look: Look) -> String {
    TextKey::TransferCopyStopped.text(look.locale).to_owned()
}

pub(super) fn stopped_page(look: Look, stopped: &UsbStopped) -> El {
    let p = look.p;
    let l = look.locale;
    let place = words::drive_place(&stopped.drive);
    let title = drive_subtitle(&stopped.drive);
    let of = |n: usize| {
        pick(
            l,
            format!("{} of {}", look.n(n), look.n(stopped.total)),
            format!("{} de {}", look.n(n), look.n(stopped.total)),
        )
    };
    let count = &stopped.copied;
    let (first, color) = match &stopped.stop {
        UsbStop::Cancelled => (
            pick(
                l,
                format!("{} tracks copied. Your lists did not change.", of(*count)),
                format!("{} pistas copiadas. Tus listas no cambiaron.", of(*count)),
            ),
            p.ink,
        ),
        UsbStop::Removed => (
            pick(
                l,
                format!("The drive was removed. {} tracks were copied.", of(*count)),
                format!("Se quitó la unidad. Se copiaron {} pistas.", of(*count)),
            ),
            p.red,
        ),
        UsbStop::OtherDrive => (
            pick(
                l,
                format!("Another drive is at {place} now. Nothing was written to it."),
                format!("Ahora hay otra unidad en {place}. No se escribió nada en ella."),
            ),
            p.red,
        ),
        UsbStop::Full => (
            pick(
                l,
                format!("The drive is full. {} tracks were copied.", of(*count)),
                format!("La unidad está llena. Se copiaron {} pistas.", of(*count)),
            ),
            p.red,
        ),
        UsbStop::NotWritable => (
            pick(
                l,
                format!(
                    "The drive does not let SLKTR write to it. {} tracks were copied.",
                    of(*count)
                ),
                format!(
                    "La unidad no permite escribir a SLKTR. Se copiaron {} pistas.",
                    of(*count)
                ),
            ),
            p.red,
        ),
        UsbStop::Failed(problem) => (
            pick(
                l,
                format!("The copy stopped. {problem}"),
                format!("La copia se detuvo. {}", reason(problem).get(l)),
            ),
            p.red,
        ),
    };
    let second = match &stopped.stop {
        UsbStop::Cancelled => pick(
            l,
            "GO ON keeps what is there and copies the rest.",
            "CONTINUAR conserva lo que hay y copia el resto.",
        )
        .to_owned(),
        UsbStop::Removed => pick(
            l,
            "Connect it again and press GO ON. It keeps what it has.",
            "Conéctala de nuevo y pulsa CONTINUAR. Conserva lo que tiene.",
        )
        .to_owned(),
        UsbStop::OtherDrive => pick(
            l,
            format!("Connect {title} again and press GO ON."),
            format!("Conecta {title} de nuevo y pulsa CONTINUAR."),
        ),
        UsbStop::Full => pick(
            l,
            "Free some space and press GO ON. It keeps what it has.",
            "Libera espacio y pulsa CONTINUAR. Conserva lo que tiene.",
        )
        .to_owned(),
        _ => pick(
            l,
            "Press GO ON to try again. It keeps what is there.",
            "Pulsa CONTINUAR para intentarlo de nuevo. Conserva lo que hay.",
        )
        .to_owned(),
    };
    col()
        .w_full()
        .shrink_by(0.0)
        .pt(6.0)
        .gap(8.0)
        .child(label(&first, TYPE_BUTTON, 750.0, color).wrap().w_full())
        .child(
            label(&second, TYPE_BUTTON_SMALL, 500.0, p.ink)
                .wrap()
                .w_full(),
        )
}

pub(super) fn stopped_footer(look: Look) -> El {
    let p = look.p;
    let close = button(
        p,
        "usb-stopped-close",
        TextKey::TransferClose.text(look.locale),
        Tone::Plain,
    )
    .on_press(State::close_editor);
    let go_on = button(
        p,
        "usb-go-on",
        TextKey::TransferGoOn.text(look.locale),
        Tone::Primary,
    )
    .autofocus()
    .on_press(State::go_on_usb);
    bar().child(spacer()).child(close).child(go_on)
}
