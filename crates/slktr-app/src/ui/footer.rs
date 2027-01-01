//! Bottom utility bar: activity chips, the status line, MIDI/audio telemetry, then recording and
//! Global Stop at the right edge. Only the status line gives way when space runs out.

use super::controls::tiny_button;
use super::header::{header_button, keycap};
use super::icons::{CLOSE, RECORD, STOP};
use super::learn::{
    KeyModeControl, LearnControl, feedback as learn_feedback, key_mode_bar, learn_bar,
};
use super::settings::SettingsTab;
use super::theme::{
    FOOTER_H, HARDWARE_RADIUS, ICON_SM, Palette, TYPE_FOOTER, TYPE_META, label, mono,
};
use super::tooltip::TooltipExt;
use crate::midi::mapping::MidiAction;
use crate::recording::export::ExportView;
use crate::recording::{clock, space_is_low};
use crate::{RecordingUi, State};
use rune::{Cursor, El, col, el, icon, row, text};
use slktr_core::actions::ActionId;
use slktr_core::i18n::TextKey;
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_ui::badge::{Badge, badge};
use slktr_ui::button::{TextButton, TextButtonColors, text_button};

/// Height of the chips inside the bar.
const CHIP_H: f32 = 18.0;

fn recording_controls(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let active = match state.recording {
        RecordingUi::Pending(id) => {
            // An export finished while its window was hidden.
            let exported = state
                .take_export
                .as_ref()
                .is_some_and(|take| matches!(take.view, ExportView::Done(_)));
            let save = if exported {
                let open = move |state: &mut State| state.open_export(id);
                tiny_button(
                    p,
                    "record",
                    TextKey::RecordExportedBadge.text(locale),
                    true,
                    p.green,
                    open,
                )
                .label(TextKey::RecordExportFinished.text(locale))
            } else {
                tiny_button(
                    p,
                    "record",
                    TextKey::RecordSave.text(locale),
                    true,
                    p.amber,
                    State::toggle_recording,
                )
                .label(TextKey::RecordSaveAction.text(locale))
            }
            .tooltip(TooltipId::FooterRecordSave);
            let discard = el()
                .key("record-discard")
                .role("button")
                .label(TextKey::RecordDiscardAction.text(locale))
                .tooltip(TooltipId::FooterRecordDiscard)
                .focusable(true)
                .cursor(Cursor::Pointer)
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.line)
                .hover_fill(p.control_hover)
                .hover_border(p.red)
                .child(icon(&CLOSE, ICON_SM).color(p.muted))
                .on_press(move |state: &mut State| state.ask_discard_take(id));
            return row()
                .key("pending-recording")
                .gap(2.0)
                .items_center()
                .shrink_by(0.0)
                .child(header_button(
                    save,
                    match (locale, exported) {
                        (Locale::En, true) => 72.0,
                        (Locale::En, false) => 44.0,
                        (Locale::Es, true) => 84.0,
                        (Locale::Es, false) => 70.0,
                    },
                ))
                .child(header_button(discard, 22.0));
        }
        RecordingUi::Exporting(id) => return export_progress(state, p, id),
        RecordingUi::Finishing => {
            return label(
                TextKey::RecordSaving.text(locale),
                TYPE_META,
                700.0,
                p.amber,
            )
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
    .key_mode_press(state, ActionId::ToggleRecord)
}

/// The export goes on while its window is hidden. A click opens the window.
fn export_progress(state: &State, p: &Palette, id: u64) -> El {
    let locale = state.settings.locale;
    let percent = state.take_export.as_ref().map_or(0, |take| take.percent());
    row()
        .key("export-footer-progress")
        .role("button")
        .label(TextKey::RecordOpenExport.with(locale, &[&percent.to_string()]))
        .focusable(true)
        .press_on_return()
        .h(22.0)
        .px(8.0)
        .gap(7.0)
        .shrink_by(0.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.open_export(id))
        .child(
            el().w(48.0)
                .min_w(48.0)
                .h(6.0)
                .fill(p.well)
                .border(1.0, p.line)
                .child(el().h_full().w_frac(percent as f32 / 100.0).fill(p.green)),
        )
        .child(mono(
            TextKey::RecordProgress.with(locale, &[&percent.to_string()]),
            TYPE_META,
            700.0,
            p.green,
        ))
        .tooltip(TooltipId::FooterExportProgress)
}

/// The master level next to the timer, so that a silent recording shows at once.
fn record_level(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    col()
        .key("record-level")
        .role("meter")
        .label(TextKey::RecordMasterLevel.text(locale))
        .w(44.0)
        .gap(2.0)
        .shrink_by(0.0)
        .children(
            [&state.live_record_level[0], &state.live_record_level[1]].map(|level| {
                el().w_full().h(4.0).fill(p.well).clip_x().child(
                    el().h_full()
                        .w_full()
                        .origin(0.0, 0.5)
                        .fill(p.green)
                        .live_w_frac(level),
                )
            }),
        )
}

fn mark_button(state: &State, p: &Palette, markers: usize) -> El {
    let locale = state.settings.locale;
    let caption = if markers == 0 {
        TextKey::RecordMark.text(locale).to_owned()
    } else {
        TextKey::RecordMarkCount.with(locale, &[&markers.to_string()])
    };
    text_button(
        TextButton {
            label: TextKey::RecordAddMarker.with(locale, &[&markers.to_string()]),
            height: Some(22.0),
            min_height: Some(22.0),
            pad_x: 8.0,
            font: TYPE_META,
            shrink: false,
            press_on_return: true,
            ..TextButton::new("record-mark", caption)
        },
        TextButtonColors::solid(p, false, p.amber),
    )
    .tooltip(TooltipId::FooterRecordMark)
    .on_press(State::add_recording_marker)
    .learn_press(state, MidiAction::AddMarker)
    .key_mode_press(state, ActionId::AddMarker)
}

/// Stops all audio, not the recording. Named apart from the sampler's STOP ALL, which only stops
/// samples, and outlined apart from the REC group.
fn global_stop(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    keycap(
        p,
        "global-stop",
        TextKey::FooterStopAudio.text(locale),
        None,
        false,
        p.amber,
        if locale == Locale::Es { 100.0 } else { 78.0 },
    )
    .fill(p.amber.alpha(0.14))
    .border(1.0, p.amber)
    .tooltip(TooltipId::FooterStopAll)
    .on_press(State::request_stop)
    .learn_press(state, MidiAction::GlobalStop)
    .key_mode_press(state, ActionId::GlobalStop)
}

pub(crate) fn footer(state: &State) -> El {
    let locale = state.settings.locale;
    let p = &state.active_palette;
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
        let progress = &state.recording_view.progress;
        let low = progress
            .minutes_left()
            .filter(|minutes| space_is_low(*minutes));
        let colour = if low.is_some() || progress.gaps > 0 {
            p.amber
        } else {
            p.red
        };
        let mut text = format!("REC   {}", clock(seconds));
        if let Some(minutes) = low {
            text.push_str(&TextKey::RecordMinutesLeft.with(locale, &[&minutes.to_string()]));
        }
        // Ahead of the button, so REC and STOP AUDIO stay put when a take starts.
        recording = recording.child(
            el().key("record-progress")
                .px(7.0)
                .h(CHIP_H)
                .shrink_by(0.0)
                .center()
                .fill(colour.alpha(0.12))
                .child(
                    row()
                        .items_center()
                        .gap(7.0)
                        .child(super::theme::reading_label(&text, TYPE_META, 700.0, colour))
                        // The time left matters more when the bar is full.
                        .children(low.is_none().then(|| record_level(state, p)))
                        .children(progress.multitrack.then(|| {
                            badge(
                                p,
                                Badge {
                                    font: 8.5,
                                    pad_x: 4.0,
                                    pad_y: 1.0,
                                    shrink: false,
                                    ..Badge::outline("MULTI", colour)
                                },
                            )
                        })),
                ),
        );
        recording = recording.child(mark_button(state, p, progress.markers));
    }
    recording = recording.child(recording_controls(state, p));
    let autodj_status = state.autodj.footer_status(state);
    let duplicate_status = autodj_status.as_ref().is_some_and(|(autodj_text, _)| {
        autodj_text
            .trim()
            .eq_ignore_ascii_case(state.status.get(locale).trim())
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
                        TextKey::FooterAnalyzing.with(
                            locale,
                            &[&analysis.done.to_string(), &analysis.total.to_string()],
                        ),
                        TYPE_META,
                        700.0,
                        p.amber,
                    )
                    .shrink_by(0.0),
                ),
        );
    }
    bar = bar.children(super::transfer_modal::footer_chip(state));
    let status_text = if duplicate_status {
        ""
    } else {
        state.status.get(locale)
    };
    let mut status = text(status_text)
        .key("status")
        .font(super::theme::reading_style(TYPE_FOOTER, 500.0))
        .color(p.muted)
        .truncate()
        .grow(1.0)
        .min_w(0.0);
    if !status_text.is_empty() {
        status = status.text_tooltip(&state.status, None);
    }
    // MIDI Learn lives inline in this single row: feedback takes the status slot, and the
    // learn/management controls sit to the left of REC and STOP AUDIO.
    let left = if state.key_mode {
        key_mode_bar(state)
    } else if learning {
        learn_feedback(state).unwrap_or(status)
    } else {
        status
    };
    bar = bar.child(left);
    let output_status = if let Some(rest) = state.output_status.strip_prefix("Audio engine running")
    {
        format!("{}{rest}", TextKey::FooterEngineRunning.text(locale))
    } else {
        state.output_status.clone()
    };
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
                        .font(super::theme::reading_style(TYPE_META, 500.0))
                        .color(p.dim)
                        .truncate()
                        .max_w(if narrow { 170.0 } else { 230.0 })
                        .dynamic_tooltip(state.midi.status(), None),
                )
                .child(
                    super::theme::reading_label(&output_status, TYPE_META, 500.0, p.dim)
                        .truncate()
                        .max_w(if narrow { 270.0 } else { 430.0 })
                        .key("footer-audio-status")
                        .role("button")
                        .focusable(true)
                        .cursor(Cursor::Pointer)
                        .on_press(|state: &mut State| state.open_settings(SettingsTab::Audio))
                        .tooltip_with_note(TooltipId::AudioMatrix, output_status),
                ),
        );
    }
    bar.child(recording).child(global_stop(state, p).ml(4.0))
}

#[cfg(test)]
mod tests {}
