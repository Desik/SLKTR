//! The export window: which files to make from a recording, how far they are, and what happens to
//! the original.

use super::smart_crate_modal::{editor_overlay, text_field};
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META, TYPE_PANEL_TITLE, label,
    mono,
};
use super::tooltip::TooltipExt;
use crate::State;
use crate::recording::export::{
    ExportPage, ExportView, ListRow, RowKind, TakeExport, report_notes, stem_name,
};
use crate::recording::{clock, file_size, local_time};
use rune::{Color, Cursor, El, ScrollSpec, TextEdit, col, el, row};
use slktr_core::recording::export::{
    ExportChoices, ExportReport, FileStage, MainFormat, Mp3Preset, Normalize, Stem,
};
use slktr_core::tooltips::TooltipId;
use slktr_ui::button::{TextButton, TextButtonColors, text_button};
use slktr_ui::scrollbar::with_scroll_bar_keyed;
use std::path::Path;

pub(super) const WIDTH: f32 = 620.0;
pub(super) const PAD: f32 = 14.0;
const LINE_H: f32 = 32.0;
pub(super) const NAME_W: f32 = 150.0;
const LIST_ROW_H: f32 = 29.0;
const LIST_H: f32 = LIST_ROW_H * 10.0;

pub(super) fn rule(p: &Palette) -> El {
    el().w_full().h(1.0).shrink_by(0.0).fill(p.line)
}

#[derive(Clone, Copy)]
pub(super) enum Tone {
    Plain,
    Primary,
    Warning,
    Danger,
}

pub(super) fn button(p: &Palette, key: &'static str, caption: &str, tone: Tone) -> El {
    let accent = match tone {
        Tone::Plain => None,
        Tone::Primary => Some(p.green),
        Tone::Warning => Some(p.amber),
        Tone::Danger => None,
    };
    text_button(
        TextButton {
            height: Some(28.0),
            min_height: Some(28.0),
            pad_x: 12.0,
            font: TYPE_BUTTON,
            weight: 750.0,
            shrink: false,
            press_on_return: true,
            ..TextButton::new(key, caption)
        },
        if matches!(tone, Tone::Danger) {
            // The same solid red as DELETE in the confirmation windows.
            TextButtonColors {
                fill: p.red,
                border: Some(p.red),
                ink: p.bg,
                hover_fill: Some(p.red.alpha(0.86)),
                hover_border: Some(p.red),
                press_fill: Some(p.red.alpha(0.82)),
            }
        } else {
            TextButtonColors {
                fill: accent.map_or(p.panel_hi, |accent| accent.alpha(0.16)),
                border: Some(accent.map_or(p.line, |accent| accent.alpha(0.6))),
                ink: accent.unwrap_or(p.ink),
                hover_fill: Some(accent.map_or(p.control_hover, |accent| accent.alpha(0.26))),
                hover_border: Some(accent.unwrap_or(p.control_hover_line)),
                press_fill: Some(p.well),
            }
        },
    )
    .focus_border(p.focus_ring)
}

/// One choice of a row. Several can be on where the row allows it.
fn choice(
    p: &Palette,
    key: String,
    caption: &'static str,
    accessible: String,
    on: bool,
    disabled: bool,
    pick: impl Fn(&mut TakeExport) + 'static,
) -> El {
    let face = text_button(
        TextButton {
            label: accessible,
            height: Some(22.0),
            min_height: Some(22.0),
            pad_x: 9.0,
            font: TYPE_META,
            weight: 750.0,
            checked: Some(on),
            shrink: false,
            press_on_return: true,
            disabled,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: if on { p.control_hover } else { p.well },
            border: Some(if on { p.muted } else { p.line }),
            ink: if on { p.ink } else { p.muted },
            hover_fill: Some(if on { p.control_hover } else { p.panel_hi }),
            hover_border: Some(p.control_hover_line),
            press_fill: None,
        },
    );
    if disabled {
        return face;
    }
    face.on_press(move |state: &mut State| {
        if let Some(take) = state.take_export_mut() {
            pick(take);
            take.touched();
        }
    })
}

pub(super) fn line(p: &Palette, name: &str, control: El, note: Option<(&str, Color)>) -> El {
    row()
        .w_full()
        .h(LINE_H)
        .min_h(LINE_H)
        .shrink_by(0.0)
        .items_center()
        .child(
            label(name, TYPE_BUTTON_SMALL, 500.0, p.muted)
                .w(NAME_W)
                .min_w(NAME_W)
                .shrink_by(0.0),
        )
        .child(control)
        .children(note.map(|(note, color)| {
            label(note, TYPE_META, 500.0, color)
                .ml(10.0)
                .min_w(0.0)
                .truncate()
        }))
}

fn section(p: &Palette, title: &str) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .pt(9.0)
        .gap(6.0)
        .child(label(title, TYPE_META, 750.0, p.muted))
        .child(rule(p))
}

/// Choices where exactly one is on.
fn one_of<T: Copy + PartialEq + 'static>(
    p: &Palette,
    key: &str,
    name: &str,
    options: &[(&'static str, T)],
    active: T,
    disabled: bool,
    set: fn(&mut ExportChoices, T),
) -> El {
    row()
        .key(format!("export-{key}"))
        .shrink_by(0.0)
        .gap(3.0)
        .children(
            options
                .iter()
                .enumerate()
                .map(|(index, &(caption, value))| {
                    choice(
                        p,
                        format!("export-{key}-{index}"),
                        caption,
                        format!("{name}: {caption}"),
                        active == value,
                        disabled,
                        move |take| set(&mut take.choices, value),
                    )
                }),
        )
}

fn files_page(p: &Palette, take: &TakeExport) -> El {
    let choices = &take.choices;
    let name = text_field(p, &take.name, "export-name", "File name", "File name")
        .autofocus()
        .grow(1.0)
        .min_w(0.0)
        .on_edit(|state: &mut State| -> &mut TextEdit {
            &mut state.take_export_mut().expect("export window open").name
        })
        .on_input_change(|state: &mut State, _| {
            if let Some(take) = state.take_export_mut() {
                take.touched();
            }
        });
    let folder = take.folder.display().to_string();
    let folder = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .items_center()
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .h(24.0)
                .px(6.0)
                .items_center()
                .radius(HARDWARE_RADIUS)
                .fill(p.well)
                .border(1.0, p.line)
                .child(
                    mono(folder.clone(), TYPE_BUTTON_SMALL, 500.0, p.muted)
                        .truncate()
                        .min_w(0.0)
                        .dynamic_tooltip(folder, None),
                ),
        )
        .child(
            button(p, "export-folder", "CHANGE...", Tone::Plain)
                .h(24.0)
                .min_h(24.0)
                .on_press(|state: &mut State, tx: &mut rune::Tx| state.choose_export_folder(tx)),
        );

    let mut page = col()
        .w_full()
        .shrink_by(0.0)
        .pt(4.0)
        .child(line(p, "Name", name, None))
        .child(line(p, "Folder", folder, None))
        .child(section(p, "AUDIO"));
    if take.multitrack() {
        let stems = [
            ("MASTER", Stem::Master),
            ("MUSIC ONLY", Stem::MusicOnly),
            ("MIC", Stem::Mic),
        ];
        let stems = row()
            .shrink_by(0.0)
            .gap(3.0)
            .children(stems.map(|(caption, stem)| {
                choice(
                    p,
                    format!("export-stem-{}", stem as usize),
                    caption,
                    format!("Export {}", stem_name(stem)),
                    choices.stems.contains(&stem),
                    false,
                    move |take| {
                        let stems = &mut take.choices.stems;
                        if stems.contains(&stem) {
                            stems.retain(|other| *other != stem);
                        } else {
                            stems.push(stem);
                            stems.sort_by_key(|stem| *stem as usize);
                        }
                    },
                )
            }));
        page = page
            .child(line(
                p,
                "Audio to export",
                stems.tooltip(TooltipId::ExportStems),
                None,
            ))
            .child(
                label(
                    "Master is your full mix in one file.",
                    TYPE_META,
                    500.0,
                    p.muted,
                )
                .wrap()
                .w_full()
                .pl(NAME_W)
                .pb(5.0)
                .shrink_by(0.0),
            );
    }
    let main = one_of(
        p,
        "main",
        "Full quality",
        &[
            ("WAV 16-BIT", MainFormat::Wav16),
            ("WAV 24-BIT", MainFormat::Wav24),
            ("WAV 32-BIT FLOAT", MainFormat::Wav32Float),
            ("FLAC", MainFormat::Flac),
            ("OFF", MainFormat::Off),
        ],
        choices.main,
        false,
        |choices, main| choices.main = main,
    );
    let problem = take.mp3_problem();
    let mp3 = one_of(
        p,
        "mp3",
        "MP3",
        &[
            ("OFF", None),
            ("320 KBPS", Some(Mp3Preset::Kbps320)),
            ("V0", Some(Mp3Preset::V0)),
        ],
        take.usable_choices().mp3,
        problem.is_some(),
        |choices, mp3| choices.mp3 = mp3,
    );
    let mp3_note = if problem.is_some() {
        let khz = f64::from(take.format().sample_rate) / 1_000.0;
        (
            format!("Not at {khz} kHz. MP3 supports 32, 44.1 and 48 kHz."),
            p.amber,
        )
    } else {
        ("V0: smaller, about the same sound".to_owned(), p.muted)
    };
    let trim = one_of(
        p,
        "trim",
        "Trim silence",
        &[("OFF", false), ("ON", true)],
        choices.trim_silence,
        false,
        |choices, on| choices.trim_silence = on,
    );
    let level = one_of(
        p,
        "level",
        "Highest level",
        &[
            ("KEEP", Normalize::Off),
            ("-0.3 dB", Normalize::Minus03),
            ("-1.0 dB", Normalize::Minus1),
        ],
        choices.normalize,
        false,
        |choices, level| choices.normalize = level,
    );
    let lists = choices.tracklist;
    let list = |index: usize, caption: &'static str, on: bool, flip: fn(&mut ExportChoices)| {
        choice(
            p,
            format!("export-list-{index}"),
            caption,
            format!("Save a {caption} tracklist"),
            on,
            false,
            move |take| flip(&mut take.choices),
        )
    };
    let lists = row()
        .shrink_by(0.0)
        .gap(3.0)
        .child(list(0, "CUE", lists.cue, |c| c.tracklist.cue ^= true))
        .child(list(1, "TXT", lists.txt, |c| c.tracklist.txt ^= true))
        .child(list(2, "JSON", lists.json, |c| c.tracklist.json ^= true));
    page.child(line(
        p,
        "Full quality",
        main.tooltip(TooltipId::ExportMain),
        None,
    ))
    .child(line(
        p,
        "Also save MP3",
        mp3.tooltip(TooltipId::ExportMp3),
        Some((&mp3_note.0, mp3_note.1)),
    ))
    .child(line(
        p,
        "Trim silence",
        trim.tooltip(TooltipId::ExportTrim),
        None,
    ))
    .child(line(
        p,
        "Highest level",
        level.tooltip(TooltipId::ExportLevel),
        Some((
            if choices.main == MainFormat::Wav32Float {
                "32-bit float can hold peaks above 0 dB"
            } else {
                "SLKTR always prevents clipping"
            },
            p.muted,
        )),
    ))
    .child(section(p, "TRACKLIST FILES"))
    .child(line(
        p,
        "Save next to audio",
        lists.tooltip(TooltipId::ExportLists),
        Some(("TXT: for Mixcloud and YouTube", p.muted)),
    ))
}

fn list_row(p: &Palette, rate: u32, index: usize, entry: &ListRow) -> El {
    let time = clock((entry.frame / u64::from(rate.max(1))) as usize);
    let (caption, color) = match (entry.kind, entry.deck) {
        (RowKind::Marker(_), _) => ("MARKER", p.amber),
        (RowKind::Track(_), 0) => ("DECK A", p.deck_a),
        (RowKind::Track(_), _) => ("DECK B", p.deck_b),
    };
    let out = entry.left_out;
    let name = if out {
        label(&entry.text.text, TYPE_BUTTON_SMALL, 500.0, p.dim)
            .truncate()
            .grow(1.0)
            .min_w(0.0)
            .px(6.0)
    } else {
        text_field(
            p,
            &entry.text,
            format!("export-track-{index}"),
            format!("Name at {time}"),
            "Unknown track",
        )
        .grow(1.0)
        .min_w(0.0)
        .fill(Color::TRANSPARENT)
        .border(1.0, Color::TRANSPARENT)
        .hover_border(p.line)
        .focus_border(p.deck_a)
        .on_edit(move |state: &mut State| -> &mut TextEdit {
            &mut state.take_export_mut().expect("export window open").rows[index].text
        })
        .tooltip(TooltipId::ExportListEdit)
    };
    let remove = el()
        .key(format!("export-track-{index}-out"))
        .role("button")
        .label(if out {
            "Put back in the tracklist"
        } else {
            "Leave out of the tracklist"
        })
        .focusable(true)
        .press_on_return()
        .size(22.0, 22.0)
        .min_w(22.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            if let Some(row) = state
                .take_export_mut()
                .and_then(|take| take.rows.get_mut(index))
            {
                row.left_out ^= true;
            }
        })
        .child(label(if out { "+" } else { "×" }, 14.0, 700.0, p.muted))
        .tooltip(TooltipId::ExportListRemove);
    row()
        .key(format!("export-row-{index}"))
        .w_full()
        .h(LIST_ROW_H)
        .min_h(LIST_ROW_H)
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(
            mono(format!("{:02}", index + 1), TYPE_META, 500.0, p.muted)
                .w(24.0)
                .shrink_by(0.0),
        )
        .child(
            mono(
                time,
                TYPE_BUTTON_SMALL,
                500.0,
                if out { p.dim } else { p.muted },
            )
            .w(56.0)
            .shrink_by(0.0),
        )
        .child(name)
        .child(
            el().w(56.0)
                .h(16.0)
                .shrink_by(0.0)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(color.alpha(if out { 0.06 } else { 0.18 }))
                .child(label(caption, 9.5, 750.0, if out { p.dim } else { color })),
        )
        .child(remove)
}

fn list_page(p: &Palette, take: &TakeExport) -> El {
    let page = col().w_full().shrink_by(0.0).pt(9.0).gap(6.0);
    if take.rows.is_empty() {
        return page.child(
            label(
                "The tracklist is empty. SLKTR adds a track when the audience has heard it long \
                 enough. Press MARK while you record to add vinyl and live inputs.",
                TYPE_BUTTON_SMALL,
                500.0,
                p.muted,
            )
            .wrap()
            .w_full()
            .py(20.0),
        );
    }
    let rate = take.format().sample_rate;
    let rows = col()
        .key("export-list")
        .w_full()
        .h(LIST_H.min(take.rows.len() as f32 * LIST_ROW_H))
        .min_h(0.0)
        .pr(12.0)
        .scroll(ScrollSpec::default())
        .children(
            take.rows
                .iter()
                .enumerate()
                .map(|(index, entry)| list_row(p, rate, index, entry)),
        );
    page.child(
        label(
            "Click a name to change it. The audio stays the same.",
            TYPE_META,
            500.0,
            p.muted,
        )
        .shrink_by(0.0),
    )
    .child(rule(p))
    .child(with_scroll_bar_keyed::<State>(
        "export-list-bar",
        p,
        &take.scroll,
        "export-list",
        "Tracklist scroll bar",
        rows,
    ))
}

fn tab(p: &Palette, key: &'static str, caption: String, on: bool, page: ExportPage) -> El {
    el().key(key)
        .role("tab")
        .label(caption.clone())
        .checked(on)
        .focusable(true)
        .press_on_return()
        .h(24.0)
        .px(12.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if on { p.deck_a.alpha(0.14) } else { p.bg })
        .border(1.0, if on { p.deck_a.alpha(0.5) } else { p.line })
        .hover_fill(if on {
            p.deck_a.alpha(0.18)
        } else {
            p.control_hover
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            if let Some(take) = state.take_export_mut() {
                take.page = page;
            }
        })
        .child(label(
            &caption,
            TYPE_BUTTON_SMALL,
            750.0,
            if on { p.deck_a } else { p.muted },
        ))
}

pub(super) fn file_row(
    p: &Palette,
    name: &str,
    mark: &str,
    color: Color,
    strong: bool,
    note: &str,
) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .child(
            row()
                .w_full()
                .h(26.0)
                .min_h(26.0)
                .items_center()
                .gap(8.0)
                .child(
                    label(mark, TYPE_BUTTON, 800.0, color)
                        .w(14.0)
                        .shrink_by(0.0),
                )
                .child(
                    label(
                        name,
                        TYPE_BUTTON_SMALL,
                        500.0,
                        if strong { p.ink } else { p.muted },
                    )
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(label(note, TYPE_META, 500.0, p.muted).shrink_by(0.0)),
        )
        .child(rule(p))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn running_body(p: &Palette, take: &TakeExport) -> El {
    let stage = |index| {
        take.control
            .as_ref()
            .map_or(FileStage::Waiting, |control| control.file_stage(index))
    };
    let percent = take.percent();
    col()
        .w_full()
        .shrink_by(0.0)
        .children(take.running.iter().enumerate().map(|(index, path)| {
            let (mark, color, note) = match stage(index) {
                FileStage::Waiting => ("", p.muted, "Waiting"),
                FileStage::Writing => ("•", p.amber, "Writing"),
                FileStage::Checking => ("•", p.amber, "Checking"),
                FileStage::Checked => ("✓", p.green, "Checked"),
            };
            file_row(p, &file_name(path), mark, color, !mark.is_empty(), note)
        }))
        .child(
            row()
                .w_full()
                .pt(14.0)
                .pb(7.0)
                .justify_between()
                .child(label("Exporting", TYPE_BUTTON, 750.0, p.ink))
                .child(mono(format!("{percent}%"), TYPE_BUTTON, 750.0, p.green)),
        )
        .child(
            el().key("export-progress")
                .role("progressbar")
                .label(format!("Export {percent}%"))
                .w_full()
                .h(8.0)
                .shrink_by(0.0)
                .fill(p.well)
                .border(1.0, p.line)
                .child(el().h_full().w_frac(percent as f32 / 100.0).fill(p.green)),
        )
        .child(
            label(
                "Your original recording stays until every file is checked and you delete it.",
                TYPE_BUTTON_SMALL,
                500.0,
                p.muted,
            )
            .pt(11.0),
        )
}

fn failed_body(p: &Palette, take: &TakeExport, error: &str) -> El {
    let text = |text: &str, color| label(text, TYPE_BUTTON_SMALL, 500.0, color).wrap().w_full();
    col()
        .w_full()
        .shrink_by(0.0)
        .pt(6.0)
        .gap(7.0)
        .child(
            label(
                &format!("The export stopped. {error}"),
                TYPE_BUTTON,
                750.0,
                p.red,
            )
            .wrap()
            .w_full(),
        )
        .child(text(
            &format!(
                "Your original recording is safe: {}, {}.",
                clock(take.seconds() as usize),
                file_size(take.bytes())
            ),
            p.ink,
        ))
        .child(text("SLKTR removed the unfinished files.", p.muted))
}

fn done_body(p: &Palette, take: &TakeExport, report: &ExportReport) -> El {
    let small = |bytes: u64| {
        if bytes < 1_000_000 {
            format!("{} KB", bytes.div_ceil(1_000))
        } else {
            file_size(bytes)
        }
    };
    let text = |text: &str, color| {
        label(text, TYPE_BUTTON_SMALL, 500.0, color)
            .wrap()
            .w_full()
            .shrink_by(0.0)
    };
    let notes = report_notes(report, take.format().sample_rate);
    let mut body = col()
        .w_full()
        .shrink_by(0.0)
        .children(report.files.iter().enumerate().map(|(index, path)| {
            let size = take.sizes.get(index).copied().unwrap_or(0);
            file_row(p, &file_name(path), "✓", p.green, true, &small(size))
        }))
        .child(
            col()
                .w_full()
                .pt(10.0)
                .gap(5.0)
                .children(notes.iter().map(|note| text(note, p.muted)))
                .child(text(
                    &format!("Original recording: {}", file_size(take.bytes())),
                    p.muted,
                )),
        );
    // Amber text in a box, right above the buttons.
    for (key, warning) in [
        ("export-loss-warning", take.warning()),
        ("export-notice", take.notice.clone()),
    ] {
        if let Some(warning) = warning.filter(|_| key == "export-notice" || !take.saved.is_empty())
        {
            body = body.child(
                row()
                    .key(key)
                    .role("alert")
                    .w_full()
                    .mt(9.0)
                    .px(9.0)
                    .py(7.0)
                    .shrink_by(0.0)
                    .radius(HARDWARE_RADIUS)
                    .fill(p.amber.alpha(0.12))
                    .border(1.0, p.amber.alpha(0.55))
                    .child(
                        label(&warning, TYPE_BUTTON_SMALL, 700.0, p.amber)
                            .wrap()
                            .w_full(),
                    ),
            );
        }
    }
    body
}

pub(super) fn spacer() -> El {
    el().grow(1.0).min_w(0.0)
}

pub(super) fn footer_note(text: &str, color: Color) -> El {
    label(text, TYPE_META, 500.0, color)
        .key("export-footer-note")
        .wrap()
        .grow(1.0)
        .min_w(0.0)
}

fn plural(count: usize, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

fn setup_footer(state: &State, p: &Palette, take: &TakeExport) -> El {
    let (files, audio) = take.planned();
    let (space, tight) = state.export_space(take);
    let (note, color) = if let Some(notice) = &take.notice {
        (notice.clone(), p.amber)
    } else if !take.replace.is_empty() {
        let one = take.replace.len() == 1;
        let text = format!(
            "{} with {} already.",
            plural(take.replace.len(), "file"),
            if one {
                "this name exists"
            } else {
                "these names exist"
            }
        );
        (text, p.amber)
    } else if files.is_empty() {
        let text = if take.multitrack() && take.choices.stems.is_empty() {
            "Choose Master, Music Only or Mic."
        } else {
            "Choose a full-quality format or MP3."
        };
        (text.to_owned(), p.amber)
    } else if take.page == ExportPage::Tracklist {
        let (tracks, markers) = take.counts();
        let text = format!(
            "{}, {} · times shift with trimmed silence",
            plural(tracks, "track"),
            plural(markers, "marker")
        );
        (text, p.muted)
    } else {
        let lists = files.len() - audio;
        let lists = if lists == 0 {
            String::new()
        } else {
            format!(", {}", plural(lists, "tracklist"))
        };
        let text = format!("{}{lists} · {space}", plural(audio, "audio file"));
        (text, if tight { p.amber } else { p.muted })
    };
    let go = if take.replace.is_empty() {
        button(p, "export-start", "EXPORT", Tone::Primary)
    } else {
        let caption = format!(
            "REPLACE {}",
            plural(take.replace.len(), "FILE").to_uppercase()
        );
        button(p, "export-start", &caption, Tone::Warning)
    };
    let go = if files.is_empty() {
        go.disabled(true).opacity(0.4)
    } else {
        go.on_press(State::start_export)
    };
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(footer_note(&note, color))
        .child(
            button(p, "export-cancel", "CANCEL", Tone::Plain)
                .tooltip(TooltipId::ExportClose)
                .on_press(State::close_editor),
        )
        .child(go.tooltip(TooltipId::ExportStart))
}

fn footer(state: &State, p: &Palette, take: &TakeExport) -> El {
    let bar = row().w_full().items_center().gap(8.0);
    match &take.view {
        ExportView::Setup => setup_footer(state, p, take),
        ExportView::Running => bar
            .child(footer_note("You can keep mixing.", p.muted))
            .child(
                button(p, "export-stop", "CANCEL EXPORT", Tone::Plain)
                    .tooltip(TooltipId::ExportCancel)
                    .on_press(State::cancel_export),
            )
            .child(
                button(p, "export-hide", "HIDE", Tone::Primary)
                    .autofocus()
                    .tooltip(TooltipId::ExportHide)
                    .on_press(State::close_editor),
            ),
        ExportView::Failed(_) => bar
            .child(spacer())
            .child(
                button(p, "export-close-failed", "CLOSE", Tone::Plain)
                    .tooltip(TooltipId::ExportKeep)
                    .on_press(State::close_editor),
            )
            .child(
                button(p, "export-back", "BACK TO EXPORT", Tone::Primary)
                    .autofocus()
                    .tooltip(TooltipId::ExportMore)
                    .on_press(State::export_more),
            ),
        ExportView::Done(_) => {
            let mut bar = bar
                .child(
                    button(p, "export-open-folder", "OPEN FOLDER", Tone::Plain)
                        .on_press(State::open_export_folder),
                )
                .child(spacer())
                .child(
                    button(p, "export-more", "EXPORT MORE", Tone::Plain)
                        .tooltip(TooltipId::ExportMore)
                        .on_press(State::export_more),
                )
                .child(
                    button(p, "export-keep", "KEEP", Tone::Plain)
                        .autofocus()
                        .tooltip(TooltipId::ExportKeep)
                        .on_press(State::close_editor),
                );
            if !take.saved.is_empty() {
                bar = bar.child(
                    button(p, "export-delete-original", "DELETE ORIGINAL", Tone::Danger)
                        .tooltip(TooltipId::ExportDeleteOriginal)
                        .on_press(State::delete_original),
                );
            }
            bar
        }
    }
}

pub(crate) fn export_modal(state: &State, window_controls: El) -> Option<El> {
    if !state.export_window_open() {
        return None;
    }
    let take = state.take_export.as_deref()?;
    let p = &state.active_palette;
    let title = if matches!(take.view, ExportView::Done(_)) {
        "EXPORT COMPLETE"
    } else {
        "EXPORT RECORDING"
    };
    let close = el()
        .key("export-close")
        .role("button")
        .label("Close the export window")
        .focusable(true)
        .press_on_return()
        .size(24.0, 24.0)
        .min_w(24.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(State::close_editor)
        .child(label("×", 15.0, 800.0, p.ink))
        .tooltip(TooltipId::ExportClose);
    let format = take.format();
    let mut facts = format!(
        "{} · {} · {} kHz",
        clock(take.seconds() as usize),
        if take.multitrack() {
            "Multitrack"
        } else {
            "Full mix"
        },
        f64::from(format.sample_rate) / 1_000.0
    );
    if let Some(when) = local_time::spoken(take.started_unix) {
        facts.push_str(&format!(" · recorded {when}"));
    }
    let mut card = col()
        .key("export-card")
        .w(WIDTH)
        .min_w(WIDTH)
        .px(PAD)
        .py(12.0)
        .items_start()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel)
        .border(1.0, p.control_hover_line)
        .shadow(6.0, 24.0, Color::BLACK.alpha(0.55))
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(label(title, TYPE_PANEL_TITLE, 800.0, p.ink))
                .child(close),
        )
        .child(label(&facts, TYPE_BUTTON_SMALL, 500.0, p.muted).pb(9.0));
    if matches!(take.view, ExportView::Setup) {
        let (tracks, markers) = take.counts();
        card = card.child(
            row()
                .w_full()
                .gap(4.0)
                .child(tab(
                    p,
                    "export-tab-files",
                    "FILES".into(),
                    take.page == ExportPage::Files,
                    ExportPage::Files,
                ))
                .child(tab(
                    p,
                    "export-tab-tracklist",
                    format!("TRACKLIST {}", tracks + markers),
                    take.page == ExportPage::Tracklist,
                    ExportPage::Tracklist,
                )),
        );
    }
    let body = match &take.view {
        ExportView::Setup if take.page == ExportPage::Files => files_page(p, take),
        ExportView::Setup => list_page(p, take),
        ExportView::Running => running_body(p, take),
        ExportView::Failed(error) => failed_body(p, take, error),
        ExportView::Done(report) => done_body(p, take, report),
    };
    let card = card
        .child(rule(p))
        .child(body)
        .child(rule(p).mt(10.0).mb(10.0))
        .child(footer(state, p, take));
    Some(editor_overlay(
        "export-overlay",
        title,
        card,
        window_controls,
    ))
}
