//! Master monitoring: stereo peak/RMS meters, limiter status, cue bus and crossfader.

use super::controls::{dense_chip, param_knob, stacked_knob};
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_META, TYPE_PANEL_TITLE, TYPE_VALUE, divider, label, mono,
    palette, panel_col,
};
use crate::State;
use crate::params::ParamId;
use rune::{Color, Cursor, Drag, El, Live, TextStyle, col, el, row, text};

/// Full-height meters in the 1-Deck master strip.
const METER_HEIGHT: f32 = 96.0;
/// The 2-Deck centre bridge is height-starved; keep the bars shorter but fully labelled.
const CONSOLE_METER_HEIGHT: f32 = 96.0;
/// Width of the dB legend to the left of the stereo bars. The same width is reserved
/// invisibly on the right so the bars, not the legend, sit on the column's centre axis.
const DB_SCALE_WIDTH: f32 = 27.0;
const METER_GAP: f32 = 5.0;

fn meter_bar(p: &Palette, peak: &Live<f32>, rms: &Live<f32>, accent: Color, height: f32) -> El {
    el().w(11.0)
        .h(height)
        .fill(p.well)
        .border(1.0, p.line)
        .clip_y()
        .child(
            el().pin(Some(1.0), None, Some(1.0), Some(1.0))
                .fill(accent)
                .live_height(peak),
        )
        .child(
            el().pin(Some(3.0), None, Some(3.0), Some(1.0))
                .fill(accent.alpha(0.50))
                .live_height(rms),
        )
}

fn db_scale(p: &Palette, height: f32) -> El {
    let mut scale = el().w(DB_SCALE_WIDTH).h(height);
    for (caption, db) in [
        ("0", 0.0f32),
        ("-12", -12.0),
        ("-24", -24.0),
        ("-48", -48.0),
    ] {
        let y = ((0.0 - db) / 60.0) * height;
        scale = scale
            .child(el().absolute(0.0, y).w(4.0).h(1.0).fill(p.muted))
            .child(
                el().absolute(5.0, (y - 6.0).clamp(0.0, height - 13.0))
                    .w(21.0)
                    .child(
                        text(caption)
                            .font(TextStyle::new(TYPE_META, 600.0))
                            .color(p.dim),
                    ),
            );
    }
    scale
}

fn stereo_meters(p: &Palette, state: &State, height: f32) -> El {
    row()
        .key("master-meters")
        .w_full()
        .items_end()
        .justify_center()
        .gap(METER_GAP)
        .child(db_scale(p, height))
        .child(
            col()
                .items_center()
                .gap(3.0)
                .child(
                    row()
                        .gap(4.0)
                        .items_end()
                        .child(meter_bar(
                            p,
                            &state.live_peak_l,
                            &state.live_rms_l,
                            p.green,
                            height,
                        ))
                        .child(meter_bar(
                            p,
                            &state.live_peak_r,
                            &state.live_rms_r,
                            p.green,
                            height,
                        )),
                )
                .child(
                    row()
                        .gap(13.0)
                        .child(label("L", TYPE_META, 700.0, p.dim))
                        .child(label("R", TYPE_META, 700.0, p.dim)),
                ),
        )
        // Mirror the dB legend's width so the bars centre optically, not the legend.
        .child(el().w(DB_SCALE_WIDTH))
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

fn cue_cluster(p: &Palette, state: &State, knob_size: f32) -> El {
    let split = state.params.get_bool(ParamId::CUE_SPLIT_MONO);
    let cue_a = state.params.get_bool(ParamId::DECK_MONITOR_CUES[0]);
    let cue_b = state.params.get_bool(ParamId::DECK_MONITOR_CUES[1]);

    col()
        .w_full()
        .gap(3.0)
        .child(
            row()
                .w_full()
                .justify_center()
                .items_center()
                .gap(10.0)
                .child(label("HEADPHONE CUE", TYPE_META, 750.0, p.ink))
                .child(label(
                    if split { "SPLIT MONO" } else { "STEREO" },
                    TYPE_META,
                    700.0,
                    if split { p.blue } else { p.dim },
                )),
        )
        .child(
            row()
                .w_full()
                .justify_center()
                .gap(6.0)
                .items_center()
                .child(dense_chip(
                    p,
                    "cue-deck-a",
                    "A CUE",
                    cue_a,
                    p.deck_a,
                    |state| state.toggle_headphone_cue(0),
                ))
                .child(dense_chip(
                    p,
                    "cue-deck-b",
                    "B CUE",
                    cue_b,
                    p.deck_b,
                    |state| state.toggle_headphone_cue(1),
                ))
                .child(dense_chip(
                    p,
                    "cue-split",
                    "CUE SPLIT",
                    split,
                    p.blue,
                    |state| state.toggle_cue_split(),
                )),
        )
        .child(
            // The knob, its readout and the assignment hint all sit on the centre axis.
            col()
                .w_full()
                .items_center()
                .gap(2.0)
                .child(stacked_knob(
                    state,
                    "cue-mix",
                    "CUE MIX",
                    ParamId::CUE_MIX,
                    p.blue,
                    knob_size,
                ))
                .child(label(
                    if split {
                        "L MASTER · R CUE"
                    } else {
                        "MASTER · CUE"
                    },
                    TYPE_META,
                    650.0,
                    p.dim,
                )),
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
                .child(label("A", TYPE_META, 800.0, p.deck_a))
                .child(dense_chip(
                    p,
                    "crossfader-curve",
                    if cut { "CUT" } else { "BLEND" },
                    cut,
                    p.amber,
                    |state| state.toggle_crossfader_curve(),
                ))
                .child(label("B", TYPE_META, 800.0, p.deck_b)),
        )
}

/// The 1-Deck master strip: meters, limiter, large master gain and the headphone cue bus.
pub(crate) fn master_strip(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .w(252.0)
        .min_w(236.0)
        .h_full()
        .min_h(0.0)
        .padding(10.0)
        .gap(6.0)
        .justify_between()
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(label("MASTER", TYPE_PANEL_TITLE, 750.0, p.ink))
                .child(label("LIMIT · CUE", TYPE_META, 600.0, p.muted)),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(clip_button(p, state))
                .child(gr_readout(p, state)),
        )
        .child(stereo_meters(p, state, METER_HEIGHT))
        .child(col().w_full().items_center().child(param_knob(
            state,
            "master-gain",
            "MASTER",
            ParamId::MASTER_GAIN,
            p.green,
            56.0,
        )))
        .child(divider(p))
        .child(cue_cluster(p, state, 30.0))
        .child(divider(p))
        .child(master_bus_block(p, state))
}

/// The 2-Deck centre bridge: master meters and cue at the top, crossfader at the bottom.
pub(crate) fn console_center(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .w(270.0)
        .min_w(258.0)
        .h_full()
        .min_h(0.0)
        .padding(8.0)
        .gap(3.0)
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
        .child(
            row()
                .w_full()
                .items_center()
                .justify_center()
                .gap(5.0)
                .child(stereo_meters(p, state, CONSOLE_METER_HEIGHT).w(116.0))
                .child(param_knob(
                    state,
                    "master-gain",
                    "MASTER",
                    ParamId::MASTER_GAIN,
                    p.green,
                    48.0,
                )),
        )
        .child(divider(p))
        .child(cue_cluster(p, state, 24.0))
        .child(divider(p))
        .child(crossfader(p, state))
}
