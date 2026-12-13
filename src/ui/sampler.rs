//! Sample pad banks, the selected-pad edit bay and the mini-waveform start scrubber.

use super::actions::choose_sample;
use super::controls::{KnobLayout, dropdown_trigger, knob_with_format};
use super::learn::LearnControl;
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_META, TYPE_PANEL_TITLE, TYPE_VALUE, label, mono, palette,
    panel_col,
};
use crate::audio::sampler::{PAD_COUNT, PadPlayMode};
use crate::drop_files::{DropTarget, accepts_audio_file};
use crate::midi::mapping::MidiAction;
use crate::params::{ParamId, format_gain_db};
use crate::{DropdownId, State};
use rune::{Color, Cursor, Drag, El, Live, col, el, row};
use std::path::PathBuf;

/// One panel height with no extra window height: a 24 pt header and a 116 pt body row.
pub(crate) const SAMPLER_HEIGHT: f32 = 156.0;
const HEADER_H: f32 = 24.0;
const BODY_GAP: f32 = 8.0;
const BANK_GAP: f32 = 4.0;
const BAY_PAD: f32 = 6.0;
const BAY_KNOB_W: f32 = 56.0;
const KNOB_SIZE: f32 = 24.0;
const ACTION_H: f32 = 20.0;
/// One compact row: a 1 pt gap inside each group and a small spacer between groups.
const ACTION_GAP: f32 = 1.0;
const ACTION_GROUP_GAP: f32 = 2.0;
const ACTION_FONT: f32 = 8.5;
const ACTION_FONT_WIDE: f32 = 9.0;
const ACTION_PAD_X: f32 = 0.75;
const WAVE_BARS: usize = 64;
const PAD_COLUMNS: usize = 4;
const PAD_ROWS: usize = 2;
const PAD_BANK: usize = PAD_ROWS * PAD_COLUMNS;

/// Four pads per category share one band colour, exactly like the sample kits.
fn sample_accent(p: &Palette, index: usize) -> Color {
    p.band_colors[(index / 4) % p.band_colors.len()]
}

/// A 24 pt edit-bay dial with its caption and readout stacked in the narrow side column.
fn bay_knob<F>(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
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
        KNOB_SIZE,
        KnobLayout::Stacked(BAY_KNOB_W),
        format,
    )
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

/// One 20 pt bay action. The compact face uses a slightly smaller silkscreen so all six
/// controls fit a single row inside the narrowest Dub Filter column.
fn bay_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    compact: bool,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    bay_button_face(p, key, caption, active, accent, compact)
        .on_press(move |state: &mut State| on_press(state))
}

/// [`bay_button`] for actions that open a native dialog through the transaction.
fn bay_button_tx<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    compact: bool,
    on_press: F,
) -> El
where
    F: Fn(&mut State, &mut rune::Tx) + 'static,
{
    bay_button_face(p, key, caption, active, accent, compact)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| on_press(state, tx))
}

fn bay_button_face(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    compact: bool,
) -> El {
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .h(ACTION_H)
        .min_h(ACTION_H)
        .px(ACTION_PAD_X)
        .py(0.0)
        .center()
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .child(label(
            caption,
            if compact {
                ACTION_FONT
            } else {
                ACTION_FONT_WIDE
            },
            750.0,
            if active { p.bg } else { p.muted },
        ))
}

fn sample_pad(state: &State, index: usize) -> El {
    let p = palette(state.settings.theme);
    let name = state.sample_names[index].as_str();
    let loaded = !name.is_empty();
    let loading = state.sample_loading[index];
    let selected = state.selected_pad == index;
    let looping = state.pad_play_mode(index) == PadPlayMode::Loop;
    let accent = sample_accent(p, index);
    let meter: Live<f32> = state.live_pad_meters[index].clone();
    let drop_hover = state.drag_hover_target(DropTarget::SamplePad(index));

    let top = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(4.0)
        .child(
            row()
                .items_center()
                .gap(3.0)
                .child(mono(format!("{:02}", index + 1), TYPE_VALUE, 700.0, accent))
                .children(looping.then(|| {
                    el().px(4.0)
                        .py(1.0)
                        .radius(HARDWARE_RADIUS)
                        .fill(accent.alpha(0.12))
                        .border(1.0, accent.alpha(0.36))
                        .child(label("LOOP", 8.0, 800.0, accent))
                })),
        )
        .child(
            // Pad focus only: selecting a pad never fires its sample.
            el().key(format!("sample-{index}-edit"))
                .role("button")
                .label(format!("Edit pad {:02}", index + 1))
                .focusable(true)
                .h(16.0)
                .min_h(16.0)
                .min_w(34.0)
                .px(4.0)
                .py(0.0)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(if selected {
                    accent.alpha(0.20)
                } else {
                    p.panel_hi
                })
                .border(1.0, if selected { accent } else { p.line })
                .cursor(Cursor::Pointer)
                .on_press(move |state: &mut State| state.select_pad_only(index))
                .child(label(
                    "EDIT",
                    8.0,
                    800.0,
                    if selected { accent } else { p.dim },
                )),
        );

    el().key(format!("sample-{index}"))
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .radius(HARDWARE_RADIUS)
        .padding(6.0)
        .fill(if drop_hover {
            accent.alpha(0.22)
        } else if selected {
            accent.alpha(0.13)
        } else {
            p.well
        })
        .border(
            if drop_hover { 2.0 } else { 1.0 },
            if drop_hover || selected {
                accent
            } else {
                p.line
            },
        )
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
        .on_press(move |state: &mut State| state.trigger_sample(index))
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
                            "LOADING…"
                        } else if loaded {
                            name
                        } else {
                            "+  DROP SAMPLE"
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
                        .fill(p.panel_hi)
                        .child(el().h(4.0).w(1.0).fill(accent).live_width(&meter))
                } else {
                    el().h(4.0)
                }),
        )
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

fn edit_header(state: &State, p: &Palette, selected: usize) -> El {
    let name = state.sample_names[selected].as_str();
    let loading = state.sample_loading[selected];
    let (caption, color) = if loading {
        ("LOADING…", p.amber)
    } else if name.is_empty() {
        ("empty", p.dim)
    } else {
        (name, p.muted)
    };
    row()
        .w_full()
        .items_center()
        .gap(4.0)
        .child(label(
            &format!("PAD {:02} EDIT", selected + 1),
            9.5,
            750.0,
            p.green,
        ))
        .child(label("·", 9.5, 600.0, p.dim))
        .child(
            label(caption, 9.5, 550.0, color)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
}

/// One tight horizontal action strip: play mode, routing and load/clear in a single row.
fn action_row(state: &State, p: &Palette, selected: usize, compact: bool) -> El {
    let looping = state.pad_play_mode(selected) == PadPlayMode::Loop;
    let through = state.params.get_bool(ParamId::SAMPLER_THROUGH_KILLS);
    let play_mode = ParamId::SAMPLE_PLAY_MODE[selected];
    let group_gap = if compact {
        ACTION_GROUP_GAP
    } else {
        ACTION_GROUP_GAP + 1.0
    };
    row()
        .w_full()
        .items_center()
        .justify_center()
        .gap(ACTION_GAP)
        .child(
            bay_button(
                p,
                "pad-play-one-shot",
                "1-SHOT",
                !looping,
                p.green,
                compact,
                move |state| state.set_pad_play_mode(selected, PadPlayMode::OneShot),
            )
            .learn_press(state, play_mode),
        )
        .child(
            bay_button(
                p,
                "pad-play-loop",
                "LOOP",
                looping,
                p.green,
                compact,
                move |state| state.set_pad_play_mode(selected, PadPlayMode::Loop),
            )
            .learn_press(state, play_mode),
        )
        .child(el().w(group_gap))
        .child(
            bay_button(
                p,
                "sampler-direct",
                "DIR",
                !through,
                p.amber,
                compact,
                |state| {
                    if state.params.get_bool(ParamId::SAMPLER_THROUGH_KILLS) {
                        state.toggle_sampler_through_kills();
                    }
                },
            )
            .learn_press(state, ParamId::SAMPLER_THROUGH_KILLS),
        )
        .child(
            bay_button(
                p,
                "sampler-thru",
                "THRU",
                through,
                p.amber,
                compact,
                |state| {
                    if !state.params.get_bool(ParamId::SAMPLER_THROUGH_KILLS) {
                        state.toggle_sampler_through_kills();
                    }
                },
            )
            .learn_press(state, ParamId::SAMPLER_THROUGH_KILLS),
        )
        .child(el().w(group_gap))
        .child(bay_button_tx(
            p,
            "load-pad",
            "LOAD",
            false,
            p.green,
            compact,
            move |state, tx| choose_sample(tx, state.selected_pad),
        ))
        .child(bay_button(
            p,
            "clear-pad",
            if compact { "CLR" } else { "CLEAR" },
            false,
            p.red,
            compact,
            |state| state.clear_sample(state.selected_pad),
        ))
}

fn waveform_bars(overview: &[f32], color: Color) -> El {
    let count = overview.len();
    let mut bars = row()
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
            col().grow(1.0).min_w(0.0).h_full().justify_center().child(
                el().w_full()
                    .h_frac((value * 0.88).clamp(0.02, 1.0))
                    .min_h(1.0)
                    .fill(color),
            ),
        );
    }
    bars
}

/// The selected pad's peaks in a recessed scrub well: a drag sets the start ratio, and the
/// amber marker always follows the same parameter the START dial reads.
fn waveform(state: &State, p: &Palette) -> El {
    let selected = state.selected_pad;
    let ratio = state.pad_start_ratio(selected);
    let overview = state.sample_overview(selected);
    let loaded = !state.sample_names[selected].is_empty();
    let mut well = el()
        .key("pad-waveform")
        .role("slider")
        .label(format!("Pad {:02} start", selected + 1))
        .focusable(true)
        .w_full()
        .min_w(0.0)
        .grow(1.0)
        .min_h(24.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .clip_x()
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.w > 0.0 {
                state.set_pad_start_ratio(selected, (drag.x / drag.w).clamp(0.0, 1.0));
            }
        })
        .on_double_press(move |state: &mut State| state.set_pad_start_ratio(selected, 0.0));

    if loaded && let Some(buckets) = overview {
        well = well
            .child(waveform_bars(&buckets, p.ink.alpha(0.42)))
            // Everything the trigger skips is dimmed behind the marker.
            .child(
                row()
                    .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                    .child(el().grow(ratio).h_full().fill(p.bg.alpha(0.45)))
                    .child(el().grow((1.0 - ratio).max(0.0)).h_full()),
            )
            .child(
                row()
                    .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                    .child(el().grow(ratio))
                    .child(el().w(2.0).h_full().fill(p.amber))
                    .child(el().grow((1.0 - ratio).max(0.0))),
            );
    } else {
        well = well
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
                    .child(el().px(6.0).py(1.0).fill(p.well).child(label(
                        "DROP SAMPLE",
                        9.0,
                        650.0,
                        p.dim,
                    ))),
            );
    }
    well
}

fn edit_bay(state: &State, p: &Palette, width: f32) -> El {
    let selected = state.selected_pad;
    let duration = state.sample_duration(selected);
    // Only the 1-deck-rack minimum (306 pt) needs the CLR/smaller-face treatment; 1600 and
    // 1920 dual plus the 420 pt single bay have room for the full CLEAR label.
    let compact = width < 330.0;
    let gain = bay_knob(
        state,
        "pad-gain",
        "GAIN",
        ParamId::SAMPLE_GAIN[selected],
        p.green,
        |value| format_gain_db(20.0 * value.max(1.0e-6).log10()),
    );
    let start = bay_knob(
        state,
        "pad-start",
        "START",
        ParamId::SAMPLE_START[selected],
        p.amber,
        move |value| start_readout(duration, value),
    );
    let echo = bay_knob(
        state,
        "pad-echo",
        "ECHO",
        ParamId::SAMPLE_ECHO_SEND[selected],
        p.green,
        move |value| ParamId::SAMPLE_ECHO_SEND[selected].spec().format(value),
    );
    let verb = bay_knob(
        state,
        "pad-verb",
        "VERB",
        ParamId::SAMPLE_REVERB_SEND[selected],
        p.violet,
        move |value| ParamId::SAMPLE_REVERB_SEND[selected].spec().format(value),
    );

    col()
        .w(width)
        .min_w(width)
        .h_full()
        .min_h(0.0)
        .padding(BAY_PAD)
        .gap(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(6.0)
                .child(
                    col()
                        .w(BAY_KNOB_W)
                        .min_w(BAY_KNOB_W)
                        .h_full()
                        .items_center()
                        .justify_center()
                        .gap(4.0)
                        .child(gain)
                        .child(start),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .min_h(0.0)
                        .gap(4.0)
                        .child(edit_header(state, p, selected))
                        .child(action_row(state, p, selected, compact))
                        .child(waveform(state, p)),
                )
                .child(
                    col()
                        .w(BAY_KNOB_W)
                        .min_w(BAY_KNOB_W)
                        .h_full()
                        .items_center()
                        .justify_center()
                        .gap(4.0)
                        .child(echo)
                        .child(verb),
                ),
        )
}

pub(crate) fn sampler_panel(state: &State, extra_height: f32, edit_width: f32) -> El {
    let p = palette(state.settings.theme);
    let header = row()
        .w_full()
        .h(HEADER_H)
        .min_h(HEADER_H)
        .items_center()
        .gap(8.0)
        .child(label("SAMPLE PLAYER", TYPE_PANEL_TITLE, 750.0, p.ink))
        .child(
            dropdown_trigger(state, p, DropdownId::SampleKit, p.amber, 168.0)
                .h(22.0)
                .min_h(22.0),
        )
        .child(label(&format!("{PAD_COUNT} PADS"), TYPE_META, 600.0, p.dim));
    let body = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(BODY_GAP)
        .child(pad_bank(state, 0).grow(1.0).min_w(0.0))
        .child(edit_bay(state, p, edit_width))
        .child(pad_bank(state, PAD_BANK).grow(1.0).min_w(0.0));

    panel_col(p)
        .w_full()
        .h(SAMPLER_HEIGHT + extra_height)
        .min_h(SAMPLER_HEIGHT)
        .padding(6.0)
        .gap(4.0)
        .child(header)
        .child(body)
}
