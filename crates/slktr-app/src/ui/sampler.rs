//! Sample pad banks, the centered Pad Inspector (with DJ headphone CUE audition and
//! EDIT PAD mode), and the droppable waveform start scrubber.

use super::actions::choose_sample;
use super::controls::{KnobLayout, dropdown_trigger, knob_with_format, module_header_label};
use super::learn::{KeyModeControl, LearnControl};
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_META, TYPE_PANEL_TITLE, TYPE_VALUE, label, mono, panel_col,
};
use super::tooltip::TooltipExt;
use crate::audio::sampler::{PAD_COUNT, PadPlayMode};
use crate::drop_files::{DropTarget, accepts_audio_file};
use crate::midi::mapping::MidiAction;
use crate::params::{ParamId, format_gain_db};
use crate::{DropdownId, State};
use rune::{Color, Cursor, Drag, El, Live, col, el, row};
use slktr_core::actions::ActionId;
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::TooltipId;
use slktr_ui::button::{TextButton, TextButtonColors, text_button};
use std::path::PathBuf;

/// One panel height with no extra window height: a 24 pt header and a 116 pt body row.
pub(crate) const FIXED_HEIGHT: f32 = 200.;
pub(crate) const SAMPLER_HEIGHT: f32 = 156.0;
const HEADER_H: f32 = 24.0;
const BODY_GAP: f32 = 8.0;
const BANK_GAP: f32 = 4.0;
const BAY_PAD: f32 = 8.0;
const KNOB_SIZE: f32 = 26.0;
const ACTION_H: f32 = 22.0;
/// Empty-pad edit controls dim to the same contrast as bypassed FX modules.
const EMPTY_EDIT_OPACITY: f32 = 0.50;
const WAVE_BARS: usize = 64;
const PAD_COLUMNS: usize = 4;
const PAD_ROWS: usize = 2;
const PAD_BANK: usize = PAD_ROWS * PAD_COLUMNS;

const PAD_KEYCAPS: [&str; PAD_COUNT] = [
    "Q", "W", "E", "R", "T", "Y", "U", "I", "⇧Q", "⇧W", "⇧E", "⇧R", "⇧T", "⇧Y", "⇧U", "⇧I",
];

/// Four pads per category share one band colour, exactly like the sample kits.
fn sample_accent(p: &Palette, index: usize) -> Color {
    p.band_colors[(index / 4) % p.band_colors.len()]
}

/// `0:01.42 s` style start time, and a bare `0:00` at the very beginning of a sample.
fn start_readout(duration: f32, ratio: f32) -> String {
    let seconds = (duration * ratio).max(0.0);
    if seconds < 0.005 {
        return "0:00".to_owned();
    }
    let minutes = (seconds / 60.0) as u32;
    let rest = seconds - minutes as f32 * 60.0;
    format!("{minutes}:{rest:05.2} s")
}

fn bay_button_face(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    tinted: bool,
) -> El {
    let colors = if active {
        TextButtonColors {
            fill: accent,
            border: Some(accent),
            ink: p.bg,
            hover_fill: Some(accent),
            hover_border: Some(accent),
            press_fill: None,
        }
    } else if tinted {
        TextButtonColors {
            fill: accent.alpha(0.12),
            border: Some(accent.alpha(0.48)),
            ink: accent,
            hover_fill: Some(p.control_hover),
            hover_border: Some(accent),
            press_fill: None,
        }
    } else {
        TextButtonColors::solid(p, false, accent)
    };
    text_button(
        TextButton {
            height: Some(ACTION_H),
            min_height: Some(ACTION_H),
            pad_x: 6.0,
            font: 9.5,
            weight: 750.0,
            ..TextButton::new(key, caption)
        },
        colors,
    )
}

fn bay_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    tinted: bool,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    bay_button_face(p, key, caption, active, accent, tinted)
        .on_press(move |state: &mut State| on_press(state))
}

fn bay_button_tx<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    tinted: bool,
    on_press: F,
) -> El
where
    F: Fn(&mut State, &mut rune::Tx) + 'static,
{
    bay_button_face(p, key, caption, active, accent, tinted)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| on_press(state, tx))
}

fn seg_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    text_button(
        TextButton {
            height: Some(20.0),
            min_height: Some(20.0),
            pad_x: 6.0,
            font: 9.5,
            weight: 750.0,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: if active { accent } else { Color::TRANSPARENT },
            border: None,
            ink: if active { p.bg } else { p.muted },
            hover_fill: Some(if active { accent } else { p.control_hover }),
            hover_border: None,
            press_fill: None,
        },
    )
    .on_press(move |state: &mut State| on_press(state))
}

fn sample_pad(state: &State, index: usize) -> El {
    let p = &state.active_palette;
    let name = state.sample_names[index].as_str();
    let loaded = !name.is_empty();
    let loading = state.sample_loads.pad_is_loading(index);
    let selected = state.selected_pad == index;
    let editing = state.pad_edit_mode;
    let highlighted = if editing {
        selected
    } else {
        state.last_hit_pad.unwrap_or(state.selected_pad) == index
    };
    let looping_mode = state.pad_play_mode(index) == PadPlayMode::Loop;
    let loop_running = state.pad_loop_active(index);
    let accent = sample_accent(p, index);
    let meter: Live<f32> = state.live_pad_meters[index].clone();
    let drop_hover = state.drag_hover_target(DropTarget::SamplePad(index));
    let highlight_color = if editing && selected { p.amber } else { accent };

    let top = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(3.0)
        .child(
            row()
                .items_center()
                .gap(4.0)
                .child(mono(format!("{:02}", index + 1), TYPE_VALUE, 750.0, accent))
                .children(looping_mode.then(|| {
                    let fg = if loop_running { p.bg } else { accent };
                    el().px(4.0)
                        .py(1.0)
                        .radius(HARDWARE_RADIUS)
                        .fill(if loop_running {
                            accent
                        } else {
                            accent.alpha(0.12)
                        })
                        .border(1.0, accent.alpha(if loop_running { 1.0 } else { 0.40 }))
                        .child(
                            row()
                                .items_center()
                                .gap(3.0)
                                .child(label("LOOP", 8.5, 800.0, fg))
                                .children(loop_running.then(|| {
                                    rune::icon(&super::icons::LOOP, super::theme::ICON_XS)
                                        .color(fg)
                                        .shrink_by(0.0)
                                })),
                        )
                })),
        )
        .child(
            el().px(3.0)
                .py(0.5)
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.line)
                .child(label(PAD_KEYCAPS[index], 8.5, 700.0, p.muted)),
        );

    el().key(format!("sample-{index}"))
        .tooltip_with_note(
            TooltipId::SamplerPad,
            if loaded {
                format!("Pad {:02}: {name}", index + 1)
            } else {
                say::SamplerPadEmpty {
                    number: format!("{:02}", index + 1),
                }
                .with(state.settings.locale)
            },
        )
        .role("button")
        .label(if loaded {
            format!("Pad {:02}: {name}", index + 1)
        } else {
            say::SamplerPadEmpty {
                number: format!("{:02}", index + 1),
            }
            .with(state.settings.locale)
        })
        .focusable(true)
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .radius(HARDWARE_RADIUS)
        .padding(5.0)
        .fill(if drop_hover {
            accent.alpha(0.22)
        } else if highlighted {
            highlight_color.alpha(0.13)
        } else if !loaded {
            p.well.mix(p.panel_hi, 0.65)
        } else {
            p.well
        })
        .border(
            if drop_hover {
                2.0
            } else if highlighted {
                1.5
            } else {
                1.0
            },
            if drop_hover {
                accent
            } else if highlighted {
                highlight_color
            } else {
                p.line
            },
        )
        .hover_border(if drop_hover {
            accent
        } else if highlighted {
            highlight_color
        } else {
            p.control_hover_line
        })
        .learn_area(super::learn::selection(
            state,
            MidiAction::TriggerPad(index),
        ))
        .accepts_drag(|_: &State, paths: &[PathBuf]| {
            paths.iter().any(|path| accepts_audio_file(path))
        })
        .on_drop_files(
            move |state: &mut State, paths: &[PathBuf], _: &mut rune::Tx| {
                state.handle_file_drop(DropTarget::SamplePad(index), paths);
            },
        )
        .on_drop_rejected(
            move |state: &mut State, paths: &[PathBuf], _: &mut rune::Tx| {
                state.handle_rejected_drop(DropTarget::SamplePad(index), paths);
            },
        )
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut rune::Tx| {
            state.set_drag_hover(DropTarget::SamplePad(index), over);
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| state.pad_pressed(index, tx))
        .on_secondary_press(
            move |state: &mut State, _: rune::PointerPress, _: &mut rune::Tx| {
                state.select_pad(index);
                state.status = say::StatusEditingPad {
                    slot: format!("{:02}", index + 1),
                }
                .say();
            },
        )
        .learn_arm(state, MidiAction::TriggerPad(index))
        .child(
            col()
                .w_full()
                .h_full()
                .min_h(0.0)
                .gap(2.0)
                .child(top)
                .child(
                    label(
                        if loading {
                            TextKey::CommonLoadingCaps.text(state.settings.locale)
                        } else if loaded {
                            name
                        } else {
                            TextKey::SamplerLoadCaps.text(state.settings.locale)
                        },
                        TYPE_META,
                        550.0,
                        if loading {
                            p.amber
                        } else if loaded {
                            p.ink
                        } else {
                            p.muted
                        },
                    )
                    .truncate()
                    .w_full(),
                )
                .child(el().grow(1.0).min_h(0.0))
                .child(if loaded && !loading {
                    el().w_full()
                        .h(4.0)
                        .clip_x()
                        .fill(p.panel_hi)
                        .child(el().h(4.0).w_full().fill(accent).live_w_frac(&meter))
                } else {
                    el().h(4.0)
                }),
        )
        .key_mode_press(state, ActionId::SamplerPad(index as u8))
}

/// One bank of eight pads: two rows of four, growing evenly into the body row.
fn pad_bank(state: &State, first: usize) -> El {
    col()
        .h_full()
        .min_h(0.0)
        .gap(BANK_GAP)
        .children((0..PAD_ROWS).map(|line| {
            row()
                .w_full()
                .h(0.0)
                .grow(1.0)
                .min_h(50.0)
                .gap(BANK_GAP)
                .children(
                    (0..PAD_COLUMNS)
                        .map(move |column| sample_pad(state, first + line * PAD_COLUMNS + column)),
                )
        }))
}

fn inspector_header(state: &State, p: &Palette, selected: usize) -> El {
    let accent = sample_accent(p, selected);
    let name = state.sample_names[selected].as_str();
    let loading = state.sample_loads.pad_is_loading(selected);
    let cueing = state.pad_cue_active == Some(selected);
    let (caption, color) = if loading {
        (
            TextKey::CommonLoadingCaps.text(state.settings.locale),
            p.amber,
        )
    } else if name.is_empty() {
        ("empty", p.dim)
    } else {
        (name, p.ink)
    };
    row()
        .w_full()
        .h(ACTION_H)
        .min_h(ACTION_H)
        .items_center()
        .justify_between()
        .gap(6.0)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .gap(6.0)
                .child(
                    el().px(5.0)
                        .py(1.5)
                        .shrink_by(0.0)
                        .radius(HARDWARE_RADIUS)
                        .fill(accent)
                        .child(mono(format!("PAD {:02}", selected + 1), 9.5, 800.0, p.bg)),
                )
                .child(
                    label(caption, 10.5, 650.0, color)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(4.0)
                .shrink_by(0.0)
                .child(
                    bay_button(p, "pad-cue", "CUE", cueing, p.blue, true, move |state| {
                        state.toggle_pad_cue(selected)
                    })
                    .dynamic_tooltip(
                        TextKey::SamplerCuePad.text(state.settings.locale),
                        Some(
                            TextKey::SamplerHearThisPadInYourHeadphones
                                .text(state.settings.locale)
                                .to_owned(),
                        ),
                    ),
                )
                .child(
                    bay_button_tx(
                        p,
                        "load-pad",
                        TextKey::LibraryColumnLoad.text(state.settings.locale),
                        false,
                        p.green,
                        false,
                        move |state, tx| choose_sample(tx, state.selected_pad),
                    )
                    .dynamic_tooltip(
                        TextKey::SamplerLoadSample.text(state.settings.locale),
                        Some(
                            TextKey::SamplerChooseASoundFileForThis
                                .text(state.settings.locale)
                                .to_owned(),
                        ),
                    ),
                )
                .child(
                    bay_button(p, "clear-pad", "CLR", false, p.red, true, |state| {
                        state.clear_sample(state.selected_pad)
                    })
                    .tooltip(TooltipId::SamplerPadClear),
                ),
        )
}

fn waveform_bars(overview: &[f32], color: Color) -> El {
    let count = overview.len();
    let mut bars = row()
        .key("pad-wave-bars")
        .pin(Some(2.0), Some(3.0), Some(2.0), Some(3.0))
        .items_center()
        .gap(1.0);
    for column in 0..WAVE_BARS {
        let value = if count == 0 {
            0.0
        } else {
            let start = column * count / WAVE_BARS;
            let end = ((column + 1) * count / WAVE_BARS).max(start + 1);
            overview[start.min(count - 1)..end.min(count)]
                .iter()
                .copied()
                .fold(0.0f32, f32::max)
        };
        bars = bars.child(
            col()
                .key(format!("pad-wave-col-{column}"))
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .justify_center()
                .child(
                    el().w_full()
                        .h_frac((value * 0.88).clamp(0.02, 1.0))
                        .min_h(1.0)
                        .fill(color),
                ),
        );
    }
    bars
}

/// The selected pad's peaks in a recessed droppable scrub well: drag sets START, double-click
/// resets to 0:00, and live playhead tracks headphone CUE or active pad playback.
fn waveform(state: &State, p: &Palette) -> El {
    let selected = state.selected_pad;
    let ratio = state.pad_start_ratio(selected);
    let duration = state.sample_duration(selected);
    let overview = state.sample_overview(selected);
    let loaded = !state.sample_names[selected].is_empty();
    let cueing = state.pad_cue_active == Some(selected);
    let drop_hover = state.drag_hover_target(DropTarget::SamplePad(selected));
    let accent = sample_accent(p, selected);

    let mut well = el()
        .key("pad-waveform")
        .role("slider")
        .label(
            say::SamplerPadStart {
                number: format!("{:02}", selected + 1),
            }
            .with(state.settings.locale),
        )
        .focusable(true)
        .w_full()
        .min_w(0.0)
        .grow(1.0)
        .min_h(32.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.bg)
        .border(1.0, p.line)
        .clip_x()
        .cursor(Cursor::Pointer)
        .accepts_drag(|_: &State, paths: &[PathBuf]| {
            paths.iter().any(|path| accepts_audio_file(path))
        })
        .on_drop_files(
            move |state: &mut State, paths: &[PathBuf], _: &mut rune::Tx| {
                state.handle_file_drop(DropTarget::SamplePad(selected), paths);
            },
        )
        .on_drop_rejected(
            move |state: &mut State, paths: &[PathBuf], _: &mut rune::Tx| {
                state.handle_rejected_drop(DropTarget::SamplePad(selected), paths);
            },
        )
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut rune::Tx| {
            if over {
                state.set_drag_hover(DropTarget::SamplePad(selected), true);
            } else {
                // The selected pad can change during the drag (a MIDI hit), so the pad lit on
                // entry may not be this one. Only one target is hovered at a time.
                for pad in 0..PAD_COUNT {
                    state.set_drag_hover(DropTarget::SamplePad(pad), false);
                }
            }
        });

    if loaded && let Some(buckets) = overview {
        let playhead: Live<f32> = state.live_pad_playhead.clone();
        well = well
            .on_drag(move |state: &mut State, drag: &mut Drag, _| {
                if drag.w > 0.0 {
                    state.set_pad_start_ratio(selected, (drag.x / drag.w).clamp(0.0, 1.0));
                }
            })
            .on_double_press(move |state: &mut State| state.set_pad_start_ratio(selected, 0.0))
            .child(waveform_bars(&buckets, p.ink.alpha(0.45)))
            // Everything the trigger skips is dimmed behind the START marker.
            .child(
                row()
                    .key("pad-wave-dim")
                    .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                    .inert()
                    .child(el().grow(ratio).h_full().fill(p.bg.alpha(0.55)))
                    .child(el().grow((1.0 - ratio).max(0.0)).h_full()),
            )
            .child(
                row()
                    .key("pad-wave-start")
                    .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                    .inert()
                    .child(el().grow(ratio))
                    .child(el().w(2.0).h_full().fill(p.amber))
                    .child(el().grow((1.0 - ratio).max(0.0))),
            );
        if state.pad_playhead_visible {
            let head_color = if cueing { p.blue } else { p.green };
            well = well.child(
                el().key("pad-wave-playhead")
                    .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                    .inert()
                    .child(
                        el().w_full()
                            .h_full()
                            .border_sides([0.0, 2.0, 0.0, 0.0], head_color)
                            .live_w_frac(&playhead),
                    ),
            );
        }
        if cueing {
            well = well.child(
                el().key("pad-wave-cue-badge")
                    .pin(Some(4.0), Some(3.0), None, None)
                    .px(4.0)
                    .py(1.0)
                    .radius(HARDWARE_RADIUS)
                    .fill(p.bg.alpha(0.85))
                    .inert()
                    .child(label("PHONES CUE", 8.5, 800.0, p.blue)),
            );
        }
        if ratio > 0.001 {
            well = well.child(
                el().key("pad-wave-start-badge")
                    .pin(None, Some(3.0), Some(4.0), None)
                    .px(4.0)
                    .py(1.0)
                    .radius(HARDWARE_RADIUS)
                    .fill(p.bg.alpha(0.85))
                    .inert()
                    .child(mono(
                        say::SamplerStartCaps {
                            ratio: (start_readout(duration, ratio)).to_string(),
                        }
                        .with(state.settings.locale),
                        8.5,
                        750.0,
                        p.amber,
                    )),
            );
        }
        well = well.learn_area(super::learn::selection(
            state,
            ParamId::SAMPLE_START[selected],
        ));
    } else {
        well = well
            .on_press(move |state: &mut State, tx: &mut rune::Tx| {
                choose_sample(tx, state.selected_pad);
            })
            .child(
                col()
                    .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                    .justify_center()
                    .inert()
                    .child(el().w_full().h(1.0).fill(p.line)),
            )
            .child(
                el().pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                    .center()
                    .inert()
                    .child(el().px(6.0).py(1.0).fill(p.bg).child(label(
                        TextKey::SamplerDropOrClickToLoadSample.text(state.settings.locale),
                        9.0,
                        650.0,
                        p.muted,
                    ))),
            );
    }
    // Drawn last, so the waveform and START dimming cannot cover the border.
    well.children(drop_hover.then(|| {
        super::library_table::drop_highlight(p, "pad-waveform-drop-highlight", accent, None)
    }))
}

fn inspector_knob<F>(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
    format: F,
) -> El
where
    F: Fn(f32) -> String + 'static,
{
    knob_with_format(
        state,
        key,
        caption,
        id,
        accent,
        size,
        KnobLayout::SideLabel {
            dial_slot: size,
            dial_on_right: false,
        },
        format,
    )
}

fn edit_bay(state: &State, p: &Palette, width: f32, extra_height: f32) -> El {
    let selected = state.selected_pad;
    let loaded = !state.sample_names[selected].is_empty();
    let duration = state.sample_duration(selected);
    let looping = state.pad_play_mode(selected) == PadPlayMode::Loop;
    let play_mode = ParamId::SAMPLE_PLAY_MODE[selected];
    let green_accent = p.green;
    let amber_accent = p.amber;
    let violet_accent = p.violet;
    let knob_growth = (extra_height * 0.10)
        .min((width - 420.0).max(0.0) * 0.08)
        .min(12.0);
    let knob_size = KNOB_SIZE + knob_growth;

    let mode_switch = row()
        .shrink_by(0.0)
        .items_center()
        .gap(2.0)
        .padding(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.bg)
        .border(1.0, p.line)
        .child(
            seg_button(
                p,
                "pad-play-one-shot",
                "1-SHOT",
                !looping,
                p.green,
                move |state| state.set_pad_play_mode(selected, PadPlayMode::OneShot),
            )
            .learn_arm(state, play_mode)
            .dynamic_tooltip(
                TextKey::SamplerOneShot.text(state.settings.locale),
                Some(
                    TextKey::SamplerPlayTheSoundOncePerPress
                        .text(state.settings.locale)
                        .to_owned(),
                ),
            ),
        )
        .child(
            seg_button(p, "pad-play-loop", "LOOP", looping, p.green, move |state| {
                state.set_pad_play_mode(selected, PadPlayMode::Loop)
            })
            .learn_arm(state, play_mode)
            .dynamic_tooltip(
                TextKey::SamplerLoop.text(state.settings.locale),
                Some(
                    TextKey::SamplerRepeatTheSoundUntilYouStop
                        .text(state.settings.locale)
                        .to_owned(),
                ),
            ),
        )
        .learn_face(super::learn::selection(state, play_mode));

    let gain = inspector_knob(
        state,
        "pad-gain",
        "GAIN",
        ParamId::SAMPLE_GAIN[selected],
        green_accent,
        knob_size,
        |value| format_gain_db(20.0 * value.max(1.0e-6).log10()),
    );
    let start = inspector_knob(
        state,
        "pad-start",
        TextKey::SamplerStartCaps2.text(state.settings.locale),
        ParamId::SAMPLE_START[selected],
        amber_accent,
        knob_size,
        move |value| start_readout(duration, value),
    );
    let echo = inspector_knob(
        state,
        "pad-echo",
        "ECHO",
        ParamId::SAMPLE_ECHO_SEND[selected],
        green_accent,
        knob_size,
        move |value| ParamId::SAMPLE_ECHO_SEND[selected].spec().format(value),
    );
    let verb = inspector_knob(
        state,
        "pad-verb",
        "VERB",
        ParamId::SAMPLE_REVERB_SEND[selected],
        violet_accent,
        knob_size,
        move |value| ParamId::SAMPLE_REVERB_SEND[selected].spec().format(value),
    );

    let controls_row = row()
        .w_full()
        .h(knob_size + 2.0)
        .min_h(knob_size + 2.0)
        .items_center()
        .justify_between()
        .opacity(if loaded { 1.0 } else { EMPTY_EDIT_OPACITY })
        .child(mode_switch)
        .child(gain.w(68.0 + knob_growth).min_w(68.0 + knob_growth))
        .child(start.w(62.0 + knob_growth).min_w(62.0 + knob_growth))
        .child(echo.w(59.0 + knob_growth).min_w(59.0 + knob_growth))
        .child(verb.w(57.0 + knob_growth).min_w(57.0 + knob_growth));

    col()
        .key("pad-edit-bay")
        .w(width)
        .min_w(width)
        .h_full()
        .min_h(0.0)
        .padding(BAY_PAD)
        .gap(BAY_PAD)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(
            1.0,
            if state.pad_edit_mode {
                p.amber.alpha(0.75)
            } else {
                p.line
            },
        )
        .child(inspector_header(state, p, selected))
        .child(waveform(state, p))
        .child(controls_row)
}

pub(crate) fn sampler_panel(state: &State, extra_height: f32, edit_width: f32) -> El {
    let p = &state.active_palette;
    let through = state.params.get_bool(ParamId::SAMPLER_THROUGH_KILLS);

    let route_switch = row()
        .items_center()
        .gap(2.0)
        .padding(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            seg_button(
                p,
                "sampler-direct",
                TextKey::SamplerDirectCaps.text(state.settings.locale),
                !through,
                p.amber,
                |state| {
                    if state.params.get_bool(ParamId::SAMPLER_THROUGH_KILLS) {
                        state.toggle_sampler_through_kills();
                    }
                },
            )
            .learn_arm(state, ParamId::SAMPLER_THROUGH_KILLS)
            .dynamic_tooltip(
                TextKey::SamplerDirect.text(state.settings.locale),
                Some(
                    TextKey::SamplerSendSamplesPastTheIsolatorCuts
                        .text(state.settings.locale)
                        .to_owned(),
                ),
            ),
        )
        .child(
            seg_button(
                p,
                "sampler-thru",
                TextKey::SamplerThruKillsCaps.text(state.settings.locale),
                through,
                p.amber,
                |state| {
                    if !state.params.get_bool(ParamId::SAMPLER_THROUGH_KILLS) {
                        state.toggle_sampler_through_kills();
                    }
                },
            )
            .learn_arm(state, ParamId::SAMPLER_THROUGH_KILLS)
            .dynamic_tooltip(
                TextKey::SamplerThroughKills.text(state.settings.locale),
                Some(
                    TextKey::SamplerSendSamplesThroughTheIsolatorCuts
                        .text(state.settings.locale)
                        .to_owned(),
                ),
            ),
        )
        .learn_face(super::learn::selection(
            state,
            ParamId::SAMPLER_THROUGH_KILLS,
        ));

    let header = row()
        .w_full()
        .h(HEADER_H)
        .min_h(HEADER_H)
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .items_center()
                .gap(6.0)
                .child(module_header_label(
                    "SAMPLE PLAYER",
                    TYPE_PANEL_TITLE - 2.0,
                    800.0,
                    p.ink,
                ))
                .child(
                    dropdown_trigger(state, p, DropdownId::SampleKit, p.amber, 140.0)
                        .h(22.0)
                        .min_h(22.0),
                )
                .child(
                    row()
                        .items_center()
                        .gap(3.0)
                        .child(
                            bay_button_tx(
                                p,
                                "sample-kit-new",
                                TextKey::SamplerNewCaps.text(state.settings.locale),
                                false,
                                p.green,
                                false,
                                |state, tx| {
                                    super::actions::new_sample_kit(state.settings.locale, tx)
                                },
                            )
                            .dynamic_tooltip(
                                TextKey::SamplerNewSampleKit.text(state.settings.locale),
                                Some(
                                    TextKey::SamplerStartAnEmptySetOfPads
                                        .text(state.settings.locale)
                                        .to_owned(),
                                ),
                            ),
                        )
                        .child(
                            bay_button_tx(
                                p,
                                "sample-kit-load",
                                TextKey::LibraryColumnLoad.text(state.settings.locale),
                                false,
                                p.blue,
                                false,
                                |state, tx| {
                                    super::actions::load_sample_kit(state.settings.locale, tx)
                                },
                            )
                            .dynamic_tooltip(
                                TextKey::SamplerLoadSampleKit.text(state.settings.locale),
                                Some(
                                    TextKey::SamplerOpenASavedSetOfPads
                                        .text(state.settings.locale)
                                        .to_owned(),
                                ),
                            ),
                        )
                        .child(
                            bay_button_tx(
                                p,
                                "sample-kit-save",
                                TextKey::RecordingSave.text(state.settings.locale),
                                false,
                                p.blue,
                                false,
                                |state, tx| super::actions::save_sample_kit_as(state, tx),
                            )
                            .dynamic_tooltip(
                                TextKey::SamplerSaveSampleKit.text(state.settings.locale),
                                Some(
                                    TextKey::SamplerSaveThesePadsAsAKit
                                        .text(state.settings.locale)
                                        .to_owned(),
                                ),
                            ),
                        )
                        .child(
                            bay_button(
                                p,
                                "sample-kit-reset",
                                "RESET",
                                false,
                                p.amber,
                                false,
                                State::reset_sample_kit,
                            )
                            .dynamic_tooltip(
                                TextKey::SamplerResetSampleKit.text(state.settings.locale),
                                Some(
                                    TextKey::SamplerGoBackToTheBuiltIn
                                        .text(state.settings.locale)
                                        .to_owned(),
                                ),
                            ),
                        ),
                )
                .child(
                    bay_button(
                        p,
                        "sampler-edit-mode",
                        TextKey::SamplerEditPadCaps.text(state.settings.locale),
                        state.pad_edit_mode,
                        p.amber,
                        true,
                        State::toggle_pad_edit_mode,
                    )
                    .dynamic_tooltip(
                        TextKey::SamplerEditPads.text(state.settings.locale),
                        Some(
                            TextKey::SamplerTouchAPadToSelectIt
                                .text(state.settings.locale)
                                .to_owned(),
                        ),
                    ),
                )
                .child(label(
                    if state.pad_edit_mode {
                        TextKey::SamplerTouchPadToSelectCaps.text(state.settings.locale)
                    } else {
                        "16 PADS"
                    },
                    TYPE_META,
                    600.0,
                    if state.pad_edit_mode { p.amber } else { p.dim },
                )),
        )
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(label(
                    TextKey::SamplerRouteCaps.text(state.settings.locale),
                    TYPE_META,
                    700.0,
                    p.dim,
                ))
                .child(route_switch)
                .child(
                    bay_button(
                        p,
                        "sampler-stop-all",
                        TextKey::SamplerStopPadsCaps.text(state.settings.locale),
                        false,
                        p.red,
                        true,
                        State::stop_all_samples,
                    )
                    .dynamic_tooltip(
                        TextKey::ShortcutActionStopPads.text(state.settings.locale),
                        Some(
                            TextKey::SamplerStopEveryPadThatIsPlaying
                                .text(state.settings.locale)
                                .to_owned(),
                        ),
                    )
                    .key_mode_press(state, ActionId::SamplerStopPads),
                ),
        );

    let body = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(BODY_GAP)
        .child(pad_bank(state, 0).grow(1.0).min_w(0.0))
        .child(edit_bay(state, p, edit_width, extra_height))
        .child(pad_bank(state, PAD_BANK).grow(1.0).min_w(0.0));

    panel_col(p)
        .w_full()
        .h(SAMPLER_HEIGHT + extra_height)
        .min_h(FIXED_HEIGHT)
        .shrink_by(0.)
        .padding(6.0)
        .gap(4.0)
        .child(header)
        .child(body)
}
