//! Deck transport strips, the single-deck front panel and the dual-deck console bay.

use super::actions::choose_deck_track;
use super::controls::{
    MINUS_ICON, PLUS_ICON, chip, compact_knob, dense_chip, dropdown_trigger, icon_momentary_button,
    tiny_button, tiny_button_tx,
};
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_DECK, TYPE_META, TYPE_TIME, TYPE_VALUE, label, palette,
    panel_col,
};
use crate::drop_files::{DropTarget, accepts_folder_or_audio};
use crate::params::ParamId;
use crate::{DropdownId, State};
use rune::{Color, Cursor, Drag, El, TextStyle, col, el, row, text};
use std::path::PathBuf;

/// Hardware waveform columns drawn from the 384-bucket engine overview (three buckets each).
const WAVE_COLUMNS: usize = 128;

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
    el().px(5.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(fill)
        .border(1.0, color.alpha(0.6))
        .child(label(caption, TYPE_META, 800.0, color))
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
    let duration = state.deck_durations[deck];
    let overview = state.deck_overview(deck);
    let inner_height = (height - 4.0).max(2.0);

    // The 384-bucket overview is grouped by max into 128 hardware columns. Played shading and
    // the playhead are live-width overlays, so scrubbing and playback never rebuild the view.
    let mut wave = row()
        .key(format!("deck-{deck}-wave"))
        .w_full()
        .h_full()
        .items_center()
        .gap(0.5);
    for column in 0..WAVE_COLUMNS {
        let value = overview
            .as_ref()
            .map(|buckets| {
                let count = buckets.len();
                let start = column * count / WAVE_COLUMNS;
                let end = ((column + 1) * count / WAVE_COLUMNS).max(start + 1);
                buckets[start.min(count.saturating_sub(1))..end.min(count)]
                    .iter()
                    .copied()
                    .fold(0.0f32, f32::max)
            })
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        wave = wave.child(
            col()
                .key(format!("deck-{deck}-wave-col-{column}"))
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .justify_center()
                .child(el().w_full().h((value * inner_height).max(1.0)).fill(
                    if overview.is_some() {
                        accent.alpha(0.52)
                    } else {
                        p.line
                    },
                )),
        );
    }

    let mut well = el()
        .key(format!("deck-{deck}-progress"))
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
        .clip_y()
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.w > 0.0 {
                state.scrub_deck(deck, (drag.x / drag.w).clamp(0.0, 1.0));
            }
        })
        .child(wave)
        .child(
            el().key(format!("deck-{deck}-wave-center"))
                .pin(Some(1.0), Some((height * 0.5).floor()), Some(1.0), None)
                .h(1.0)
                .fill(p.line.alpha(0.8)),
        );

    if duration > 0.0 {
        let loop_start = f64::from(state.param(ParamId::DECK_LOOP_STARTS[deck]));
        let loop_end = f64::from(state.param(ParamId::DECK_LOOP_ENDS[deck]));
        if loop_end > loop_start + 0.05 {
            let start = (loop_start / duration).clamp(0.0, 1.0) as f32;
            let end = (loop_end / duration).clamp(0.0, 1.0) as f32;
            let span = (end - start).max(0.004);
            let tail = (1.0 - (start + span)).max(0.0);
            well = well.child(
                row()
                    .key(format!("deck-{deck}-wave-loop"))
                    .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                    .items_center()
                    .child(el().grow(start.max(0.0001)))
                    .child(
                        el().h_full()
                            .grow(span)
                            .min_w(1.0)
                            .fill(accent.alpha(0.10))
                            .border_sides([0.0, 1.0, 0.0, 1.0], accent.alpha(0.55)),
                    )
                    .child(el().grow(tail.max(0.0001))),
            );
        }

        let cue = f64::from(state.param(ParamId::DECK_CUE_POINTS[deck]));
        if cue > 0.05 {
            let position = (cue / duration).clamp(0.0, 1.0) as f32;
            well = well.child(
                row()
                    .key(format!("deck-{deck}-wave-cue"))
                    .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                    .items_center()
                    .child(el().grow(position.max(0.0001)))
                    .child(el().w(2.0).h_full().fill(p.amber))
                    .child(el().grow((1.0 - position).max(0.0001))),
            );
        }
    }

    well.child(
        el().key(format!("deck-{deck}-wave-played"))
            .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
            .fill(accent.alpha(0.22))
            .origin(0.0, 0.5)
            .live_w_frac(&state.live_progress[deck])
            .border_sides([0.0, 1.0, 0.0, 0.0], p.ink.alpha(0.85)),
    )
}

fn time_readout(p: &Palette, value: &rune::LiveText, width: f32, color: Color) -> El {
    el().w(width)
        .px(4.0)
        .py(1.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            text(value.get().to_string())
                .font(TextStyle::new(TYPE_TIME, 600.0).mono().features("'tnum' 1"))
                .color(color)
                .live_text(value),
        )
}

fn progress_row(state: &State, deck: usize, accent: Color, compact: bool) -> El {
    let p = palette(state.settings.theme);
    let width = if compact { 42.0 } else { 48.0 };
    let remaining_width = if compact { 52.0 } else { 58.0 };
    let warning = state.deck_time_warning[deck];
    let mut remaining = time_readout(
        p,
        &state.live_remaining[deck],
        remaining_width,
        if warning { p.red } else { p.muted },
    );
    if warning {
        // The readout turns amber/red at the threshold and pulses via a live opacity binding,
        // so the warning animates without a view rebuild.
        remaining = remaining
            .fill(p.amber.alpha(0.10))
            .border(1.0, p.amber)
            .live_opacity(&state.live_time_warning[deck]);
    }
    row()
        .w_full()
        .items_center()
        .gap(if compact { 4.0 } else { 6.0 })
        .child(time_readout(p, &state.live_elapsed[deck], width, p.ink))
        .child(progress_bar(
            state,
            deck,
            accent,
            if compact { 40.0 } else { 36.0 },
        ))
        .child(remaining)
}

fn transport_buttons(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    let playing = state.deck_playing[deck];
    let looping = state.params.get_bool(ParamId::DECK_LOOPS[deck]);
    let ab = state.params.get_bool(ParamId::DECK_LOOP_ABS[deck]);

    row()
        .gap(2.0)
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
            format!("deck-{deck}-rwd"),
            "RWD",
            state.deck_backspinning[deck],
            accent,
            move |state| state.trigger_backspin(deck),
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
    // Buttons first, caption below: the +/- pair lands on the dial band while the caption
    // falls where the knobs print their value lines.
    col()
        .gap(1.0)
        .items_center()
        .child(
            row()
                .gap(2.0)
                .items_center()
                .child(icon_momentary_button(
                    p,
                    format!("deck-{deck}-nudge-down"),
                    "Nudge down",
                    &MINUS_ICON,
                    nudge < -0.05,
                    accent,
                    move |state, active| state.set_nudge(deck, -1, active),
                ))
                .child(icon_momentary_button(
                    p,
                    format!("deck-{deck}-nudge-up"),
                    "Nudge up",
                    &PLUS_ICON,
                    nudge > 0.05,
                    accent,
                    move |state, active| state.set_nudge(deck, 1, active),
                )),
        )
        .child(label("NUDGE", TYPE_META, 750.0, p.dim))
}

fn knob_group(state: &State, deck: usize, accent: Color, size: f32) -> El {
    let p = palette(state.settings.theme);
    row()
        .items_start()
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

/// Opens the crate drawer on this deck so LOAD pulls from the right crate.
fn crate_button(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    let open = state.crate_open && state.active_crate_deck() == deck;
    dense_chip(
        p,
        format!("deck-{deck}-crate"),
        "CRATE",
        open,
        accent,
        move |state| state.toggle_crate(deck),
    )
}

/// A crisp FILE | LIVE segmented toggle. The active side uses the deck LED.
fn source_toggle(p: &Palette, state: &State, deck: usize, accent: Color) -> El {
    let live = state.deck_source_live(deck);
    row()
        .gap(1.0)
        .items_center()
        .child(dense_chip(
            p,
            format!("deck-{deck}-source-file"),
            "FILE",
            !live,
            accent,
            move |state| state.set_deck_source(deck, false),
        ))
        .child(dense_chip(
            p,
            format!("deck-{deck}-source-live"),
            "LIVE",
            live,
            accent,
            move |state| state.set_deck_source(deck, true),
        ))
}

/// A compact UR/OR counter in a recessed well, matching the file time readouts.
fn live_stats_readout(state: &State, deck: usize, width: f32, color: Color) -> El {
    let p = palette(state.settings.theme);
    el().w(width)
        .px(5.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            text("UR 0 · OR 0")
                .key(format!("deck-{deck}-input-stats"))
                .font(
                    TextStyle::new(TYPE_VALUE, 700.0)
                        .mono()
                        .features("'tnum' 1"),
                )
                .color(color)
                .w(width - 10.0)
                .live_text(&state.live_input_stats[deck]),
        )
}

/// The live source readout that replaces the file seek/progress row on a deck.
fn live_input_row(state: &State, deck: usize, accent: Color, compact: bool) -> El {
    let p = palette(state.settings.theme);
    row()
        .w_full()
        .h(28.0)
        .items_center()
        .gap(if compact { 4.0 } else { 7.0 })
        .child(label("IN", TYPE_META, 800.0, p.dim))
        .child(dropdown_trigger(
            state,
            p,
            DropdownId::DeckInput(deck),
            accent,
            if compact { 118.0 } else { 178.0 },
        ))
        .child(live_stats_readout(
            state,
            deck,
            if compact { 150.0 } else { 176.0 },
            accent,
        ))
        .child(
            label(
                state.deck_input_status[deck].as_str(),
                TYPE_META,
                500.0,
                p.dim,
            )
            .key(format!("deck-{deck}-input-status"))
            .truncate()
            .grow(1.0)
            .min_w(0.0),
        )
}

fn deck_identity(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    row()
        .w_full()
        .items_center()
        .gap(5.0)
        .child(el().w(3.0).h(16.0).fill(accent))
        .child(label(
            if deck == 0 { "DECK A" } else { "DECK B" },
            TYPE_DECK,
            850.0,
            accent,
        ))
        .child(
            label(
                deck_name(state, deck),
                TYPE_VALUE,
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
        .child(crate_button(state, deck, accent))
        .child(pfl_toggle(p, state, deck, accent))
        .child(source_toggle(p, state, deck, accent))
        .child(load_button(p, deck))
}

fn deck_transport(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let accent = deck_accent(p, deck);
    let readout = if state.deck_source_live(deck) {
        live_input_row(state, deck, accent, true)
    } else {
        progress_row(state, deck, accent, true)
    };
    panel_col(p)
        .w_full()
        .padding(6.0)
        .gap(3.0)
        .child(deck_identity(state, deck, accent))
        .child(readout)
        .child(
            row()
                .w_full()
                .items_start()
                .gap(6.0)
                .pt(2.0)
                .child(transport_buttons(state, deck, accent))
                .child(el().grow(1.0))
                .child(knob_group(state, deck, accent, 28.0)),
        )
}

fn single_identity(state: &State, accent: Color) -> El {
    let p = palette(state.settings.theme);
    col()
        .w(236.0)
        .min_w(220.0)
        .gap(2.0)
        .justify_center()
        .child(
            row()
                .gap(5.0)
                .items_center()
                .child(el().w(3.0).h(16.0).fill(accent))
                .child(label("DECK A", TYPE_DECK, 850.0, accent))
                .child(label("TRANSPORT", TYPE_META, 750.0, p.dim))
                .child(deck_status_badge(p, state, 0, accent)),
        )
        .child(
            label(
                deck_name(state, 0),
                TYPE_VALUE,
                600.0,
                if state.deck_names[0].is_empty() {
                    p.dim
                } else {
                    p.ink
                },
            )
            .truncate()
            .max_w(228.0),
        )
        .child(
            row()
                .gap(3.0)
                .items_center()
                .child(crate_button(state, 0, accent))
                .child(pfl_toggle(p, state, 0, accent))
                .child(source_toggle(p, state, 0, accent))
                .child(load_button(p, 0)),
        )
}

/// One deck's whole column is the drop target, so a drag anywhere over the transport or its
/// isolator lands on that deck. A 2 pt accent ring marks the target while a drag is over it.
fn deck_column(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let accent = deck_accent(p, deck);
    let drop_hover = state.drag_hover_target(DropTarget::Deck(deck));
    col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(6.0)
        .padding(1.0)
        .radius(HARDWARE_RADIUS)
        .border(
            1.0,
            if drop_hover {
                accent
            } else {
                Color::TRANSPARENT
            },
        )
        .accepts_drag(|_: &State, paths: &[PathBuf]| {
            paths.iter().any(|path| accepts_folder_or_audio(path))
        })
        .on_drop_files(
            move |state: &mut State, paths: &[PathBuf], _: &mut rune::Tx| {
                state.handle_file_drop(DropTarget::Deck(deck), paths);
            },
        )
        .on_drop_rejected(
            move |state: &mut State, paths: &[PathBuf], _: &mut rune::Tx| {
                state.handle_rejected_drop(DropTarget::Deck(deck), paths);
            },
        )
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut rune::Tx| {
            state.set_drag_hover(DropTarget::Deck(deck), over);
        })
        .child(deck_transport(state, deck))
        .child(super::panels::deck_isolator(state, deck))
}

/// Full-width Deck A transport strip for the single-deck preamp. The strip itself is the deck
/// drop target so a drop over its readout, transport or knobs loads Deck A.
pub(crate) fn single_deck_strip(state: &State) -> El {
    let p = palette(state.settings.theme);
    let accent = p.deck_a;
    let drop_hover = state.drag_hover_target(DropTarget::Deck(0));
    let readout = if state.deck_source_live(0) {
        live_input_row(state, 0, accent, false)
    } else {
        progress_row(state, 0, accent, false)
    };
    panel_col(p)
        .w_full()
        .h(86.0)
        .padding(7.0)
        .gap(8.0)
        .fill(if drop_hover { p.control_hover } else { p.panel })
        .border(
            if drop_hover { 2.0 } else { 1.0 },
            if drop_hover { accent } else { p.line },
        )
        .accepts_drag(|_: &State, paths: &[PathBuf]| {
            paths.iter().any(|path| accepts_folder_or_audio(path))
        })
        .on_drop_files(
            move |state: &mut State, paths: &[PathBuf], _: &mut rune::Tx| {
                state.handle_file_drop(DropTarget::Deck(0), paths);
            },
        )
        .on_drop_rejected(
            move |state: &mut State, paths: &[PathBuf], _: &mut rune::Tx| {
                state.handle_rejected_drop(DropTarget::Deck(0), paths);
            },
        )
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut rune::Tx| {
            state.set_drag_hover(DropTarget::Deck(0), over);
        })
        .child(
            row()
                .w_full()
                .h_full()
                .items_center()
                .gap(8.0)
                .child(single_identity(state, accent))
                .child(el().w(1.0).h(48.0).fill(p.line))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(5.0)
                        .justify_center()
                        .child(readout)
                        .child(transport_buttons(state, 0, accent)),
                )
                .child(el().w(1.0).h(48.0).fill(p.line))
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
