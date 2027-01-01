//! Recording destination and master capture details.

#![forbid(unsafe_code)]

use super::library_tab::{heading, note};
use super::{hairline, pane, setting_line};
use crate::audio::engine::bytes_per_second;
use crate::recording::export::{describe, quick_choices};
use crate::recording::{clock, file_size, space_left};
use crate::ui::controls::{tiny_button, tiny_button_tx};
use crate::ui::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono};
use crate::ui::tooltip::TooltipExt;
use crate::{RecordingUi, State};
use rune::{El, col, row};
use slktr_core::i18n::{TextKey, say};
use slktr_core::recording::export::{EncoderState, Mp3Program};
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_ui::settings::{ToggleSwitchSpec, segmented_control, toggle_switch};
use std::path::Path;

const TRACK_SECONDS: [u32; 3] = [10, 12, 15];

fn line(p: &Palette, name: &str, value: &str, color: rune::Color) -> El {
    row()
        .w_full()
        .items_center()
        .justify_between()
        .child(label(name, TYPE_BUTTON_SMALL, 500.0, p.muted))
        .child(mono(value.to_owned(), TYPE_BUTTON_SMALL, 500.0, color))
}

fn status_card(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let view = &state.recording_view;
    // A running take keeps its own format, even if the setting changes.
    let bytes_a_second = match (state.recording, view.progress.bytes_per_second) {
        (RecordingUi::Capturing(_), running) if running > 0 => running,
        _ => bytes_per_second(state.engine.sample_rate(), state.settings.record_multitrack),
    };
    let (status, color, bytes) = match state.recording {
        RecordingUi::Idle => (
            TextKey::RecordingReady.text(locale).to_owned(),
            p.muted,
            None,
        ),
        RecordingUi::Capturing(seconds) => (
            say::RecordingCapturing {
                time: clock(seconds),
            }
            .with(locale),
            p.red,
            Some(seconds as u64 * view.progress.bytes_per_second),
        ),
        RecordingUi::Finishing => (
            TextKey::RecordingFinishing.text(locale).to_owned(),
            p.amber,
            None,
        ),
        RecordingUi::Pending(_) => (
            say::RecordingNotSaved {
                length: clock(view.waiting_seconds as usize),
            }
            .with(locale),
            p.amber,
            Some(view.waiting_bytes),
        ),
        RecordingUi::Exporting(_) => (
            TextKey::RecordingExporting.text(locale).to_owned(),
            p.green,
            Some(view.waiting_bytes),
        ),
    };
    let space = view.progress.free_bytes.map(|free| {
        let (text, low) = space_left(locale, free, bytes_a_second);
        (text, if low { p.amber } else { p.green })
    });
    let (space, space_color) = space.unwrap_or_else(|| {
        (
            TextKey::RecordingUnknownSpace.text(locale).to_owned(),
            p.muted,
        )
    });
    col()
        .w_full()
        .shrink_by(0.0)
        .padding(10.0)
        .gap(6.0)
        .radius(HARDWARE_RADIUS)
        .border(1.0, p.line)
        .child(line(
            p,
            TextKey::RecordingStatus.text(locale),
            &status,
            color,
        ))
        .child(hairline(p))
        .children(bytes.map(|bytes| {
            line(
                p,
                TextKey::RecordingFileSize.text(locale),
                &file_size(bytes),
                p.muted,
            )
        }))
        .child(line(
            p,
            TextKey::RecordingSpaceLeft.text(locale),
            &space,
            space_color,
        ))
}

fn folder_controls(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let folder = state.settings.recording_folder.as_ref();
    let choose = tiny_button_tx(
        p,
        "recording-folder",
        TextKey::RecordingChooseFolder.text(locale),
        false,
        p.green,
        move |state, tx| {
            tx.open_folder(
                rune::FileDialogOptions {
                    title: TextKey::RecordingChooseFolderTitle.text(locale).into(),
                    directory: state.settings.recording_folder.clone(),
                    ..Default::default()
                },
                |state: &mut State, result, _| match result {
                    Ok(Some(path)) => {
                        state.settings.recording_folder = Some(path);
                        state.save_settings();
                    }
                    Ok(None) => {}
                    Err(error) => {
                        state.status = say::RecordingChooseFolderError {
                            error: error.to_string(),
                        }
                        .say()
                    }
                },
            );
        },
    );
    let buttons = row().gap(4.0).child(choose).children(folder.map(|_| {
        tiny_button(
            p,
            "recording-folder-reset",
            TextKey::CommonResetButton.text(locale),
            false,
            p.amber,
            |state| {
                state.settings.recording_folder = None;
                state.save_settings();
            },
        )
    }));
    col()
        .w_full()
        .shrink_by(0.0)
        .child(setting_line(
            p,
            TextKey::RecordingSaveFolder.text(locale),
            buttons,
        ))
        .child(note(
            p,
            &folder.map_or_else(
                || TextKey::RecordingSystemDefault.text(locale).to_owned(),
                |path| path.display().to_string(),
            ),
        ))
}

/// Which program makes MP3 files, and where it is.
fn mp3_encoder(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let program = state.settings.mp3_encoder.program;
    let active = Mp3Program::ALL.iter().position(|one| *one == program);
    let choices = setting_line(
        p,
        TextKey::RecordingEncoderLabel.text(locale),
        segmented_control(
            p,
            "recording-mp3-encoder",
            &[
                TextKey::RecordingEncoderBuiltIn.text(locale),
                Mp3Program::Lame.name(),
                Mp3Program::Ffmpeg.name(),
            ],
            active.unwrap_or_default(),
            |state: &mut State, index| {
                state.settings.mp3_encoder.program = Mp3Program::ALL[index];
                state.save_settings();
            },
        )
        .tooltip(TooltipId::RecordMp3Encoder),
    );
    let section = col().w_full().shrink_by(0.0).child(choices);
    if program == Mp3Program::BuiltIn {
        return section;
    }
    let name = program.name();
    let file_name = |path: &Path| {
        let file = path.file_name().unwrap_or_default();
        file.to_string_lossy().into_owned()
    };
    let (found, color) = match &state.encoder_check.state {
        None => (
            TextKey::RecordingExportChecking.text(locale).to_owned(),
            p.muted,
        ),
        Some(EncoderState::Ready(path)) => (path.display().to_string(), p.muted),
        Some(EncoderState::Missing) => (
            TextKey::RecordingEncoderMissing.text(locale).to_owned(),
            p.amber,
        ),
        Some(EncoderState::Wrong(path)) => (
            say::RecordingEncoderWrong {
                file: file_name(path),
                program: name,
            }
            .with(locale),
            p.red,
        ),
        Some(EncoderState::NoMp3(path)) => (
            say::RecordingEncoderNoMp3 {
                file: file_name(path),
            }
            .with(locale),
            p.red,
        ),
    };
    let choose = tiny_button_tx(
        p,
        "recording-mp3-program",
        TextKey::RecordingEncoderChooseFile.text(locale),
        false,
        p.green,
        |state: &mut State, tx| state.choose_mp3_program(tx),
    );
    section
        .child(
            setting_line(
                p,
                &say::RecordingEncoderProgram { program: name }.with(locale),
                choose,
            )
            .mt(6.0),
        )
        .child(
            label(&found, TYPE_META, 500.0, color)
                .key("recording-mp3-program-state")
                .w_full()
                .truncate(),
        )
}

fn switch(
    p: &Palette,
    key: &str,
    name: &str,
    on: bool,
    tip: TooltipId,
    locale: Locale,
    flip: fn(&mut State),
) -> El {
    let control = toggle_switch(
        p,
        ToggleSwitchSpec {
            key: key.to_owned(),
            label: name.to_owned(),
            on,
            on_label: TextKey::CommonSwitchOn.text(locale).to_owned(),
            off_label: TextKey::CommonSwitchOff.text(locale).to_owned(),
            disabled: false,
            accent: None,
        },
        move |state: &mut State| {
            flip(state);
            state.save_settings();
        },
    );
    setting_line(p, name, control.tooltip(tip))
}

/// Quick Save, and what it would make now.
fn quick_save(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let settings = &state.settings;
    let makes = settings.record_quick_save.then(|| {
        let choices = quick_choices(&settings.record_export, state.engine.sample_rate());
        describe(locale, &choices, settings.record_multitrack)
    });
    col()
        .w_full()
        .shrink_by(0.0)
        .child(switch(
            p,
            "recording-quick-save",
            TextKey::RecordingQuickSave.text(locale),
            settings.record_quick_save,
            TooltipId::RecordQuickSave,
            locale,
            |state| state.settings.record_quick_save ^= true,
        ))
        .child(note(p, TextKey::RecordingQuickSaveNote.text(locale)))
        .children(makes.map(|makes| {
            label(&makes, TYPE_META, 700.0, p.ink)
                .key("recording-quick-save-makes")
                .mt(5.0)
                .w_full()
                .truncate()
        }))
}

fn track_seconds(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let now = state.settings.record_track_seconds;
    let active = TRACK_SECONDS
        .iter()
        .position(|seconds| *seconds == now)
        .unwrap_or(usize::MAX);
    setting_line(
        p,
        TextKey::RecordingTracklistThreshold.text(locale),
        segmented_control(
            p,
            "recording-track-seconds",
            &["10 s", "12 s", "15 s"],
            active,
            |state: &mut State, index| {
                state.settings.record_track_seconds = TRACK_SECONDS[index];
                state.save_settings();
            },
        )
        .tooltip(TooltipId::RecordTrackSeconds),
    )
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let a_minute = file_size(bytes_per_second(state.engine.sample_rate(), true) * 60);
    let section = |title| {
        col()
            .w_full()
            .shrink_by(0.0)
            .child(heading(p, title).mb(4.0))
    };
    pane()
        .gap(21.0)
        .child(status_card(state, p))
        .child(
            section(TextKey::RecordingWhileRecording.text(locale))
                .child(switch(
                    p,
                    "recording-multitrack",
                    TextKey::RecordingMultitrack.text(locale),
                    state.settings.record_multitrack,
                    TooltipId::RecordMultitrack,
                    locale,
                    |state| state.settings.record_multitrack ^= true,
                ))
                .child(note(
                    p,
                    &say::RecordingMultitrackNote { size: &a_minute }.with(locale),
                ))
                .child(track_seconds(state, p).mt(6.0)),
        )
        .child(
            section(TextKey::RecordingAfterRecording.text(locale))
                .child(quick_save(state, p))
                .child(folder_controls(state, p).mt(6.0))
                .child(mp3_encoder(state, p).mt(12.0)),
        )
}
