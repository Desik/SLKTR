//! Deck transport strips, the single-deck front panel and the dual-deck console bay.

use super::actions::choose_deck_track;
use super::controls::{
    chip, compact_knob, dense_chip, momentary_button, tiny_button, tiny_button_tx,
};
use super::theme::{HARDWARE_RADIUS, Palette, label, palette, panel_col};
use crate::State;
use crate::params::ParamId;
use rune::{Color, Cursor, Drag, El, TextStyle, col, el, row, text};

fn deck_accent(p: &Palette, deck: usize) -> Color {
    if deck == 0 { p.deck_a } else { p.deck_b }
}

fn deck_name(state: &State, deck: usize) -> &str {
    let name = state.deck_names[deck].as_str();
    if name.is_empty() || name == "No track loaded" {
        "NO TRACK"
    } else {
        name
    }
}

fn badge(caption: &'static str, fill: Color, color: Color) -> El {
    el().px(4.0)
        .py(1.0)
        .radius(HARDWARE_RADIUS)
        .fill(fill)
        .border(1.0, color.alpha(0.6))
        .child(label(caption, 5.8, 800.0, color))
}

fn deck_status_badge(p: &Palette, state: &State, deck: usize, accent: Color) -> El {
    if state.deck_loading[deck] {
        badge("LOADING", p.panel_hi, p.amber)
    } else if state.deck_is_demo[deck] {
        badge("DEMO", p.panel_hi, p.muted)
    } else if state.params.get_bool(ParamId::DECK_MONITOR_CUES[deck]) {
        badge("PFL", accent, p.bg)
    } else {
        el().size(0.0, 0.0)
    }
}

fn progress_bar(state: &State, deck: usize, accent: Color, height: f32) -> El {
    let p = palette(state.settings.theme);
    el().key(format!("deck-{deck}-progress"))
        .role("slider")
        .label(format!(
            "Deck {} position",
            if deck == 0 { "A" } else { "B" }
        ))
        .focusable(true)
        .grow(1.0)
        .min_w(60.0)
        .h(height)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.w > 0.0 {
                state.seek_fraction(deck, (drag.x / drag.w).clamp(0.0, 1.0));
            }
        })
        .child(
            el().h_full()
                .w_full()
                .fill(accent)
                .origin(0.0, 0.5)
                .live_w_frac(&state.live_progress[deck]),
        )
}

fn time_readout(p: &Palette, value: &rune::LiveText, width: f32, color: Color, size: f32) -> El {
    el().w(width)
        .px(4.0)
        .py(1.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            text(value.get().to_string())
                .font(TextStyle::new(size, 600.0).mono().features("'tnum' 1"))
                .color(color)
                .live_text(value),
        )
}

fn progress_row(state: &State, deck: usize, accent: Color, compact: bool) -> El {
    let p = palette(state.settings.theme);
    let size = if compact { 7.2 } else { 8.6 };
    let width = if compact { 36.0 } else { 42.0 };
    let remaining_width = if compact { 40.0 } else { 46.0 };
    row()
        .w_full()
        .items_center()
        .gap(if compact { 4.0 } else { 6.0 })
        .child(time_readout(
            p,
            &state.live_elapsed[deck],
            width,
            p.ink,
            size,
        ))
        .child(progress_bar(
            state,
            deck,
            accent,
            if compact { 16.0 } else { 20.0 },
        ))
        .child(time_readout(
            p,
            &state.live_remaining[deck],
            remaining_width,
            p.muted,
            size,
        ))
}

fn transport_buttons(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    let playing = state.deck_playing[deck];
    let looping = state.params.get_bool(ParamId::DECK_LOOPS[deck]);
    let ab = state.params.get_bool(ParamId::DECK_LOOP_ABS[deck]);

    row()
        .gap(3.0)
        .items_center()
        .child(chip(
            p,
            format!("deck-{deck}-play"),
            if playing { "PAUSE" } else { "PLAY" },
            playing,
            accent,
            move |state| state.toggle_play(deck),
        ))
        .child(dense_chip(
            p,
            format!("deck-{deck}-cue-jump"),
            "CUE",
            false,
            p.amber,
            move |state| state.jump_to_cue(deck),
        ))
        .child(dense_chip(
            p,
            format!("deck-{deck}-cue-set"),
            "SET CUE",
            false,
            p.amber,
            move |state| state.set_cue(deck),
        ))
        .child(dense_chip(
            p,
            format!("deck-{deck}-loop"),
            "LOOP",
            looping,
            accent,
            move |state| state.toggle_deck_loop(deck),
        ))
        .child(dense_chip(
            p,
            format!("deck-{deck}-loop-a"),
            "A",
            false,
            accent,
            move |state| state.set_loop_a(deck),
        ))
        .child(dense_chip(
            p,
            format!("deck-{deck}-loop-b"),
            "B",
            false,
            accent,
            move |state| state.set_loop_b(deck),
        ))
        .child(dense_chip(
            p,
            format!("deck-{deck}-loop-ab"),
            "A/B",
            ab,
            accent,
            move |state| state.toggle_loop_ab(deck),
        ))
}

fn nudge_group(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    let nudge = state.param(ParamId::DECK_NUDGES[deck]);
    col()
        .gap(1.0)
        .items_center()
        .child(label("NUDGE", 5.4, 750.0, p.dim))
        .child(
            row()
                .gap(2.0)
                .items_center()
                .child(momentary_button(
                    p,
                    format!("deck-{deck}-nudge-down"),
                    "-",
                    nudge < -0.05,
                    accent,
                    move |state, active| state.set_nudge(deck, -1, active),
                ))
                .child(momentary_button(
                    p,
                    format!("deck-{deck}-nudge-up"),
                    "+",
                    nudge > 0.05,
                    accent,
                    move |state, active| state.set_nudge(deck, 1, active),
                )),
        )
}

fn knob_group(state: &State, deck: usize, accent: Color, size: f32) -> El {
    let p = palette(state.settings.theme);
    row()
        .items_end()
        .gap(4.0)
        .child(compact_knob(
            state,
            format!("deck-{deck}-gain"),
            "GAIN",
            ParamId::DECK_GAINS[deck],
            accent,
            size,
        ))
        .child(compact_knob(
            state,
            format!("deck-{deck}-pitch"),
            "PITCH",
            ParamId::DECK_PITCHES[deck],
            p.amber,
            size,
        ))
        .child(nudge_group(state, deck, accent))
}

fn pfl_toggle(p: &Palette, state: &State, deck: usize, accent: Color) -> El {
    let cue = state.params.get_bool(ParamId::DECK_MONITOR_CUES[deck]);
    tiny_button(
        p,
        format!("deck-{deck}-pfl"),
        "PFL",
        cue,
        accent,
        move |state| state.toggle_headphone_cue(deck),
    )
}

fn load_button(p: &Palette, deck: usize) -> El {
    tiny_button_tx(
        p,
        format!("deck-{deck}-load"),
        "LOAD",
        false,
        if deck == 0 { p.deck_a } else { p.deck_b },
        move |_, tx| choose_deck_track(tx, deck),
    )
}

fn deck_identity(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    row()
        .w_full()
        .items_center()
        .gap(5.0)
        .child(el().w(3.0).h(13.0).fill(accent))
        .child(label(
            if deck == 0 { "DECK A" } else { "DECK B" },
            12.0,
            850.0,
            accent,
        ))
        .child(
            label(
                deck_name(state, deck),
                9.0,
                600.0,
                if state.deck_names[deck].is_empty() {
                    p.dim
                } else {
                    p.ink
                },
            )
            .truncate()
            .grow(1.0)
            .min_w(0.0),
        )
        .child(deck_status_badge(p, state, deck, accent))
        .child(pfl_toggle(p, state, deck, accent))
        .child(load_button(p, deck))
}

fn deck_transport(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let accent = deck_accent(p, deck);
    panel_col(p)
        .w_full()
        .padding(8.0)
        .gap(4.0)
        .child(deck_identity(state, deck, accent))
        .child(progress_row(state, deck, accent, true))
        .child(
            row()
                .w_full()
                .items_end()
                .gap(6.0)
                .child(transport_buttons(state, deck, accent))
                .child(el().grow(1.0))
                .child(knob_group(state, deck, accent, 32.0)),
        )
}

fn single_identity(state: &State, accent: Color) -> El {
    let p = palette(state.settings.theme);
    col()
        .w(168.0)
        .min_w(150.0)
        .gap(2.0)
        .justify_center()
        .child(
            row()
                .gap(5.0)
                .items_center()
                .child(el().w(3.0).h(14.0).fill(accent))
                .child(label("DECK A", 13.0, 850.0, accent))
                .child(label("TRANSPORT", 6.0, 750.0, p.dim))
                .child(deck_status_badge(p, state, 0, accent)),
        )
        .child(
            label(
                deck_name(state, 0),
                9.0,
                600.0,
                if state.deck_names[0].is_empty() {
                    p.dim
                } else {
                    p.ink
                },
            )
            .truncate()
            .max_w(160.0),
        )
        .child(
            row()
                .gap(3.0)
                .items_center()
                .child(pfl_toggle(p, state, 0, accent))
                .child(load_button(p, 0)),
        )
}

fn deck_column(state: &State, deck: usize) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(6.0)
        .child(deck_transport(state, deck))
        .child(super::panels::deck_isolator(state, deck))
}

/// Full-width Deck A transport strip for the single-deck preamp.
pub(crate) fn single_deck_strip(state: &State) -> El {
    let p = palette(state.settings.theme);
    let accent = p.deck_a;
    panel_col(p).w_full().h(76.0).padding(7.0).gap(8.0).child(
        row()
            .w_full()
            .h_full()
            .items_center()
            .gap(8.0)
            .child(single_identity(state, accent))
            .child(el().w(1.0).h(44.0).fill(p.line))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(5.0)
                    .justify_center()
                    .child(progress_row(state, 0, accent, false))
                    .child(transport_buttons(state, 0, accent)),
            )
            .child(el().w(1.0).h(44.0).fill(p.line))
            .child(knob_group(state, 0, accent, 38.0)),
    )
}

/// The entire 2-Deck main bay: Deck A, the centre master/cue/crossfader bridge and Deck B.
pub(crate) fn dual_console_bay(state: &State) -> El {
    row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(deck_column(state, 0))
        .child(super::master::console_center(state))
        .child(deck_column(state, 1))
}
