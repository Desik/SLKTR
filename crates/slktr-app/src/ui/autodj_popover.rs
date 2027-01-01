//! Split AutoDJ settings popovers anchored strictly beneath the header AUTO and MIX split
//! controls. The AUTO popover exposes automation type, silence trimming and the live `NEXT:`
//! footer; the MIX popover exposes transition style, length and BPM match window. Each floats
//! a dark matte card over the workspace with a full-window transparent dismiss scrim.

#![forbid(unsafe_code)]

use super::controls::{
    popover_divider, popover_section_header, popover_segmented_button, popover_shell,
};
use super::theme::{HARDWARE_RADIUS, Palette, label, mono};
use super::tooltip::TooltipExt;
use crate::HeaderPopover;
use crate::autodj::{
    AutomixType, BpmMatchWindow, TRIM_SILENCE_THRESHOLD_DB, TransitionLength, TransitionStyle,
};
use crate::overlays::Popover;
use crate::{PendingModal, State};
use rune::{Color, Cursor, El, col, el, row};
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::{Locale, TooltipId};

/// Popover card width; right-aligned to the trigger and clamped inside the window. Wide enough
/// for the AUTO type-list descriptions to read on one line while keeping the MIX rows balanced.
const POPOVER_W: f32 = 340.0;
/// AUTO automation-type list row: bold title over a single-line muted description.
const TYPE_ROW_MIN_H: f32 = 34.0;
const TYPE_TITLE_FONT: f32 = 10.0;
const TYPE_DESC_FONT: f32 = 9.5;
const TYPE_ROW_GAP: f32 = 6.0;
/// Gap between a popover section header and its control row.
const SECTION_GAP: f32 = 6.0;
/// Gap between the trigger's bottom edge and the popover's top edge.
const ANCHOR_GAP: f32 = 3.0;
/// Window margin kept clear on every side of the card.
const MARGIN: f32 = 6.0;

fn section(p: &Palette, caption: &str, body: El) -> El {
    col()
        .w_full()
        .gap(SECTION_GAP)
        .child(popover_section_header(p, caption))
        .child(body)
}

/// One row of the AUTO popover's automation-type list. Selection is carried by a tinted fill,
/// a crisp full-perimeter amber border and amber title — never a vertical side-accent strip.
fn type_row(
    locale: Locale,
    p: &Palette,
    key: &'static str,
    option: AutomixType,
    description: &'static str,
    active: bool,
) -> El {
    let title = option.label().text(locale);
    col()
        .key(key)
        .role("button")
        .label(title)
        .dynamic_tooltip(title, Some(description.to_owned()))
        .checked(active)
        .focusable(true)
        .w_full()
        .min_h(TYPE_ROW_MIN_H)
        .gap(1.0)
        .px(8.0)
        .py(4.0)
        .items_start()
        .justify_center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { p.amber.alpha(0.16) } else { p.well })
        .border(1.0, if active { p.amber } else { p.line })
        .hover_fill(if active {
            p.amber.alpha(0.22)
        } else {
            p.control_hover
        })
        .hover_border(if active {
            p.amber
        } else {
            p.control_hover_line
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.set_automix_type(option))
        .child(label(
            title,
            TYPE_TITLE_FONT,
            800.0,
            if active { p.amber } else { p.ink },
        ))
        .child(
            label(
                description,
                TYPE_DESC_FONT,
                600.0,
                if active { p.ink.alpha(0.8) } else { p.muted },
            )
            .truncate()
            .w_full(),
        )
}

/// AUTO popover: automation rules and silence trimming only.
fn auto_card(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let automix = state.autodj.config.automix_type;
    let type_list = col()
        .w_full()
        .gap(TYPE_ROW_GAP)
        .child(popover_section_header(p, TextKey::AutodjType.text(locale)))
        .children(
            [
                (
                    AutomixType::Smart,
                    "autodj-type-smart",
                    TextKey::AutodjSmartHelp.text(locale),
                ),
                (
                    AutomixType::TrimIntroOutro,
                    "autodj-type-trim",
                    TextKey::AutodjTrimIntroOutroHelp.text(locale),
                ),
                (
                    AutomixType::FadeOutCutIn,
                    "autodj-type-fade-cut",
                    TextKey::AutodjFadeCutHelp.text(locale),
                ),
                (
                    AutomixType::BackToBack,
                    "autodj-type-b2b",
                    TextKey::AutodjBackToBackHelp.text(locale),
                ),
            ]
            .map(|(option, key, description)| {
                type_row(locale, p, key, option, description, automix == option)
            }),
        );

    let trim_silence = state.autodj.config.trim_silence;
    let trim_caption = say::AutodjTrimLevel {
        db: format!("{TRIM_SILENCE_THRESHOLD_DB:.0}"),
    }
    .with(locale);
    let trim_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(popover_section_header(p, &trim_caption).grow(1.0))
        .child(
            popover_segmented_button(
                p,
                "autodj-trim-silence",
                if trim_silence {
                    TextKey::CommonSwitchOn
                } else {
                    TextKey::CommonSwitchOff
                }
                .text(locale),
                trim_silence,
                p.green,
                |state: &mut State| state.set_trim_silence(!state.autodj.config.trim_silence),
            )
            .min_w(44.0)
            .dynamic_tooltip(
                TextKey::RecordingExportTrimSilence.text(locale),
                Some(TextKey::AutodjTrimSilenceHelp.text(locale).to_owned()),
            ),
        );

    let played = state.played_count();
    let played_caption = say::AutodjPlayedCount { count: played }.with(locale);
    let clear_played = popover_segmented_button(
        p,
        "autodj-clear-played",
        TextKey::ConfirmClear.text(locale),
        false,
        p.amber,
        |state: &mut State| state.ask(PendingModal::ClearPlayed),
    )
    .min_w(44.0);
    let clear_played = if played == 0 {
        clear_played.disabled(true).opacity(0.42).tooltip_with_note(
            TooltipId::QueueClearPlayed,
            TextKey::AutodjNoPlayed.text(locale),
        )
    } else {
        clear_played.tooltip(TooltipId::QueueClearPlayed)
    };
    let played_row = row()
        .key("autodj-played-row")
        .w_full()
        .items_center()
        .gap(8.0)
        .child(popover_section_header(p, &played_caption).grow(1.0))
        .child(clear_played);

    let next_label = state.autodj.next_label(state);
    let footer = row().w_full().items_center().gap(6.0).child(
        mono(
            next_label.get(state.settings.locale).to_owned(),
            9.0,
            700.0,
            p.ink,
        )
        .text_tooltip(next_label, None)
        .truncate()
        .grow(1.0)
        .min_w(0.0),
    );

    popover_shell("auto-popover", p, POPOVER_W)
        .child(type_list)
        .child(trim_row)
        .child(played_row)
        .child(popover_divider(p))
        .child(footer)
}

/// MIX popover: transition execution settings only.
fn mix_card(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let style = state.autodj.config.style;
    let style_row = row().w_full().items_center().gap(4.0).children(
        [
            TransitionStyle::Blend,
            TransitionStyle::BassSwap,
            TransitionStyle::EchoOut,
            TransitionStyle::FilterWash,
            TransitionStyle::QuickCut,
        ]
        .into_iter()
        .map(|option| {
            popover_segmented_button(
                p,
                format!("autodj-style-{}", option.label().to_lowercase()),
                option.label(),
                style == option,
                p.amber,
                move |state: &mut State| state.set_transition_style(option),
            )
            .grow(1.0)
            .min_w(0.0)
            .tooltip_with_note(TooltipId::MixSettings, option.label())
        }),
    );

    let length = state.autodj.config.length;
    let mut length_row = row().w_full().items_center().gap(3.0);
    for beats in [4u32, 8, 16] {
        let target = TransitionLength::Beats(beats);
        length_row = length_row.child(
            popover_segmented_button(
                p,
                format!("autodj-length-{beats}b"),
                &target.label(),
                length == target,
                p.amber,
                move |state: &mut State| state.set_transition_length(target),
            )
            .grow(1.0)
            .min_w(0.0)
            .tooltip_with_note(TooltipId::MixSettings, target.label()),
        );
    }
    length_row = length_row.child(el().w(1.0).h(16.0).mx(2.0).fill(p.line).shrink_by(0.0));
    for seconds in [4u32, 8, 12, 16] {
        let target = TransitionLength::Seconds(seconds as f32);
        length_row = length_row.child(
            popover_segmented_button(
                p,
                format!("autodj-length-{seconds}s"),
                &target.label(),
                length == target,
                p.amber,
                move |state: &mut State| state.set_transition_length(target),
            )
            .grow(1.0)
            .min_w(0.0)
            .tooltip_with_note(TooltipId::MixSettings, target.label()),
        );
    }

    let bpm_window = state.autodj.config.bpm_window;
    let bpm_row = row().w_full().items_center().gap(4.0).children(
        [
            (BpmMatchWindow::Percent8, "autodj-bpm-8"),
            (BpmMatchWindow::Percent12, "autodj-bpm-12"),
            (BpmMatchWindow::Off, "autodj-bpm-off"),
        ]
        .into_iter()
        .map(|(option, key)| {
            let caption = match option {
                BpmMatchWindow::Off => TextKey::CommonSwitchOff.text(state.settings.locale),
                _ => option.label(),
            };
            popover_segmented_button(
                p,
                key,
                caption,
                bpm_window == option,
                p.green,
                move |state: &mut State| state.set_bpm_match(option),
            )
            .grow(1.0)
            .min_w(0.0)
            .tooltip_with_note(TooltipId::MixSettings, caption)
        }),
    );

    popover_shell("mix-popover", p, POPOVER_W)
        .child(section(p, TextKey::AutodjMixStyle.text(locale), style_row))
        .child(section(p, TextKey::AutodjLength.text(locale), length_row))
        .child(section(p, TextKey::AutodjBpmMatch.text(locale), bpm_row))
}

pub(crate) fn overlay(state: &State) -> Option<El> {
    let p = &state.active_palette;
    let (anchor, card, overlay_key) = match state.popover {
        Some(Popover::Header(HeaderPopover::Auto)) => (
            state.auto_popover_anchor,
            auto_card(state, p),
            "auto-popover-overlay",
        ),
        Some(Popover::Header(HeaderPopover::Mix)) => (
            state.mix_popover_anchor,
            mix_card(state, p),
            "mix-popover-overlay",
        ),
        _ => return None,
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
