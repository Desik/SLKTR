#![allow(dead_code)]
//! Master monitoring: segmented stereo meters, per-deck FX sends, master inserts, cue bus,
//! limiter status and the crossfader.

use super::controls::{
    KnobLayout, WheelControl, dense_chip, knob, param_knob, power_button, segmented_horizontal,
    segmented_vertical, stacked_knob, tiny_button,
};
use super::learn::LearnControl;
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_META, TYPE_PANEL_TITLE,
    TYPE_VALUE, divider, label, mono, palette, panel_col,
};
use super::tooltip::TooltipExt;
use crate::SegmentMeter;
use crate::State;
use crate::held::HeldControl;
use crate::midi::mapping::MidiAction;
use crate::params::{GAIN_UNITY_FADER, ParamId, gain_db_from_fader, gain_db_to_fader};
use crate::preset::LayoutMode;
use rune::{Color, Cursor, Drag, El, Phase, TextStyle, col, el, row, text};
use slktr_core::tooltips::TooltipId;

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
/// Dense FX button row: 11 pt small-button label, 3 pt vertical padding and the hairline.
const FX_ROW_H: f32 = 19.75;
/// Gap between a meter well and its L/R caption.
const METER_CAPTION_GAP: f32 = 2.0;
/// Line box of the 10 pt L/R caption under each ladder.
const METER_CAPTION_H: f32 = 12.5;
/// Vertical gap between the core's top row and the three-knob bottom row.
const CORE_ROW_GAP: f32 = 1.0;
/// Keep a visible breath between FX and ECHO even if a future layout shrinks the ladder.
const ECHO_MIN_GAP: f32 = 8.0;
/// Shared 2-deck/1-deck master header height; matches the 19 pt CLIP button with a little air.
const MASTER_HEADER_H: f32 = 22.0;
/// Space between the inward-facing insert and headphone knobs.
const INSERT_COLUMN_GUTTER: f32 = 9.0;

#[derive(Clone, Copy)]
struct MasterSizes {
    center_width: f32,
    meter_height: f32,
    master_knob: f32,
    send_knob: f32,
    insert_knob: f32,
    cue_knob: f32,
}

/// The bridge's minimum sizes.
const CONSOLE: MasterSizes = MasterSizes {
    center_width: 76.0,
    meter_height: 97.0,
    master_knob: 32.0,
    send_knob: 20.0,
    insert_knob: 24.0,
    cue_knob: 32.0,
};

/// 1-Deck strip: leave room for the taller transport and the limiter at minimum height.
const STRIP: MasterSizes = MasterSizes {
    center_width: 86.0,
    meter_height: 150.0,
    master_knob: 55.0,
    send_knob: 35.0,
    insert_knob: 37.0,
    cue_knob: 35.0,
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
                        .color(p.ink),
                ),
        );
    }
    scale
}

fn meter_column(p: &Palette, meter: &SegmentMeter, height: f32, caption: &'static str) -> El {
    col()
        .items_center()
        .gap(METER_CAPTION_GAP)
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
    tiny_button(p, "clip-reset", "CLIP", state.clip_hold, p.red, |state| {
        state.reset_clip()
    })
    .size(32.0, 19.0)
    .px(0.0)
    .py(0.0)
    .center()
}

fn master_header(state: &State, p: &Palette) -> El {
    // Equal side slots keep CLIP on the stereo meter axis at every bridge width.
    row()
        .w_full()
        .min_h(MASTER_HEADER_H)
        .items_center()
        .gap(4.0)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .child(label("MASTER", TYPE_PANEL_TITLE, 750.0, p.ink)),
        )
        .child(clip_button(p, state))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .justify_end()
                .items_center()
                .gap(4.0)
                .child(gr_readout(p, state))
                .child(gr_ladder(state)),
        )
}

/// The lamp follows the momentary press, independent of the stored FX bypass state.
fn fx_hold_paddle(state: &State, p: &Palette, deck: usize, growth: f32) -> El {
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let held = state.fx_hold_active(deck);
    let width = 32.0 + 8.0 * growth;
    let height = 18.0 + 5.0 * growth;
    let font = 8.0 + 2.0 * growth;
    let travel = if held { 1.0 } else { 0.0 };
    let lamp = el()
        .absolute(9.0 + 2.0 * growth, 2.0 + growth + travel)
        .size(14.0 + 4.0 * growth, 4.0 + growth)
        .fill(if held { accent } else { p.dim.alpha(0.35) })
        .border(1.0, p.well);
    let caption = el()
        .absolute(0.0, 7.0 + 2.0 * growth + travel)
        .size(width, font)
        .center()
        .child(
            text("HOLD")
                .font(TextStyle::new(font, 700.0).lh(font))
                .color(if held { p.ink } else { p.muted }),
        );

    el().key(format!("deck-{deck}-fx-hold"))
        .role("button")
        .label(if deck == 0 {
            "Deck A FX HOLD (momentary)"
        } else {
            "Deck B FX HOLD (momentary)"
        })
        .focusable(true)
        .size(width, height)
        .shrink_by(0.0)
        .fill(if held { p.panel_hi } else { p.control_hover })
        .border(1.0, p.control_hover_line)
        .radius(HARDWARE_RADIUS)
        .cursor(Cursor::Pointer)
        .on_drag(
            move |state: &mut State, drag: &mut Drag, _| match drag.phase {
                Phase::Down => state.hold_with_pointer(HeldControl::FxHold(deck), true),
                Phase::Up => state.hold_with_pointer(HeldControl::FxHold(deck), false),
                Phase::Move => {}
            },
        )
        .child(lamp)
        .child(caption)
        .learn_face(super::learn::selection(state, MidiAction::DeckFxHold(deck)))
}

/// One deck's FX bypass, HOLD paddle and echo send: the top flank of the stereo ladder.
/// `echo_gap` is derived by `master_core` so the ECHO dial is exactly halfway between the FX
/// button and the VERB dial; inserting the paddle does not change that total gap.
fn deck_fx(state: &State, p: &Palette, deck: usize, knob: f32, echo_gap: f32) -> El {
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let enabled = state.params.get_bool(ParamId::DECK_FX_ENABLED[deck]);
    // Both layouts gain 12 points of send dial diameter at the large reference size.
    let base = match state.settings.layout {
        LayoutMode::SingleDeck => STRIP.send_knob,
        LayoutMode::DualDeck => CONSOLE.send_knob,
    };
    let growth = ((knob - base) / 12.0).clamp(0.0, 1.0);
    col()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .child(
            // The FX button is the fixed centre; the A/B tag and ON/OFF state sit on equal
            // grow flanks so the button centre matches the paddle and ECHO axis exactly.
            row()
                .w_full()
                .items_center()
                .gap(3.0)
                .child(col().grow(1.0).items_end().child(label(
                    if deck == 0 { "A" } else { "B" },
                    TYPE_META,
                    800.0,
                    accent,
                )))
                .child(
                    tiny_button(
                        p,
                        format!("deck-{deck}-fx"),
                        "FX",
                        enabled,
                        accent,
                        move |state| state.toggle_param(ParamId::DECK_FX_ENABLED[deck]),
                    )
                    .tooltip_with_note(
                        TooltipId::FxDeckAssign,
                        format!("Deck {} FX on or off.", if deck == 0 { "A" } else { "B" }),
                    )
                    .learn_press(state, ParamId::DECK_FX_ENABLED[deck]),
                )
                .child(col().grow(1.0).items_start().child(label(
                    if enabled { "ON" } else { "OFF" },
                    TYPE_META,
                    700.0,
                    if enabled { accent } else { p.dim },
                ))),
        )
        .child(
            el().h(echo_gap)
                .w_full()
                .center()
                .child(fx_hold_paddle(state, p, deck, growth)),
        )
        .child(stacked_knob(
            state,
            format!("deck-{deck}-echo-send"),
            "ECHO",
            ParamId::DECK_ECHO_SENDS[deck],
            p.green,
            knob,
        ))
}

/// One deck's post-isolator reverb send. `pt` lifts the smaller dial so every knob centre in the
/// three-knob bottom row shares one exact centreline.
fn verb_send(state: &State, p: &Palette, deck: usize, knob: f32, pt: f32) -> El {
    stacked_knob(
        state,
        format!("deck-{deck}-reverb-send"),
        if deck == 0 { "VERB A" } else { "VERB B" },
        ParamId::DECK_REVERB_SENDS[deck],
        p.violet,
        knob,
    )
    .pt(pt)
}

/// The right flank mirrors Deck A with either Deck B or single-deck monitoring.
fn master_core(state: &State, p: &Palette, sizes: MasterSizes) -> El {
    let single = state.settings.layout == LayoutMode::SingleDeck;
    // Equalise the two visual gaps around the ECHO dial: FX button bottom → dial top must match
    // dial bottom → VERB dial top. The VERB control is top-offset by `verb_lift`, so its dial top
    // is the top-row height plus the core gap plus that lift.
    let top_h = sizes.meter_height + METER_CAPTION_GAP + METER_CAPTION_H;
    let verb_lift = ((sizes.master_knob - sizes.send_knob) * 0.5).max(0.0);
    let verb_dial_top = top_h + CORE_ROW_GAP + verb_lift;
    let echo_gap = ((verb_dial_top - FX_ROW_H - sizes.send_knob) * 0.5).max(ECHO_MIN_GAP);

    let center = col()
        .w(sizes.center_width)
        .min_w(sizes.center_width)
        .items_center()
        .child(stereo_meters(p, state, sizes.meter_height));
    let top = row()
        .w_full()
        .items_start()
        .gap(4.0)
        .child(deck_fx(state, p, 0, sizes.send_knob, echo_gap))
        .child(center)
        .child(if single {
            cue_cluster(state, p, sizes.cue_knob, echo_gap)
        } else {
            deck_fx(state, p, 1, sizes.send_knob, echo_gap)
        });

    let verb_a = verb_send(state, p, 0, sizes.send_knob, verb_lift);
    let master = param_knob(
        state,
        "master-gain",
        "MASTER",
        ParamId::MASTER_GAIN,
        p.green,
        sizes.master_knob,
    );
    // Keep the bottom knobs on one centreline with MASTER on the meter axis.
    let right = if single {
        stacked_knob(
            state,
            "phones-level",
            "PHONES",
            ParamId::PHONES_LEVEL,
            p.green,
            sizes.cue_knob,
        )
        .pt(verb_lift)
    } else {
        verb_send(state, p, 1, sizes.send_knob, verb_lift)
    };
    let bottom = row()
        .w_full()
        .items_start()
        .gap(4.0)
        .child(col().grow(1.0).items_center().child(verb_a))
        .child(
            col()
                .w(sizes.center_width)
                .min_w(sizes.center_width)
                .items_center()
                .child(master),
        )
        .child(col().grow(1.0).items_center().child(right));

    col()
        .w_full()
        .items_center()
        .gap(CORE_ROW_GAP)
        .child(top)
        .child(bottom)
}

struct InsertSpec {
    title: &'static str,
    enabled: ParamId,
    knobs: [(&'static str, &'static str, ParamId); 2],
    accent: Color,
    key: &'static str,
}

fn insert_specs(p: &Palette) -> [InsertSpec; 2] {
    [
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
    ]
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
        .h_full()
        .child(
            row()
                .w_full()
                .items_center()
                .gap(3.0)
                .child(power_button(
                    p,
                    format!("{key}-toggle"),
                    title,
                    enabled,
                    on,
                    accent,
                ))
                .child(label(title, TYPE_META, 800.0, accent)),
        )
        .child(
            row()
                .w_full()
                .grow(1.0)
                .items_center()
                .children(knobs.into_iter().map(|(knob_key, caption, id)| {
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .items_center()
                        .child(stacked_knob(state, knob_key, caption, id, accent, knob))
                })),
        )
}

/// Zone 2: a bordered 50/50 master-inserts tray. COLOR is amber; GLUE uses the green bus LED.
/// The tray uses the same skin panel face as the FX modules so it blends with every palette.
fn inserts_tray(state: &State, p: &Palette, sizes: MasterSizes) -> El {
    let [color, glue] = insert_specs(p);
    let tray_h = (122.0 + (sizes.insert_knob - STRIP.insert_knob) * 1.75).min(200.0);
    col()
        .w_full()
        .h(tray_h)
        .min_h(116.0)
        .padding(5.0)
        .gap(5.0)
        .fill(p.panel)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .child(row().w_full().justify_between().items_center().child(label(
            "MASTER INSERTS",
            TYPE_META,
            800.0,
            p.muted,
        )))
        .child(divider(p))
        .child(
            row()
                .w_full()
                .grow(1.0)
                .items_stretch()
                .gap(6.0)
                .child(insert_block(state, p, color, sizes.insert_knob))
                .child(el().w(1.0).h_full().fill(p.line))
                .child(insert_block(state, p, glue, sizes.insert_knob)),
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
    compact: bool,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    let size = if compact { TYPE_META } else { TYPE_BUTTON };
    el().key(key)
        .role("button")
        .label(format!("{letter} CUE"))
        .checked(active)
        .focusable(true)
        .px(if compact { 4.0 } else { 7.0 })
        .py(if compact { 2.0 } else { 4.0 })
        .min_h(if compact { 18.0 } else { CONTROL_H_SMALL })
        .center()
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
                        .font(TextStyle::new(size, 800.0))
                        .color(if active { p.bg } else { accent }),
                )
                .child(label(
                    "CUE",
                    size,
                    750.0,
                    if active { p.bg } else { p.muted },
                )),
        )
}

fn cue_buttons(state: &State, p: &Palette) -> El {
    let split = state.params.get_bool(ParamId::CUE_SPLIT_MONO);
    let cue_a = state.params.get_bool(ParamId::DECK_MONITOR_CUES[0]);
    let cue_b = state.params.get_bool(ParamId::DECK_MONITOR_CUES[1]);
    let split_button = tiny_button(p, "cue-split", "|", split, p.blue, |state| {
        state.toggle_cue_split()
    })
    .label("Split headphone cue")
    .checked(split)
    .size(24.0, 18.0)
    .px(0.0)
    .py(0.0)
    .center()
    .learn_press(state, ParamId::CUE_SPLIT_MONO);
    row()
        .w_full()
        .justify_center()
        .gap(4.0)
        .items_center()
        .child(
            cue_chip(p, "cue-deck-a", "A", cue_a, p.deck_a, true, |state| {
                state.toggle_headphone_cue(0)
            })
            .learn_press(state, ParamId::DECK_MONITOR_CUES[0]),
        )
        .child(split_button)
        .child(
            cue_chip(p, "cue-deck-b", "B", cue_b, p.deck_b, true, |state| {
                state.toggle_headphone_cue(1)
            })
            .learn_press(state, ParamId::DECK_MONITOR_CUES[1]),
        )
}

/// Align A CUE, CUE SPLIT and CUE MIX with FX, HOLD and ECHO respectively.
fn cue_cluster(state: &State, p: &Palette, knob: f32, echo_gap: f32) -> El {
    let split = state.params.get_bool(ParamId::CUE_SPLIT_MONO);
    let cue = state.params.get_bool(ParamId::DECK_MONITOR_CUES[0]);
    let gap = (echo_gap - CONTROL_H_SMALL) * 0.5;
    col()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .child(
            cue_chip(p, "cue-deck-a", "A", cue, p.deck_a, false, |state| {
                state.toggle_headphone_cue(0)
            })
            .w(74.0)
            .learn_press(state, ParamId::DECK_MONITOR_CUES[0]),
        )
        .child(el().h(gap + FX_ROW_H - CONTROL_H_SMALL))
        .child(
            dense_chip(p, "cue-split", "CUE SPLIT", split, p.blue, |state| {
                state.toggle_cue_split()
            })
            .checked(split)
            .size(74.0, CONTROL_H_SMALL)
            .padding(0.0)
            .center()
            .learn_press(state, ParamId::CUE_SPLIT_MONO),
        )
        .child(stacked_knob(state, "cue-mix", "CUE MIX", ParamId::CUE_MIX, p.blue, knob).pt(gap))
}

/// Deck-volume faders use the same gain law and parameter as the deck's Gain knob and MIDI.
fn deck_volume_fader(state: &State, p: &Palette, deck: usize) -> El {
    const W: f32 = 42.0;
    const CAP_H: f32 = 14.0;
    let id = ParamId::DECK_GAINS[deck];
    let value = state.param(id);
    let fraction = gain_db_to_fader(value);
    let accent = if state.learn.is_selected(id) {
        p.learn
    } else if deck == 0 {
        p.deck_a
    } else {
        p.deck_b
    };
    let (title, accessible_name, tick_x) = if deck == 0 {
        ("A VOL", "Deck A volume", 30.0)
    } else {
        ("B VOL", "Deck B volume", 8.0)
    };
    let slider = el()
        .key(format!("deck-{deck}-volume"))
        .role("slider")
        .label(accessible_name)
        .focusable(true)
        .w_full()
        .grow(1.0)
        .min_h(CAP_H + 8.0)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = gain_db_to_fader(state.param(id));
            }
            let travel = (drag.h - CAP_H).max(1.0);
            let position = (drag.data - drag.dy / travel).clamp(0.0, 1.0);
            state.set_param(id, gain_db_from_fader(position));
        })
        .wheel_gain(id)
        .on_double_press(move |state: &mut State| {
            state.set_param(id, id.spec().default);
        })
        .child(
            el().pin(Some(16.0), None, None, Some(0.0))
                .w(10.0)
                .h_full()
                .radius(1.0)
                .fill(p.well)
                .border(1.0, p.line),
        )
        .children([0.2, 0.4, 0.6, GAIN_UNITY_FADER, 0.9].map(|tick| {
            col()
                .pin(Some(tick_x), Some(CAP_H / 2.0), None, Some(CAP_H / 2.0))
                .w(4.0)
                .justify_end()
                .child(el().h_frac(tick).child(el().w_full().h(1.0).fill(
                    if tick == GAIN_UNITY_FADER {
                        p.muted
                    } else {
                        p.dim
                    },
                )))
        }))
        .child(
            col()
                .pin(Some(20.0), Some(CAP_H / 2.0), None, Some(CAP_H / 2.0))
                .w(2.0)
                .justify_end()
                .child(
                    el().w_full()
                        .h_frac(fraction.max(0.001))
                        .fill(accent)
                        .child(
                            el().absolute(-12.0, -CAP_H / 2.0)
                                .size(26.0, CAP_H)
                                .center()
                                .radius(HARDWARE_RADIUS)
                                .fill(p.panel_hi)
                                .border(1.0, p.muted)
                                .child(el().size(16.0, 2.0).fill(accent)),
                        ),
                ),
        );
    col()
        .learn_area(super::learn::selection(state, id))
        .w(W)
        .shrink_by(0.0)
        .py(4.0)
        .gap(4.0)
        .items_center()
        .child(label(title, TYPE_META, 800.0, accent))
        .child(slider)
        .child(mono(id.spec().format(value), 9.0, 600.0, p.muted))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BridgeControlsLayout {
    /// Compact default (1360×720..1920×1080): side-labelled dials in 2×2 + 1×2 cue.
    Compact,
    /// Tall-narrow (e.g. 1360×1440): 2×2 stacked dials + 1×2 stacked cue.
    TallStacked,
    /// Wide-tall (e.g. 2560×1440, 3840×2160): side-by-side inserts (matching 1-Deck) + 1×2 cue.
    WideRow,
}

fn console_insert_column(
    state: &State,
    p: &Palette,
    insert: InsertSpec,
    size: f32,
    dial_slot: f32,
    dial_on_right: bool,
    layout: BridgeControlsLayout,
) -> El {
    let title = label(insert.title, TYPE_META, 800.0, insert.accent);
    if layout != BridgeControlsLayout::Compact {
        let power = power_button(
            p,
            format!("{}-toggle", insert.key),
            insert.title,
            insert.enabled,
            state.params.get_bool(insert.enabled),
            insert.accent,
        );
        let knobs_group = if layout == BridgeControlsLayout::WideRow {
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .justify_evenly()
                .children(insert.knobs.into_iter().map(|(key, caption, id)| {
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .items_center()
                        .child(stacked_knob(state, key, caption, id, insert.accent, size))
                }))
        } else {
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .justify_evenly()
                .children(insert.knobs.into_iter().map(|(key, caption, id)| {
                    stacked_knob(state, key, caption, id, insert.accent, size)
                }))
        };
        return col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .min_h(0.0)
            .items_center()
            .gap(4.0)
            .child(
                row()
                    .h(18.0)
                    .items_center()
                    .justify_center()
                    .gap(4.0)
                    .child(power)
                    .child(title),
            )
            .child(knobs_group);
    }
    let power = el().w(dial_slot).h(18.0).center().child(power_button(
        p,
        format!("{}-toggle", insert.key),
        insert.title,
        insert.enabled,
        state.params.get_bool(insert.enabled),
        insert.accent,
    ));
    let title = col().grow(1.0).min_w(0.0).child(title);
    let heading = if dial_on_right {
        [title.items_end(), power]
    } else {
        [power, title.items_start()]
    };
    col()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(1.0)
        .justify_center()
        .child(row().w_full().items_center().gap(3.0).children(heading))
        .children(insert.knobs.into_iter().map(|(key, caption, id)| {
            knob(
                state,
                key,
                caption,
                id,
                insert.accent,
                size,
                KnobLayout::SideLabel {
                    dial_slot,
                    dial_on_right,
                },
            )
        }))
}

fn console_deck_controls(
    state: &State,
    p: &Palette,
    insert_size: f32,
    cue_size: f32,
    layout: BridgeControlsLayout,
) -> El {
    let [color, glue] = insert_specs(p);
    let stacked = layout != BridgeControlsLayout::Compact;
    let column_gutter = if stacked { INSERT_COLUMN_GUTTER } else { 6.0 };
    let mut cue_row = if stacked {
        row()
            .w_full()
            .py(2.0)
            .items_center()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .child(stacked_knob(
                        state,
                        "cue-mix",
                        "CUE MIX",
                        ParamId::CUE_MIX,
                        p.blue,
                        cue_size,
                    )),
            )
            .child(el().w(column_gutter))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .items_center()
                    .child(stacked_knob(
                        state,
                        "phones-level",
                        "PHONES",
                        ParamId::PHONES_LEVEL,
                        p.green,
                        cue_size,
                    )),
            )
    } else {
        row()
            .w_full()
            .items_center()
            .child(
                knob(
                    state,
                    "cue-mix",
                    "CUE MIX",
                    ParamId::CUE_MIX,
                    p.blue,
                    cue_size,
                    KnobLayout::SideLabel {
                        dial_slot: cue_size,
                        dial_on_right: true,
                    },
                )
                .grow(1.0)
                .min_w(0.0),
            )
            .child(el().w(column_gutter))
            .child(
                knob(
                    state,
                    "phones-level",
                    "PHONES",
                    ParamId::PHONES_LEVEL,
                    p.green,
                    cue_size,
                    KnobLayout::SideLabel {
                        dial_slot: cue_size,
                        dial_on_right: false,
                    },
                )
                .grow(1.0)
                .min_w(0.0),
            )
    };
    if layout == BridgeControlsLayout::WideRow {
        cue_row = cue_row.grow(1.0);
    }
    let inserts_box = super::probe(
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .items_stretch()
            .padding(if stacked { 6.0 } else { 3.0 })
            .radius(HARDWARE_RADIUS)
            .fill(p.bg)
            .border(1.0, p.line)
            .child(console_insert_column(
                state,
                p,
                color,
                insert_size,
                insert_size,
                true,
                layout,
            ))
            .child(
                row()
                    .w(column_gutter)
                    .h_full()
                    .justify_center()
                    .child(el().w(1.0).h_full().fill(p.line)),
            )
            .child(console_insert_column(
                state,
                p,
                glue,
                insert_size,
                insert_size,
                false,
                layout,
            )),
        "master-inserts",
    );

    let mut cue_box = super::probe(
        col()
            .w_full()
            .padding(if stacked { 6.0 } else { 3.0 })
            .gap(if stacked { 6.0 } else { 2.0 })
            .radius(HARDWARE_RADIUS)
            .fill(p.bg)
            .border(1.0, p.line)
            .child(cue_row)
            .child(cue_buttons(state, p)),
        "master-cue",
    );
    if layout == BridgeControlsLayout::WideRow {
        cue_box = cue_box.grow(1.0).min_h(0.0);
    }

    let controls = super::probe(
        col()
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .px(4.0)
            .py(if stacked { 4.0 } else { 3.0 })
            .gap(if stacked { 8.0 } else { 3.0 })
            .child(inserts_box)
            .child(cue_box),
        "master-controls",
    );
    row()
        .key("master-deck-controls")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_stretch()
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
        .child(deck_volume_fader(state, p, 0))
        .child(el().w(1.0).h_full().fill(p.line))
        .child(controls)
        .child(el().w(1.0).h_full().fill(p.line))
        .child(deck_volume_fader(state, p, 1))
}

/// Zone 4 (1-Deck): the master bus limiter anchor, keeping ceiling and stereo status.
fn limiter_block(p: &Palette, state: &State) -> El {
    let ceiling = state.param(ParamId::LIMITER_CEILING);
    col()
        .w_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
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

fn crossfader(p: &Palette, state: &State, bridge_extra_width: f32) -> El {
    let value = state.param(ParamId::CROSSFADER).clamp(-1.0, 1.0);
    let fraction = (value + 1.0) * 0.5;
    // The slot and auto-fade buttons share the same endpoints.
    let travel = (238.0 + bridge_extra_width * 0.85).min(520.0);
    let slider_h = 20.0f32;
    let track_h = 6.0f32;
    let track_y = (slider_h - track_h) * 0.5;
    let handle_w = 26.0f32;
    let handle_h = 18.0f32;
    let handle_left = fraction * (travel - handle_w);
    let handle_y = (slider_h - handle_h) * 0.5;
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

    let mut slider = el()
        .learn_area(super::learn::selection(state, ParamId::CROSSFADER))
        .key("crossfader")
        .role("slider")
        .label("Crossfader, minus one Deck A to plus one Deck B")
        .focusable(true)
        .size(travel, slider_h)
        .cursor(Cursor::Pointer)
        .on_drag(|state: &mut State, drag: &mut Drag, _| {
            if drag.w > 0.0 {
                let position = (drag.x / drag.w).clamp(0.0, 1.0) * 2.0 - 1.0;
                state.set_param(ParamId::CROSSFADER, position);
            }
        })
        .wheel_param(ParamId::CROSSFADER)
        .on_double_press(|state: &mut State| state.reset_crossfader())
        .child(
            el().absolute(0.0, track_y)
                .size(travel, track_h)
                .radius(1.0)
                .fill(p.well)
                .border(1.0, p.line),
        );
    // Sparse calibration ticks sit just above the slot; the centre detent is twice as wide and
    // runs the full slot height so it stays readable as the cap travels away from centre.
    for step in 0..=6 {
        let x = handle_w * 0.5 + (travel - handle_w) * step as f32 / 6.0;
        let centre = step == 3;
        slider = slider.child(
            el().absolute(x - if centre { 1.0 } else { 0.5 }, track_y - 4.0)
                .size(
                    if centre { 2.0 } else { 1.0 },
                    if centre { 12.0 } else { 4.0 },
                )
                .fill(if centre { p.ink } else { p.muted }),
        );
    }
    slider = slider.child(
        el().absolute(handle_left, handle_y)
            .size(handle_w, handle_h)
            .center()
            .radius(HARDWARE_RADIUS)
            .fill(p.panel_hi)
            .border(1.0, p.muted)
            .child(el().size(2.0, 12.0).fill(p.ink)),
    );

    col()
        .key("crossfader-bridge")
        .w_full()
        .h(62.0)
        .shrink_by(0.0)
        .py(2.0)
        .justify_between()
        .items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
        .child(
            text(readout)
                .key("crossfader-value")
                .font(TextStyle::new(9.0, 650.0).mono().features("'tnum' 1"))
                .color(accent),
        )
        .child(slider)
        .child(
            row()
                .w(travel)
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
                .child(
                    dense_chip(
                        p,
                        "crossfader-curve",
                        if cut { "CUT" } else { "BLEND" },
                        cut,
                        p.amber,
                        |state| state.toggle_crossfader_curve(),
                    )
                    .learn_press(state, ParamId::CROSSFADER_CURVE),
                )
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

/// Share extra height and width between the stereo core and the two equal-width insert modules.
pub(crate) fn master_strip(state: &State, extra_width: f32, extra_height: f32) -> El {
    let p = palette(state.settings.theme);
    let strip_extra_w = extra_width * 0.22;
    let growth = (extra_height * 0.075 + (strip_extra_w * 0.025).min(6.0))
        .min(12.0 + strip_extra_w * 0.14)
        .min(30.0);
    let master_knob = STRIP.master_knob + growth;
    let sizes = MasterSizes {
        center_width: STRIP.center_width.max(master_knob + 14.0),
        meter_height: STRIP.meter_height + (extra_height * 0.39).min(300.0),
        master_knob,
        send_knob: STRIP.send_knob + growth,
        cue_knob: STRIP.cue_knob + growth,
        insert_knob: STRIP.insert_knob
            + (extra_height * 0.12 + (strip_extra_w * 0.03).min(8.0))
                .min(19.0 + strip_extra_w * 0.14)
                .min(34.0),
    };
    panel_col(p)
        .w_full()
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .padding(6.0)
        .gap(7.0)
        .justify_start()
        .child(master_header(state, p))
        .child(master_core(state, p, sizes))
        .child(inserts_tray(state, p, sizes))
        .child(el().grow(1.0).min_h(0.0))
        .child(limiter_block(p, state))
}

/// In the 2-Deck bay, the bridge takes 20% of added width (up to a ceiling); both decks share the rest.
pub(crate) fn console_center(state: &State, extra_width: f32, extra_height: f32) -> El {
    let p = palette(state.settings.theme);
    let bridge_extra_width = (extra_width * 0.20).min(340.0);
    let bridge_w = 270.0 + bridge_extra_width;
    let controls_layout = if bridge_w >= 440.0 && extra_height >= 140.0 {
        BridgeControlsLayout::WideRow
    } else if extra_height >= 200.0 {
        BridgeControlsLayout::TallStacked
    } else {
        BridgeControlsLayout::Compact
    };
    let core_dial_growth = (extra_height * 0.10)
        .min(12.0 + bridge_extra_width * 0.15)
        .min(46.0);
    let master_knob = CONSOLE.master_knob + core_dial_growth;
    let (cue_knob, insert_knob) = match controls_layout {
        BridgeControlsLayout::WideRow => {
            // Four insert dials sit side-by-side (COLOR [SWEEP RES] | GLUE [THRESH MIX]),
            // leaving room for large dials in both the Inserts and Cue boxes.
            let per_insert_w = (bridge_w - 84.0 - 34.0) * 0.25;
            let max_insert_w = (per_insert_w - 28.0).max(36.0);
            let controls_h = 152.0 + extra_height * 0.56 - core_dial_growth;
            let max_dial_h = ((controls_h - 86.0) * 0.5 - 34.0).max(36.0);
            let insert_dial = (CONSOLE.insert_knob + (extra_height * 0.12).min(36.0))
                .min(max_insert_w)
                .min(max_dial_h)
                .min(60.0);
            let cue_dial = (CONSOLE.cue_knob + (extra_height * 0.12).min(34.0))
                .min(max_dial_h)
                .min(64.0);
            (cue_dial, insert_dial)
        }
        BridgeControlsLayout::TallStacked => {
            // On tall-narrow bridges, switch inserts + cue to centered 2×2 + 1×2 stacked knobs.
            let col_half_w = (bridge_w - 84.0 - 30.0) * 0.5;
            let max_dial_w = (col_half_w - 28.0).max(34.0);
            let controls_h = 152.0 + extra_height * 0.56 - core_dial_growth;
            let max_dial_h = ((controls_h - 80.0) / 3.0 - 34.0).max(30.0);
            let max_dial = max_dial_w.min(max_dial_h);
            (
                (CONSOLE.cue_knob + (extra_height * 0.10).min(34.0))
                    .min(max_dial)
                    .min(62.0),
                (CONSOLE.insert_knob + (extra_height * 0.11).min(36.0))
                    .min(max_dial)
                    .min(58.0),
            )
        }
        BridgeControlsLayout::Compact => {
            // Compact inserts and cue boxes share the limited vertical space with the master core.
            // Cap both dial sizes so their labels keep breathing room above each box border even
            // when the inline sampler reduces the deck bay (for example 1360×860). The narrow
            // 270 pt bridge also trims the cue dial so side labels stay inside the box borders.
            let narrow = bridge_w < 300.0;
            let cue_dial = (CONSOLE.cue_knob + (extra_height * 0.12).min(7.0)).min(39.0);
            (
                if narrow { cue_dial - 4.0 } else { cue_dial },
                (CONSOLE.insert_knob + (extra_height * 0.18).min(10.0)).min(34.0),
            )
        }
    };
    let meter_base = if controls_layout == BridgeControlsLayout::Compact {
        CONSOLE.meter_height - 12.0
    } else {
        CONSOLE.meter_height
    };
    let sizes = MasterSizes {
        center_width: CONSOLE.center_width.max(master_knob + 12.0),
        meter_height: meter_base + (extra_height * 0.38).min(280.0),
        master_knob,
        send_knob: CONSOLE.send_knob + core_dial_growth,
        cue_knob,
        insert_knob,
    };
    panel_col(p)
        .key("master-bridge")
        .w(bridge_w)
        .min_w(270.0)
        .shrink_by(0.0)
        .h_full()
        .min_h(0.0)
        .padding(3.0)
        .gap(1.0)
        .child(master_header(state, p))
        .child(master_core(state, p, sizes))
        .child(console_deck_controls(
            state,
            p,
            sizes.insert_knob,
            sizes.cue_knob,
            controls_layout,
        ))
        .child(crossfader(p, state, bridge_extra_width))
}
