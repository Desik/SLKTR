//! Bottom utility bar: activity chips, the status line, MIDI/audio telemetry, then recording and
//! Global Stop at the right edge. Only the status line gives way when space runs out.

use super::controls::tiny_button_tx;
use super::header::{header_button, keycap};
use super::icons::{CLOSE, RECORD, STOP};
use super::learn::{LearnControl, feedback as learn_feedback, learn_bar};
use super::theme::{
    FOOTER_H, HARDWARE_RADIUS, ICON_SM, Palette, TYPE_FOOTER, TYPE_META, label, mono, palette,
};
use super::tooltip::TooltipExt;
use crate::audio::engine::RECORD_MAX_SECONDS;
use crate::midi::mapping::MidiAction;
use crate::{RecordingUi, State};
use rune::{Cursor, El, TextStyle, el, icon, row, text};
use slktr_core::tooltips::TooltipId;

/// Height of the chips inside the bar.
const CHIP_H: f32 = 18.0;

fn recording_controls(state: &State, p: &Palette) -> El {
    let active = match state.recording {
        RecordingUi::Pending(id) => {
            let save = tiny_button_tx(p, "record", "SAVE", true, p.amber, State::toggle_recording)
                .label("Save recording")
                .tooltip(TooltipId::FooterRecordSave);
            let discard = el()
                .key("record-discard")
                .role("button")
                .label("Discard recording")
                .tooltip(TooltipId::FooterRecordDiscard)
                .focusable(true)
                .cursor(Cursor::Pointer)
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.line)
                .hover_fill(p.control_hover)
                .hover_border(p.red)
                .child(icon(&CLOSE, ICON_SM).color(p.muted))
                .on_press(move |state: &mut State| state.discard_take(id));
            return row()
                .key("pending-recording")
                .gap(2.0)
                .items_center()
                .shrink_by(0.0)
                .child(header_button(save, 44.0))
                .child(header_button(discard, 22.0));
        }
        RecordingUi::ChoosingPath(_) | RecordingUi::Writing(_) => {
            return label("Saving…", TYPE_META, 700.0, p.amber)
                .key("saving-recording")
                .shrink_by(0.0);
        }
        RecordingUi::Capturing(_) => true,
        RecordingUi::Idle => false,
    };
    keycap(
        p,
        "record",
        if active { "END" } else { "REC" },
        Some(if active { &STOP } else { &RECORD }),
        active,
        p.red,
        56.0,
    )
    .tooltip(TooltipId::FooterRecordToggle)
    .on_press(State::toggle_recording)
    .learn_press(state, MidiAction::ToggleRecord)
}

/// Stops all audio, not the recording. Named apart from the sampler's STOP ALL, which only stops
/// samples, and outlined apart from the REC group.
fn global_stop(state: &State, p: &Palette) -> El {
    keycap(p, "global-stop", "STOP AUDIO", None, false, p.amber, 78.0)
        .fill(p.amber.alpha(0.14))
        .border(1.0, p.amber)
        .tooltip(TooltipId::FooterStopAll)
        .on_press(State::request_stop)
        .learn_press(state, MidiAction::GlobalStop)
}

pub(crate) fn footer(state: &State) -> El {
    let p = palette(state.settings.theme);
    let narrow = state.window_size()[0] < 1500.0;
    let learning = state.learn.active();
    let mut recording = row()
        .key("record-group")
        .shrink_by(0.0)
        .items_center()
        .gap(4.0);
    let mut bar = row()
        .key("status-footer")
        .shrink_by(0.)
        .w_full()
        .h(FOOTER_H)
        .items_center()
        .gap(10.0);
    if let RecordingUi::Capturing(seconds) = state.recording {
        let remaining = RECORD_MAX_SECONDS.saturating_sub(seconds);
        let colour = if remaining <= 15 { p.amber } else { p.red };
        let mut progress = format!(
            "REC   {:02}:{:02} / {:02}:{:02}",
            seconds / 60,
            seconds % 60,
            RECORD_MAX_SECONDS / 60,
            RECORD_MAX_SECONDS % 60
        );
        if remaining <= 15 {
            progress.push_str(&format!("   ·   {remaining}s LEFT"));
        }
        // Ahead of the button, so REC and STOP AUDIO stay put when a take starts.
        recording = recording.child(
            el().key("record-progress")
                .px(7.0)
                .h(CHIP_H)
                .shrink_by(0.0)
                .center()
                .fill(colour.alpha(0.12))
                .child(label(&progress, TYPE_META, 700.0, colour)),
        );
    }
    recording = recording.child(recording_controls(state, p));
    let autodj_status = state.autodj.footer_status(state);
    let duplicate_status = autodj_status.as_ref().is_some_and(|(autodj_text, _)| {
        autodj_text.trim().eq_ignore_ascii_case(state.status.trim())
    });
    if let Some((autodj_text, blocked)) = autodj_status {
        let colour = if blocked { p.amber } else { p.green };
        bar = bar.child(
            el().key("autodj-footer-status")
                .px(7.0)
                .h(CHIP_H)
                .shrink_by(0.0)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(colour.alpha(0.14))
                .child(
                    mono(autodj_text.clone(), TYPE_META, 750.0, colour)
                        .max_w(220.0)
                        .truncate()
                        .dynamic_tooltip(autodj_text, None),
                ),
        );
    }
    let analysis = state.analysis_progress();
    if analysis.active {
        let fraction = if analysis.total > 0 {
            (analysis.done as f32 / analysis.total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        bar = bar.child(
            row()
                .key("analysis-progress")
                .h(CHIP_H)
                .shrink_by(0.0)
                .gap(6.0)
                .items_center()
                .child(
                    el().w(48.0)
                        .min_w(48.0)
                        .h(6.0)
                        .radius(HARDWARE_RADIUS)
                        .fill(p.well)
                        .border(1.0, p.line)
                        .clip_x()
                        .child(el().h_full().w_frac(fraction).fill(p.amber)),
                )
                .child(
                    mono(
                        format!("ANALYZING {}/{}", analysis.done, analysis.total),
                        TYPE_META,
                        700.0,
                        p.amber,
                    )
                    .shrink_by(0.0),
                ),
        );
    }
    let status_text = if duplicate_status {
        ""
    } else {
        state.status.as_str()
    };
    let mut status = text(status_text)
        .key("status")
        .font(TextStyle::new(TYPE_FOOTER, 500.0))
        .color(p.muted)
        .truncate()
        .grow(1.0)
        .min_w(0.0);
    if !status_text.is_empty() {
        status = status.dynamic_tooltip(status_text, None);
    }
    // MIDI Learn lives inline in this single row: feedback takes the status slot, and the
    // learn/management controls sit to the left of REC and STOP AUDIO.
    let left = if learning {
        learn_feedback(state, true).unwrap_or(status)
    } else {
        status
    };
    bar = bar.child(left);
    if learning {
        bar = bar.child(learn_bar(state));
    } else {
        bar = bar.child(
            row()
                .key("telemetry")
                .shrink_by(0.0)
                .gap(7.0)
                .items_center()
                .child(
                    text(state.midi.status())
                        .font(TextStyle::new(TYPE_META, 500.0))
                        .color(p.dim)
                        .truncate()
                        .max_w(if narrow { 170.0 } else { 230.0 })
                        .dynamic_tooltip(state.midi.status(), None),
                )
                .child(
                    label(&state.output_status, TYPE_META, 500.0, p.dim)
                        .truncate()
                        .max_w(if narrow { 270.0 } else { 430.0 })
                        .dynamic_tooltip(state.output_status.clone(), None),
                ),
        );
    }
    bar.child(recording).child(global_stop(state, p).ml(4.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::mapping::LearnTarget;
    use crate::params::ParamId;
    use slktr_core::midi::MidiEvent;
    use std::collections::HashMap;
    use std::time::Duration;

    const FRAME: f64 = 1.0 / 60.0;
    const WINDOW: (f32, f32) = (1360.0, 720.0);

    fn rects(rt: &rune::Runtime<State>) -> HashMap<String, [f32; 4]> {
        rt.elements()
            .into_iter()
            .filter(|element| !element.exiting)
            .filter_map(|element| Some((element.key?, element.rect)))
            .collect()
    }

    fn inside(child: [f32; 4], parent: [f32; 4]) -> bool {
        child[0] >= parent[0] - 0.5
            && child[1] >= parent[1] - 0.5
            && child[0] + child[2] <= parent[0] + parent[2] + 0.5
            && child[1] + child[3] <= parent[1] + parent[3] + 0.5
    }

    #[test]
    fn midi_learn_renders_inline_in_the_single_row_footer() {
        for scale in [1.0, 1.5] {
            for mapped in [false, true] {
                let case = format!("1360x720 @{scale} mapped={mapped}");
                let mut rt = crate::app().headless_runtime(WINDOW, rune::Env::new(true, scale));
                rt.frame(FRAME);
                rt.frame(FRAME);
                let before = rects(&rt);
                rt.update(|state, _| {
                    assert!(state.learn.arm_with_timeout(
                        LearnTarget::Param(ParamId::DECK_GAINS[0]),
                        Some(Duration::from_secs(5)),
                    ));
                    if mapped {
                        state.learn.confirm(
                            MidiEvent::Control {
                                channel: 0,
                                controller: 7,
                                value: 64,
                            },
                            true,
                        );
                    }
                });
                rt.frame(FRAME);
                rt.frame(FRAME);
                let now = rects(&rt);
                assert!(
                    !now.contains_key("midi-mapping-tools"),
                    "{case}: stacked MIDI learn row must be gone"
                );
                assert_eq!(
                    now["dj-top-row"], before["dj-top-row"],
                    "{case}: opening Learn must not resize the console"
                );
                assert_eq!(
                    now["library-sidebar"], before["library-sidebar"],
                    "{case}: opening Learn must not resize the library bay"
                );
                let footer = now["status-footer"];
                assert!(
                    (footer[3] - FOOTER_H).abs() < 0.5,
                    "{case}: footer height {}",
                    footer[3]
                );
                let feedback = now["learn-feedback"];
                assert!(inside(feedback, footer), "{case}: feedback {feedback:?}");
                assert!(
                    !now.contains_key("status"),
                    "{case}: feedback replaces the status line"
                );
                for key in ["learn-timeout", "learn-current-binding"] {
                    if let Some(&rect) = now.get(key) {
                        assert!(
                            inside(rect, feedback),
                            "{case}: {key} {rect:?} overflowed feedback {feedback:?}"
                        );
                    }
                }
                let controls = [
                    "learn-preset",
                    "learn-pickup",
                    "learn-led",
                    "learn-clear",
                    "map-default",
                    "map-save",
                    "map-load",
                    "map-export",
                    "map-import",
                    "learn-exit",
                ];
                let mut previous_right = feedback[0] + feedback[2];
                for key in controls {
                    let rect = now[key];
                    assert!(
                        (rect[3] - 20.0).abs() < 0.5,
                        "{case}: {key} height {} must be 20 pt",
                        rect[3]
                    );
                    assert!(
                        inside(rect, footer),
                        "{case}: {key} {rect:?} outside footer"
                    );
                    assert!(
                        rect[0] >= previous_right - 0.5,
                        "{case}: {key} {rect:?} overlaps the control before it"
                    );
                    previous_right = rect[0] + rect[2];
                }
                for key in ["record", "global-stop"] {
                    let rect = now[key];
                    assert!(
                        inside(rect, footer) && rect[0] >= previous_right - 0.5,
                        "{case}: {key} {rect:?} clipped or overlapped"
                    );
                    previous_right = rect[0] + rect[2];
                }
                assert!(
                    previous_right <= footer[0] + footer[2] + 0.5,
                    "{case}: footer content runs past the right edge"
                );
                assert!(
                    (footer[0] + footer[2] - previous_right).abs() < 1.0,
                    "{case}: STOP AUDIO must stay pinned at the right edge"
                );
            }
        }
    }
}
