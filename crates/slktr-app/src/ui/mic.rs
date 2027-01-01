//! Dedicated Mic Channel preamp strip: tone presets, CaptureState badge, enable/mute/PTT,
//! gain, HPF (OFF / 20..300 Hz), 2-band EQ, PITCH / VOICE, Talkover ducking controls + indicator, FX sends,
//! and Peak/RMS meter.

#![forbid(unsafe_code)]

use super::controls::{
    module_header_label, momentary_button, power_button, segmented_horizontal, segmented_vertical,
    stacked_compact_knob, tiny_button,
};
use super::learn::{KeyModeControl, LearnControl};
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, TYPE_PANEL_TITLE, label, mono,
    panel_col,
};
use super::tooltip::{TooltipExt, tr};
use crate::State;
use crate::audio::capture::CaptureState;
use crate::held::HeldControl;
use crate::midi::mapping::MidiAction;
use crate::params::ParamId;
use rune::{Color, Cursor, El, TextStyle, col, el, row, text};
use slktr_core::actions::ActionId;
use slktr_core::i18n::TextKey;
use slktr_core::tooltips::Locale;
use slktr_core::tooltips::TooltipId;
use slktr_ui::badge::{Badge, badge};

/// Fixed strip height for the horizontal Mic Channel preamp bar.
pub(crate) const MIC_STRIP_H: f32 = 68.0;
const MIC_DIAL: f32 = 22.0;
const MIC_SLOT_W: f32 = 52.0;
/// Rack card metrics: four knob cells, the button stack and the level ladder share one column.
/// The row height and dial match the FX cards in `panels.rs`.
const CARD_ROW_H: f32 = 55.0;
const CARD_DIAL: f32 = 26.0;
const CARD_SLOT_W: f32 = 40.0;
/// Empty space above the top dial and below the bottom readout inside a knob row.
const CARD_STACK_W: f32 = 46.0;
const STACK_H: f32 = 103.0;
const METER_BAR_H: f32 = STACK_H - 12.0;
const CARD_METER_W: f32 = 16.0;
const MIC_CARD_METER_W: f32 = 12.0;

fn capture_badge(locale: Locale, p: &Palette, state: &CaptureState) -> (&'static str, Color) {
    match state {
        CaptureState::Off => (TextKey::SwitchOff.text(locale), p.dim),
        CaptureState::Open { fallback: true, .. } => (TextKey::AudioFallback.text(locale), p.amber),
        CaptureState::Open { shared: true, .. } => (TextKey::UiSharedCaps.text(locale), p.green),
        CaptureState::Open { .. } => ("LIVE", p.green),
        CaptureState::NoDevice => (TextKey::UiNoDevCaps.text(locale), p.amber),
        CaptureState::Failed(_) => ("ERR", p.red),
        CaptureState::Lost(_) => (TextKey::UiLostCaps.text(locale), p.red),
    }
}

fn strip_rule(p: &Palette) -> El {
    el().w(1.0).h_full().fill(p.line).shrink_by(0.0)
}

fn section_tag(caption: &'static str, color: Color) -> El {
    label(caption, TYPE_META - 0.5, 800.0, color)
        .shrink_by(0.0)
        .w_full()
        .center()
}

fn status_badge(p: &Palette, tag: &'static str, color: Color) -> El {
    badge(
        p,
        Badge {
            font: 8.0,
            pad_x: 4.0,
            ..Badge::tinted(tag, color, 0.16, 0.65)
        },
    )
}

/// MIC power button and title.
fn power_group(state: &State, p: &Palette) -> El {
    row()
        .items_center()
        .gap(4.0)
        .child(
            power_button(
                p,
                "mic-enabled",
                "MIC",
                ParamId::MIC_ENABLED,
                state.params.get_bool(ParamId::MIC_ENABLED),
                p.violet,
            )
            .learn_press(state, ParamId::MIC_ENABLED)
            .key_mode_press(state, ActionId::ToggleMic),
        )
        .child(module_header_label(
            "MIC",
            TYPE_PANEL_TITLE - 2.0,
            800.0,
            p.ink,
        ))
}

fn capture_status(state: &State, p: &Palette) -> El {
    let (badge_text, badge_color) =
        capture_badge(state.settings.locale, p, &state.mic_input_status);
    let badge = status_badge(p, badge_text, badge_color).key("mic-capture-badge");
    if !matches!(state.mic_input_status, CaptureState::Open { .. })
        || !state.params.get_bool(ParamId::MIC_TALKOVER_ENABLED)
    {
        return badge;
    }
    row().items_center().gap(2.0).child(badge).child(
        text("")
            .key("mic-talkover-duck")
            .w(44.0)
            .font(TextStyle::new(8.5, 700.0).mono().features("'tnum' 1"))
            .color(p.amber)
            .live_text(&state.live_talkover_duck),
    )
}

pub(super) fn mic_heading(state: &State, p: &Palette) -> El {
    row()
        .h(21.0)
        .gap(3.0)
        .items_center()
        .child(power_group(state, p).gap(3.0))
        .child(capture_status(state, p))
}

fn mute_button(state: &State, p: &Palette, width: f32) -> El {
    let muted = state.params.get_bool(ParamId::MIC_MUTE);
    tiny_button(p, "mic-mute", "MUTE", muted, p.red, |state| {
        state.toggle_param(ParamId::MIC_MUTE);
    })
    .size(width, 22.0)
    .px(0.0)
    .py(0.0)
    .center()
    .learn_press(state, ParamId::MIC_MUTE)
    .tooltip(TooltipId::MixerMicMute)
    .key_mode_press(state, ActionId::MicMute)
}

fn ptt_button(state: &State, p: &Palette, width: f32) -> El {
    momentary_button(
        p,
        "mic-ptt",
        "PTT",
        state.mic_ptt_active(),
        p.green,
        TYPE_BUTTON_SMALL,
        |state, active| state.hold_with_pointer(HeldControl::MicPtt, active),
    )
    .size(width, 22.0)
    .px(0.0)
    .py(0.0)
    .center()
    .tooltip_with_note(
        TooltipId::MixerMicPtt,
        tr(
            "Overrides MUTE while held.",
            "Anula MUTE mientras lo mantienes.",
        ),
    )
    .learn_press(state, MidiAction::MicPtt)
    .key_mode_press(state, ActionId::MicPtt)
}

fn talk_button(state: &State, p: &Palette, width: f32) -> El {
    let talkover_on = state.params.get_bool(ParamId::MIC_TALKOVER_ENABLED);
    tiny_button(p, "mic-talkover", "TALK", talkover_on, p.amber, |state| {
        state.toggle_param(ParamId::MIC_TALKOVER_ENABLED)
    })
    .size(width, 22.0)
    .px(0.0)
    .py(0.0)
    .center()
    .learn_press(state, ParamId::MIC_TALKOVER_ENABLED)
    .text_tooltip(
        tr("Talkover", "Talkover"),
        Some(tr(
            "Turn the music down while you speak.",
            "Baja la música mientras hablas.",
        )),
    )
    .key_mode_press(state, ActionId::MicTalkover)
}

pub(super) fn rack_meter(p: &Palette, meter: &crate::SegmentMeter, key: &'static str) -> El {
    col()
        .w(CARD_METER_W)
        .min_w(CARD_METER_W)
        .h_full()
        .shrink_by(0.0)
        .items_center()
        .justify_center()
        .child(
            col()
                .w_full()
                .h(STACK_H)
                .items_center()
                .justify_between()
                .child(segmented_vertical(p, meter, CARD_METER_W, METER_BAR_H).key(key))
                .child(mono("LVL".to_owned(), 7.5, 700.0, p.dim)),
        )
}

fn level_meter(state: &State, p: &Palette, width: f32) -> El {
    segmented_horizontal(p, &state.live_mic_segment, width, 10.0).key("mic-level-meter")
}

/// The Mic Channel as one rack column: clean module header, a 5x2 knob grid (with PITCH and
/// VOICE in column 5), a bottom-aligned gate button stack with an IDLE / ducking readout above
/// MUTE, and a matching bottom-aligned level ladder. Shares every `mic-*` key with the strip;
/// only one of the two is ever drawn.
pub(crate) fn mic_card(state: &State) -> El {
    let p = &state.active_palette;
    let header = super::panels::module_header(state, p, "MIC", crate::ModuleKind::Mic, p.violet);
    let knob_row = |knobs: [(&'static str, &'static str, ParamId, Color); 5]| {
        row()
            .w_full()
            .h(CARD_ROW_H)
            .min_h(CARD_ROW_H)
            .items_center()
            .children(knobs.map(|(key, caption, id, accent)| {
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .child(stacked_compact_knob(
                        state,
                        key,
                        caption,
                        id,
                        accent,
                        CARD_DIAL,
                        CARD_SLOT_W,
                    ))
            }))
    };
    let knobs = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .justify_evenly()
        .child(knob_row([
            ("mic-gain", "GAIN", ParamId::MIC_GAIN_DB, p.violet),
            ("mic-hpf", "HPF", ParamId::MIC_HPF_HZ, p.violet),
            ("mic-eq-low", "LOW", ParamId::MIC_EQ_LOW_DB, p.violet),
            ("mic-eq-high", "HIGH", ParamId::MIC_EQ_HIGH_DB, p.violet),
            ("mic-pitch", "PITCH", ParamId::MIC_PITCH_ST, p.violet),
        ]))
        .child(knob_row([
            ("mic-echo-send", "ECHO", ParamId::MIC_ECHO_SEND, p.green),
            (
                "mic-reverb-send",
                "VERB",
                ParamId::MIC_REVERB_SEND,
                p.violet,
            ),
            (
                "mic-talkover-depth",
                "DEPTH",
                ParamId::MIC_TALKOVER_DEPTH_DB,
                p.amber,
            ),
            (
                "mic-talkover-threshold",
                "THRESH",
                ParamId::MIC_TALKOVER_THRESHOLD_DB,
                p.amber,
            ),
            ("mic-voice", "VOICE", ParamId::MIC_VOICE_FILTER, p.violet),
        ]));
    // Align the 3-button stack and level ladder to the bottom of the lower value readouts
    // (VOICE 0%), with an IDLE / ducking dB indicator filling the space above MUTE.
    const BTN_GAP: f32 = 4.0;
    const BTN_H: f32 = 24.0;
    const BTN_STACK_H: f32 = BTN_H * 3.0 + BTN_GAP * 2.0;
    const STATUS_H: f32 = 16.0;

    let ducking =
        state.params.get_bool(ParamId::MIC_TALKOVER_ENABLED) && state.talkover_duck_hold_db >= 0.3;
    let status_readout = if ducking {
        text("")
            .key("mic-talkover-duck")
            .font(TextStyle::new(8.0, 700.0).mono().features("'tnum' 1"))
            .color(p.amber)
            .live_text(&state.live_talkover_duck)
    } else {
        mono(
            TextKey::UiIdleCaps.text(state.settings.locale).to_owned(),
            7.5,
            700.0,
            p.dim,
        )
        .key("mic-talkover-duck")
    };
    let status_box = el()
        .w_full()
        .h(STATUS_H)
        .min_h(STATUS_H)
        .fill(p.well)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .center()
        .child(status_readout);

    let gate = |button: El| button.h(BTN_H).min_h(BTN_H).shrink_by(0.0);
    let buttons = col()
        .w(CARD_STACK_W)
        .min_w(CARD_STACK_W)
        .h_full()
        .shrink_by(0.0)
        .justify_center()
        .child(
            col()
                .w_full()
                .h(STACK_H)
                .justify_between()
                .child(status_box)
                .child(
                    col()
                        .w_full()
                        .h(BTN_STACK_H)
                        .gap(BTN_GAP)
                        .child(gate(mute_button(state, p, CARD_STACK_W)))
                        .child(gate(ptt_button(state, p, CARD_STACK_W)))
                        .child(gate(talk_button(state, p, CARD_STACK_W))),
                ),
        );
    let mic_clip = state.mic_clip_hold;
    let clip_led = el()
        .key("mic-clip-led")
        .role("button")
        .label(TextKey::UiResetMicrophoneClipHold.text(state.settings.locale))
        .text_tooltip(
            tr(
                "Reset microphone clip hold",
                "Borrar el aviso de saturación del micrófono",
            ),
            Some(tr(
                "Clear the clip warning light.",
                "Apaga la luz de saturación.",
            )),
        )
        .focusable(true)
        .size(MIC_CARD_METER_W, STATUS_H)
        .min_w(MIC_CARD_METER_W)
        .min_h(STATUS_H)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(if mic_clip { p.red } else { p.well })
        .border(1.0, if mic_clip { p.red } else { p.line })
        .hover_fill(if mic_clip { p.red } else { p.control_hover })
        .hover_border(if mic_clip {
            p.red
        } else {
            p.control_hover_line
        })
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.mic_clip_hold = false);

    let meter = col()
        .w(MIC_CARD_METER_W)
        .min_w(MIC_CARD_METER_W)
        .h_full()
        .shrink_by(0.0)
        .items_center()
        .justify_center()
        .child(
            col()
                .w_full()
                .h(STACK_H)
                .items_center()
                .justify_between()
                .child(clip_led)
                .child(
                    segmented_vertical(p, &state.live_mic_segment, MIC_CARD_METER_W, BTN_STACK_H)
                        .key("mic-level-meter"),
                ),
        );
    let body = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_stretch()
        .gap(4.0)
        .child(knobs)
        .child(buttons)
        .child(meter);
    let card = col()
        .key("mic-channel-strip")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .gap(2.0)
        .pt(5.0)
        .pb(1.0)
        .child(header)
        .child(body);
    super::probe(card, "mic-strip")
}

/// Horizontal Mic Channel strip rendered above the FX rack when toggled open.
pub(crate) fn mic_strip(state: &State) -> El {
    let p = &state.active_palette;

    let routing_block = col()
        .w(166.0)
        .min_w(166.0)
        .shrink_by(0.0)
        .h_full()
        .justify_between()
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(4.0)
                .child(power_group(state, p))
                .child(capture_status(state, p)),
        )
        .child(super::controls::fx_preset_step_pill(
            state,
            p,
            crate::ModuleKind::Mic,
            p.violet,
        ));

    let preamp_block = row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .items_center()
        .justify_evenly()
        .child(stacked_compact_knob(
            state,
            "mic-gain",
            "GAIN",
            ParamId::MIC_GAIN_DB,
            p.violet,
            MIC_DIAL,
            MIC_SLOT_W,
        ))
        .child(stacked_compact_knob(
            state,
            "mic-hpf",
            "HPF",
            ParamId::MIC_HPF_HZ,
            p.violet,
            MIC_DIAL,
            MIC_SLOT_W,
        ))
        .child(stacked_compact_knob(
            state,
            "mic-eq-low",
            "LOW",
            ParamId::MIC_EQ_LOW_DB,
            p.violet,
            MIC_DIAL,
            MIC_SLOT_W,
        ))
        .child(stacked_compact_knob(
            state,
            "mic-eq-high",
            "HIGH",
            ParamId::MIC_EQ_HIGH_DB,
            p.violet,
            MIC_DIAL,
            MIC_SLOT_W,
        ));

    let voice_block = row()
        .w(104.0)
        .min_w(104.0)
        .shrink_by(0.0)
        .h_full()
        .items_center()
        .justify_evenly()
        .child(stacked_compact_knob(
            state,
            "mic-pitch",
            "PITCH",
            ParamId::MIC_PITCH_ST,
            p.violet,
            MIC_DIAL,
            MIC_SLOT_W,
        ))
        .child(stacked_compact_knob(
            state,
            "mic-voice",
            "VOICE",
            ParamId::MIC_VOICE_FILTER,
            p.violet,
            MIC_DIAL,
            MIC_SLOT_W,
        ));

    let gate_block = col()
        .w(66.0)
        .min_w(66.0)
        .shrink_by(0.0)
        .h_full()
        .items_center()
        .justify_evenly()
        .gap(4.0)
        .child(mute_button(state, p, 62.0))
        .child(ptt_button(state, p, 62.0));

    let talkover_block = row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .items_center()
        .justify_evenly()
        .gap(2.0)
        .child(
            col()
                .w(66.0)
                .min_w(66.0)
                .shrink_by(0.0)
                .h_full()
                .items_center()
                .justify_evenly()
                .gap(4.0)
                .child(talk_button(state, p, 64.0)),
        )
        .child(stacked_compact_knob(
            state,
            "mic-talkover-depth",
            "DEPTH",
            ParamId::MIC_TALKOVER_DEPTH_DB,
            p.amber,
            MIC_DIAL,
            MIC_SLOT_W,
        ))
        .child(stacked_compact_knob(
            state,
            "mic-talkover-threshold",
            "THRESH",
            ParamId::MIC_TALKOVER_THRESHOLD_DB,
            p.amber,
            MIC_DIAL,
            MIC_SLOT_W,
        ));

    let sends_block = row()
        .w(114.0)
        .min_w(114.0)
        .shrink_by(0.0)
        .h_full()
        .items_center()
        .justify_evenly()
        .child(stacked_compact_knob(
            state,
            "mic-echo-send",
            "ECHO",
            ParamId::MIC_ECHO_SEND,
            p.green,
            MIC_DIAL,
            MIC_SLOT_W,
        ))
        .child(stacked_compact_knob(
            state,
            "mic-reverb-send",
            "VERB",
            ParamId::MIC_REVERB_SEND,
            p.violet,
            MIC_DIAL,
            MIC_SLOT_W,
        ));

    let meter_block = col()
        .w(96.0)
        .min_w(96.0)
        .shrink_by(0.0)
        .h_full()
        .items_center()
        .justify_center()
        .gap(5.0)
        .child(section_tag(
            TextKey::UiMicLevelCaps.text(state.settings.locale),
            p.muted,
        ))
        .child(level_meter(state, p, 88.0))
        .child(mono("RMS / PEAK".to_owned(), 8.0, 600.0, p.dim));

    let panel = panel_col(p)
        .key("mic-channel-strip")
        .w_full()
        .h(MIC_STRIP_H)
        .min_h(MIC_STRIP_H)
        .shrink_by(0.0)
        .px(8.0)
        .py(5.0)
        .child(
            row()
                .w_full()
                .h_full()
                .items_center()
                .gap(8.0)
                .child(routing_block)
                .child(strip_rule(p))
                .child(preamp_block)
                .child(strip_rule(p))
                .child(voice_block)
                .child(strip_rule(p))
                .child(gate_block)
                .child(strip_rule(p))
                .child(talkover_block)
                .child(strip_rule(p))
                .child(sends_block)
                .child(strip_rule(p))
                .child(meter_block),
        );
    super::probe(panel, "mic-strip")
}

#[cfg(test)]
mod tests {}
