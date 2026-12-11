//! Master monitoring: segmented stereo meters, per-deck FX sends, master inserts, cue bus,
//! limiter status and the crossfader.

use super::controls::{
    dense_chip, param_knob, segmented_horizontal, segmented_vertical, stacked_knob, tiny_button,
};
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_META, TYPE_PANEL_TITLE,
    TYPE_VALUE, divider, label, mono, palette, panel_col,
};
use crate::SegmentMeter;
use crate::State;
use crate::params::ParamId;
use rune::{Color, Cursor, Drag, El, TextStyle, col, el, row, text};

/// Width of one segmented stereo ladder.
const METER_BAR_WIDTH: f32 = 12.0;
/// Width of the dB scale centred between the two meter bars.
const DB_SCALE_WIDTH: f32 = 28.0;
/// Gap on each side of the centre scale, between it and the L/R bars.
const METER_GAP: f32 = 7.0;
/// The complete stereo block: L bar, centre dB scale, R bar.
const METER_WIDTH: f32 = 2.0 * METER_BAR_WIDTH + 2.0 * METER_GAP + DB_SCALE_WIDTH;
/// Compact gain-reduction ladder in the Master header.
const GR_BAR_W: f32 = 42.0;
const GR_BAR_H: f32 = 8.0;

#[derive(Clone, Copy)]
struct MasterSizes {
    center_width: f32,
    meter_height: f32,
    master_knob: f32,
    send_knob: f32,
    insert_knob: f32,
    cue_knob: f32,
    tray_pad: f32,
    /// The 2-Deck bridge is short enough at 1360x860 that the cue header must fold away.
    cue_header: bool,
}

/// 2-Deck bridge at the 860 pt minimum. The view has no reliable viewport height at build time,
/// so the console always uses this single set; taller windows let `justify_between` distribute
/// the spare space rather than growing the ladder (which would overflow the 860 pt minimum).
const CONSOLE: MasterSizes = MasterSizes {
    center_width: 76.0,
    meter_height: 72.0,
    master_knob: 32.0,
    send_knob: 16.0,
    insert_knob: 14.0,
    cue_knob: 14.0,
    tray_pad: 2.0,
    cue_header: false,
};

/// 1-Deck strip: the tallest meters, a 44 pt master dial and roomy inserts.
const STRIP: MasterSizes = MasterSizes {
    center_width: 86.0,
    meter_height: 112.0,
    master_knob: 44.0,
    send_knob: 26.0,
    insert_knob: 24.0,
    cue_knob: 22.0,
    tray_pad: 5.0,
    cue_header: true,
};

fn db_scale(p: &Palette, height: f32) -> El {
    // Four figures share the well; the line box shrinks with the well so the labels stay
    // separated at both the compact bridge and the tall strip. No leading tick marks: the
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

fn meter_column(p: &Palette, meter: &SegmentMeter, height: f32, caption: &'static str) -> El {
    col()
        .items_center()
        .gap(2.0)
        .child(segmented_vertical(p, meter, METER_BAR_WIDTH, height))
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
        .child(meter_column(p, &state.live_master_segments[0], height, "L"))
        .child(db_scale(p, height))
        .child(meter_column(p, &state.live_master_segments[1], height, "R"))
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
                .font(
                    TextStyle::new(TYPE_VALUE, 600.0)
                        .mono()
                        .features("'tnum' 1"),
                )
                .color(p.dim)
                .live_text(&state.live_gr),
        )
}

fn gr_ladder(state: &State) -> El {
    segmented_horizontal(
        palette(state.settings.theme),
        &state.live_gr_segment,
        GR_BAR_W,
        GR_BAR_H,
    )
    .key("master-gr-meter")
}

fn clip_button(p: &Palette, state: &State) -> El {
    dense_chip(p, "clip-reset", "CLIP", state.clip_hold, p.red, |state| {
        state.reset_clip()
    })
}

fn master_header(state: &State, p: &Palette) -> El {
    row()
        .w_full()
        .justify_between()
        .items_center()
        .gap(4.0)
        .child(label("MASTER", TYPE_PANEL_TITLE, 750.0, p.ink))
        .child(
            row()
                .items_center()
                .gap(4.0)
                .child(clip_button(p, state))
                .child(gr_readout(p, state))
                .child(gr_ladder(state)),
        )
}

/// One deck's post-isolator send pair and universal FX bypass, carrying the deck LED.
fn deck_fx(state: &State, p: &Palette, deck: usize, knob: f32) -> El {
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let enabled = state.params.get_bool(ParamId::DECK_FX_ENABLED[deck]);
    col()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .gap(2.0)
        .child(
            row()
                .items_center()
                .gap(3.0)
                .child(label(
                    if deck == 0 { "A" } else { "B" },
                    TYPE_META,
                    800.0,
                    accent,
                ))
                .child(tiny_button(
                    p,
                    format!("deck-{deck}-fx"),
                    "FX",
                    enabled,
                    accent,
                    move |state| state.toggle_param(ParamId::DECK_FX_ENABLED[deck]),
                ))
                .child(label(
                    if enabled { "ON" } else { "OFF" },
                    TYPE_META,
                    700.0,
                    if enabled { accent } else { p.dim },
                )),
        )
        .child(stacked_knob(
            state,
            format!("deck-{deck}-echo-send"),
            "ECHO",
            ParamId::DECK_ECHO_SENDS[deck],
            p.green,
            knob,
        ))
        .child(stacked_knob(
            state,
            format!("deck-{deck}-reverb-send"),
            "VERB",
            ParamId::DECK_REVERB_SENDS[deck],
            p.violet,
            knob,
        ))
}

/// Zone 1: deck FX flanks around the tall stereo ladders and the oversized MASTER dial.
fn master_core(state: &State, p: &Palette, sizes: MasterSizes) -> El {
    row()
        .w_full()
        .items_start()
        .gap(4.0)
        .child(deck_fx(state, p, 0, sizes.send_knob))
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
        .child(deck_fx(state, p, 1, sizes.send_knob))
}

struct InsertSpec {
    title: &'static str,
    enabled: ParamId,
    knobs: [(&'static str, &'static str, ParamId); 2],
    accent: Color,
    key: &'static str,
}

fn insert_block(state: &State, p: &Palette, insert: InsertSpec, knob: f32) -> El {
    let InsertSpec {
        title,
        enabled,
        knobs,
        accent,
        key,
    } = insert;
    let on = state.params.get_bool(enabled);
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            row()
                .items_center()
                .gap(3.0)
                .child(tiny_button(
                    p,
                    format!("{key}-toggle"),
                    if on { "ON" } else { "OFF" },
                    on,
                    accent,
                    move |state| state.toggle_param(enabled),
                ))
                .child(label(title, TYPE_META, 800.0, accent)),
        )
        .child(
            row()
                .w_full()
                .justify_center()
                .gap(2.0)
                .children(knobs.into_iter().map(|(knob_key, caption, id)| {
                    stacked_knob(state, knob_key, caption, id, accent, knob)
                })),
        )
}

/// Zone 2: a bordered 50/50 master-inserts tray. COLOR is amber; GLUE uses the green bus LED.
/// The tray uses the same skin panel face as the FX modules so it blends with every palette.
fn inserts_tray(state: &State, p: &Palette, sizes: MasterSizes) -> El {
    col()
        .w_full()
        .padding(sizes.tray_pad)
        .gap(2.0)
        .fill(p.panel)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(label("MASTER INSERTS", TYPE_META, 800.0, p.muted))
                .child(label("50 / 50", TYPE_META, 600.0, p.dim)),
        )
        .child(divider(p))
        .child(
            row()
                .w_full()
                .items_stretch()
                .gap(4.0)
                .child(insert_block(
                    state,
                    p,
                    InsertSpec {
                        title: "COLOR",
                        enabled: ParamId::COLOR_FILTER_ENABLED,
                        knobs: [
                            ("color-sweep", "SWEEP", ParamId::COLOR_FILTER_SWEEP),
                            ("color-res", "RES", ParamId::COLOR_FILTER_RESONANCE),
                        ],
                        accent: p.amber,
                        key: "color-filter",
                    },
                    sizes.insert_knob,
                ))
                .child(el().w(1.0).h_full().fill(p.line))
                .child(insert_block(
                    state,
                    p,
                    InsertSpec {
                        title: "GLUE",
                        enabled: ParamId::BUS_GLUE_ENABLED,
                        knobs: [
                            ("glue-thresh", "THRESH", ParamId::BUS_GLUE_THRESHOLD_DB),
                            ("glue-mix", "MIX", ParamId::BUS_GLUE_MIX),
                        ],
                        accent: p.green,
                        key: "bus-glue",
                    },
                    sizes.insert_knob,
                )),
        )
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

/// Zone 3: A/CUE SPLIT/B over the side-by-side CUE MIX and PHONES trims.
fn cue_cluster(state: &State, p: &Palette, knob: f32, header: bool) -> El {
    let split = state.params.get_bool(ParamId::CUE_SPLIT_MONO);
    let cue_a = state.params.get_bool(ParamId::DECK_MONITOR_CUES[0]);
    let cue_b = state.params.get_bool(ParamId::DECK_MONITOR_CUES[1]);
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

    let mut cluster = col().w_full().gap(2.0);
    if header {
        cluster = cluster.child(
            row()
                .w_full()
                .justify_center()
                .items_center()
                .gap(8.0)
                .child(label("HEADPHONE CUE", TYPE_META, 750.0, p.ink))
                .child(label(
                    if split { "SPLIT MONO" } else { "STEREO" },
                    TYPE_META,
                    700.0,
                    if split { p.blue } else { p.dim },
                )),
        );
    }
    cluster.child(buttons).child(
        row()
            .w_full()
            .justify_center()
            .items_start()
            .gap(if knob < 20.0 { 8.0 } else { 20.0 })
            .child(stacked_knob(
                state,
                "cue-mix",
                "CUE MIX",
                ParamId::CUE_MIX,
                p.blue,
                knob,
            ))
            .child(stacked_knob(
                state,
                "phones-level",
                "PHONES",
                ParamId::PHONES_LEVEL,
                p.green,
                knob,
            )),
    )
}

/// Zone 4 (1-Deck): the master bus limiter anchor, keeping ceiling and stereo status.
fn limiter_block(p: &Palette, state: &State) -> El {
    let ceiling = state.param(ParamId::LIMITER_CEILING);
    col()
        .w_full()
        .gap(2.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(label("MASTER BUS LIMITER", TYPE_META, 800.0, p.muted))
                .child(label("STEREO", TYPE_META, 650.0, p.dim)),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(label("CEILING", TYPE_META, 600.0, p.dim))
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

/// The 1-Deck master strip: header, stereo core, inserts, cue bus and limiter anchor.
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
        .child(master_header(state, p))
        .child(master_core(state, p, STRIP))
        .child(divider(p))
        .child(inserts_tray(state, p, STRIP))
        .child(divider(p))
        .child(cue_cluster(state, p, STRIP.cue_knob, true))
        .child(divider(p))
        .child(limiter_block(p, state))
}

/// The 2-Deck centre bridge: one strict vertical axis for core, inserts, cue and fader.
pub(crate) fn console_center(state: &State) -> El {
    let p = palette(state.settings.theme);
    let sizes = CONSOLE;
    panel_col(p)
        .w(270.0)
        .min_w(258.0)
        .h_full()
        .min_h(0.0)
        .padding(4.0)
        .gap(1.0)
        .justify_between()
        .child(master_header(state, p))
        .child(master_core(state, p, sizes))
        .child(inserts_tray(state, p, sizes))
        .child(cue_cluster(state, p, sizes.cue_knob, sizes.cue_header))
        .child(divider(p))
        .child(crossfader(p, state))
}
