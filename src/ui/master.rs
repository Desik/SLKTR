//! Master monitoring: stereo peak/RMS meters, limiter status, cue bus and crossfader.

use super::controls::{dense_chip, param_knob, stacked_knob, tiny_button};
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_META, TYPE_PANEL_TITLE,
    TYPE_VALUE, divider, label, mono, palette, panel_col,
};
use crate::State;
use crate::params::ParamId;
use rune::{Color, Cursor, Drag, El, Live, TextStyle, col, el, row, text};

/// Live meter heights are published on this full-scale point range; shorter wells scale the
/// drawn bars so the dB legend stays truthful.
const METER_SCALE_POINTS: f32 = 96.0;
/// Width of the dB scale centred between the two meter bars.
const DB_SCALE_WIDTH: f32 = 24.0;
/// Gap on each side of the centre scale, between it and the L/R bars.
const METER_GAP: f32 = 6.0;
const METER_BAR_WIDTH: f32 = 10.0;
/// The complete stereo block: L bar, centre dB scale, R bar.
const METER_WIDTH: f32 = 2.0 * METER_BAR_WIDTH + 2.0 * METER_GAP + DB_SCALE_WIDTH;

fn meter_bar(p: &Palette, peak: &Live<f32>, rms: &Live<f32>, accent: Color, height: f32) -> El {
    let scale = height / METER_SCALE_POINTS;
    el().w(METER_BAR_WIDTH)
        .h(height)
        .fill(p.well)
        .border(1.0, p.line)
        .clip_y()
        .child(
            el().pin(Some(1.0), None, Some(1.0), Some(1.0))
                .w(METER_BAR_WIDTH - 2.0)
                .h(METER_SCALE_POINTS)
                .origin(0.5, 1.0)
                .scale_xy(1.0, scale)
                .fill(accent)
                .live_height(peak),
        )
        .child(
            el().pin(Some(3.0), None, Some(3.0), Some(1.0))
                .w(METER_BAR_WIDTH - 6.0)
                .h(METER_SCALE_POINTS)
                .origin(0.5, 1.0)
                .scale_xy(1.0, scale)
                .fill(accent.alpha(0.50))
                .live_height(rms),
        )
}

fn db_scale(p: &Palette, height: f32) -> El {
    // Four figures share the well; the line box shrinks with the well so the labels stay
    // separated at both the 48 pt bridge and the 64 pt strip. No leading tick marks: the
    // numbers alone form the centre scale between the L and R bars.
    let line = (height / 5.0).min(12.5);
    let mut scale = el().w(DB_SCALE_WIDTH).h(height);
    for (caption, db) in [
        ("0", 0.0f32),
        ("-12", -12.0),
        ("-24", -24.0),
        ("-48", -48.0),
    ] {
        let y = ((0.0 - db) / 60.0) * height;
        let label_y = y.min(height - line);
        scale = scale.child(
            el().absolute(0.0, label_y)
                .w(DB_SCALE_WIDTH)
                .h(line)
                .center()
                .child(
                    text(caption)
                        .font(TextStyle::new(TYPE_META, 600.0).lh(line))
                        .color(p.dim),
                ),
        );
    }
    scale
}

fn meter_column(
    p: &Palette,
    peak: &Live<f32>,
    rms: &Live<f32>,
    height: f32,
    caption: &'static str,
) -> El {
    col()
        .items_center()
        .gap(2.0)
        .child(meter_bar(p, peak, rms, p.green, height))
        .child(
            label(caption, TYPE_META, 700.0, p.dim)
                .w(METER_BAR_WIDTH)
                .center(),
        )
}

fn stereo_meters(p: &Palette, state: &State, height: f32) -> El {
    row()
        .key("master-meters")
        .w(METER_WIDTH)
        .min_w(METER_WIDTH)
        .items_start()
        .justify_center()
        .gap(METER_GAP)
        .child(meter_column(
            p,
            &state.live_peak_l,
            &state.live_rms_l,
            height,
            "L",
        ))
        .child(db_scale(p, height))
        .child(meter_column(
            p,
            &state.live_peak_r,
            &state.live_rms_r,
            height,
            "R",
        ))
}

fn gr_readout(p: &Palette, state: &State) -> El {
    el().px(6.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            text("GR 0.0 dB")
                .key("master-gr")
                .font(
                    TextStyle::new(TYPE_VALUE, 600.0)
                        .mono()
                        .features("'tnum' 1"),
                )
                .color(p.dim)
                .live_text(&state.live_gr),
        )
}

fn clip_button(p: &Palette, state: &State) -> El {
    dense_chip(p, "clip-reset", "CLIP", state.clip_hold, p.red, |state| {
        state.reset_clip()
    })
}

/// A compact raised side button with one deck-coloured letter. The face and border match the
/// standard dense chip; only the letter changes colour, and the active cue/crossfade target
/// uses the solid accent face like every other engaged button.
fn letter_button<F>(
    p: &Palette,
    key: impl Into<String>,
    letter: &'static str,
    label: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .w(34.0)
        .h(CONTROL_H_SMALL)
        .min_h(CONTROL_H_SMALL)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(
            text(letter)
                .font(TextStyle::new(TYPE_BUTTON, 800.0))
                .color(if active { p.bg } else { accent }),
        )
}

/// The cue chips keep their raised boxed face and `X CUE` caption, but the leading letter
/// carries the deck colour in the normal state. Active cues invert to the solid accent face.
fn cue_chip<F>(
    p: &Palette,
    key: impl Into<String>,
    letter: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(format!("{letter} CUE"))
        .focusable(true)
        .px(7.0)
        .py(4.0)
        .min_h(CONTROL_H_SMALL)
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(
            row()
                .items_center()
                .gap(3.0)
                .child(
                    text(letter)
                        .font(TextStyle::new(TYPE_BUTTON, 800.0))
                        .color(if active { p.bg } else { accent }),
                )
                .child(label(
                    "CUE",
                    TYPE_BUTTON,
                    750.0,
                    if active { p.bg } else { p.muted },
                )),
        )
}

/// One set of Master Core dimensions. The 2-Deck bridge must fit three columns into 260 pt;
/// the 1-Deck strip has more height and width, so every element steps up one size.
#[derive(Clone, Copy)]
struct CoreSizes {
    center_width: f32,
    meter_height: f32,
    tower_knob: f32,
    master_knob: f32,
}

/// Fixed centre column for both cores: wide enough for the 74 pt MASTER knob, with the
/// 56 pt stereo meter block centred inside it for equal breathing room on both sides.
const CORE_CENTER_WIDTH: f32 = 82.0;

/// 2-Deck: 87 pt towers either side of an 82 pt meter/master column inside the 260 pt bridge.
const CONSOLE_CORE: CoreSizes = CoreSizes {
    center_width: CORE_CENTER_WIDTH,
    meter_height: 48.0,
    tower_knob: 20.0,
    master_knob: 34.0,
};

/// 1-Deck: an 82 pt centre column with taller meters, a larger master dial and 28 pt inserts.
const STRIP_CORE: CoreSizes = CoreSizes {
    center_width: CORE_CENTER_WIDTH,
    meter_height: 64.0,
    tower_knob: 28.0,
    master_knob: 44.0,
};

/// A master-insert tower: a 26 pt ON/OFF lamp beside an accent title, then two stacked dials
/// with 2 pt of extra air between the upper readout and the lower dial.
fn master_tower(
    state: &State,
    p: &Palette,
    title: &'static str,
    enabled: ParamId,
    knobs: [(&'static str, ParamId); 2],
    accent: Color,
    knob_size: f32,
) -> El {
    let on = state.params.get_bool(enabled);
    let caption = if on { "ON" } else { "OFF" };
    let [(top_caption, top_id), (bottom_caption, bottom_id)] = knobs;
    col()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(2.0)
        .child(
            row()
                .items_center()
                .gap(2.0)
                .child(
                    tiny_button(p, enabled.key(), caption, on, accent, move |state| {
                        state.toggle_param(enabled)
                    })
                    .w(26.0)
                    .px(3.0)
                    .center(),
                )
                .child(label(title, TYPE_META, 600.0, accent)),
        )
        .child(stacked_knob(
            state,
            top_id.key(),
            top_caption,
            top_id,
            accent,
            knob_size,
        ))
        .child(col().w_full().items_center().pt(2.0).child(stacked_knob(
            state,
            bottom_id.key(),
            bottom_caption,
            bottom_id,
            accent,
            knob_size,
        )))
}

/// The reusable three-column Master Core: Dub Drive, meters over MASTER, and Tremolo. All three
/// columns top-align; the centre column fixes the core height and the towers grow into the rest.
fn master_core(state: &State, p: &Palette, sizes: CoreSizes) -> El {
    row()
        .w_full()
        .items_stretch()
        .gap(2.0)
        .child(master_tower(
            state,
            p,
            "DUB DRIVE",
            ParamId::DUB_DRIVE_ENABLED,
            [
                ("DRIVE", ParamId::DUB_DRIVE_AMOUNT),
                ("MIX", ParamId::DUB_DRIVE_MIX),
            ],
            p.amber,
            sizes.tower_knob,
        ))
        .child(
            col()
                .w(sizes.center_width)
                .min_w(sizes.center_width)
                .items_center()
                .gap(2.0)
                .child(stereo_meters(p, state, sizes.meter_height))
                .child(param_knob(
                    state,
                    "master-gain",
                    "MASTER",
                    ParamId::MASTER_GAIN,
                    p.green,
                    sizes.master_knob,
                )),
        )
        .child(master_tower(
            state,
            p,
            "TREMOLO",
            ParamId::TREMOLO_ENABLED,
            [
                ("RATE", ParamId::TREMOLO_RATE_HZ),
                ("DEPTH", ParamId::TREMOLO_DEPTH),
            ],
            p.violet,
            sizes.tower_knob,
        ))
}

fn cue_cluster(p: &Palette, state: &State, knob_size: f32, compact: bool) -> El {
    let split = state.params.get_bool(ParamId::CUE_SPLIT_MONO);
    let cue_a = state.params.get_bool(ParamId::DECK_MONITOR_CUES[0]);
    let cue_b = state.params.get_bool(ParamId::DECK_MONITOR_CUES[1]);
    let assignment = if split {
        "L MASTER · R CUE"
    } else {
        "MASTER · CUE"
    };
    let mut header = row()
        .w_full()
        .justify_center()
        .items_center()
        .gap(if compact { 8.0 } else { 10.0 })
        .child(label("HEADPHONE CUE", TYPE_META, 750.0, p.ink))
        .child(label(
            if split { "SPLIT MONO" } else { "STEREO" },
            TYPE_META,
            700.0,
            if split { p.blue } else { p.dim },
        ));
    if compact {
        header = header.child(label(assignment, TYPE_META, 650.0, p.dim));
    }
    let buttons = row()
        .w_full()
        .justify_center()
        .gap(6.0)
        .items_center()
        .child(cue_chip(p, "cue-deck-a", "A", cue_a, p.deck_a, |state| {
            state.toggle_headphone_cue(0)
        }))
        .child(dense_chip(
            p,
            "cue-split",
            "CUE SPLIT",
            split,
            p.blue,
            |state| state.toggle_cue_split(),
        ))
        .child(cue_chip(p, "cue-deck-b", "B", cue_b, p.deck_b, |state| {
            state.toggle_headphone_cue(1)
        }));

    let mut knob = col().w_full().items_center().gap(2.0).child(stacked_knob(
        state,
        "cue-mix",
        "CUE MIX",
        ParamId::CUE_MIX,
        p.blue,
        knob_size,
    ));
    if !compact {
        knob = knob.child(label(assignment, TYPE_META, 650.0, p.dim));
    }

    col()
        .w_full()
        .gap(if compact { 2.0 } else { 3.0 })
        .child(header)
        .child(buttons)
        .child(
            // The knob, its readout and the assignment hint all sit on the centre axis.
            knob,
        )
}

fn master_bus_block(p: &Palette, state: &State) -> El {
    let ceiling = state.param(ParamId::LIMITER_CEILING);
    col()
        .w_full()
        .gap(2.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(label("MASTER BUS", TYPE_META, 800.0, p.dim))
                .child(label("STEREO", TYPE_META, 650.0, p.dim)),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(label("LIMITER", TYPE_META, 600.0, p.dim))
                .child(mono(
                    format!("{ceiling:.1} dBFS"),
                    TYPE_VALUE,
                    600.0,
                    p.muted,
                )),
        )
}

fn crossfader(p: &Palette, state: &State) -> El {
    let value = state.param(ParamId::CROSSFADER).clamp(-1.0, 1.0);
    let fraction = (value + 1.0) * 0.5;
    let travel = 238.0f32;
    let handle = 16.0f32;
    let handle_left = fraction * (travel - handle);
    let cut = state.params.get_choice(ParamId::CROSSFADER_CURVE) == 1;
    let a_active = state.crossfader_button_active(-1.0);
    let b_active = state.crossfader_button_active(1.0);
    let accent = if value < -0.02 {
        p.deck_a
    } else if value > 0.02 {
        p.deck_b
    } else {
        p.ink
    };
    let readout = if value.abs() < 0.02 {
        "CENTRE".to_owned()
    } else {
        ParamId::CROSSFADER.spec().format(value)
    };

    let slider = el()
        .key("crossfader")
        .role("slider")
        .label("Crossfader, minus one Deck A to plus one Deck B")
        .focusable(true)
        .size(travel, 22.0)
        .cursor(Cursor::Pointer)
        .on_drag(|state: &mut State, drag: &mut Drag, _| {
            if drag.w > 0.0 {
                let position = (drag.x / drag.w).clamp(0.0, 1.0) * 2.0 - 1.0;
                state.set_param(ParamId::CROSSFADER, position);
            }
        })
        .on_double_press(|state: &mut State| state.reset_crossfader())
        .child(
            el().absolute(0.0, 9.0)
                .size(travel, 4.0)
                .fill(p.well)
                .border(1.0, p.line),
        )
        .child(
            el().absolute(travel * 0.5 - 0.5, 3.0)
                .size(1.0, 16.0)
                .fill(p.muted),
        )
        .child(
            el().absolute(handle_left, 4.0)
                .size(handle, 14.0)
                .radius(1.0)
                .fill(accent)
                .border(1.0, p.bg),
        );

    col()
        .key("crossfader-bridge")
        .w_full()
        .gap(2.0)
        .items_center()
        .child(
            row()
                .justify_center()
                .items_center()
                .gap(10.0)
                .child(label("CROSSFADER", TYPE_META, 800.0, p.muted))
                .child(
                    text(readout)
                        .key("crossfader-value")
                        .font(
                            TextStyle::new(TYPE_VALUE, 650.0)
                                .mono()
                                .features("'tnum' 1"),
                        )
                        .color(accent),
                ),
        )
        .child(slider)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(letter_button(
                    p,
                    "crossfader-a",
                    "A",
                    "Auto-crossfade to Deck A",
                    a_active,
                    p.deck_a,
                    |state| state.start_auto_crossfade(-1.0),
                ))
                .child(dense_chip(
                    p,
                    "crossfader-curve",
                    if cut { "CUT" } else { "BLEND" },
                    cut,
                    p.amber,
                    |state| state.toggle_crossfader_curve(),
                ))
                .child(letter_button(
                    p,
                    "crossfader-b",
                    "B",
                    "Auto-crossfade to Deck B",
                    b_active,
                    p.deck_b,
                    |state| state.start_auto_crossfade(1.0),
                )),
        )
}

/// The 1-Deck master strip: one header, the three-column core, the cue bus and limiter status.
pub(crate) fn master_strip(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .w_full()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(8.0)
        .gap(4.0)
        .justify_between()
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(label("MASTER", TYPE_PANEL_TITLE, 750.0, p.ink))
                .child(
                    row()
                        .items_center()
                        .gap(4.0)
                        .child(clip_button(p, state))
                        .child(gr_readout(p, state)),
                ),
        )
        .child(master_core(state, p, STRIP_CORE))
        .child(divider(p))
        .child(cue_cluster(p, state, 26.0, false))
        .child(divider(p))
        .child(master_bus_block(p, state))
}

/// The 2-Deck centre bridge: one strict vertical axis for core, cue and fader.
pub(crate) fn console_center(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .w(270.0)
        .min_w(258.0)
        .h_full()
        .min_h(0.0)
        .padding(5.0)
        .gap(2.0)
        .justify_between()
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .gap(6.0)
                .child(label("MASTER", TYPE_PANEL_TITLE, 750.0, p.ink))
                .child(
                    row()
                        .items_center()
                        .gap(4.0)
                        .child(clip_button(p, state))
                        .child(gr_readout(p, state)),
                ),
        )
        .child(master_core(state, p, CONSOLE_CORE))
        .child(divider(p))
        .child(cue_cluster(p, state, 18.0, true))
        .child(divider(p))
        .child(crossfader(p, state))
}
