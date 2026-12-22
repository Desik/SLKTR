//! Split AutoDJ settings popovers anchored strictly beneath the header AUTO and MIX split
//! controls. The AUTO popover exposes automation type, silence trimming and the live `NEXT:`
//! footer; the MIX popover exposes transition style, length and BPM match window. Each floats
//! a dark matte card over the workspace with a full-window transparent dismiss scrim.

#![forbid(unsafe_code)]

use super::theme::{HARDWARE_RADIUS, Palette, divider, label, mono, palette};
use crate::HeaderPopover;
use crate::State;
use crate::autodj::{
    AutomixType, BpmMatchWindow, TRIM_SILENCE_THRESHOLD_DB, TransitionLength, TransitionStyle,
};
use rune::{Color, Cursor, El, col, el, row};

/// Popover card width; right-aligned to the trigger and clamped inside the window.
const POPOVER_W: f32 = 304.0;
/// Section caption and option-chip typography.
const CAPTION_FONT: f32 = 9.5;
const CHIP_FONT: f32 = 10.0;
const CHIP_H: f32 = 21.0;
/// Gap between the trigger's bottom edge and the popover's top edge.
const ANCHOR_GAP: f32 = 3.0;
/// Window margin kept clear on every side of the card.
const MARGIN: f32 = 6.0;

fn option_chip<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .h(CHIP_H)
        .min_h(CHIP_H)
        .px(5.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(label(
            caption,
            CHIP_FONT,
            800.0,
            if active { p.bg } else { p.muted },
        ))
}

fn section(p: &Palette, caption: &str, chips: Vec<El>) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(label(caption, CAPTION_FONT, 800.0, p.muted))
        .child(row().w_full().items_center().gap(4.0).children(chips))
}

/// Shared with the general settings menu. The MIX popover no longer repeats the crossfader curve.
pub(super) fn curve_controls(state: &State) -> El {
    use crate::params::ParamId;
    let p = palette(state.settings.theme);
    let id = ParamId::CROSSFADER_CURVE;
    section(
        p,
        "CROSSFADER",
        ["BLEND", "CUT", "LIN"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                option_chip(
                    p,
                    format!("curve-{i}"),
                    name,
                    state.params.get_choice(id) == i,
                    p.amber,
                    move |s| {
                        if !s.arm_learn(id) {
                            s.params.set(id, i as f32);
                        }
                    },
                )
            })
            .collect(),
    )
}

fn card_shell(key: &'static str, p: &Palette) -> El {
    col()
        .key(key)
        .w(POPOVER_W)
        .min_w(POPOVER_W)
        .padding(8.0)
        .gap(8.0)
        .fill(p.panel.alpha(1.0))
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .on_press(|_: &mut State| {})
}

/// AUTO popover: automation rules and silence trimming only.
fn auto_card(state: &State, p: &Palette) -> El {
    // The four automix labels do not fit on one 304 px row, so lay them out as a 2x2 grid.
    let automix = state.autodj.config.automix_type;
    let type_chip = |option: AutomixType, key: &'static str| {
        option_chip(
            p,
            key,
            option.label(),
            automix == option,
            super::theme::AMBER,
            move |state: &mut State| state.autodj.config.automix_type = option,
        )
        .grow(1.0)
    };
    let type_grid = col()
        .w_full()
        .gap(4.0)
        .child(label("TYPE", CAPTION_FONT, 800.0, p.muted))
        .child(
            row()
                .w_full()
                .items_center()
                .gap(4.0)
                .child(type_chip(AutomixType::Smart, "autodj-type-smart"))
                .child(type_chip(AutomixType::TrimIntroOutro, "autodj-type-trim")),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .gap(4.0)
                .child(type_chip(AutomixType::FadeOutCutIn, "autodj-type-fade-cut"))
                .child(type_chip(AutomixType::BackToBack, "autodj-type-b2b")),
        );

    let trim_silence = state.autodj.config.trim_silence;
    let trim_caption = format!("TRIM SILENCE ({TRIM_SILENCE_THRESHOLD_DB:.0} dB)");
    let trim_chips = vec![option_chip(
        p,
        "autodj-trim-silence",
        if trim_silence { "ON" } else { "OFF" },
        trim_silence,
        super::theme::GREEN,
        |state: &mut State| state.autodj.config.trim_silence = !state.autodj.config.trim_silence,
    )];

    let next_label = state.autodj.next_label(state);
    let footer = row().w_full().items_center().gap(6.0).child(
        mono(next_label, 9.0, 700.0, p.ink)
            .truncate()
            .grow(1.0)
            .min_w(0.0),
    );

    card_shell("auto-popover", p)
        .child(type_grid)
        .child(section(p, &trim_caption, trim_chips))
        .child(divider(p))
        .child(footer)
}

/// MIX popover: transition execution settings only.
fn mix_card(state: &State, p: &Palette) -> El {
    let style = state.autodj.config.style;
    let style_chips = [
        TransitionStyle::Blend,
        TransitionStyle::BassSwap,
        TransitionStyle::EchoOut,
        TransitionStyle::FilterWash,
        TransitionStyle::QuickCut,
    ]
    .into_iter()
    .map(|option| {
        option_chip(
            p,
            format!("autodj-style-{}", option.label().to_lowercase()),
            option.label(),
            style == option,
            super::theme::AMBER,
            move |state: &mut State| state.autodj.config.style = option,
        )
    })
    .collect();

    let length = state.autodj.config.length;
    let mut length_chips = Vec::new();
    for beats in [4u32, 8, 16] {
        let target = TransitionLength::Beats(beats);
        length_chips.push(option_chip(
            p,
            format!("autodj-length-{beats}b"),
            &target.label(),
            length == target,
            super::theme::AMBER,
            move |state: &mut State| state.autodj.config.length = target,
        ));
    }
    length_chips.push(label("·", 10.0, 800.0, p.dim).shrink_by(0.0));
    for seconds in [4u32, 8, 12, 16] {
        let target = TransitionLength::Seconds(seconds as f32);
        length_chips.push(option_chip(
            p,
            format!("autodj-length-{seconds}s"),
            &target.label(),
            length == target,
            super::theme::AMBER,
            move |state: &mut State| state.autodj.config.length = target,
        ));
    }

    let bpm_window = state.autodj.config.bpm_window;
    let bpm_chips = [
        (BpmMatchWindow::Percent8, "autodj-bpm-8"),
        (BpmMatchWindow::Percent12, "autodj-bpm-12"),
        (BpmMatchWindow::Off, "autodj-bpm-off"),
    ]
    .into_iter()
    .map(|(option, key)| {
        option_chip(
            p,
            key,
            option.label(),
            bpm_window == option,
            super::theme::GREEN,
            move |state: &mut State| state.autodj.config.bpm_window = option,
        )
    })
    .collect();

    card_shell("mix-popover", p)
        .child(section(p, "STYLE", style_chips))
        .child(section(p, "LENGTH", length_chips))
        .child(section(p, "BPM MATCH", bpm_chips))
}

pub(crate) fn overlay(state: &State) -> Option<El> {
    let p = palette(state.settings.theme);
    let (anchor, card, overlay_key) = match state.header_popover {
        HeaderPopover::None => return None,
        HeaderPopover::Auto => (
            state.auto_popover_anchor,
            auto_card(state, p),
            "auto-popover-overlay",
        ),
        HeaderPopover::Mix => (
            state.mix_popover_anchor,
            mix_card(state, p),
            "mix-popover-overlay",
        ),
    };
    let [raw_w, _raw_h] = state.window_size();
    let window_w = if raw_w > 0.0 {
        raw_w
    } else {
        crate::MIN_WINDOW_SIZE.0
    };

    // Right-align the card to the trigger, clamped to the window edge; never flip above.
    let max_x = (window_w - POPOVER_W - MARGIN).max(MARGIN);
    let x = if anchor[2] > 0.0 {
        (anchor[0] + anchor[2] - POPOVER_W).clamp(MARGIN, max_x)
    } else {
        MARGIN
    };
    // Strictly beneath the trigger rect; first-frame fallback sits just below the header wing.
    let y = if anchor[3] > 0.0 {
        anchor[1] + anchor[3] + ANCHOR_GAP
    } else {
        super::theme::HEADER_H + ANCHOR_GAP
    };

    let scrim = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::TRANSPARENT)
        .on_background_press(|state: &mut State| state.close_header_popover());

    Some(
        el().key(overlay_key)
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(scrim)
            .child(card.absolute(x, y)),
    )
}
