//! Master monitoring: stereo peak/RMS meters, limiter status, cue bus and crossfader.

use super::controls::{dense_chip, param_knob, stacked_knob};
use super::theme::{
    HARDWARE_RADIUS, Palette, divider, label, mono, palette, panel_col, section_title,
};
use crate::State;
use crate::params::ParamId;
use rune::{Color, Cursor, Drag, El, Live, TextStyle, col, el, row, text};

const METER_HEIGHT: f32 = 120.0;
/// Width of the dB legend to the left of the stereo bars. The same width is reserved
/// invisibly on the right so the bars, not the legend, sit on the column's centre axis.
const DB_SCALE_WIDTH: f32 = 19.0;
const METER_GAP: f32 = 5.0;

fn meter_bar(p: &Palette, peak: &Live<f32>, rms: &Live<f32>, accent: Color, height: f32) -> El {
    el().w(11.0)
        .h(height)
        .fill(p.well)
        .border(1.0, p.line)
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
                el().absolute(5.0, (y - 3.0).clamp(0.0, height - 7.0))
                    .w(15.0)
                    .child(text(caption).font(TextStyle::new(5.8, 600.0)).color(p.dim)),
            );
    }
    scale
}

fn stereo_meters(p: &Palette, state: &State, height: f32) -> El {
    row()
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
                        .gap(11.0)
                        .child(label("L", 6.5, 700.0, p.dim))
                        .child(label("R", 6.5, 700.0, p.dim)),
                ),
        )
        // Mirror the dB legend's width so the bars centre optically, not the legend.
        .child(el().w(DB_SCALE_WIDTH))
}

fn gr_readout(p: &Palette, state: &State) -> El {
    el().px(5.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            text("GR 0.0 dB")
                .key("master-gr")
                .font(TextStyle::new(7.2, 600.0).mono().features("'tnum' 1"))
                .color(p.dim)
                .live_text(&state.live_gr),
        )
}

fn clip_button(p: &Palette, state: &State) -> El {
    dense_chip(p, "clip-reset", "CLIP", state.clip_hold, p.red, |state| {
        state.reset_clip()
    })
}

fn cue_cluster(p: &Palette, state: &State) -> El {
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
                .child(label("HEADPHONE CUE", 7.0, 750.0, p.ink))
                .child(label(
                    if split { "SPLIT MONO" } else { "STEREO" },
                    6.2,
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
                    28.0,
                ))
                .child(label(
                    if split {
                        "L MASTER · R CUE"
                    } else {
                        "MASTER · CUE"
                    },
                    6.2,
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
                .child(label("MASTER BUS", 6.2, 800.0, p.dim))
                .child(label("STEREO", 6.2, 650.0, p.dim)),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(label("LIMITER", 6.2, 600.0, p.dim))
                .child(mono(format!("{ceiling:.1} dBFS"), 6.2, 600.0, p.muted)),
        )
}

fn crossfader(p: &Palette, state: &State) -> El {
    let value = state.param(ParamId::CROSSFADER).clamp(-1.0, 1.0);
    let fraction = (value + 1.0) * 0.5;
    let travel = 226.0f32;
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
        .size(travel, 26.0)
        .cursor(Cursor::Pointer)
        .on_drag(|state: &mut State, drag: &mut Drag, _| {
            if drag.w > 0.0 {
                let position = (drag.x / drag.w).clamp(0.0, 1.0) * 2.0 - 1.0;
                state.set_param(ParamId::CROSSFADER, position);
            }
        })
        .on_double_press(|state: &mut State| state.reset_crossfader())
        .child(
            el().absolute(0.0, 11.0)
                .size(travel, 4.0)
                .fill(p.well)
                .border(1.0, p.line),
        )
        .child(
            el().absolute(travel * 0.5 - 0.5, 5.0)
                .size(1.0, 16.0)
                .fill(p.muted),
        )
        .child(
            el().absolute(handle_left, 6.0)
                .size(handle, 14.0)
                .radius(1.0)
                .fill(accent)
                .border(1.0, p.bg),
        );

    col()
        .key("crossfader-bridge")
        .w_full()
        .gap(3.0)
        .items_center()
        .child(
            row()
                .justify_center()
                .items_center()
                .gap(10.0)
                .child(label("CROSSFADER", 7.0, 800.0, p.muted))
                .child(
                    text(readout)
                        .key("crossfader-value")
                        .font(TextStyle::new(7.5, 650.0).mono().features("'tnum' 1"))
                        .color(accent),
                ),
        )
        .child(slider)
        .child(
            row()
                .w(travel)
                .items_center()
                .justify_between()
                .child(label("A", 7.0, 800.0, p.deck_a))
                .child(label("B", 7.0, 800.0, p.deck_b)),
        )
        .child(dense_chip(
            p,
            "crossfader-curve",
            if cut { "CUT" } else { "BLEND" },
            cut,
            p.amber,
            |state| state.toggle_crossfader_curve(),
        ))
}

/// The 1-Deck master strip: meters, limiter, large master gain and the headphone cue bus.
pub(crate) fn master_strip(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .w(224.0)
        .min_w(210.0)
        .h_full()
        .min_h(0.0)
        .padding(10.0)
        .gap(8.0)
        .justify_between()
        .child(section_title(p, "MASTER", "LIMIT · CUE"))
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
            64.0,
        )))
        .child(divider(p))
        .child(cue_cluster(p, state))
        .child(divider(p))
        .child(master_bus_block(p, state))
}

/// The 2-Deck centre bridge: master meters and cue at the top, crossfader at the bottom.
pub(crate) fn console_center(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .w(250.0)
        .min_w(238.0)
        .h_full()
        .min_h(0.0)
        .padding(8.0)
        .gap(5.0)
        .justify_between()
        .child(
            row()
                .w_full()
                .justify_center()
                .items_center()
                .gap(10.0)
                .child(label("MASTER", 10.0, 800.0, p.ink))
                .child(label("LIMIT · CUE", 6.2, 600.0, p.dim)),
        )
        .child(
            row()
                .w_full()
                .justify_center()
                .items_center()
                .gap(12.0)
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
            48.0,
        )))
        .child(divider(p))
        .child(cue_cluster(p, state))
        .child(divider(p))
        .child(crossfader(p, state))
}
