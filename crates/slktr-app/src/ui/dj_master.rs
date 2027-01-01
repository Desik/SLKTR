//! Unified center master module: a compact, divider-free five-slice strip with switchable
//! `FX | ISO` Deck A/B side columns flanking the L/R clip meters, top-center GR readout/ladder,
//! the master/phones/mic/cue-mix knobs, and the inline headphone cue pills at the bottom.

use super::controls::{KnobLayout, knob, master_channel_meter, stacked_compact_knob};
use super::learn::{KeyModeControl, LearnControl};
use super::theme::{HARDWARE_RADIUS, Palette, TYPE_META, label, panel_col};
use super::tooltip::TooltipExt;
use crate::held::HeldControl;
use crate::midi::mapping::MidiAction;
use crate::params::{IsolatorMode, ParamId};
use crate::preset::LayoutMode;
use crate::{MasterSideMode, State};
use rune::{Color, Cursor, Drag, El, Phase, TextStyle, col, el, row, text};
use slktr_core::actions::ActionId;
use slktr_core::i18n::TextKey;
use slktr_core::tooltips::TooltipId;
use slktr_ui::button::{TextButton, TextButtonColors, fx_hold_paddle_face, text_button};

/// Fixed outer width of the unified master module, matched by the lower COLOR/GLUE bay.
pub(super) const PANEL_WIDTH: f32 = 292.0;
/// Fixed width of each deck side column.
const SIDE_COLUMN_WIDTH: f32 = 60.0;
/// Fixed width of the center master column.
const CENTER_COLUMN_WIDTH: f32 = 92.0;
/// Slot width for the four center knobs.
const CENTER_KNOB_SLOT_WIDTH: f32 = 72.0;
/// Dial diameter for all four center knobs in the tall Master panel (+20% for Phase 8 polish).
const CENTER_DIAL_SIZE: f32 = 33.0;
/// Dial diameter for all four side-column knobs in both FX and ISO modes (+20% for Phase 8).
const SIDE_DIAL_SIZE: f32 = 36.0;
/// Enlarged width of each vertical LED channel meter bar.
pub(super) const METER_WIDTH: f32 = 14.0;
/// Horizontal GR ladder geometry in the top-center readout chip.
const GR_BAR_W: f32 = 76.0;
const GR_BAR_H: f32 = 5.0;
/// Micro pill geometry shared by cue and FX toggle controls.
const CUE_PILL_H: f32 = 15.0;
const MICRO_PILL_FONT: f32 = 7.5;
/// Dim factor applied to the Deck B side column in single-deck mode.
const INACTIVE_DECK_OPACITY: f32 = 0.45;

/// Element keys and band indices for the ISO column, lowest band first. Keys stay tied to the
/// band, so a band keeps its key when the isolator mode renames it.
const ISOLATOR_KEYS: [&str; 4] = ["sub", "low", "mid", "high"];

fn micro_pill<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    height: f32,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    text_button(
        TextButton {
            height: Some(height),
            min_height: Some(height),
            pad_x: 3.0,
            font: MICRO_PILL_FONT,
            weight: 800.0,
            checked: Some(active),
            ..TextButton::new(key, caption)
        },
        TextButtonColors::solid(p, active, accent),
    )
    .on_press(move |state: &mut State| on_press(state))
}

/// Classic hardware paddle-style momentary FX HOLD button with top LED lamp bar.
fn fx_hold_paddle(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    fx_hold_paddle_face(
        p,
        format!("dj-master-deck-{deck}-hold"),
        if deck == 0 {
            TextKey::MixerDeckAFxHoldMomentary.text(state.settings.locale)
        } else {
            TextKey::MixerDeckBFxHoldMomentary.text(state.settings.locale)
        },
        state.fx_hold_active(deck),
        accent,
    )
    .tooltip(TooltipId::MixerChannelFxPunch)
    .on_drag(
        move |state: &mut State, drag: &mut Drag, _| match drag.phase {
            Phase::Down => state.hold_with_pointer(HeldControl::FxHold(deck), true),
            Phase::Up => state.hold_with_pointer(HeldControl::FxHold(deck), false),
            Phase::Move => {}
        },
    )
    .learn_face(super::learn::selection(state, MidiAction::DeckFxHold(deck)))
    .key_mode_press(state, ActionId::DeckFxHold(deck as u8))
}

/// Classic hardware `A [FX] ON` / `B [FX] ON` toggle with the paddle-style `HOLD` button
/// directly underneath it.
fn side_column_header(state: &State, p: &Palette, deck: usize) -> El {
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let fx_id = ParamId::DECK_FX_ENABLED[deck];
    let enabled = state.params.get_bool(fx_id);

    let fx_badge = text_button(
        TextButton {
            label: if deck == 0 {
                TextKey::MixerDeckAFx.text(state.settings.locale)
            } else {
                TextKey::MixerDeckBFx.text(state.settings.locale)
            }
            .to_owned(),
            width: Some(22.0),
            height: Some(20.0),
            font: 9.5,
            weight: 800.0,
            checked: Some(enabled),
            ..TextButton::new(format!("dj-master-deck-{deck}-fx"), "FX")
        },
        TextButtonColors::solid(p, enabled, accent),
    )
    .tooltip(TooltipId::MixerChannelFxSend)
    .on_press(move |state: &mut State| state.toggle_param(fx_id))
    .learn_press(state, fx_id);

    let fx_row = row()
        .w_full()
        .items_center()
        .gap(3.0)
        .child(col().grow(1.0).min_w(0.0).items_end().child(label(
            if deck == 0 { "A" } else { "B" },
            9.5,
            800.0,
            accent,
        )))
        .child(fx_badge)
        .child(
            col().grow(1.0).min_w(0.0).items_start().child(label(
                if enabled {
                    TextKey::CommonSwitchOn
                } else {
                    TextKey::CommonSwitchOff
                }
                .text(state.settings.locale),
                9.0,
                800.0,
                if enabled { accent } else { p.dim },
            )),
        );

    col()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(fx_row)
        .child(fx_hold_paddle(state, p, deck, accent))
}

fn side_column(state: &State, p: &Palette, deck: usize) -> El {
    let deck_key = if deck == 0 { "a" } else { "b" };
    let knobs = match state.master_side_mode(deck) {
        MasterSideMode::Fx => col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .items_center()
            .justify_between()
            .child(stacked_compact_knob(
                state,
                format!("dj-master-deck-{deck_key}-echo"),
                "ECHO",
                ParamId::DECK_ECHO_SENDS[deck],
                p.green,
                SIDE_DIAL_SIZE,
                SIDE_COLUMN_WIDTH,
            ))
            .child(stacked_compact_knob(
                state,
                format!("dj-master-deck-{deck_key}-verb"),
                "VERB",
                ParamId::DECK_REVERB_SENDS[deck],
                p.violet,
                SIDE_DIAL_SIZE,
                SIDE_COLUMN_WIDTH,
            ))
            .child(stacked_compact_knob(
                state,
                format!("dj-master-deck-{deck_key}-filter"),
                "FILTER",
                ParamId::DECK_FILTERS[deck],
                p.amber,
                SIDE_DIAL_SIZE,
                SIDE_COLUMN_WIDTH,
            ))
            .child(stacked_compact_knob(
                state,
                format!("dj-master-deck-{deck_key}-res"),
                "RES",
                ParamId::DECK_RESONANCES[deck],
                p.amber,
                SIDE_DIAL_SIZE,
                SIDE_COLUMN_WIDTH,
            )),
        MasterSideMode::Iso => {
            let mode = state.params.isolator_mode();
            let mut column = col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .justify_between();
            // Highest band first: HIGH/TOPS, then the middle bands, then LOW/SUB.
            for index in [3, 2, 1, 0] {
                if !mode.control_bands().contains(&index) {
                    continue;
                }
                column = column.child(stacked_compact_knob(
                    state,
                    format!("dj-master-deck-{deck_key}-{}", ISOLATOR_KEYS[index]),
                    mode.band_label(index),
                    ParamId::BAND_GAINS[deck][index],
                    p.band_colors[index],
                    SIDE_DIAL_SIZE,
                    SIDE_COLUMN_WIDTH,
                ));
            }
            if mode == IsolatorMode::Standard {
                column = column.child(stacked_compact_knob(
                    state,
                    format!("dj-master-deck-{deck_key}-filter"),
                    "FILTER",
                    ParamId::DECK_FILTERS[deck],
                    p.amber,
                    SIDE_DIAL_SIZE,
                    SIDE_COLUMN_WIDTH,
                ));
            }
            column
        }
    };

    col()
        .w(SIDE_COLUMN_WIDTH)
        .min_w(SIDE_COLUMN_WIDTH)
        .shrink_by(0.0)
        .h_full()
        .items_center()
        .gap(10.0)
        .pb(2.0)
        .child(side_column_header(state, p, deck))
        .child(knobs)
}

/// Top-center `MASTER` label + gain-reduction readout and live segmented GR bar, flanked by L/R CLIP LEDs.
fn gr_strip(state: &State, p: &Palette) -> El {
    col()
        .key("dj-master-gr")
        .h(42.0)
        .justify_between()
        .w_full()
        .gap(1.0)
        .items_center()
        .child(label("MASTER", TYPE_META, 800.0, p.ink))
        .child(
            col()
                .w_full()
                .px(4.0)
                .py(2.0)
                .gap(2.0)
                .items_center()
                .radius(HARDWARE_RADIUS)
                .fill(p.well)
                .border(1.0, p.line)
                .child(
                    text(state.live_gr.get().to_string())
                        .key("dj-master-gr-text")
                        .font(
                            TextStyle::new(TYPE_META - 0.5, 500.0)
                                .mono()
                                .features("'tnum' 1"),
                        )
                        .color(p.muted)
                        .live_text(&state.live_gr),
                )
                .child(
                    row()
                        .w(GR_BAR_W)
                        .h(GR_BAR_H)
                        .gap(1.0)
                        .children((0..24).map(|i| {
                            let distance = if i < 12 { 11 - i } else { i - 12 };
                            let color = match distance {
                                0..=5 => p.green,
                                6..=9 => p.amber,
                                _ => p.red,
                            };
                            el().grow(1.0).h_full().fill(p.panel_hi).child(
                                el().w_full()
                                    .h_full()
                                    .fill(color)
                                    .live_opacity(&state.live_gr_cells[distance]),
                            )
                        }))
                        .key("dj-master-gr-meter"),
                ),
        )
}

/// The limiter's own reduction, as a thin top-down bar beside the right master meter. It stays
/// dark until the limiter works.
fn limiter_gr(state: &State, p: &Palette) -> El {
    col()
        .key("dj-master-limiter-gr")
        .w(10.0)
        .items_center()
        .gap(1.0)
        .children(
            state
                .live_limiter_cells
                .iter()
                .enumerate()
                .map(|(i, cell)| {
                    let color = if i < 4 { p.amber } else { p.red };
                    el().w(4.0)
                        .h(4.0)
                        .fill(p.well)
                        .child(el().w_full().h_full().fill(color).live_opacity(cell))
                }),
        )
        .child(label("LIM", 6.5, 800.0, p.dim))
        .child(label("GR", 6.5, 800.0, p.dim))
        .tooltip(TooltipId::MixerLimiterGr)
}

fn phones(state: &State, p: &Palette, d: usize) -> El {
    let id = ParamId::DECK_MONITOR_CUES[d];
    let on = state.params.get_bool(id);
    let accent = if d == 0 { p.deck_a } else { p.deck_b };
    el().key(if d == 0 {
        "dj-master-cue-a"
    } else {
        "dj-master-cue-b"
    })
    .role("button")
    .label(if d == 0 {
        TextKey::MixerCueDeckA.text(state.settings.locale)
    } else {
        TextKey::MixerCueDeckB.text(state.settings.locale)
    })
    .tooltip(TooltipId::MixerChannelCue)
    .checked(on)
    .focusable(true)
    .cursor(Cursor::Pointer)
    .hover_border(p.control_hover_line)
    .size(21., 21.)
    .center()
    .radius(HARDWARE_RADIUS)
    .fill(p.panel_hi)
    .border(1., p.line)
    .child(
        rune::icon(&super::icons::HEADPHONES, super::theme::ICON_LG).color(if on {
            accent
        } else {
            p.dim
        }),
    )
    .on_press(move |s: &mut State| s.toggle_headphone_cue(d))
    .learn_press(state, id)
    .key_mode_press(state, ActionId::DeckCueMonitor(d as u8))
}
fn cue_pills(state: &State, p: &Palette) -> El {
    row().w_full().justify_center().child(
        micro_pill(
            p,
            "dj-master-cue-split",
            "SPLIT",
            state.params.get_bool(ParamId::CUE_SPLIT_MONO),
            p.amber,
            CUE_PILL_H,
            State::toggle_cue_split_saved,
        )
        .label(TextKey::MixerSplitCue.text(state.settings.locale))
        .tooltip(TooltipId::MixerSplitCue)
        .w(44.)
        .learn_press(state, ParamId::CUE_SPLIT_MONO)
        .key_mode_press(state, ActionId::ToggleSplitCue),
    )
}

fn center_column(state: &State, p: &Palette) -> El {
    let control = |key: &'static str, caption: &'static str, id, accent| {
        knob(
            state,
            key,
            caption,
            id,
            accent,
            CENTER_DIAL_SIZE,
            KnobLayout::StackedCompact(CENTER_KNOB_SLOT_WIDTH, CENTER_DIAL_SIZE),
        )
    };
    let cue_row = col()
        .w_full()
        .items_center()
        .child(control(
            "dj-master-cue-mix",
            "CUE MIX",
            ParamId::CUE_MIX,
            p.amber,
        ))
        .child(phones(state, p, 0).absolute(3.0, 4.5))
        .child(phones(state, p, 1).absolute(68.0, 4.5))
        .child(
            el().w(21.0)
                .center()
                .inert()
                .child(label("CUE", 7.5, 700.0, p.dim))
                .absolute(3.0, 27.5),
        )
        .child(
            el().w(21.0)
                .center()
                .inert()
                .child(label("MST", 7.5, 700.0, p.dim))
                .absolute(68.0, 27.5),
        );
    col()
        .w(CENTER_COLUMN_WIDTH)
        .min_w(CENTER_COLUMN_WIDTH)
        .shrink_by(0.0)
        .h_full()
        .items_center()
        .child(gr_strip(state, p))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .justify_between()
                .pt(4.0)
                .pb(2.0)
                .child(control(
                    "dj-master-gain",
                    "MASTER",
                    ParamId::MASTER_GAIN,
                    p.green,
                ))
                .child(control(
                    "dj-master-mic",
                    "MIC",
                    ParamId::MIC_GAIN_DB,
                    p.violet,
                ))
                .child(control(
                    "dj-phones-level",
                    "PHONES",
                    ParamId::PHONES_LEVEL,
                    p.amber,
                ))
                .child(cue_row)
                .child(limiter_gr(state, p).absolute(81.0, 4.0)),
        )
        .child(cue_pills(state, p))
}

/// Unified center master module shared by Selector and DJ Mode: compact five-slice strip with no
/// internal header, no crossfader and no column dividers. Each side column switches independently
/// via the header `FX | ISO` toggle between `FX` (ECHO / VERB / FILTER / RES) and `ISO`
/// (the current mode's isolator bands, plus FILTER in the fourth slot in Standard mode).
pub(crate) fn dj_master_panel(state: &State) -> El {
    let p = &state.active_palette;
    let single_deck = state.settings.layout == LayoutMode::SingleDeck;
    let width = if single_deck {
        super::single_master_width(state.window_size()[0])
    } else {
        PANEL_WIDTH
    };
    let left_col = if single_deck && state.visible_single_deck != 0 {
        side_column(state, p, 0)
            .disabled(true)
            .inert()
            .opacity(INACTIVE_DECK_OPACITY)
    } else {
        side_column(state, p, 0)
    };
    let right_col = if single_deck && state.visible_single_deck != 1 {
        side_column(state, p, 1)
            .disabled(true)
            .inert()
            .opacity(INACTIVE_DECK_OPACITY)
    } else {
        side_column(state, p, 1)
    };
    panel_col(p)
        .key("dj-master")
        .w(width)
        .min_w(width)
        .shrink_by(0.0)
        .h_full()
        .min_h(0.0)
        .padding(0.0)
        .child(
            row()
                .w_full()
                .h_full()
                .px(6.0)
                .pt(8.0)
                .pb(6.0)
                .gap(if width < PANEL_WIDTH { 0. } else { 4. })
                .items_stretch()
                .justify_between()
                .child(left_col)
                .child(master_channel_meter(state, 0, METER_WIDTH).pt(3.0))
                .child(center_column(state, p))
                .child(master_channel_meter(state, 1, METER_WIDTH).pt(3.0))
                .child(right_col),
        )
}
