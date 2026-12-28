//! Shared Stop, Exit and preset-replace confirmation dialog: dimmed full-window backdrop with a
//! centered dark flat hardware card matching SLKTR's panel, border and typography language.

use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_META, TYPE_PANEL_TITLE, label, palette,
};
use super::tooltip::TooltipExt;
use crate::{EXIT_CONFIRM_ACTIVE, EXIT_CONFIRM_TITLE, PendingModal, State};
use rune::{Color, El, col, el, row};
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
}

impl ConfirmKind {
    fn from_state(state: &State) -> Option<Self> {
        match state.confirmation()? {
            PendingModal::Stop => Some(Self::Stop),
            PendingModal::Exit => Some(Self::Exit),
            PendingModal::ReplaceUserPreset => Some(Self::ReplacePreset),
            _ => None,
        }
    }
}

fn modal_button(p: &Palette, key: &'static str, caption: &'static str, danger: bool) -> El {
    text_button(
        TextButton {
            width: Some(EXIT_BUTTON_W),
            height: Some(EXIT_BUTTON_H),
            min_height: Some(EXIT_BUTTON_H),
            font: TYPE_BUTTON,
            weight: 800.0,
            shrink: false,
            press_on_return: true,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: if danger { p.red } else { p.panel_hi },
            border: Some(if danger { p.red } else { p.line }),
            ink: if danger { p.bg } else { p.ink },
            hover_fill: Some(if danger {
                p.red.alpha(0.86)
            } else {
                p.control_hover
            }),
            hover_border: Some(if danger { p.red } else { p.muted }),
            press_fill: Some(if danger { p.red.alpha(0.82) } else { p.well }),
        },
    )
}

pub(crate) fn exit_confirm_modal(state: &State) -> Option<El> {
    let kind = ConfirmKind::from_state(state)?;
    let p = palette(state.settings.theme);
    let mut reasons: Vec<&'static str> = Vec::new();
    let (title, detail) = match kind {
        ConfirmKind::Stop => {
            // Global Stop leaves the recorder and unsaved takes intact.
            let (playing, live, loops, _) = state.close_activity_snapshot();
            reasons = crate::close_activity_reasons_for(
                playing,
                live,
                loops,
                crate::CloseRecordingState::Idle,
            );
            (
                "STOP ALL AUDIO?",
                "Pause both decks, stop samples, mute live inputs and clear FX tails.".to_owned(),
            )
        }
        ConfirmKind::Exit => {
            reasons = state.exit_confirm_reasons();
            let detail = if reasons.is_empty() {
                crate::exit_confirm_detail(&reasons)
            } else {
                EXIT_CONFIRM_ACTIVE.to_owned()
            };
            (EXIT_CONFIRM_TITLE, detail)
        }
        ConfirmKind::ReplacePreset => (
            "REPLACE USER PRESET?",
            "The sound you saved before will be lost. To keep both, cancel and use Export."
                .to_owned(),
        ),
    };
    let warning = !reasons.is_empty();

    let mut header = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(el().size(8.0, 8.0).shrink_by(0.0).radius(1.0).fill(p.red))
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
                ..Badge::tinted("AUDIO ACTIVE", p.amber, 0.12, 0.65)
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
    };
    let (cancel, confirm) = match kind {
        ConfirmKind::Stop => (
            modal_button(p, "stop-cancel", "CANCEL", false).tooltip(TooltipId::ExitModalCancel),
            modal_button(p, "stop-confirm", "STOP", true)
                .tooltip(TooltipId::FooterStopAll)
                .on_press(|state: &mut State| state.resolve_stop(true)),
        ),
        ConfirmKind::Exit => {
            let cancel = modal_button(p, "exit-confirm-cancel", "CANCEL", false)
                .label("Cancel closing SLKTR (Esc)")
                .tooltip(TooltipId::ExitModalCancel);
            let exit = modal_button(p, "exit-confirm-exit", "EXIT", true)
                .label("Exit SLKTR")
                .tooltip(TooltipId::ExitModalConfirm)
                .on_press(|state: &mut State, tx: &mut rune::Tx| {
                    state.confirm_exit_confirmation();
                    tx.close_window();
                });
            (cancel, exit)
        }
        ConfirmKind::ReplacePreset => (
            modal_button(p, "preset-replace-cancel", "CANCEL", false)
                .label("Cancel replacing the user preset")
                .tooltip_with_note(
                    TooltipId::PresetReplace,
                    "Keeps the preset you saved before.",
                ),
            modal_button(p, "preset-replace-confirm", "REPLACE", true)
                .label("Replace the user preset")
                .tooltip(TooltipId::PresetReplace)
                .on_press(|state: &mut State| state.resolve_preset_save(true)),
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
