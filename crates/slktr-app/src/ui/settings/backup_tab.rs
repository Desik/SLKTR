//! Backup: copies of the library and settings, how many automatic ones stay, and the newest ones.

#![forbid(unsafe_code)]

use super::library_tab::{
    care_button, care_status, disabled_during_job, heading, heading_row, note, tinted_button,
    warning_button,
};
use super::{SettingsTab, hairline, pane, setting_line};
use crate::State;
use crate::library_care::{day_and_time, file_size};
use crate::ui::controls::tiny_button_tx;
use crate::ui::theme::{Palette, TYPE_BUTTON_SMALL, TYPE_META, label};
use crate::ui::tooltip::{TooltipExt, tr};
use rune::{El, Tx, col, row};
use slktr_core::backup::BackupFile;
use slktr_core::i18n::TextKey;
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_ui::popover::settings_segmented_button;

const CREATE_WORDS: &str =
    "create a backup format zip archive folder save a copy now library settings keybinds";
const AUTOMATIC_WORDS: &str = "automatic backups number to keep all delete old backup";
const RECENT_WORDS: &str = "recent backups restore another backup zip folder made by you";
pub(super) const KEYWORDS: &[&str] = &[CREATE_WORDS, AUTOMATIC_WORDS, RECENT_WORDS];

fn create_section(state: &State, p: &Palette, busy: bool) -> El {
    let locale = state.settings.locale;
    let formats = [
        (
            true,
            TextKey::BackupZip.text(locale),
            TextKey::BackupZipType.text(locale),
        ),
        (
            false,
            TextKey::BackupFolder.text(locale),
            TextKey::BackupFolderType.text(locale),
        ),
    ]
    .map(|(zipped, caption, name)| {
        disabled_during_job(
            settings_segmented_button(
                p,
                format!("settings-care-format-{caption}"),
                caption,
                state.care.zipped == zipped,
                p.muted,
                move |state: &mut State| state.care.zipped = zipped,
            )
            .label(name)
            .tooltip(TooltipId::CareFormat),
            busy,
        )
    });
    let create = tinted_button(
        p,
        "settings-care-backup",
        TextKey::BackupCreateButton.text(locale),
        p.green,
    )
    .h(24.0)
    .on_press(State::care_backup)
    .tooltip(TooltipId::CareBackup);
    col()
        .key("settings-backup")
        .w_full()
        .shrink_by(0.0)
        .child(heading(p, TextKey::BackupCreateHeading.text(locale)))
        .child(
            setting_line(
                p,
                TextKey::BackupFormat.text(locale),
                row().gap(2.0).children(formats),
            )
            .mt(5.0),
        )
        .child(setting_line(
            p,
            TextKey::BackupSaveCopy.text(locale),
            disabled_during_job(create, busy),
        ))
        .child(note(p, TextKey::BackupIncluded.text(locale)).mt(4.0))
        // The line stays when it is empty, so a result does not move the page.
        .child(
            col()
                .w_full()
                .min_h(14.0)
                .mt(6.0)
                .shrink_by(0.0)
                .children(care_status(state, p)),
        )
}

fn automatic_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let choices = [(2, "2"), (5, "5"), (10, "10"), (25, "25"), (0, TextKey::BackupAll.text(locale))].map(|(keep, caption)| {
        let name = if keep == 0 {
            TextKey::BackupKeepAll.text(locale).to_owned()
        } else {
            TextKey::BackupKeepCount.with(locale, &[&keep.to_string()])
        };
        disabled_during_job(
            settings_segmented_button(
                p,
                format!("settings-automatic-backups-{keep}"),
                caption,
                state.settings.automatic_backups == keep,
                p.muted,
                move |state: &mut State| {
                    state.settings.automatic_backups = keep;
                    state.save_settings();
                },
            )
            .label(name),
            state.library_writes_paused(),
        )
        .text_tooltip(
            tr("Automatic backups to keep", "Copias automáticas que se conservan"),
            Some(tr(
                "SLKTR deletes the oldest ones after the next automatic backup. Your own backups stay.",
                "SLKTR borra las más antiguas tras la próxima copia automática. Tus propias copias se conservan.",
            )),
        )
    });
    col()
        .key("settings-automatic-backups")
        .w_full()
        .shrink_by(0.0)
        .child(heading(p, TextKey::BackupAutomaticHeading.text(locale)))
        .child(
            setting_line(
                p,
                TextKey::BackupNumberToKeep.text(locale),
                row().gap(2.0).children(choices),
            )
            .mt(4.0),
        )
        .child(note(p, TextKey::BackupBeforeChanges.text(locale)).mt(3.0))
        .child(note(p, TextKey::BackupKeepsManual.text(locale)).mt(2.0))
}

fn recent_heading(locale: Locale, p: &Palette, busy: bool) -> El {
    let choose = |key, caption, name: &str, zipped| {
        care_button(
            tiny_button_tx(
                p,
                key,
                caption,
                false,
                p.muted,
                move |state: &mut State, tx: &mut Tx| state.care_restore(zipped, tx),
            )
            .label(name.to_owned()),
            TooltipId::CareRestore,
            busy,
        )
    };
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(4.0)
        .child(
            heading_row(p, TextKey::BackupRecentHeading.text(locale), 20.0)
                .justify_between()
                .child(
                    row()
                        .gap(4.0)
                        .items_center()
                        .child(
                            label(
                                TextKey::BackupRestoreAnother.text(locale),
                                TYPE_META,
                                500.0,
                                p.dim,
                            )
                            .mr(5.0),
                        )
                        .child(choose(
                            "settings-care-restore-zip",
                            "ZIP...",
                            TextKey::BackupRestoreZip.text(locale),
                            true,
                        ))
                        .child(choose(
                            "settings-care-restore-folder",
                            TextKey::BackupFolderPicker.text(locale),
                            TextKey::BackupRestoreFolder.text(locale),
                            false,
                        )),
                ),
        )
        .child(hairline(p))
}

fn backup_row(locale: Locale, p: &Palette, file: &BackupFile, busy: bool) -> El {
    let when = day_and_time(locale, &file.made_at);
    let folder = file.path.parent().unwrap_or(&file.path).display();
    let place = if file.automatic {
        TextKey::BackupSettingsFolder.text(locale).to_owned()
    } else {
        folder.to_string()
    };
    let form = if file.zipped {
        "ZIP"
    } else {
        TextKey::BackupFolderKind.text(locale)
    };
    let maker = if file.automatic {
        TextKey::BackupAutomatic.text(locale)
    } else {
        TextKey::BackupMadeByYou.text(locale)
    };
    let source = file.path.clone();
    let restore = disabled_during_job(
        warning_button(
            p,
            format!("settings-care-restore-{}", file.path.display()),
            TextKey::BackupRestoreButton.text(locale),
            p.amber,
            move |state: &mut State| state.preview_care_restore(source.clone()),
        )
        .label(TextKey::BackupRestoreAt.with(locale, &[&when])),
        busy,
    )
    .tooltip(TooltipId::CareRestore);
    let details = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .items_center()
                .child(
                    label(&when, TYPE_BUTTON_SMALL, 700.0, p.ink)
                        .w(152.0)
                        .shrink_by(0.0)
                        .truncate(),
                )
                .child(
                    label(maker, TYPE_META, 500.0, p.muted)
                        .w(91.0)
                        .shrink_by(0.0),
                )
                .child(
                    label(
                        &format!("{form} · {}", file_size(file.size)),
                        TYPE_META,
                        500.0,
                        p.muted,
                    )
                    .min_w(0.0)
                    .truncate(),
                ),
        )
        .child(
            label(&place, TYPE_META, 500.0, p.dim)
                .w_full()
                .truncate()
                .key(format!("settings-backup-place-{}", file.path.display()))
                .text_tooltip(
                    tr("Backup location", "Ubicación de la copia"),
                    Some(file.path.display().to_string().into()),
                ),
        );
    col()
        .w_full()
        .shrink_by(0.0)
        .child(
            row()
                .w_full()
                .h(41.0)
                .gap(8.0)
                .items_center()
                .child(details)
                .child(restore),
        )
        .child(hairline(p))
}

fn recent_section(state: &State, p: &Palette, busy: bool) -> El {
    let locale = state.settings.locale;
    let section = col()
        .key("settings-recent-backups")
        .w_full()
        .shrink_by(0.0)
        .child(recent_heading(locale, p, busy));
    let message = |title: &str, detail: Option<&str>| {
        col()
            .w_full()
            .h(212.0)
            .gap(6.0)
            .center()
            .child(label(title, TYPE_BUTTON_SMALL, 500.0, p.ink))
            .children(detail.map(|detail| label(detail, TYPE_META, 500.0, p.dim)))
    };
    match state.care.backups.as_deref() {
        None => section.child(message(TextKey::BackupLooking.text(locale), None)),
        Some([]) => section.child(message(
            TextKey::BackupEmpty.text(locale),
            Some(TextKey::BackupEmptyHint.text(locale)),
        )),
        Some(files) => section.children(files.iter().map(|file| backup_row(locale, p, file, busy))),
    }
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let shows = |words| state.settings_shows(SettingsTab::Backup, words);
    let busy = state.library_job_busy();
    let mut body = pane().gap(21.0);
    if shows(CREATE_WORDS) {
        body = body.child(create_section(state, p, busy));
    }
    if shows(AUTOMATIC_WORDS) {
        body = body.child(automatic_section(state, p));
    }
    if shows(RECENT_WORDS) {
        body = body.child(recent_section(state, p, busy));
    }
    body
}
