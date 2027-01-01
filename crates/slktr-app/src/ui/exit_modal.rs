//! Shared confirmation dialog for Stop, Exit, preset replace, clear played, library reset, folder
//! removal and deleting a recording: dimmed full-window backdrop with a
//! centered dark flat hardware card matching SLKTR's panel, border and typography language.

use super::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_META, TYPE_PANEL_TITLE, label};
use super::tooltip::{TooltipExt, tr};
use super::transfer_modal;
use crate::recording::clock;
use crate::{PendingModal, State};
use rune::{Color, El, col, el, row};
use slktr_core::i18n::TextKey;
use slktr_core::tooltips::TooltipId;
use slktr_ui::badge::{Badge, badge};
use slktr_ui::button::{TextButton, TextButtonColors, text_button};

const EXIT_MODAL_WIDTH: f32 = 430.0;
const EXIT_BUTTON_W: f32 = 96.0;
const EXIT_BUTTON_H: f32 = 30.0;

#[derive(Clone, Copy)]
enum ConfirmKind {
    Stop,
    Exit,
    ReplacePreset,
    ClearPlayed,
    ResetLibrary,
    RemoveFolder,
    DiscardRecording,
    LargeRemoval,
    ChangeMusicFiles,
    ReplaceUsbLists,
    ReplaceUsbTracks,
}

impl ConfirmKind {
    fn from_state(state: &State) -> Option<Self> {
        match state.confirmation()? {
            PendingModal::Stop => Some(Self::Stop),
            PendingModal::Exit => Some(Self::Exit),
            PendingModal::ReplaceUserPreset => Some(Self::ReplacePreset),
            PendingModal::ClearPlayed => Some(Self::ClearPlayed),
            PendingModal::ResetLibrary => Some(Self::ResetLibrary),
            PendingModal::RemoveFolder(_) => Some(Self::RemoveFolder),
            PendingModal::DiscardRecording(_) => Some(Self::DiscardRecording),
            PendingModal::LargeRemoval => Some(Self::LargeRemoval),
            PendingModal::ChangeMusicFiles => Some(Self::ChangeMusicFiles),
            PendingModal::ReplaceUsbLists => Some(Self::ReplaceUsbLists),
            PendingModal::ReplaceUsbTracks => Some(Self::ReplaceUsbTracks),
            _ => None,
        }
    }
}

fn modal_button(p: &Palette, key: &'static str, caption: &str, accent: Option<Color>) -> El {
    text_button(
        TextButton {
            min_width: Some(EXIT_BUTTON_W),
            pad_x: 12.0,
            height: Some(EXIT_BUTTON_H),
            min_height: Some(EXIT_BUTTON_H),
            font: TYPE_BUTTON,
            weight: 800.0,
            shrink: false,
            press_on_return: true,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: accent.unwrap_or(p.panel_hi),
            border: Some(accent.unwrap_or(p.line)),
            ink: if accent.is_some() { p.bg } else { p.ink },
            hover_fill: Some(accent.map_or(p.control_hover, |accent| accent.alpha(0.86))),
            hover_border: Some(accent.unwrap_or(p.muted)),
            press_fill: Some(accent.map_or(p.well, |accent| accent.alpha(0.82))),
        },
    )
}

fn cancel_caption(state: &State) -> &'static str {
    TextKey::CancelButton.text(state.settings.locale)
}

pub(crate) fn exit_confirm_modal(state: &State) -> Option<El> {
    let locale = state.settings.locale;
    let kind = ConfirmKind::from_state(state)?;
    let p = &state.active_palette;
    let mut reasons: Vec<&'static str> = Vec::new();
    let asked;
    let mut confirm_caption = String::new();
    let (title, detail) = match kind {
        ConfirmKind::LargeRemoval
        | ConfirmKind::ChangeMusicFiles
        | ConfirmKind::ReplaceUsbLists
        | ConfirmKind::ReplaceUsbTracks => {
            let (title, detail, caption) = match kind {
                ConfirmKind::LargeRemoval => transfer_modal::removal_question(state),
                ConfirmKind::ChangeMusicFiles => transfer_modal::cues_question(state),
                ConfirmKind::ReplaceUsbLists => transfer_modal::usb_lists_question(state),
                _ => transfer_modal::usb_tracks_question(state),
            };
            (asked, confirm_caption) = (title, caption);
            (asked.as_str(), detail)
        }
        ConfirmKind::Stop => {
            // Global Stop leaves the recorder and unsaved takes intact.
            let (playing, live, loops, _) = state.close_activity_snapshot();
            reasons = crate::close_activity_reasons_for(
                locale,
                playing,
                live,
                loops,
                crate::CloseRecordingState::Idle,
            );
            (
                TextKey::ConfirmStopAudio.text(locale),
                TextKey::ConfirmStopAudioDetail.text(locale).to_owned(),
            )
        }
        ConfirmKind::Exit => {
            reasons = state.exit_confirm_reasons();
            let detail = if reasons.is_empty() {
                crate::exit_confirm_detail(locale, &reasons)
            } else {
                TextKey::ConfirmExitActive.text(locale).to_owned()
            };
            (TextKey::ConfirmExitTitle.text(locale), detail)
        }
        ConfirmKind::ReplacePreset => (
            TextKey::ConfirmReplacePreset.text(locale),
            TextKey::ConfirmReplacePresetDetail.text(locale).to_owned(),
        ),
        ConfirmKind::ClearPlayed => (
            TextKey::ConfirmClearPlayed.text(locale),
            TextKey::ConfirmClearPlayedDetail.text(locale).to_owned(),
        ),
        ConfirmKind::ResetLibrary => (
            TextKey::ConfirmResetLibrary.text(locale),
            TextKey::ConfirmResetLibraryDetail.text(locale).to_owned(),
        ),
        ConfirmKind::DiscardRecording => (
            TextKey::ConfirmDeleteRecording.text(locale),
            TextKey::ConfirmDeleteRecordingDetail.with(
                locale,
                &[&clock(state.recording_view.waiting_seconds as usize)],
            ),
        ),
        ConfirmKind::RemoveFolder => {
            let folder = match state.confirmation() {
                Some(PendingModal::RemoveFolder(folder)) => folder.display().to_string(),
                _ => String::new(),
            };
            (
                TextKey::ConfirmRemoveFolder.text(locale),
                TextKey::ConfirmRemoveFolderDetail.with(locale, &[&folder]),
            )
        }
    };
    let warning = !reasons.is_empty();
    // Removing a folder keeps the music, cues and analysis, so it warns instead of alarming.
    let mark = if matches!(kind, ConfirmKind::RemoveFolder) {
        p.amber
    } else {
        p.red
    };

    let mut header = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(el().size(8.0, 8.0).shrink_by(0.0).radius(1.0).fill(mark))
                .child(label(title, TYPE_PANEL_TITLE, 800.0, p.ink)),
        );
    if warning {
        header = header.child(badge(
            p,
            Badge {
                font: 8.5,
                pad_x: 5.0,
                pad_y: 2.0,
                shrink: false,
                ..Badge::tinted(
                    TextKey::ConfirmActiveAudio.text(locale),
                    p.amber,
                    0.12,
                    0.65,
                )
            },
        ));
    }

    let mut body = col()
        .w_full()
        .gap(7.0)
        .child(label(&detail, TYPE_BUTTON, 600.0, p.muted).wrap().w_full());
    for reason in &reasons {
        body = body.child(
            row()
                .w_full()
                .items_center()
                .gap(7.0)
                .child(el().size(4.0, 4.0).shrink_by(0.0).radius(1.0).fill(p.amber))
                .child(
                    label(reason, TYPE_META, 600.0, p.ink)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                ),
        );
    }

    let cancel_action: fn(&mut State) = match kind {
        ConfirmKind::Stop => |state| state.resolve_stop(false),
        ConfirmKind::Exit => State::cancel_exit_confirmation,
        ConfirmKind::ReplacePreset => |state| state.resolve_preset_save(false),
        ConfirmKind::ClearPlayed => |state| state.resolve_clear_played(false),
        ConfirmKind::ResetLibrary => |state| state.resolve_library_reset(false),
        ConfirmKind::RemoveFolder => |state| state.resolve_remove_folder(false),
        ConfirmKind::DiscardRecording => |state| state.resolve_discard_take(false),
        ConfirmKind::LargeRemoval => |state| state.resolve_large_removal(false),
        ConfirmKind::ChangeMusicFiles => |state| state.resolve_change_music_files(false),
        ConfirmKind::ReplaceUsbLists => |state| state.resolve_usb_replace_lists(false),
        ConfirmKind::ReplaceUsbTracks => |state| state.resolve_usb_replace_tracks(false),
    };
    let (cancel, confirm) = match kind {
        ConfirmKind::Stop => (
            modal_button(p, "stop-cancel", TextKey::CancelButton.text(locale), None)
                .tooltip(TooltipId::ExitModalCancel),
            modal_button(
                p,
                "stop-confirm",
                TextKey::ConfirmStop.text(locale),
                Some(p.red),
            )
            .tooltip(TooltipId::FooterStopAll)
            .on_press(|state: &mut State| state.resolve_stop(true)),
        ),
        ConfirmKind::Exit => {
            let cancel = modal_button(
                p,
                "exit-confirm-cancel",
                TextKey::CancelButton.text(locale),
                None,
            )
            .label(TextKey::UiCancelClosingSlktrEsc.text(locale))
            .tooltip(TooltipId::ExitModalCancel);
            let exit = modal_button(
                p,
                "exit-confirm-exit",
                TextKey::ConfirmExit.text(locale),
                Some(p.red),
            )
            .label(TextKey::ConfirmExitAction.text(locale))
            .tooltip(TooltipId::ExitModalConfirm)
            .on_press(|state: &mut State, tx: &mut rune::Tx| {
                state.confirm_exit_confirmation();
                tx.close_window();
            });
            (cancel, exit)
        }
        ConfirmKind::ReplacePreset => (
            modal_button(
                p,
                "preset-replace-cancel",
                TextKey::CancelButton.text(locale),
                None,
            )
            .label(TextKey::ConfirmReplaceCancel.text(locale))
            .tooltip_with_note(
                TooltipId::PresetReplace,
                TextKey::UiKeepsThePresetYouSavedBefore.text(locale),
            ),
            modal_button(
                p,
                "preset-replace-confirm",
                TextKey::ConfirmReplace.text(locale),
                Some(p.red),
            )
            .label(TextKey::ConfirmReplaceAction.text(locale))
            .tooltip(TooltipId::PresetReplace)
            .on_press(|state: &mut State| state.resolve_preset_save(true)),
        ),
        ConfirmKind::ClearPlayed => (
            modal_button(
                p,
                "clear-played-cancel",
                TextKey::CancelButton.text(locale),
                None,
            )
            .label(TextKey::ConfirmClearCancel.text(locale))
            .text_tooltip(tr("Keep the PLAYED marks", "Conservar las marcas"), None),
            modal_button(
                p,
                "clear-played-confirm",
                TextKey::ConfirmClear.text(locale),
                Some(p.red),
            )
            .label(TextKey::ConfirmClearAction.text(locale))
            .tooltip(TooltipId::QueueClearPlayed)
            .on_press(|state: &mut State| state.resolve_clear_played(true)),
        ),
        ConfirmKind::ResetLibrary => (
            modal_button(
                p,
                "reset-library-cancel",
                TextKey::CancelButton.text(locale),
                None,
            )
            .label(TextKey::ConfirmResetCancel.text(locale))
            .text_tooltip(tr("Keep the library", "Conservar la biblioteca"), None),
            modal_button(
                p,
                "reset-library-confirm",
                TextKey::ResetButton.text(locale),
                Some(p.red),
            )
            .label(TextKey::ConfirmResetAction.text(locale))
            .tooltip(TooltipId::ResetLibrary)
            .on_press(|state: &mut State| state.resolve_library_reset(true)),
        ),
        ConfirmKind::DiscardRecording => (
            modal_button(
                p,
                "discard-recording-cancel",
                TextKey::CancelButton.text(locale),
                None,
            )
            .label(TextKey::ConfirmDiscardCancel.text(locale))
            .text_tooltip(tr("Keep the recording", "Conservar la grabación"), None),
            modal_button(
                p,
                "discard-recording-confirm",
                TextKey::ConfirmDelete.text(locale),
                Some(p.red),
            )
            .label(TextKey::ConfirmDiscardAction.text(locale))
            .tooltip(TooltipId::FooterRecordDiscard)
            .on_press(|state: &mut State| state.resolve_discard_take(true)),
        ),
        ConfirmKind::LargeRemoval => (
            modal_button(p, "large-removal-cancel", cancel_caption(state), None)
                .text_tooltip(tr("Remove nothing", "No quitar nada"), None),
            modal_button(p, "large-removal-confirm", &confirm_caption, Some(p.red))
                .tooltip(TooltipId::TransferImport)
                .on_press(|state: &mut State| state.resolve_large_removal(true)),
        ),
        ConfirmKind::ChangeMusicFiles => (
            modal_button(p, "change-files-cancel", cancel_caption(state), None)
                .text_tooltip(tr("Change nothing", "No cambiar nada"), None),
            modal_button(p, "change-files-confirm", &confirm_caption, Some(p.red))
                .tooltip(TooltipId::TransferCues)
                .on_press(|state: &mut State| state.resolve_change_music_files(true)),
        ),
        ConfirmKind::ReplaceUsbLists => (
            modal_button(p, "usb-replace-lists-cancel", cancel_caption(state), None).text_tooltip(
                tr("Keep them on the drive", "Conservarlas en la unidad"),
                Some(tr(
                    "The lists on the drive stay as they are.",
                    "Las listas de la unidad siguen igual.",
                )),
            ),
            modal_button(
                p,
                "usb-replace-lists-confirm",
                &confirm_caption,
                Some(p.red),
            )
            .text_tooltip(
                tr("Replace the lists", "Reemplazar las listas"),
                Some(tr(
                    "SLKTR saves a copy on this computer first.",
                    "SLKTR guarda antes una copia en esta computadora.",
                )),
            )
            .on_press(|state: &mut State| state.resolve_usb_replace_lists(true)),
        ),
        ConfirmKind::ReplaceUsbTracks => (
            modal_button(p, "usb-replace-tracks-cancel", cancel_caption(state), None).text_tooltip(
                tr("Keep them on the drive", "Conservarlas en la unidad"),
                Some(tr(
                    "The copies on the drive stay as they are.",
                    "Las copias de la unidad siguen igual.",
                )),
            ),
            modal_button(
                p,
                "usb-replace-tracks-confirm",
                &confirm_caption,
                Some(p.red),
            )
            .text_tooltip(
                tr("Replace the copies", "Reemplazar las copias"),
                Some(tr(
                    "The music on this computer stays as it is.",
                    "La música de esta computadora sigue igual.",
                )),
            )
            .on_press(|state: &mut State| state.resolve_usb_replace_tracks(true)),
        ),
        ConfirmKind::RemoveFolder => (
            modal_button(
                p,
                "remove-folder-cancel",
                TextKey::CancelButton.text(locale),
                None,
            )
            .label(TextKey::ConfirmFolderCancel.text(locale))
            .text_tooltip(tr("Keep the folder", "Conservar la carpeta"), None),
            modal_button(
                p,
                "remove-folder-confirm",
                TextKey::LibraryRemoveFolderButton.text(locale),
                Some(p.amber),
            )
            .label(TextKey::ConfirmFolderAction.text(locale))
            .text_tooltip(
                tr(
                    "Remove this folder from the library",
                    "Quitar esta carpeta de la biblioteca",
                ),
                Some(tr(
                    "The files stay on your disk.",
                    "Los archivos siguen en tu disco.",
                )),
            )
            .on_press(|state: &mut State| state.resolve_remove_folder(true)),
        ),
    };
    let actions = row()
        .w_full()
        .items_center()
        .justify_end()
        .gap(8.0)
        .child(cancel.autofocus().on_press(cancel_action))
        .child(confirm);

    let (card_key, overlay_key) = match kind {
        ConfirmKind::Stop => ("stop-dialog", "stop-overlay"),
        ConfirmKind::Exit => ("exit-confirm-card", "exit-confirm-overlay"),
        ConfirmKind::ReplacePreset => ("preset-replace-dialog", "preset-replace-overlay"),
        ConfirmKind::ClearPlayed => ("clear-played-dialog", "clear-played-overlay"),
        ConfirmKind::ResetLibrary => ("reset-library-dialog", "reset-library-overlay"),
        ConfirmKind::RemoveFolder => ("remove-folder-dialog", "remove-folder-overlay"),
        ConfirmKind::DiscardRecording => ("discard-recording-dialog", "discard-recording-overlay"),
        ConfirmKind::LargeRemoval => ("large-removal-dialog", "large-removal-overlay"),
        ConfirmKind::ChangeMusicFiles => ("change-files-dialog", "change-files-overlay"),
        ConfirmKind::ReplaceUsbLists => ("usb-replace-lists-dialog", "usb-replace-lists-overlay"),
        ConfirmKind::ReplaceUsbTracks => {
            ("usb-replace-tracks-dialog", "usb-replace-tracks-overlay")
        }
    };
    let card = col()
        .key(card_key)
        .role("dialog")
        .label(title)
        .w(EXIT_MODAL_WIDTH)
        .px(20.0)
        .py(18.0)
        .gap(12.0)
        .items_start()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel)
        .border(1.0, p.line)
        .shadow(6.0, 24.0, Color::BLACK.alpha(0.55))
        // Keep the app behind the modal inert; Escape cancels, outside clicks do nothing.
        .modal(false, cancel_action)
        .child(header)
        .child(body)
        .child(el().w_full().h(1.0).shrink_by(0.0).fill(p.line))
        .child(actions);

    Some(
        el().key(overlay_key)
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .w_full()
            .h_full()
            .center()
            .px(24.0)
            .py(24.0)
            .fill(Color::BLACK.alpha(0.72))
            .on_background_press(|_: &mut State| {})
            .child(card),
    )
}
