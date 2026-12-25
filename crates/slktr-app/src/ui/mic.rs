//! Dedicated Mic Channel preamp strip: device selector, CaptureState badge, enable/mute/PTT,
//! gain, HPF (OFF / 20..300 Hz), 2-band EQ, Talkover ducking controls + indicator, FX sends,
//! and Peak/RMS meter.

#![forbid(unsafe_code)]

use super::controls::{
    dropdown_trigger, momentary_button, power_button, segmented_horizontal, stacked_compact_knob,
    tiny_button,
};
use super::learn::LearnControl;
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, TYPE_PANEL_TITLE, label, mono, palette,
    panel_col,
};
use super::tooltip::TooltipExt;
use crate::audio::capture::CaptureState;
use crate::held::HeldControl;
use crate::midi::mapping::MidiAction;
use crate::params::ParamId;
use crate::{DropdownId, State};
use rune::{Color, El, TextStyle, col, el, row, text};
use slktr_core::tooltips::TooltipId;

/// Fixed strip height for the horizontal Mic Channel preamp bar.
pub(crate) const MIC_STRIP_H: f32 = 68.0;
const MIC_DIAL: f32 = 22.0;
const MIC_SLOT_W: f32 = 52.0;

fn capture_badge(p: &Palette, state: &CaptureState) -> (&'static str, Color) {
    match state {
        CaptureState::Off => ("OFF", p.dim),
        CaptureState::Open { fallback: true, .. } => ("FALLBACK", p.amber),
        CaptureState::Open { shared: true, .. } => ("SHARED", p.green),
        CaptureState::Open { .. } => ("LIVE", p.green),
        CaptureState::NoDevice => ("NO DEV", p.amber),
        CaptureState::Failed(_) => ("ERR", p.red),
        CaptureState::Lost(_) => ("LOST", p.red),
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

fn status_badge(tag: &'static str, color: Color) -> El {
    el().px(4.0)
        .py(1.0)
        .radius(HARDWARE_RADIUS)
        .fill(color.alpha(0.16))
        .border(1.0, color.alpha(0.65))
        .shrink_by(0.0)
        .child(label(tag, 8.0, 800.0, color))
}

/// Horizontal Mic Channel strip rendered above the FX rack when toggled open.
pub(crate) fn mic_strip(state: &State) -> El {
    let p = palette(state.settings.theme);
    let enabled = state.params.get_bool(ParamId::MIC_ENABLED);
    let muted = state.params.get_bool(ParamId::MIC_MUTE);
    let ptt_active = state.mic_ptt_active();
    let talkover_on = state.params.get_bool(ParamId::MIC_TALKOVER_ENABLED);
    let (badge_text, badge_color) = capture_badge(p, &state.mic_input_status);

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
                .child(
                    row()
                        .items_center()
                        .gap(4.0)
                        .child(
                            power_button(
                                p,
                                "mic-enabled",
                                "MIC",
                                ParamId::MIC_ENABLED,
                                enabled,
                                p.violet,
                            )
                            .learn_press(state, ParamId::MIC_ENABLED),
                        )
                        .child(label("MIC", TYPE_PANEL_TITLE, 800.0, p.ink)),
                )
                .child(status_badge(badge_text, badge_color).key("mic-capture-badge")),
        )
        .child(
            dropdown_trigger(state, p, DropdownId::MicInput, p.violet, 166.0)
                .h(22.0)
                .min_h(22.0)
                .px(6.0),
        );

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

    let gate_block = col()
        .w(66.0)
        .min_w(66.0)
        .shrink_by(0.0)
        .h_full()
        .items_center()
        .justify_evenly()
        .gap(4.0)
        .child(
            tiny_button(p, "mic-mute", "MUTE", muted, p.red, |state| {
                state.toggle_param(ParamId::MIC_MUTE);
            })
            .size(62.0, 22.0)
            .px(0.0)
            .py(0.0)
            .center()
            .learn_press(state, ParamId::MIC_MUTE)
            .tooltip(TooltipId::MixerMicMute),
        )
        .child(
            momentary_button(
                p,
                "mic-ptt",
                "PTT",
                ptt_active,
                p.green,
                TYPE_BUTTON_SMALL,
                |state, active| state.hold_with_pointer(HeldControl::MicPtt, active),
            )
            .size(62.0, 22.0)
            .px(0.0)
            .py(0.0)
            .center()
            .tooltip_with_note(TooltipId::MixerMicPtt, "Overrides MUTE while held.")
            .learn_press(state, MidiAction::MicPtt),
        );

    let duck_led = el()
        .size(7.0, 7.0)
        .radius(3.5)
        .fill(p.well)
        .border(1.0, p.line)
        .shrink_by(0.0)
        .child(
            el().w_full()
                .h_full()
                .radius(3.0)
                .fill(p.amber)
                .live_opacity(&state.live_talkover_active),
        );

    let talkover_status = row()
        .w(64.0)
        .h(20.0)
        .px(4.0)
        .gap(4.0)
        .items_center()
        .justify_center()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(duck_led)
        .child(
            text("IDLE")
                .key("mic-talkover-duck")
                .font(TextStyle::new(8.5, 700.0).mono().features("'tnum' 1"))
                .color(if talkover_on { p.amber } else { p.dim })
                .live_text(&state.live_talkover_duck),
        );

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
                .child(
                    tiny_button(p, "mic-talkover", "TALK", talkover_on, p.amber, |state| {
                        state.toggle_param(ParamId::MIC_TALKOVER_ENABLED)
                    })
                    .size(64.0, 22.0)
                    .px(0.0)
                    .py(0.0)
                    .center()
                    .learn_press(state, ParamId::MIC_TALKOVER_ENABLED)
                    .dynamic_tooltip(
                        "Talkover",
                        Some("Turn the music down while you speak.".to_owned()),
                    ),
                )
                .child(talkover_status),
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
        .child(section_tag("MIC LEVEL", p.muted))
        .child(segmented_horizontal(p, &state.live_mic_segment, 88.0, 10.0).key("mic-level-meter"))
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
