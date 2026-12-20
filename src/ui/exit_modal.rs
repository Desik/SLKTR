//! Custom in-app exit confirmation modal: dimmed full-window backdrop with a centered dark
//! flat hardware card matching SLKTR's panel, border and typography language.

use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_META, TYPE_PANEL_TITLE, label, palette,
};
use crate::{EXIT_CONFIRM_ACTIVE, EXIT_CONFIRM_TITLE, State};
use rune::{Color, Cursor, El, col, el, row};

const EXIT_MODAL_WIDTH: f32 = 430.0;
const EXIT_BUTTON_W: f32 = 96.0;
const EXIT_BUTTON_H: f32 = 30.0;

fn modal_button(p: &Palette, key: &'static str, caption: &'static str, danger: bool) -> El {
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .h(EXIT_BUTTON_H)
        .min_h(EXIT_BUTTON_H)
        .w(EXIT_BUTTON_W)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if danger { p.red } else { p.panel_hi })
        .border(1.0, if danger { p.red } else { p.line })
        .hover_fill(if danger {
            p.red.alpha(0.86)
        } else {
            p.control_hover
        })
        .hover_border(if danger { p.red } else { p.muted })
        .press_fill(if danger { p.red.alpha(0.82) } else { p.well })
        .cursor(Cursor::Pointer)
        .child(label(
            caption,
            TYPE_BUTTON,
            800.0,
            if danger { p.bg } else { p.ink },
        ))
}

pub(crate) fn exit_confirm_modal(state: &State) -> Option<El> {
    if state.stop_pending && !state.show_exit_confirm {
        let p = palette(state.settings.theme);
        let buttons = row()
            .w_full()
            .justify_end()
            .gap(8.)
            .child(
                modal_button(p, "stop-cancel", "CANCEL", false)
                    .autofocus()
                    .on_press(|s: &mut State| s.resolve_stop(false)),
            )
            .child(
                modal_button(p, "stop-confirm", "STOP", false)
                    .on_press(|s: &mut State| s.resolve_stop(true)),
            );
        let detail = label(
            "Pause both decks, stop samples, mute live inputs and clear FX tails.",
            TYPE_BUTTON,
            600.,
            p.muted,
        )
        .wrap()
        .w_full();
        let card = col()
            .key("stop-dialog")
            .role("dialog")
            .label("Stop all audio?")
            .w(EXIT_MODAL_WIDTH)
            .padding(20.)
            .gap(14.)
            .fill(p.panel)
            .border(1., p.line)
            .radius(HARDWARE_RADIUS)
            .modal(false, |s: &mut State| s.resolve_stop(false))
            .child(label("Stop all audio?", TYPE_PANEL_TITLE, 800., p.ink))
            .child(detail)
            .child(buttons);
        return Some(
            el().key("stop-overlay")
                .pin(Some(0.), Some(0.), Some(0.), Some(0.))
                .center()
                .fill(Color::BLACK.alpha(0.72))
                .on_background_press(|_: &mut State| {})
                .child(card),
        );
    }
    if !state.show_exit_confirm {
        return None;
    }
    let p = palette(state.settings.theme);
    let reasons = state.exit_confirm_reasons();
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
                .child(label(EXIT_CONFIRM_TITLE, TYPE_PANEL_TITLE, 800.0, p.ink)),
        );
    if warning {
        header = header.child(
            el().px(5.0)
                .py(2.0)
                .radius(HARDWARE_RADIUS)
                .fill(p.amber.alpha(0.12))
                .border(1.0, p.amber.alpha(0.65))
                .child(label("AUDIO ACTIVE", 8.5, 800.0, p.amber)),
        );
    }

    let mut body = col().w_full().gap(7.0);
    if warning {
        body = body.child(
            label(EXIT_CONFIRM_ACTIVE, TYPE_BUTTON, 600.0, p.muted)
                .wrap()
                .w_full(),
        );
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
    } else {
        body = body.child(
            label(
                &crate::exit_confirm_detail(&reasons),
                TYPE_BUTTON,
                600.0,
                p.muted,
            )
            .wrap()
            .w_full(),
        );
    }

    let cancel = modal_button(p, "exit-confirm-cancel", "CANCEL", false)
        .label("Cancel closing SLKTR (Esc)")
        .help("Keep SLKTR open (Esc)")
        .autofocus()
        .on_press(|state: &mut State| state.cancel_exit_confirmation());
    let exit = modal_button(p, "exit-confirm-exit", "EXIT", true)
        .label("Exit SLKTR (Enter)")
        .help("Close SLKTR and stop the audio engine (Enter)")
        .on_press(|state: &mut State, tx: &mut rune::Tx| {
            state.confirm_exit_confirmation();
            tx.close_window();
        });
    let actions = row()
        .w_full()
        .items_center()
        .justify_end()
        .gap(8.0)
        .child(cancel)
        .child(exit);

    let card = col()
        .key("exit-confirm-card")
        .role("dialog")
        .label(EXIT_CONFIRM_TITLE)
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
        .modal(false, |state: &mut State| state.cancel_exit_confirmation())
        .child(header)
        .child(body)
        .child(el().w_full().h(1.0).shrink_by(0.0).fill(p.line))
        .child(actions);

    Some(
        el().key("exit-confirm-overlay")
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
