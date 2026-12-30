//! Recording destination and master capture details.

#![forbid(unsafe_code)]

use super::{hairline, pane, placeholder, section_title, setting_line};
use crate::audio::engine::RECORD_MAX_SECONDS;
use crate::ui::controls::{tiny_button, tiny_button_tx};
use crate::ui::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono};
use crate::{RecordingUi, State};
use rune::{El, col, el, row};

/// Takes are stereo 32-bit float WAV: eight bytes a frame.
const BYTES_PER_FRAME: f64 = 8.0;

fn clock(seconds: usize) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn status_card(state: &State, p: &Palette) -> El {
    let (status, color, captured) = match state.recording {
        RecordingUi::Idle => ("Ready".to_owned(), p.muted, 0),
        RecordingUi::Capturing(seconds) => {
            (format!("Recording {}", clock(seconds)), p.red, seconds)
        }
        RecordingUi::Pending(_) => ("Take not saved".to_owned(), p.amber, 0),
        RecordingUi::ChoosingPath(_) => ("Choosing a file".to_owned(), p.amber, 0),
        RecordingUi::Writing(_) => ("Saving".to_owned(), p.green, 0),
    };
    let fraction = (captured as f32 / RECORD_MAX_SECONDS as f32).clamp(0.0, 1.0);
    let rate = f64::from(state.engine.sample_rate());
    let megabytes_a_minute = rate * BYTES_PER_FRAME * 60.0 / 1_000_000.0;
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
        .child(
            // Time used of the longest take.
            row()
                .w_full()
                .h(5.0)
                .shrink_by(0.0)
                .fill(p.well)
                .child(el().w_frac(fraction).h_full().fill(color)),
        )
        .child(label(
            &format!("{} of {} used", clock(captured), clock(RECORD_MAX_SECONDS)),
            TYPE_META,
            500.0,
            p.muted,
        ))
        .child(hairline(p))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(label(
                    "Master → WAV 32-bit float",
                    TYPE_BUTTON_SMALL,
                    500.0,
                    p.muted,
                ))
                .child(mono(
                    format!("{megabytes_a_minute:.0} MB / min"),
                    TYPE_BUTTON_SMALL,
                    500.0,
                    p.green,
                )),
        )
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
        .child(fact(p, "Longest take", clock(RECORD_MAX_SECONDS)))
        .child(hairline(p))
        .child(placeholder(
            p,
            "Use REC to start and stop. Choose SAVE to confirm the file name and location.",
        ))
}
