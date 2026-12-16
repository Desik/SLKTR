//! Deck transport strips, the single-deck front panel and the dual-deck console bay.

use super::actions::choose_deck_track;
use super::controls::{
    MINUS_ICON, PLUS_ICON, dense_chip, dropdown_trigger, icon_momentary_button, inline_knob,
    labeled_icon_button, labeled_icon_button_with_order, tiny_button, tiny_button_tx,
    vertical_knob,
};
use super::icons::{CUE, DECK_RECORD_MARK, LOOP, NEXT_TRACK, PAUSE, PLAY, PREVIOUS_TRACK, SET_CUE};
use super::learn::LearnControl;
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_DECK, TYPE_META, TYPE_TIME, TYPE_TRACK,
    TYPE_VALUE, label, palette, panel_col,
};
use crate::drop_files::{DropTarget, accepts_folder_or_audio};
use crate::midi::mapping::MidiAction;
use crate::params::ParamId;
use crate::track_meta::{HOT_CUE_SLOTS, TrackAnalysis, default_hot_cue_color};
use crate::{DropdownId, State};
use rune::{
    Color, Cursor, Drag, El, LoopSpec, Shape, TextStyle, canvas_with, col, el, icon, row, text,
};
use std::path::PathBuf;

/// Hardware waveform columns drawn from the 384-bucket engine overview (three buckets each).
const WAVE_COLUMNS: usize = 128;
const WAVE_HEIGHT: f32 = 64.0;
const WAVE_INDICATOR_BAND: f32 = 18.0;
/// Readability thresholds for beat-grid overlay density. Beats step out earlier and very long
/// mixes keep every fourth bar as a phrase tick.
const BEAT_TICK_MIN_PX: f32 = 8.0;
const BAR_PHRASE_MIN_PX: f32 = 10.0;
/// Beat/bar grid markers are edge-anchored ticks so the waveform itself stays dominant.
const GRID_BEAT_TICK_H: f32 = 4.0;
const GRID_BAR_TICK_H: f32 = 7.0;
const MAX_GRID_MARKERS: usize = 20_000;
const HOT_CUE_FLAG_SIZE: f32 = 12.0;
const HOT_CUE_DIGITS: [[&str; 5]; 4] = [
    ["010", "110", "010", "010", "111"],
    ["111", "001", "111", "100", "111"],
    ["111", "001", "111", "001", "111"],
    ["101", "101", "111", "001", "001"],
];
const DECK_ROW_GAP: f32 = 4.0;
const DECK_HEADER_BUTTON_W: f32 = 38.0;
const DECK_HEADER_BUTTON_GAP: f32 = 3.0;
const DECK_DIAL_SIZE: f32 = 24.0;
const DECK_SIDE_GAP: f32 = 8.0;
const HOT_CUE_STRIP_H: f32 = 24.0;
const SINGLE_DECK_CONTROL_W: f32 = 264.0;
const SINGLE_HOT_CUE_STRIP_W: f32 = 620.0;
// The waveform and transport end halfway between LIVE and CRATE.
const DECK_SIDE_W: f32 = 2.0 * DECK_HEADER_BUTTON_W + 1.5 * DECK_HEADER_BUTTON_GAP - DECK_SIDE_GAP;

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

fn deck_record(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    let playing = state.deck_playing[deck] && !state.deck_source_live(deck);
    let backspinning = state.deck_backspinning[deck];
    let spin_scale = if backspinning {
        -6.0
    } else if playing {
        1.0
    } else {
        0.0
    };
    el().key(format!("deck-{deck}-record-marker"))
        .size(16.0, 16.0)
        .shrink_by(0.0)
        .radius(8.0)
        .fill(accent)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.trigger_backspin(deck))
        .child(
            icon(&DECK_RECORD_MARK, 16.0)
                .color(p.bg)
                .looping(LoopSpec::rotation(1.8))
                .time_scale(spin_scale),
        )
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct GridMarker {
    seconds: f64,
    downbeat: bool,
    sequence: usize,
}

#[derive(Clone, Debug, Default)]
struct ResolvedGrid {
    markers: Vec<GridMarker>,
    beat_interval: Option<f64>,
    bar_interval: Option<f64>,
}

#[derive(Clone, Copy)]
struct CueOverlay {
    fraction: f32,
    color: Color,
    slot: usize,
}

#[derive(Clone)]
struct WaveOverlay {
    duration: f64,
    grid: ResolvedGrid,
    cues: Vec<CueOverlay>,
    beat_color: Color,
    bar_color: Color,
    badge_text_color: Color,
}

fn periodic_times(anchor: f64, interval: f64, duration: f64, cap: usize) -> Vec<f64> {
    if !anchor.is_finite()
        || !interval.is_finite()
        || interval <= 0.0
        || !duration.is_finite()
        || duration <= 0.0
    {
        return Vec::new();
    }
    let first = (-anchor / interval).ceil();
    let last = ((duration - anchor) / interval).floor();
    if !first.is_finite() || !last.is_finite() || last < first {
        return Vec::new();
    }
    let count = (last - first + 1.0).max(0.0) as usize;
    let stride = if count > cap { count / cap + 1 } else { 1 };
    let mut times = Vec::with_capacity(count.min(cap));
    let mut index = first;
    while index <= last {
        times.push(anchor + index * interval);
        index += stride as f64;
    }
    times
}

fn average_interval(times: &[f64]) -> Option<f64> {
    let mut intervals: Vec<f64> = times
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|interval| interval.is_finite() && *interval > 0.0)
        .collect();
    if intervals.is_empty() {
        return None;
    }
    intervals.sort_by(f64::total_cmp);
    Some(intervals[intervals.len() / 2])
}

/// Resolves beat and bar/downbeat markers across `[0, duration]`.
///
/// Constant grids extrapolate both backward toward 0 s and forward to the track end, so `SET 1`
/// placed mid-track still paints the intro. Variable grids use their explicit beat times and
/// anchor their bar phase to `downbeat_offset`.
fn resolve_grid_markers(analysis: &TrackAnalysis, duration: f64) -> ResolvedGrid {
    let mut resolved = ResolvedGrid::default();
    if !duration.is_finite() || duration <= 0.0 {
        return resolved;
    }
    let Some(grid) = analysis.beat_grid.as_ref().filter(|grid| !grid.is_empty()) else {
        return resolved;
    };
    let beats_per_bar = grid.beats_per_bar().clamp(1.0, 32.0);
    let beat_interval = grid
        .beat_interval_seconds()
        .filter(|interval| interval.is_finite() && *interval > 0.0);
    let constant_lattice = grid.is_constant() || grid.beats.is_empty();
    let fallback_anchor = if grid.first_beat_seconds.is_finite() {
        grid.first_beat_seconds
    } else if analysis.downbeat_offset.is_finite() {
        analysis.downbeat_offset
    } else {
        0.0
    };
    let bar_anchor = if analysis.downbeat_offset.is_finite() {
        analysis.downbeat_offset
    } else {
        fallback_anchor
    };

    let mut beats: Vec<f64>;
    let mut bars: Vec<f64>;
    let mut beat_interval = beat_interval;
    let mut bar_interval = None;

    if constant_lattice {
        let Some(interval) = beat_interval else {
            return resolved;
        };
        beats = periodic_times(fallback_anchor, interval, duration, MAX_GRID_MARKERS);
        let bar_span = interval * beats_per_bar;
        bars = periodic_times(bar_anchor, bar_span, duration, MAX_GRID_MARKERS / 4);
        bar_interval = Some(bar_span);
    } else {
        beats = grid
            .beats
            .iter()
            .copied()
            .filter(|time| time.is_finite() && *time >= 0.0 && *time <= duration)
            .collect();
        beats.sort_by(f64::total_cmp);
        beats.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
        if beat_interval.is_none() {
            beat_interval = average_interval(&beats);
        }
        let explicit_bars = if !grid.downbeats.is_empty() {
            &grid.downbeats
        } else {
            &grid.bars
        };
        bars = Vec::new();
        let explicit_first = explicit_bars.iter().copied().find(|time| time.is_finite());
        if let Some(first_explicit) = explicit_first {
            let shift = bar_anchor - first_explicit;
            bars = explicit_bars
                .iter()
                .copied()
                .filter(|time| time.is_finite())
                .map(|time| time + shift)
                .filter(|time| *time >= 0.0 && *time <= duration)
                .collect();
            bars.sort_by(f64::total_cmp);
            bars.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
            bar_interval = average_interval(&bars)
                .or_else(|| beat_interval.map(|interval| interval * beats_per_bar));
        } else if let Some(interval) = beat_interval {
            let bar_span = interval * beats_per_bar;
            bars = periodic_times(bar_anchor, bar_span, duration, MAX_GRID_MARKERS / 4);
            bar_interval = Some(bar_span);
        } else if !beats.is_empty() {
            let step = beats_per_bar.round().max(1.0) as usize;
            let start = beats
                .iter()
                .position(|time| *time >= bar_anchor - 1.0e-6)
                .unwrap_or(0);
            for (offset, time) in beats.iter().skip(start).enumerate() {
                if offset.is_multiple_of(step) {
                    bars.push(*time);
                }
            }
        }
    }

    let match_epsilon = beat_interval
        .map(|interval| interval.max(0.001) * 1.0e-3)
        .unwrap_or(1.0e-4);
    for (sequence, time) in bars.into_iter().enumerate() {
        resolved.markers.push(GridMarker {
            seconds: time,
            downbeat: true,
            sequence,
        });
    }
    let bar_times = resolved
        .markers
        .iter()
        .map(|marker| marker.seconds)
        .collect::<Vec<_>>();
    let mut beat_sequence = 0;
    for time in beats {
        if bar_times
            .iter()
            .any(|bar| (*bar - time).abs() <= match_epsilon)
        {
            continue;
        }
        resolved.markers.push(GridMarker {
            seconds: time,
            downbeat: false,
            sequence: beat_sequence,
        });
        beat_sequence += 1;
    }
    resolved
        .markers
        .sort_by(|left, right| left.seconds.total_cmp(&right.seconds));
    resolved.beat_interval = beat_interval;
    resolved.bar_interval = bar_interval;
    resolved
}

/// Applies pixel-density thinning: sub-bar beats step out when they fall below
/// `BEAT_TICK_MIN_PX`, and long mixes whose bars fall below `BAR_PHRASE_MIN_PX` keep every
/// fourth bar as a phrase mark. Bar downbeats remain visible on normal-length tracks.
fn visible_grid_markers(grid: &ResolvedGrid, duration: f64, width: f32) -> Vec<GridMarker> {
    if duration <= 0.0 || width <= 0.0 || !duration.is_finite() || !width.is_finite() {
        return Vec::new();
    }
    let beat_px = grid
        .beat_interval
        .map(|interval| (interval / duration * f64::from(width)) as f32)
        .unwrap_or(f32::INFINITY);
    let bar_px = grid
        .bar_interval
        .map(|interval| (interval / duration * f64::from(width)) as f32)
        .unwrap_or(f32::INFINITY);
    let beat_stride = if beat_px >= BEAT_TICK_MIN_PX {
        1
    } else {
        (BEAT_TICK_MIN_PX / beat_px.max(0.001)).ceil() as usize
    };
    let phrase_bars = bar_px < BAR_PHRASE_MIN_PX;
    grid.markers
        .iter()
        .copied()
        .filter(|marker| {
            if marker.downbeat {
                !phrase_bars || marker.sequence.is_multiple_of(4)
            } else {
                beat_stride <= 1 || marker.sequence.is_multiple_of(beat_stride)
            }
        })
        .collect()
}

fn draw_slot_digit(mut shape: Shape, slot: usize, x: f32, y: f32, color: Color) -> Shape {
    let Some(glyph) = HOT_CUE_DIGITS.get(slot) else {
        return shape;
    };
    let cell = 1.35;
    for (row, line) in glyph.iter().enumerate() {
        for (column, pixel) in line.bytes().enumerate() {
            if pixel == b'1' {
                shape = shape.rect(
                    [x + column as f32 * cell, y + row as f32 * cell, cell, cell],
                    color,
                );
            }
        }
    }
    shape
}

fn draw_wave_overlay(overlay: &WaveOverlay, width: f32, height: f32) -> Shape {
    let mut shape = Shape::new();
    if width <= 0.0 || height <= 0.0 {
        return shape;
    }
    let markers = visible_grid_markers(&overlay.grid, overlay.duration, width);
    let half_h = height * 0.5;
    let beat_tick_h = GRID_BEAT_TICK_H.min(half_h);
    let bar_tick_h = GRID_BAR_TICK_H.min(half_h);
    for marker in markers {
        let fraction = (marker.seconds / overlay.duration).clamp(0.0, 1.0) as f32;
        let x = fraction * width;
        // Subtle edge-anchored ticks: full-height columns turn dense grids into visual bars.
        let (half_w, tick_h, color) = if marker.downbeat {
            (0.8, bar_tick_h, overlay.bar_color)
        } else {
            (0.45, beat_tick_h, overlay.beat_color)
        };
        let left = (x - half_w).clamp(0.0, (width - 2.0 * half_w).max(0.0));
        shape = shape.rect([left, 0.0, 2.0 * half_w, tick_h], color);
        shape = shape.rect([left, height - tick_h, 2.0 * half_w, tick_h], color);
    }
    for cue in &overlay.cues {
        let x = cue.fraction.clamp(0.0, 1.0) * width;
        shape = shape.rect(
            [(x - 1.0).max(0.0), 0.0, 2.0, height],
            cue.color.alpha(0.88),
        );
        let badge = HOT_CUE_FLAG_SIZE;
        let badge_x = if x + 3.0 + badge <= width {
            x + 3.0
        } else {
            (x - badge - 3.0).max(0.0)
        };
        let badge_y = 2.0;
        shape = shape.rounded_rect([badge_x, badge_y, badge, badge], 2.0, cue.color);
        let digit_x = badge_x + (badge - 3.0 * 1.35) * 0.5;
        let digit_y = badge_y + (badge - 5.0 * 1.35) * 0.5;
        shape = draw_slot_digit(shape, cue.slot, digit_x, digit_y, overlay.badge_text_color);
    }
    shape
}

fn cue_overlays(analysis: &TrackAnalysis, duration: f64, accent: Color) -> Vec<CueOverlay> {
    if !duration.is_finite() || duration <= 0.0 {
        return Vec::new();
    }
    let mut cues = Vec::new();
    for slot in 0..HOT_CUE_SLOTS as usize {
        let Some(cue) = analysis.hot_cue_for_slot(slot as u8) else {
            continue;
        };
        if !cue.position_seconds.is_finite() {
            continue;
        }
        let color = cue
            .color
            .and_then(packed_cue_color)
            .or_else(|| packed_cue_color(default_hot_cue_color(slot)))
            .unwrap_or(accent);
        cues.push(CueOverlay {
            fraction: (cue.position_seconds / duration).clamp(0.0, 1.0) as f32,
            color,
            slot,
        });
    }
    cues
}

fn wave_overlay(state: &State, deck: usize, accent: Color, duration: f64) -> Option<WaveOverlay> {
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let analysis = state.deck_analysis(deck)?;
    let p = palette(state.settings.theme);
    let grid = resolve_grid_markers(analysis, duration);
    let cues = cue_overlays(analysis, duration, accent);
    if grid.markers.is_empty() && cues.is_empty() {
        return None;
    }
    Some(WaveOverlay {
        duration,
        grid,
        cues,
        beat_color: p.ink.alpha(0.13),
        bar_color: p.ink.alpha(0.34),
        badge_text_color: p.bg,
    })
}

fn progress_bar(state: &State, deck: usize, accent: Color, wave_height: f32) -> El {
    let p = palette(state.settings.theme);
    let duration = state.deck_durations[deck];
    let overview = state.deck_overview(deck);
    let inner_height = wave_height - 2.0 * WAVE_INDICATOR_BAND;

    // The 384-bucket overview is grouped by max into 128 hardware columns. Played shading and
    // the playhead are live-width overlays, so scrubbing and playback never rebuild the view.
    let mut wave = row()
        .key(format!("deck-{deck}-wave"))
        .pin(
            Some(1.0),
            Some(WAVE_INDICATOR_BAND),
            Some(1.0),
            Some(WAVE_INDICATOR_BAND),
        )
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
        .w_full()
        .h(wave_height)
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
                .pin(Some(1.0), Some(wave_height * 0.5), Some(1.0), None)
                .h(1.0)
                .fill(p.line.alpha(0.8)),
        );

    if duration <= 0.0 && !state.deck_loading[deck] {
        return well.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .inert()
                .child(el().px(10.0).py(3.0).fill(p.well).child(label(
                    "DROP AUDIO HERE",
                    TYPE_META,
                    650.0,
                    p.dim,
                ))),
        );
    }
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

    well = well.child(
        el().key(format!("deck-{deck}-wave-played"))
            .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
            .fill(accent.alpha(0.22))
            .origin(0.0, 0.5)
            .live_w_frac(&state.live_progress[deck])
            .border_sides([0.0, 1.0, 0.0, 0.0], p.ink.alpha(0.85)),
    );

    if let Some(overlay) = wave_overlay(state, deck, accent, duration) {
        well = well.child(
            canvas_with(move |[width, height], _scale| draw_wave_overlay(&overlay, width, height))
                .key(format!("deck-{deck}-wave-overlay"))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .inert(),
        );
    }
    well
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

fn progress_row(state: &State, deck: usize, accent: Color, wave_height: f32) -> El {
    let p = palette(state.settings.theme);
    let warning = state.deck_time_warning[deck];
    let mut remaining = time_readout(
        p,
        &state.live_remaining[deck],
        52.0,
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
    progress_bar(state, deck, accent, wave_height)
        .child(
            time_readout(p, &state.live_elapsed[deck], 42.0, p.ink)
                .key(format!("deck-{deck}-elapsed"))
                .pin(Some(4.0), None, None, Some(3.0))
                .inert(),
        )
        .child(
            remaining
                .key(format!("deck-{deck}-remaining"))
                .pin(None, None, Some(4.0), Some(3.0))
                .inert(),
        )
}

fn transport_buttons(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    let playing = state.deck_playing[deck];
    let looping = state.params.get_bool(ParamId::DECK_LOOPS[deck]);
    let ab = state.params.get_bool(ParamId::DECK_LOOP_ABS[deck]);

    let playback = row()
        .gap(2.0)
        .items_center()
        .shrink_by(0.0)
        .child(
            labeled_icon_button(
                p,
                format!("deck-{deck}-play"),
                if playing { "PAUSE" } else { "PLAY" },
                if playing { &PAUSE } else { &PLAY },
                playing,
                accent,
            )
            .min_w(66.0)
            .border(1.0, if playing { accent } else { accent.alpha(0.55) })
            .on_press(move |state: &mut State| state.toggle_play(deck))
            .learn_press(state, MidiAction::DeckPlayPause(deck)),
        )
        .child(
            labeled_icon_button(
                p,
                format!("deck-{deck}-cue-jump"),
                "CUE",
                &CUE,
                false,
                p.amber,
            )
            .on_press(move |state: &mut State| state.jump_to_cue(deck))
            .learn_press(state, MidiAction::DeckCue(deck)),
        )
        .child(
            labeled_icon_button(
                p,
                format!("deck-{deck}-cue-set"),
                "SET",
                &SET_CUE,
                false,
                p.amber,
            )
            .label("Set cue point")
            .on_press(move |state: &mut State| state.set_cue(deck)),
        )
        .child(
            labeled_icon_button(
                p,
                format!("deck-{deck}-previous"),
                "PRV",
                &PREVIOUS_TRACK,
                false,
                accent,
            )
            .label("Play previous crate track")
            .on_press(move |state: &mut State| state.step_crate_playback(deck, -1)),
        )
        .child(
            labeled_icon_button_with_order(
                p,
                format!("deck-{deck}-next"),
                "NXT",
                &NEXT_TRACK,
                false,
                accent,
                true,
            )
            .label("Play next crate track")
            .on_press(move |state: &mut State| state.step_crate_playback(deck, 1)),
        );
    let loop_controls = row()
        .gap(2.0)
        .items_center()
        .shrink_by(0.0)
        .child(
            labeled_icon_button(
                p,
                format!("deck-{deck}-loop"),
                "LOOP",
                &LOOP,
                looping,
                accent,
            )
            .on_press(move |state: &mut State| state.toggle_deck_loop(deck))
            .learn_press(state, ParamId::DECK_LOOPS[deck]),
        )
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
        .child(
            dense_chip(
                p,
                format!("deck-{deck}-loop-ab"),
                "A/B",
                ab,
                accent,
                move |state| state.toggle_loop_ab(deck),
            )
            .learn_press(state, ParamId::DECK_LOOP_ABS[deck]),
        );
    // Keep the loop switch and its markers together when the deck is narrow.
    row()
        .w_full()
        .gap(5.0)
        .items_center()
        .justify_between()
        .flex_wrap()
        .child(playback)
        .child(loop_controls)
}

fn packed_cue_color(value: u32) -> Option<Color> {
    rune::color::hex(&format!("#{:06x}", value & 0x00FF_FFFF))
}

/// Four hot-cue pads plus compact downbeat and ±10 ms beat-grid controls. Every handler calls a
/// `State` action; no cache mutation or file I/O happens in the view.
fn hot_cue_grid_strip(state: &State, deck: usize, accent: Color, max_width: Option<f32>) -> El {
    let p = palette(state.settings.theme);
    let enabled = state.deck_controls_available(deck);
    let grid_enabled = state.deck_grid_available(deck);
    let deck_tag = if deck == 0 { "A" } else { "B" };
    let mut strip = row()
        .key(format!("deck-{deck}-cue-grid"))
        .h(HOT_CUE_STRIP_H)
        .min_h(HOT_CUE_STRIP_H)
        .gap(3.0)
        .items_center();
    strip = if let Some(width) = max_width {
        strip.w(width).shrink_by(0.0)
    } else {
        strip.w_full()
    };

    for slot in 0..HOT_CUE_SLOTS as usize {
        let cue = state.deck_hot_cue(deck, slot);
        let populated = cue.is_some();
        let cue_color = cue
            .and_then(|cue| cue.color)
            .and_then(packed_cue_color)
            .or_else(|| packed_cue_color(default_hot_cue_color(slot)))
            .unwrap_or(accent);
        let caption = match cue {
            Some(cue) => cue
                .label
                .as_deref()
                .filter(|label| !label.trim().is_empty())
                .map_or_else(
                    || crate::format_time(cue.position_seconds),
                    ToOwned::to_owned,
                ),
            None => "+".to_owned(),
        };
        let accessible = match cue {
            Some(cue) => format!(
                "Deck {deck_tag} hot cue {}: {} at {}",
                slot + 1,
                cue.label.as_deref().unwrap_or("cue"),
                crate::format_time(cue.position_seconds)
            ),
            None => format!("Deck {deck_tag} hot cue {}: empty", slot + 1),
        };
        let mut pad = el()
            .key(format!("deck-{deck}-hot-cue-{slot}"))
            .role("button")
            .label(accessible)
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .h(HOT_CUE_STRIP_H)
            .px(4.0)
            .radius(HARDWARE_RADIUS)
            .fill(if populated {
                cue_color.alpha(0.18)
            } else {
                p.well
            })
            .border(
                1.0,
                if populated {
                    cue_color.alpha(0.85)
                } else {
                    p.line
                },
            )
            .opacity(if enabled { 1.0 } else { 0.48 })
            .disabled(!enabled)
            .child(
                row()
                    .w_full()
                    .h(HOT_CUE_STRIP_H - 2.0)
                    .items_center()
                    .gap(4.0)
                    .child(
                        el().w(17.0)
                            .h(16.0)
                            .shrink_by(0.0)
                            .radius(2.0)
                            .fill(if populated { cue_color } else { p.panel_hi })
                            .center()
                            .child(label(
                                &format!("{}", slot + 1),
                                TYPE_META,
                                800.0,
                                if populated { p.bg } else { p.dim },
                            )),
                    )
                    .child(
                        label(
                            &caption,
                            TYPE_META,
                            700.0,
                            if populated { p.ink } else { p.dim },
                        )
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                    ),
            );
        if enabled {
            pad = pad
                .cursor(Cursor::Pointer)
                .hover_fill(if populated {
                    cue_color.alpha(0.28)
                } else {
                    p.control_hover
                })
                .hover_border(if populated { cue_color } else { accent })
                .on_press(move |state: &mut State| {
                    if state.shift_held {
                        state.clear_hot_cue(deck, slot);
                    } else {
                        state.press_hot_cue(deck, slot);
                    }
                })
                .learn_press(state, MidiAction::HotCue { deck, slot });
            if !state.learn.active() {
                pad = pad.on_secondary_press(
                    move |state: &mut State, _: rune::PointerPress, _: &mut rune::Tx| {
                        state.clear_hot_cue(deck, slot);
                    },
                );
            }
        }
        strip = strip.child(pad);
    }

    let controls_opacity = if enabled { 1.0 } else { 0.48 };
    let grid_opacity = if grid_enabled { 1.0 } else { 0.48 };
    let set_one = tiny_button(
        p,
        format!("deck-{deck}-downbeat-set"),
        "SET 1",
        false,
        p.amber,
        move |state| state.set_deck_downbeat(deck),
    )
    .size(42.0, HOT_CUE_STRIP_H)
    .shrink_by(0.0)
    .px(0.0)
    .py(0.0)
    .center()
    .label("Set downbeat to playhead (SET 1)")
    .disabled(!enabled)
    .opacity(controls_opacity);
    let earlier = tiny_button(
        p,
        format!("deck-{deck}-grid-nudge-earlier"),
        "−10",
        false,
        accent,
        move |state| state.nudge_deck_grid(deck, -1),
    )
    .size(28.0, HOT_CUE_STRIP_H)
    .shrink_by(0.0)
    .px(0.0)
    .py(0.0)
    .center()
    .label("Nudge beat grid 10 ms earlier")
    .disabled(!grid_enabled)
    .opacity(grid_opacity);
    let later = tiny_button(
        p,
        format!("deck-{deck}-grid-nudge-later"),
        "+10",
        false,
        accent,
        move |state| state.nudge_deck_grid(deck, 1),
    )
    .size(28.0, HOT_CUE_STRIP_H)
    .shrink_by(0.0)
    .px(0.0)
    .py(0.0)
    .center()
    .label("Nudge beat grid 10 ms later")
    .disabled(!grid_enabled)
    .opacity(grid_opacity);

    strip = strip
        .child(el().w(1.0).h(16.0).shrink_by(0.0).fill(p.line))
        .child(set_one)
        .child(earlier)
        .child(later);
    super::probe(
        strip,
        if deck == 0 {
            "cue-grid-a"
        } else {
            "cue-grid-b"
        },
    )
}

fn nudge_group(state: &State, deck: usize, accent: Color, side_w: f32) -> El {
    let p = palette(state.settings.theme);
    let nudge = state.param(ParamId::DECK_NUDGES[deck]);
    let mut group = row()
        .h(CONTROL_H_SMALL)
        .w(side_w)
        .gap(3.0)
        .items_center()
        .justify_center();
    for (suffix, title, glyph, direction, active) in [
        ("down", "Nudge down", &MINUS_ICON, -1, nudge < -0.05),
        ("up", "Nudge up", &PLUS_ICON, 1, nudge > 0.05),
    ] {
        group = group.child(
            icon_momentary_button(
                p,
                format!("deck-{deck}-nudge-{suffix}"),
                title,
                glyph,
                active,
                accent,
                move |state, active| state.set_nudge(deck, direction, active),
            )
            .hover_delays(
                std::time::Duration::from_millis(450),
                std::time::Duration::ZERO,
            )
            .on_hover_change(move |state: &mut State, inside, _| {
                if inside {
                    state.nudge_tip = Some((deck, title));
                } else if state.nudge_tip == Some((deck, title)) {
                    state.nudge_tip = None;
                }
            }),
        );
    }
    if let Some((owner, title)) = state.nudge_tip
        && owner == deck
    {
        group = group.child(
            el().key(format!("nudge-tip-{deck}"))
                .absolute(0.0, -22.0)
                .size(side_w, 20.0)
                .inert()
                .fill(p.panel_hi)
                .border(1.0, p.line)
                .center()
                .child(label(title, TYPE_META, 600.0, p.ink)),
        );
    }
    group
}

fn deck_side_controls(state: &State, deck: usize, accent: Color, wave_height: f32) -> El {
    let p = palette(state.settings.theme);
    let dial = (DECK_DIAL_SIZE + (wave_height - WAVE_HEIGHT).max(0.0) * 0.14).min(36.0);
    let side_w = DECK_SIDE_W + (dial - DECK_DIAL_SIZE);
    let knob_h = CONTROL_H_SMALL.max(dial);
    col()
        .w(side_w)
        .h_full()
        .shrink_by(0.0)
        .items_start()
        .gap(DECK_ROW_GAP)
        .child(
            col()
                .h(wave_height)
                .items_start()
                .justify_around()
                .child(
                    inline_knob(
                        state,
                        format!("deck-{deck}-gain"),
                        "GAIN",
                        ParamId::DECK_GAINS[deck],
                        accent,
                        dial,
                    )
                    .h(knob_h),
                )
                .child(
                    inline_knob(
                        state,
                        format!("deck-{deck}-pitch"),
                        "PITCH",
                        ParamId::DECK_PITCHES[deck],
                        p.amber,
                        dial,
                    )
                    .h(knob_h),
                ),
        )
        .child(nudge_group(state, deck, accent, side_w))
}

fn deck_header_button(button: El) -> El {
    button
        .size(DECK_HEADER_BUTTON_W, 20.0)
        .px(0.0)
        .py(0.0)
        .center()
}

/// Four matching source and loading controls. FILE and LIVE reflect the input source.
fn deck_header_controls(p: &Palette, state: &State, deck: usize, accent: Color) -> El {
    let live = state.deck_source_live(deck);
    let open = state.crate_open && state.active_crate_deck() == deck;
    row()
        .gap(DECK_HEADER_BUTTON_GAP)
        .items_center()
        .shrink_by(0.0)
        .children(
            [
                tiny_button(
                    p,
                    format!("deck-{deck}-source-file"),
                    "FILE",
                    !live,
                    accent,
                    move |state| state.set_deck_source(deck, false),
                ),
                tiny_button(
                    p,
                    format!("deck-{deck}-source-live"),
                    "LIVE",
                    live,
                    accent,
                    move |state| state.set_deck_source(deck, true),
                ),
                tiny_button(
                    p,
                    format!("deck-{deck}-crate"),
                    "CRATE",
                    open,
                    accent,
                    move |state| state.toggle_crate(deck),
                )
                .learn_press(state, MidiAction::CrateToggle),
                tiny_button_tx(
                    p,
                    format!("deck-{deck}-load"),
                    "LOAD",
                    false,
                    accent,
                    move |_, tx| choose_deck_track(tx, deck),
                ),
            ]
            .map(deck_header_button),
        )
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
fn live_input_row(
    state: &State,
    deck: usize,
    accent: Color,
    compact: bool,
    wave_height: f32,
) -> El {
    let p = palette(state.settings.theme);
    row()
        .w_full()
        .h(wave_height)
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
        .child(deck_record(state, deck, accent))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .items_baseline()
                .gap(5.0)
                .child(label(
                    if deck == 0 { "DECK A" } else { "DECK B" },
                    TYPE_DECK,
                    850.0,
                    accent,
                ))
                .child(
                    label(
                        deck_name(state, deck),
                        TYPE_TRACK,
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
                ),
        )
        .children(
            state.deck_loading[deck]
                .then(|| badge("LOADING", p.panel_hi, p.amber).key(format!("deck-{deck}-loading"))),
        )
        .child(deck_header_controls(p, state, deck, accent))
}

fn deck_readout(state: &State, deck: usize, compact: bool, wave_height: f32) -> El {
    let accent = deck_accent(palette(state.settings.theme), deck);
    if state.deck_source_live(deck) {
        live_input_row(state, deck, accent, compact, wave_height)
    } else {
        progress_row(state, deck, accent, wave_height)
    }
}

/// 1-deck dedicated right-hand panel: GAIN, PITCH and the pitch nudge pair sit horizontally so
/// the waveform keeps the full remaining width. Beat-grid controls stay on the hot-cue row.
fn single_deck_control_panel(state: &State, deck: usize, accent: Color, height: f32) -> El {
    let p = palette(state.settings.theme);
    let dial = (height - 38.0).clamp(42.0, 54.0);
    let nudge_w = 2.0 * CONTROL_H_SMALL + 3.0;
    let divider = || el().w(1.0).h(24.0).shrink_by(0.0).fill(p.line);
    let panel = row()
        .key(format!("deck-{deck}-gain-pitch-panel"))
        .w(SINGLE_DECK_CONTROL_W)
        .h(height)
        .shrink_by(0.0)
        .px(7.0)
        .py(1.0)
        .items_center()
        .gap(7.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .child(vertical_knob(
                    state,
                    format!("deck-{deck}-gain"),
                    "GAIN",
                    ParamId::DECK_GAINS[deck],
                    accent,
                    dial,
                )),
        )
        .child(divider())
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .child(vertical_knob(
                    state,
                    format!("deck-{deck}-pitch"),
                    "PITCH",
                    ParamId::DECK_PITCHES[deck],
                    p.amber,
                    dial,
                )),
        )
        .child(divider())
        .child(
            col()
                .shrink_by(0.0)
                .items_center()
                .gap(2.0)
                .child(label("NUDGE", TYPE_META, 700.0, p.muted))
                .child(nudge_group(state, deck, accent, nudge_w)),
        );
    super::probe(panel, "single-deck-gain-pitch")
}

fn single_deck_transport(state: &State, wave_height: f32) -> El {
    let p = palette(state.settings.theme);
    let accent = deck_accent(p, 0);
    let readout = deck_readout(state, 0, false, wave_height);
    let row_h = wave_height + DECK_ROW_GAP + CONTROL_H_SMALL;
    panel_col(p)
        .w_full()
        .padding(4.0)
        .gap(DECK_ROW_GAP)
        .child(deck_identity(state, 0, accent))
        .child(
            row()
                .w_full()
                .h(row_h)
                .items_start()
                .gap(DECK_SIDE_GAP)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(DECK_ROW_GAP)
                        .child(readout)
                        .child(transport_buttons(state, 0, accent)),
                )
                .child(single_deck_control_panel(state, 0, accent, row_h)),
        )
        .child(row().w_full().justify_start().child(hot_cue_grid_strip(
            state,
            0,
            accent,
            Some(SINGLE_HOT_CUE_STRIP_W),
        )))
}

fn deck_transport(state: &State, deck: usize, compact: bool, wave_height: f32) -> El {
    let p = palette(state.settings.theme);
    let accent = deck_accent(p, deck);
    let readout = deck_readout(state, deck, compact, wave_height);
    panel_col(p)
        .w_full()
        .padding(4.0)
        .gap(DECK_ROW_GAP)
        .child(deck_identity(state, deck, accent))
        .child(
            row()
                .w_full()
                .h(wave_height + DECK_ROW_GAP + CONTROL_H_SMALL)
                .items_start()
                .gap(DECK_SIDE_GAP)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(DECK_ROW_GAP)
                        .child(readout)
                        .child(transport_buttons(state, deck, accent)),
                )
                .child(deck_side_controls(state, deck, accent, wave_height)),
        )
        .child(hot_cue_grid_strip(state, deck, accent, None))
}

/// One deck's whole column is the drop target, so a drag anywhere over the transport or its
/// isolator lands on that deck. A 2 pt accent ring marks the target while a drag is over it.
fn deck_column(state: &State, deck: usize, wave_height: f32) -> El {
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
        .child(deck_transport(state, deck, true, wave_height))
        .child(super::panels::deck_isolator(state, deck))
}

/// Full-width Deck A transport strip for the single-deck preamp. The strip itself is the deck
/// drop target so a drop over its readout, transport or knobs loads Deck A.
pub(crate) fn single_deck_strip(state: &State, wave_extra: f32) -> El {
    let p = palette(state.settings.theme);
    let accent = p.deck_a;
    let drop_hover = state.drag_hover_target(DropTarget::Deck(0));
    // The single deck trades 8 pt of waveform height at the compact floor for the inline sampler
    // row, then grows smoothly with extra vertical space.
    single_deck_transport(state, (WAVE_HEIGHT - 8.0) + wave_extra)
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
}

/// The entire 2-Deck main bay: Deck A, the centre master/cue/crossfader bridge and Deck B.
pub(crate) fn dual_console_bay(state: &State, extra_width: f32, extra_height: f32) -> El {
    // Share the added height between the waveform and the isolator underneath it, capped on
    // ultra-tall displays so the isolator faders keep the dominant share.
    let wave_height = WAVE_HEIGHT + (extra_height * 0.34).min(160.0);
    row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(8.0)
        .child(deck_column(state, 0, wave_height))
        .child(super::master::console_center(
            state,
            extra_width,
            extra_height,
        ))
        .child(deck_column(state, 1, wave_height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::{BeatGrid, HotCue};

    fn constant_analysis(bpm: f64, anchor: f64, downbeat: f64) -> TrackAnalysis {
        let mut analysis = TrackAnalysis::default();
        analysis.set_bpm(bpm, 0.9);
        analysis.beat_grid = BeatGrid::constant(bpm, anchor);
        analysis.downbeat_offset = downbeat;
        analysis
    }

    #[test]
    fn constant_grid_extrapolates_backward_to_track_start() {
        let analysis = constant_analysis(120.0, 5.0, 5.0);
        let resolved = resolve_grid_markers(&analysis, 10.0);
        assert!(!resolved.markers.is_empty());
        let first = resolved.markers[0].seconds;
        assert!((0.0..0.5).contains(&first), "intro beat at {first}s");
        let downbeats = resolved
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert!(downbeats.iter().any(|time| *time < 2.0));
        assert!(downbeats.iter().any(|time| *time > 5.0));
        assert!(resolved.markers.iter().any(|marker| !marker.downbeat));
    }

    #[test]
    fn set_downbeat_and_nudge_shift_resolved_markers() {
        let mut analysis = constant_analysis(120.0, 1.0, 1.0);
        let before = resolve_grid_markers(&analysis, 12.0);
        let before_bars = before
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert!(analysis.set_downbeat(2.0));
        let shifted = resolve_grid_markers(&analysis, 12.0);
        let shifted_bars = shifted
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert_ne!(before_bars, shifted_bars, "SET 1 must move bar markers");
        assert_eq!(analysis.nudge_beat_grid(0.010), Some(0.010));
        let nudged = resolve_grid_markers(&analysis, 12.0);
        let nudged_bars = nudged
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert!(
            (nudged_bars[0] - shifted_bars[0] - 0.010).abs() < 1.0e-6,
            "nudge shifts bars by 10 ms"
        );
    }

    #[test]
    fn variable_grid_uses_explicit_beats_and_anchors_bars_to_downbeat_offset() {
        let mut analysis = TrackAnalysis {
            beat_grid: Some(BeatGrid::variable(
                120.0,
                0.25,
                vec![0.25, 0.75, 1.25, 1.75, 2.25, 2.75],
                vec![0.25, 2.25],
                vec![0.25],
            )),
            downbeat_offset: 0.25,
            ..Default::default()
        };
        let resolved = resolve_grid_markers(&analysis, 4.0);
        let bars = resolved
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert_eq!(bars, vec![0.25, 2.25]);
        let beats = resolved
            .markers
            .iter()
            .filter(|marker| !marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert_eq!(beats, vec![0.75, 1.25, 1.75, 2.75]);

        assert!(analysis.set_downbeat(1.25));
        let moved = resolve_grid_markers(&analysis, 4.0);
        let moved_bars = moved
            .markers
            .iter()
            .filter(|marker| marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert_eq!(moved_bars, vec![1.25, 3.25], "SET 1 re-anchors bars");
        let moved_beats = moved
            .markers
            .iter()
            .filter(|marker| !marker.downbeat)
            .map(|marker| marker.seconds)
            .collect::<Vec<_>>();
        assert_eq!(
            moved_beats,
            vec![0.25, 0.75, 1.75, 2.25, 2.75],
            "variable explicit beat timing stays intact"
        );
    }

    #[test]
    fn long_track_thins_beats_and_phrase_thins_bars() {
        let analysis = constant_analysis(140.0, 0.2, 0.2);
        let short = resolve_grid_markers(&analysis, 30.0);
        let short_visible = visible_grid_markers(&short, 30.0, 600.0);
        assert_eq!(short_visible.len(), short.markers.len());
        assert!(short_visible.iter().filter(|m| m.downbeat).count() >= 6);

        let long = resolve_grid_markers(&analysis, 900.0);
        let long_bars = long.markers.iter().filter(|m| m.downbeat).count();
        let long_beats = long.markers.iter().filter(|m| !m.downbeat).count();
        let visible = visible_grid_markers(&long, 900.0, 600.0);
        let visible_bars = visible.iter().filter(|m| m.downbeat).count();
        let visible_beats = visible.iter().filter(|m| !m.downbeat).count();
        assert!(long_bars > 100);
        assert!(long_beats > 100);
        assert!(visible_bars > 0, "phrase bars stay visible");
        assert!(
            visible_bars <= long_bars / 3 + 2,
            "bars thin to every fourth phrase mark: {} of {long_bars}",
            visible_bars
        );
        assert!(
            visible_beats < long_beats / 4,
            "sub-bar beats are thinned on long tracks"
        );
        assert!(
            visible.len() < 250,
            "thinned overlay stays legible: {}",
            visible.len()
        );
    }

    #[test]
    fn hot_cue_overlays_use_exact_fractions_packed_colors_and_slot_numbers() {
        let analysis = TrackAnalysis {
            hot_cues: vec![
                HotCue {
                    index: 0,
                    position_seconds: 2.5,
                    label: None,
                    color: Some(0x22E55E),
                },
                HotCue {
                    index: 3,
                    position_seconds: 7.5,
                    label: None,
                    color: None,
                },
            ],
            ..Default::default()
        };
        let accent = packed_cue_color(0x3FA9FF).unwrap();
        let cues = cue_overlays(&analysis, 10.0, accent);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].slot, 0);
        assert!((cues[0].fraction - 0.25).abs() < 1.0e-6);
        assert_eq!(cues[0].color, packed_cue_color(0x22E55E).unwrap());
        assert_eq!(cues[1].slot, 3);
        assert!((cues[1].fraction - 0.75).abs() < 1.0e-6);
        assert_eq!(
            cues[1].color, accent,
            "missing cue color falls back to accent"
        );
    }
}
