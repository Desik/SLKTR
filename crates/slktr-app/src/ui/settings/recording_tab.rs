//! Recording destination and master capture details.

#![forbid(unsafe_code)]

use super::{hairline, pane, placeholder, section_title, setting_line};
use crate::audio::engine::bytes_per_second;
use crate::recording::{clock, file_size, space_left};
use crate::ui::controls::{tiny_button, tiny_button_tx};
use crate::ui::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono};
use crate::{RecordingUi, State};
use rune::{El, col, row};

fn line(p: &Palette, name: &str, value: &str, color: rune::Color) -> El {
    row()
        .w_full()
        .items_center()
        .justify_between()
        .child(label(name, TYPE_BUTTON_SMALL, 500.0, p.muted))
        .child(mono(value.to_owned(), TYPE_BUTTON_SMALL, 500.0, color))
}

fn status_card(state: &State, p: &Palette) -> El {
    let view = &state.recording_view;
    // A running take keeps its own format, even if the setting changes.
    let bytes_a_second = match (state.recording, view.progress.bytes_per_second) {
        (RecordingUi::Capturing(_), running) if running > 0 => running,
        _ => bytes_per_second(state.engine.sample_rate(), state.settings.record_multitrack),
    };
    let (status, color, bytes) = match state.recording {
        RecordingUi::Idle => ("Ready".to_owned(), p.muted, None),
        RecordingUi::Capturing(seconds) => (
            format!("Recording {}", clock(seconds)),
            p.red,
            Some(seconds as u64 * view.progress.bytes_per_second),
        ),
        RecordingUi::Finishing => ("Finishing".to_owned(), p.amber, None),
        RecordingUi::Pending(_) => (
            format!("Not saved: {}", clock(view.waiting_seconds as usize)),
            p.amber,
            Some(view.waiting_bytes),
        ),
        RecordingUi::ChoosingPath(_) => ("Choosing a file".to_owned(), p.amber, None),
        RecordingUi::Writing(_) => ("Saving".to_owned(), p.green, None),
    };
    let size = bytes.map_or_else(|| "-".to_owned(), file_size);
    let space = view.progress.free_bytes.map(|free| {
        let (text, low) = space_left(free, bytes_a_second);
        (text, if low { p.amber } else { p.green })
    });
    let (space, space_color) = space.unwrap_or_else(|| ("Not known".to_owned(), p.muted));
    col()
        .w_full()
        .shrink_by(0.0)
        .padding(10.0)
        .gap(6.0)
        .radius(HARDWARE_RADIUS)
        .border(1.0, p.line)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(label("Master recording", 12.5, 700.0, p.ink))
                .child(label(&status, TYPE_META, 700.0, color)),
        )
        .child(hairline(p))
        .child(line(p, "File size", &size, p.muted))
        .child(line(p, "Space left", &space, space_color))
        .child(line(
            p,
            "Space used per minute",
            &file_size(bytes_a_second * 60),
            p.muted,
        ))
}

fn fact(p: &Palette, name: &str, value: String) -> El {
    setting_line(p, name, mono(value, TYPE_BUTTON_SMALL, 500.0, p.muted))
}

fn folder_controls(state: &State, p: &Palette) -> El {
    let folder = state.settings.recording_folder.as_ref();
    let choose = tiny_button_tx(
        p,
        "recording-folder",
        "CHOOSE FOLDER",
        false,
        p.green,
        |state, tx| {
            tx.open_folder(
                rune::FileDialogOptions {
                    title: "Choose a recording folder".into(),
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
                        state.status = format!("Could not choose recording folder: {error}")
                    }
                },
            );
        },
    );
    let buttons = row().gap(4.0).child(choose).children(folder.map(|_| {
        tiny_button(
            p,
            "recording-folder-reset",
            "RESET",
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
        .child(setting_line(p, "Default save folder", buttons))
        .child(placeholder(
            p,
            &folder.map_or_else(
                || "Use the system default".to_owned(),
                |path| path.display().to_string(),
            ),
        ))
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let khz = f64::from(state.engine.sample_rate()) / 1_000.0;
    pane()
        .gap(8.0)
        .child(status_card(state, p))
        .child(section_title(p, "SAVE RECORDINGS"))
        .child(hairline(p))
        .child(folder_controls(state, p))
        .child(section_title(p, "CAPTURE DETAILS"))
        .child(hairline(p))
        .child(fact(p, "Format", "WAV 32-bit float".to_owned()))
        .child(hairline(p))
        .child(fact(p, "Source", "Master (stereo)".to_owned()))
        .child(hairline(p))
        .child(fact(p, "Sample rate", format!("{khz} kHz")))
        .child(hairline(p))
        .child(fact(
            p,
            "Longest take",
            "Until the drive is full".to_owned(),
        ))
        .child(hairline(p))
        .child(placeholder(
            p,
            "Use REC to start and stop. Choose SAVE to confirm the file name and location.",
        ))
}
