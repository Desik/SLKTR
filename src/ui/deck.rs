//! Deck transport strips, the single-deck front panel and the dual-deck console bay.

use super::actions::choose_deck_track;
use super::controls::{
    MINUS_ICON, PLUS_ICON, dense_chip, dropdown_trigger, icon_momentary_button, inline_knob,
    labeled_icon_button, labeled_icon_button_trailing, segmented_horizontal_flex, tiny_button,
    tiny_button_tx, vertical_knob,
};
use super::icons::{CUE, DECK_RECORD_MARK, LOOP, NEXT_TRACK, PAUSE, PLAY, PREVIOUS_TRACK};
use super::learn::LearnControl;
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_DECK, TYPE_META, TYPE_TIME, TYPE_TRACK, label,
    palette, panel_col,
};
use crate::audio::input::{
    INPUT_WAVEFORM_BINS, MAX_LIVE_BUFFER_MS, MAX_LIVE_HPF_HZ, MIN_LIVE_BUFFER_MS, MIN_LIVE_HPF_HZ,
};
use crate::autodj::AutoCueBounds;
use crate::drop_files::{DropTarget, accepts_folder_or_audio};
use crate::midi::mapping::MidiAction;
use crate::params::ParamId;
use crate::track_meta::{HOT_CUE_SLOTS, TrackAnalysis};
use crate::{DropdownId, LayoutMode, State};
use rune::{
    Color, Cursor, Drag, El, Icon, LoopSpec, Phase, Shape, TextStyle, canvas_with,
    canvas_with_live, col, el, icon, row, text,
};
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

/// Hardware waveform columns drawn from the 384-bucket engine overview (three buckets each).
const WAVE_COLUMNS: usize = 128;
const WAVE_HEIGHT: f32 = 64.0;
pub(super) const WAVE_INDICATOR_BAND: f32 = 18.0;
/// Readability thresholds for beat-grid overlay density. Beats step out earlier and very long
/// mixes keep every fourth bar as a phrase tick.
const BEAT_TICK_MIN_PX: f32 = 8.0;
const BAR_PHRASE_MIN_PX: f32 = 10.0;
/// Beat/bar grid markers are edge-anchored ticks so the waveform itself stays dominant.
const GRID_BEAT_TICK_H: f32 = 4.0;
const GRID_BAR_TICK_H: f32 = 7.0;
const MAX_GRID_MARKERS: usize = 20_000;
pub(super) const HOT_CUE_FLAG_SIZE: f32 = 12.0;
/// Dim level for file-only controls while a deck is playing its LIVE input.
pub(super) const LIVE_DISABLED_OPACITY: f32 = 0.38;
const HOT_CUE_DIGITS: [[&str; 5]; 4] = [
    ["010", "110", "010", "010", "111"],
    ["111", "001", "111", "100", "111"],
    ["111", "001", "111", "001", "111"],
    ["101", "101", "111", "001", "001"],
];
pub(super) const DECK_ROW_GAP: f32 = 4.0;
const DECK_HEADER_BUTTON_W: f32 = 38.0;
const DECK_HEADER_BUTTON_GAP: f32 = 3.0;
const DECK_DIAL_SIZE: f32 = 24.0;
const DECK_SIDE_GAP: f32 = 8.0;
/// Shared height of the FILE hot-cue strip and the LIVE quick-preset strip so toggling
/// modes never shifts the deck layout. Two text lines fit comfortably at 30 pt.
pub(super) const HOT_CUE_STRIP_H: f32 = 30.0;
const SINGLE_DECK_CONTROL_W: f32 = 264.0;
const SINGLE_HOT_CUE_STRIP_W: f32 = 620.0;
/// Bottom stereo-meter dock inside the LIVE waveform well.
const LIVE_METER_DOCK_H: f32 = 24.0;
/// LED bar height inside the LIVE meter dock (slim, fine-cell understated companion meters).
const LIVE_METER_BAR_H: f32 = 6.5;
/// UI range for the LIVE GAIN knob; the parameter itself still spans -60..=+12 dB.
const LIVE_GAIN_MIN_DB: f32 = -12.0;
const LIVE_GAIN_MAX_DB: f32 = 12.0;
/// Lowest 5% of the HPF knob sweep is OFF; the rest covers 20..=150 Hz.
const LIVE_HPF_OFF_FRACTION: f32 = 0.05;
const LIVE_KNOB_TRAVEL: f32 = 150.0;
// The waveform and transport end halfway between LIVE and CRATE.
const DECK_SIDE_W: f32 = 2.0 * DECK_HEADER_BUTTON_W + 1.5 * DECK_HEADER_BUTTON_GAP - DECK_SIDE_GAP;

static LIVE_KNOB_SCALE: Icon = Icon {
    name: "slktr-live-knob-scale",
    view: 32.0,
    body: r#"<path d="M5.7 26.3 A14.6 14.6 0 1 1 26.3 26.3 M16 0.9V3.1" fill="none" stroke="currentColor" stroke-width="1.55" stroke-linecap="round"/>"#,
};
static LIVE_KNOB_FACE: Icon = Icon {
    name: "slktr-live-knob-face",
    view: 32.0,
    body: r#"<circle cx="16" cy="16" r="11.4" fill="currentColor"/>"#,
};
static LIVE_KNOB_POINTER: Icon = Icon {
    name: "slktr-live-knob-pointer",
    view: 32.0,
    body: r#"<path d="M16 7.5V15" fill="none" stroke="currentColor" stroke-width="3.3" stroke-linecap="round"/>"#,
};

fn side_panel_width(wave_height: f32) -> f32 {
    let dial = (DECK_DIAL_SIZE + (wave_height - WAVE_HEIGHT).max(0.0) * 0.14).min(36.0);
    DECK_SIDE_W + (dial - DECK_DIAL_SIZE)
}

pub(super) fn deck_accent(p: &Palette, deck: usize) -> Color {
    if deck == 0 { p.deck_a } else { p.deck_b }
}

pub(super) fn deck_name(state: &State, deck: usize) -> &str {
    let name = state.deck_names[deck].as_str();
    if name.is_empty() || name == "No track loaded" {
        "NO TRACK"
    } else {
        name
    }
}

pub(super) fn badge(caption: &'static str, fill: Color, color: Color) -> El {
    el().px(5.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(fill)
        .border(1.0, color.alpha(0.6))
        .child(label(caption, TYPE_META, 800.0, color))
}

pub(super) fn deck_record(state: &State, deck: usize, accent: Color) -> El {
    record_marker(state, deck, accent, 16.0)
}
pub(super) fn record_marker(state: &State, deck: usize, accent: Color, size: f32) -> El {
    let p = palette(state.settings.theme);
    let live = state.deck_source_live(deck);
    let playing = state.deck_playing[deck] && !live;
    let backspinning = state.deck_backspinning[deck] && !live;
    let spin_scale = if backspinning {
        -6.0
    } else if playing {
        1.0
    } else {
        0.0
    };
    el().key(format!("deck-{deck}-record-marker"))
        .size(size, size)
        .shrink_by(0.0)
        .radius(size * 0.5)
        .fill(accent)
        .opacity(if live { LIVE_DISABLED_OPACITY } else { 1.0 })
        .disabled(live)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            if !state.deck_source_live(deck) {
                state.trigger_backspin(deck);
            }
        })
        .child(
            icon(&DECK_RECORD_MARK, size)
                .color(p.bg)
                .looping(LoopSpec::rotation(1.8))
                .time_scale(spin_scale),
        )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GridMarker {
    pub(super) seconds: f64,
    pub(super) downbeat: bool,
    pub(super) sequence: usize,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ResolvedGrid {
    pub(super) markers: Vec<GridMarker>,
    pub(super) beat_interval: Option<f64>,
    pub(super) bar_interval: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GridCacheKey {
    deck: usize,
    duration_bits: u64,
    analysis_fingerprint: u64,
}

struct GridCacheEntry {
    key: GridCacheKey,
    grid: Arc<ResolvedGrid>,
}

thread_local! {
    static GRID_CACHE: RefCell<[Option<GridCacheEntry>; 2]> =
        const { RefCell::new([None, None]) };
}

/// Hashes only the grid fields that affect resolved markers so manual downbeat nudges and grid
/// edits invalidate the per-deck cache immediately without scanning every beat each frame.
fn grid_analysis_fingerprint(analysis: &TrackAnalysis) -> u64 {
    let mut hasher = DefaultHasher::new();
    analysis.downbeat_offset.to_bits().hash(&mut hasher);
    if let Some(grid) = analysis.beat_grid.as_ref() {
        1u8.hash(&mut hasher);
        grid.bpm.to_bits().hash(&mut hasher);
        grid.first_beat_seconds.to_bits().hash(&mut hasher);
        grid.is_constant().hash(&mut hasher);
        grid.beats.len().hash(&mut hasher);
        grid.downbeats.len().hash(&mut hasher);
        grid.bars.len().hash(&mut hasher);
        for bound in [
            grid.beats.first(),
            grid.beats.last(),
            grid.downbeats.first(),
            grid.downbeats.get(1),
            grid.downbeats.last(),
            grid.bars.first(),
            grid.bars.last(),
        ] {
            bound
                .copied()
                .map_or(u64::MAX, f64::to_bits)
                .hash(&mut hasher);
        }
    } else {
        0u8.hash(&mut hasher);
    }
    hasher.finish()
}

fn cached_grid(deck: usize, duration: f64, analysis: &TrackAnalysis) -> Arc<ResolvedGrid> {
    let deck = deck.min(1);
    let key = GridCacheKey {
        deck,
        duration_bits: duration.to_bits(),
        analysis_fingerprint: grid_analysis_fingerprint(analysis),
    };
    GRID_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let slot = &mut cache[deck];
        if let Some(entry) = slot.as_ref()
            && entry.key == key
        {
            return Arc::clone(&entry.grid);
        }
        let grid = Arc::new(resolve_grid_markers(analysis, duration));
        *slot = Some(GridCacheEntry {
            key,
            grid: Arc::clone(&grid),
        });
        grid
    })
}

#[derive(Clone, Copy)]
pub(super) struct CueOverlay {
    pub(super) fraction: f32,
    pub(super) color: Color,
    pub(super) slot: usize,
}

#[derive(Clone)]
pub(super) struct WaveOverlay {
    pub(super) duration: f64,
    pub(super) grid: Arc<ResolvedGrid>,
    pub(super) cues: Vec<CueOverlay>,
    pub(super) beat_color: Color,
    pub(super) bar_color: Color,
    pub(super) badge_text_color: Color,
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
pub(super) fn resolve_grid_markers(analysis: &TrackAnalysis, duration: f64) -> ResolvedGrid {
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
    bars.sort_by(f64::total_cmp);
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
        // Bar times are sorted: binary-search the first bar at/after `time - epsilon` and
        // check it and its predecessor instead of scanning every bar for each beat.
        let next = bar_times.partition_point(|bar| *bar < time - match_epsilon);
        let overlaps_bar = bar_times
            .get(next)
            .is_some_and(|bar| (*bar - time).abs() <= match_epsilon)
            || next
                .checked_sub(1)
                .and_then(|previous| bar_times.get(previous))
                .is_some_and(|bar| (*bar - time).abs() <= match_epsilon);
        if overlaps_bar {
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
pub(super) fn visible_grid_markers(
    grid: &ResolvedGrid,
    duration: f64,
    width: f32,
) -> Vec<GridMarker> {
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

pub(super) fn draw_slot_digit(
    mut shape: Shape,
    slot: usize,
    x: f32,
    y: f32,
    color: Color,
) -> Shape {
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

pub(super) fn draw_wave_overlay(overlay: &WaveOverlay, width: f32, height: f32) -> Shape {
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

pub(super) fn cue_overlays(
    analysis: &TrackAnalysis,
    duration: f64,
    p: &Palette,
) -> Vec<CueOverlay> {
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
            .unwrap_or(p.slot_accents[slot]);
        cues.push(CueOverlay {
            fraction: (cue.position_seconds / duration).clamp(0.0, 1.0) as f32,
            color,
            slot,
        });
    }
    cues
}

pub(super) fn wave_overlay(state: &State, deck: usize, duration: f64) -> Option<WaveOverlay> {
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let analysis = state.deck_analysis(deck)?;
    let p = palette(state.settings.theme);
    let grid = cached_grid(deck, duration, analysis);
    let cues = cue_overlays(analysis, duration, p);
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

/// Paints AutoDJ's virtual trim/skip overlay over the visible zoomed waveform window `[t0, t1]`.
///
/// Skipped leading silence / intro (`0.0..cue_in`) and trailing silence / outro
/// (`mix_out..duration`) are dimmed; visible `IN` and `OUT` boundaries get crisp vertical marker
/// lines with a small top flag tick. Zero allocations.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_auto_cue_zoom_overlay(
    mut shape: Shape,
    width: f32,
    height: f32,
    t0: f64,
    t1: f64,
    duration: f64,
    bounds: AutoCueBounds,
    p: &Palette,
) -> Shape {
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || !duration.is_finite()
        || duration <= 0.0
        || !t0.is_finite()
        || !t1.is_finite()
        || t1 <= t0
    {
        return shape;
    }
    let span = t1 - t0;
    if !span.is_finite() || span <= 0.0 {
        return shape;
    }
    let to_x = |seconds: f64| -> f32 { (((seconds - t0) / span) as f32) * width };
    let skip_fill = p.bg.alpha(0.52);

    if let Some(cue_in) = bounds.cue_in_sec
        && cue_in.is_finite()
    {
        let start = t0.max(0.0);
        let end = t1.min(cue_in).min(duration);
        if end > start {
            let x0 = to_x(start).clamp(0.0, width);
            let x1 = to_x(end).clamp(0.0, width);
            if x1 > x0 {
                shape = shape.rect([x0, 0.0, x1 - x0, height], skip_fill);
            }
        }
    }
    if let Some(mix_out) = bounds.mix_out_sec
        && mix_out.is_finite()
    {
        let start = t0.max(mix_out).max(0.0);
        let end = t1.min(duration);
        if end > start {
            let x0 = to_x(start).clamp(0.0, width);
            let x1 = to_x(end).clamp(0.0, width);
            if x1 > x0 {
                shape = shape.rect([x0, 0.0, x1 - x0, height], skip_fill);
            }
        }
    }
    if let Some(cue_in) = bounds.cue_in_sec
        && cue_in.is_finite()
        && cue_in > 0.0
        && cue_in <= duration
        && (t0..=t1).contains(&cue_in)
    {
        shape = draw_auto_cue_zoom_marker(shape, width, height, to_x(cue_in), p.green.alpha(0.9));
    }
    if let Some(mix_out) = bounds.mix_out_sec
        && mix_out.is_finite()
        && mix_out > 0.0
        && mix_out < duration
        && (t0..=t1).contains(&mix_out)
    {
        shape = draw_auto_cue_zoom_marker(shape, width, height, to_x(mix_out), p.amber.alpha(0.9));
    }
    shape
}

/// One crisp trim marker line with a small top flag tick pointing into the visible window.
fn draw_auto_cue_zoom_marker(
    mut shape: Shape,
    width: f32,
    height: f32,
    x: f32,
    color: Color,
) -> Shape {
    if !x.is_finite() || x < 0.0 || x > width {
        return shape;
    }
    let line_w = 2.0_f32.min(width);
    if line_w <= 0.0 {
        return shape;
    }
    let line_left = (x - line_w * 0.5).clamp(0.0, (width - line_w).max(0.0));
    shape = shape.rect([line_left, 0.0, line_w, height], color);
    let flag_w = 7.0_f32.min(width);
    let flag_h = 6.0_f32.min(height * 0.5);
    if flag_w > 0.0 && flag_h > 0.0 {
        let x = x.clamp(0.0, width);
        if x + flag_w <= width {
            shape = shape.fill([[x, 0.0], [x + flag_w, 0.0], [x, flag_h]], color);
        } else if x - flag_w >= 0.0 {
            shape = shape.fill([[x, 0.0], [x - flag_w, 0.0], [x, flag_h]], color);
        }
    }
    shape
}

/// Paints AutoDJ's virtual trim/skip shading and crisp `IN` / `OUT` markers over the full track
/// overview. Zero allocations.
pub(super) fn draw_auto_cue_overview_overlay(
    width: f32,
    height: f32,
    duration: f64,
    bounds: AutoCueBounds,
    p: &Palette,
) -> Shape {
    let mut shape = Shape::new();
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || !duration.is_finite()
        || duration <= 0.0
    {
        return shape;
    }
    let skip_fill = p.bg.alpha(0.55);
    if let Some(cue_in) = bounds.cue_in_sec
        && cue_in.is_finite()
        && cue_in > 0.0
    {
        let fraction = (cue_in / duration).clamp(0.0, 1.0) as f32;
        let x = fraction * width;
        if x > 0.0 {
            shape = shape.rect([0.0, 0.0, x, height], skip_fill);
        }
    }
    if let Some(mix_out) = bounds.mix_out_sec
        && mix_out.is_finite()
        && mix_out < duration
    {
        let fraction = (mix_out / duration).clamp(0.0, 1.0) as f32;
        let x = fraction * width;
        if x < width {
            shape = shape.rect([x, 0.0, width - x, height], skip_fill);
        }
    }
    for (marker, color) in [
        (bounds.cue_in_sec, p.green.alpha(0.9)),
        (bounds.mix_out_sec, p.amber.alpha(0.9)),
    ] {
        if let Some(seconds) = marker
            && seconds.is_finite()
            && seconds > 0.0
            && seconds < duration
        {
            let fraction = (seconds / duration).clamp(0.0, 1.0) as f32;
            let x = fraction * width;
            let line_w = 2.0_f32.min(width);
            let line_left = (x - line_w * 0.5).clamp(0.0, (width - line_w).max(0.0));
            shape = shape.rect([line_left, 0.0, line_w, height], color);
        }
    }
    shape
}

/// Positions one compact `IN` / `OUT` micro-tag at a fractional overview edge. With
/// `place_right` the marker sits at the tag's left edge; otherwise at its right edge.
fn auto_cue_tag_row(
    key: String,
    caption: &'static str,
    fraction: f32,
    place_right: bool,
    color: Color,
    p: &Palette,
) -> El {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let pill = el()
        .h(13.0)
        .px(3.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.bg.alpha(0.84))
        .border(1.0, color.alpha(0.85))
        .center()
        .child(label(caption, 8.0, 850.0, color));
    let mut tags = row()
        .key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .w_full()
        .h_full()
        .items_start()
        .pt(2.0);
    if place_right {
        if fraction > 0.0 {
            tags = tags.child(el().w_frac(fraction).h(0.0).shrink_by(0.0));
        }
        tags.child(pill)
    } else {
        let tail = 1.0 - fraction;
        tags = tags.justify_end().child(pill);
        if tail > 0.0 {
            tags = tags.child(el().w_frac(tail).h(0.0).shrink_by(0.0));
        }
        tags
    }
}

/// Overview overlay layer for AutoDJ trim/skip bounds: dimmed skipped regions, crisp `IN` /
/// `OUT` marker lines and compact `IN` / `OUT` micro-tag pills beside each visible marker.
/// Returns `None` when AUTO is off or no trim bound is active for the deck.
pub(super) fn auto_cue_overview_layer(
    state: &State,
    p: &Palette,
    deck: usize,
    duration: f64,
) -> Option<El> {
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let bounds = state.cached_autodj_visual().cue_bounds[deck.min(1)]?;
    let overlay_palette = palette(state.settings.theme);
    let canvas = canvas_with(move |[width, height], _scale| {
        draw_auto_cue_overview_overlay(width, height, duration, bounds, overlay_palette)
    })
    .key(format!("deck-{deck}-auto-cue-overview"))
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
    .inert();
    let mut layer = el()
        .key(format!("deck-{deck}-auto-cue-overview-layer"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .inert()
        .child(canvas);
    let in_color = p.green.alpha(0.9);
    let out_color = p.amber.alpha(0.9);
    if let Some(cue_in) = bounds.cue_in_sec
        && cue_in.is_finite()
    {
        let fraction = (cue_in / duration).clamp(0.0, 1.0) as f32;
        layer = layer.child(auto_cue_tag_row(
            format!("deck-{deck}-auto-cue-in-tag"),
            "IN",
            fraction,
            fraction <= 0.82,
            in_color,
            p,
        ));
    }
    if let Some(mix_out) = bounds.mix_out_sec
        && mix_out.is_finite()
    {
        let fraction = (mix_out / duration).clamp(0.0, 1.0) as f32;
        layer = layer.child(auto_cue_tag_row(
            format!("deck-{deck}-auto-cue-out-tag"),
            "OUT",
            fraction,
            fraction < 0.18,
            out_color,
            p,
        ));
    }
    Some(layer)
}

pub(super) fn progress_bar(state: &State, deck: usize, accent: Color, wave_height: f32) -> El {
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

    if let Some(overlay) = wave_overlay(state, deck, duration) {
        well = well.child(
            canvas_with(move |[width, height], _scale| draw_wave_overlay(&overlay, width, height))
                .key(format!("deck-{deck}-wave-overlay"))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .inert(),
        );
    }
    if let Some(layer) = auto_cue_overview_layer(state, p, deck, duration) {
        well = well.child(layer);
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

pub(super) fn transport_buttons(state: &State, deck: usize, accent: Color) -> El {
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let p = palette(state.settings.theme);
    let live = state.deck_source_live(deck);
    // Narrow dual-deck strips keep every transport/loop control on the fixed 24 pt row: tighter
    // gaps and padding plus no wrapping keep them clear of the overview waveform below.
    let compact = state.settings.layout == LayoutMode::DualDeck && state.window_size()[0] < 1320.0;
    let chip_px = if compact { 3.0 } else { 7.0 };
    let button_px = if compact { 4.0 } else { 7.0 };
    let control_gap = if compact { 1.0 } else { 2.0 };
    // File-only controls stay live in FILE mode and are only dimmed/disabled while the deck is
    // sourcing LIVE. Always write disabled(live) and opacity explicitly so a node that was
    // disabled in LIVE mode is re-enabled when the deck returns to FILE.
    let playing = state.deck_playing[deck] && !live;
    let looping = !live && state.params.get_bool(ParamId::DECK_LOOPS[deck]);
    let ab = !live && state.params.get_bool(ParamId::DECK_LOOP_ABS[deck]);
    let file_only = |button: El| {
        button
            .disabled(live)
            .opacity(if live { LIVE_DISABLED_OPACITY } else { 1.0 })
    };

    let mut play = file_only(
        labeled_icon_button(
            p,
            format!("deck-{deck}-play"),
            if playing { "PAUSE" } else { "PLAY" },
            if playing { &PAUSE } else { &PLAY },
            playing,
            accent,
        )
        .px(button_px)
        .min_w(if compact { 56.0 } else { 66.0 })
        .border(1.0, if playing { accent } else { accent.alpha(0.55) })
        .on_press(move |state: &mut State| {
            if !state.deck_source_live(deck) {
                state.toggle_play(deck);
            }
        }),
    );
    if !live {
        play = play.learn_press(state, MidiAction::DeckPlayPause(deck));
    }

    let mut cue = file_only(
        labeled_icon_button(
            p,
            format!("deck-{deck}-cue-jump"),
            "CUE",
            &CUE,
            false,
            p.amber,
        )
        .px(button_px)
        .on_press(move |state: &mut State| {
            if !state.deck_source_live(deck) {
                if state.shift_held {
                    state.set_cue(deck);
                } else {
                    state.jump_to_cue(deck);
                }
            }
        }),
    );
    if !live {
        cue = cue.learn_press(state, MidiAction::DeckCue(deck));
    }

    let restart = file_only(
        dense_chip(
            p,
            format!("deck-{deck}-restart"),
            "↶",
            false,
            accent,
            move |state| state.seek_fraction(deck, 0.0),
        )
        .px(chip_px)
        .label("Return to track start"),
    );
    let previous = file_only(
        labeled_icon_button(
            p,
            format!("deck-{deck}-previous"),
            if single { "PREVIOUS" } else { "PREV" },
            &PREVIOUS_TRACK,
            false,
            accent,
        )
        .px(button_px)
        .label("Play previous crate track")
        .on_press(move |state: &mut State| {
            if !state.deck_source_live(deck) {
                state.step_crate_playback(deck, -1);
            }
        }),
    );

    let next = file_only(
        labeled_icon_button_trailing(
            p,
            format!("deck-{deck}-next"),
            if single { "NEXT TRACK" } else { "NEXT" },
            &NEXT_TRACK,
            false,
            accent,
        )
        .px(button_px)
        .label("Play next crate track")
        .on_press(move |state: &mut State| {
            if !state.deck_source_live(deck) {
                state.step_crate_playback(deck, 1);
            }
        }),
    );

    let playback = row()
        .gap(control_gap)
        .items_center()
        .shrink_by(0.0)
        .child(restart)
        .child(play)
        .child(cue)
        .child(previous)
        .child(next);

    let mut loop_button = file_only(
        labeled_icon_button(
            p,
            format!("deck-{deck}-loop"),
            "LOOP",
            &LOOP,
            looping || ab,
            accent,
        )
        .px(button_px)
        .on_press(move |state: &mut State| {
            if !state.deck_source_live(deck) {
                if state.shift_held {
                    state.toggle_deck_loop(deck);
                } else {
                    state.beat_loop(deck, 0);
                }
            }
        }),
    );
    if !live {
        loop_button = loop_button.learn_press(state, ParamId::DECK_LOOPS[deck]);
    }
    let count = match state.loop_beats[deck] {
        1 => "1",
        2 => "2",
        4 => "4",
        8 => "8",
        16 => "16",
        _ => "32",
    };
    let loop_controls = row()
        .gap(control_gap)
        .items_center()
        .shrink_by(0.0)
        .child(loop_button)
        .child(file_only(
            dense_chip(
                p,
                format!("deck-{deck}-halve"),
                "1/2",
                false,
                accent,
                move |state| {
                    if state.shift_held {
                        state.set_loop_a(deck);
                    } else {
                        state.beat_loop(deck, -1);
                    }
                },
            )
            .px(chip_px),
        ))
        .child(file_only(
            dense_chip(
                p,
                format!("deck-{deck}-loop-ab"),
                count,
                ab,
                accent,
                move |state| {
                    if state.shift_held {
                        state.toggle_loop_ab(deck);
                    } else {
                        state.beat_loop(deck, 0);
                    }
                },
            )
            .px(chip_px)
            .learn_press(state, ParamId::DECK_LOOP_ABS[deck]),
        ))
        .child(file_only(
            dense_chip(
                p,
                format!("deck-{deck}-double"),
                "2x",
                false,
                accent,
                move |state| {
                    if state.shift_held {
                        state.set_loop_b(deck);
                    } else {
                        state.beat_loop(deck, 1);
                    }
                },
            )
            .px(chip_px),
        ));
    // Keep the loop switch and its markers together on one row when the deck is wide; narrow
    // decks drop wrapping so the strip never grows past the fixed CONTROL_H_SMALL row.
    let mut strip = row()
        .w_full()
        .gap(if compact { 3.0 } else { 5.0 })
        .items_center()
        .justify_between();
    if !compact {
        strip = strip.flex_wrap();
    }
    strip.child(playback).child(loop_controls)
}

pub(super) fn packed_cue_color(value: u32) -> Option<Color> {
    rune::color::hex(&format!("#{:06x}", value & 0x00FF_FFFF))
}

/// Four hot-cue pads plus compact downbeat and ±10 ms beat-grid controls. Every handler calls a
/// `State` action; no cache mutation or file I/O happens in the view.
pub(super) fn hot_cue_grid_strip(
    state: &State,
    deck: usize,
    accent: Color,
    max_width: Option<f32>,
) -> El {
    let p = palette(state.settings.theme);
    let live = state.deck_source_live(deck);
    // Hot cues are file actions. They are disabled in LIVE mode or when the FILE deck has no
    // editable, file-backed track loaded; in ordinary FILE playback they stay interactive.
    let enabled = !live && state.deck_controls_available(deck);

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
            .unwrap_or(p.slot_accents[slot]);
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
                    cue_color.alpha(0.45)
                },
            )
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
                                if populated { p.bg } else { cue_color },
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
        pad = pad
            .disabled(!enabled)
            .opacity(if enabled { 1.0 } else { 0.48 })
            .cursor(Cursor::Pointer)
            .hover_fill(if populated {
                cue_color.alpha(0.28)
            } else {
                p.control_hover
            })
            .hover_border(cue_color)
            .on_press(move |state: &mut State| {
                if !state.deck_controls_available(deck) {
                    return;
                }
                if state.shift_held {
                    state.clear_hot_cue(deck, slot);
                } else {
                    state.press_hot_cue(deck, slot);
                }
            });
        if !state.learn.active() {
            pad = pad.on_secondary_press(
                move |state: &mut State, _: rune::PointerPress, _: &mut rune::Tx| {
                    if state.deck_controls_available(deck) {
                        state.clear_hot_cue(deck, slot);
                    }
                },
            );
        } else if enabled {
            pad = pad.learn_press(state, MidiAction::HotCue { deck, slot });
        }
        strip = strip.child(pad);
    }

    let single = state.settings.layout == LayoutMode::SingleDeck;
    let jumps = if single {
        [("◀ 4 BEATS", -4), ("4 BEATS ▶", 4)]
    } else {
        [("◀ 4", -4), ("4 ▶", 4)]
    };
    for (caption, beats) in jumps {
        strip = strip.child(
            tiny_button(
                p,
                format!("deck-{deck}-jump-{beats}"),
                caption,
                false,
                accent,
                move |state| state.beat_jump(deck, beats),
            )
            .size(if single { 76. } else { 28. }, HOT_CUE_STRIP_H)
            .shrink_by(0.0)
            .px(0.0)
            .py(0.0)
            .center()
            .disabled(!enabled)
            .opacity(if enabled { 1.0 } else { 0.48 }),
        );
    }
    super::probe(
        strip,
        if deck == 0 {
            "cue-grid-a"
        } else {
            "cue-grid-b"
        },
    )
}

pub(super) fn nudge_group(state: &State, deck: usize, accent: Color, side_w: f32) -> El {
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
    let side_w = side_panel_width(wave_height);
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
    let open = state.library_visible;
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
                    move |state| state.request_deck_source(deck, false),
                ),
                tiny_button(
                    p,
                    format!("deck-{deck}-source-live"),
                    "LIVE",
                    live,
                    accent,
                    move |state| state.request_deck_source(deck, true),
                ),
                tiny_button(
                    p,
                    format!("deck-{deck}-crate"),
                    "CRATE",
                    open,
                    accent,
                    move |state| state.open_crate(deck),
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

/// Horizontal segmented LED meter: reuses the shared three-zone green/amber/red LED helper
/// (dim unlit backing, 1 px seams, live peak cap) with stacked compact L/R labels.
fn live_meter_bar(state: &State, deck: usize, channel: usize) -> El {
    let p = palette(state.settings.theme);
    row()
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            label(if channel == 0 { "L" } else { "R" }, 8.0, 700.0, p.dim)
                .w(7.0)
                .shrink_by(0.0),
        )
        .child(
            segmented_horizontal_flex(
                p,
                &state.live_input_segments[deck][channel],
                LIVE_METER_BAR_H,
            )
            .key(format!(
                "deck-{deck}-input-meter-{}",
                if channel == 0 { "l" } else { "r" }
            )),
        )
}

/// Compact latched CLIP pill docked at the right end of the live meter dock.
fn live_clip_pill(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let clip = state.live_input_clip[deck];
    el().key(format!("deck-{deck}-input-clip"))
        .h(14.0)
        .px(4.0)
        .shrink_by(0.0)
        .radius(1.5)
        .fill(if clip { p.red } else { p.well })
        .border(1.0, if clip { p.red } else { p.line })
        .center()
        .help("Latched live input clip; click the OK/DROPS badge to reset.")
        .child(label(
            "CLIP",
            8.0,
            800.0,
            if clip { p.panel } else { p.dim },
        ))
}

/// Clickable live-input health badge: green OK, red DROPS. Activating it resets the raw underrun
/// and overrun counters and the latched clip flag. Shows a muted STANDBY pill while the LIVE
/// input power switch is OFF.
fn live_health_badge(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let underruns = state.deck_input_underruns[deck];
    let overruns = state.deck_input_overruns[deck];
    if !state.deck_live_is_on(deck) {
        return el()
            .key(format!("deck-{deck}-input-health"))
            .role("status")
            .label("Live input standby")
            .h(CONTROL_H_SMALL)
            .px(6.0)
            .shrink_by(0.0)
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, p.line)
            .center()
            .child(label("STANDBY", TYPE_META, 800.0, p.dim));
    }
    if crate::live_input_identity_from_status(&state.deck_input_status[deck]).is_none() {
        return el().key(format!("deck-{deck}-input-health")).inert();
    }
    let healthy = underruns == 0 && overruns == 0;
    let color = if healthy { p.green } else { p.red };
    let caption = if healthy { "OK" } else { "DROPS" };
    el().key(format!("deck-{deck}-input-health"))
        .role("button")
        .label(format!(
            "Live input health {caption}: {underruns} underruns, {overruns} overruns. Activate to reset."
        ))
        .help(format!(
            "Live input health: UR {underruns} · OR {overruns} ({underruns} underruns, {overruns} overruns). Click to reset counters and clip latch."
        ))
        .focusable(true)
        .h(CONTROL_H_SMALL)
        .px(6.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(if healthy { p.well } else { p.red.alpha(0.16) })
        .border(1.0, color.alpha(if healthy { 0.6 } else { 0.95 }))
        .hover_fill(if healthy {
            p.control_hover
        } else {
            p.red.alpha(0.24)
        })
        .hover_border(color)
        .cursor(Cursor::Pointer)
        .center()
        .on_press(move |state: &mut State| state.reset_live_input_stats(deck))
        .child(label(caption, TYPE_META, 800.0, color))
}

/// Appends the scrolling LIVE input waveform bars into a prepared canvas shape: thin mirrored
/// bars centred vertically, oldest at the left and newest at the right so fresh peaks enter on
/// the right and scroll left.
fn draw_live_waveform_into(
    mut shape: Shape,
    samples: &[f32; INPUT_WAVEFORM_BINS],
    width: f32,
    height: f32,
    color: Color,
) -> Shape {
    if width <= 0.0 || height <= 0.0 {
        return shape;
    }
    let pitch = width / INPUT_WAVEFORM_BINS as f32;
    let bar_width = (pitch * 0.58).clamp(0.75, 3.0);
    let center = height * 0.5;
    let max_half = (height * 0.5 - 2.5).max(1.0);
    for (index, sample) in samples.iter().enumerate() {
        let peak = live_wave_peak(*sample);
        if peak <= 0.0005 {
            continue;
        }
        let half = live_wave_bar_half(peak, max_half);
        let x = index as f32 * pitch + (pitch - bar_width) * 0.5;
        shape = shape.rect([x, center - half, bar_width, half * 2.0], color);
    }
    shape
}

/// Sanitizes one live waveform bin to a finite 0..=1 peak; invalid samples draw nothing.
fn live_wave_peak(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.abs().clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Mirrored half-height for one waveform bar: a gentle curve keeps quiet signals readable while
/// loud peaks still nearly fill the well.
fn live_wave_bar_half(peak: f32, max_half: f32) -> f32 {
    let max_half = max_half.max(0.0);
    (peak.clamp(0.0, 1.0).sqrt() * max_half).clamp(0.6, max_half.max(0.6))
}

/// Main LIVE visual slot: a full-width waveform well (same size as the FILE progress well) with
/// the stereo L/R meters and CLIP pill docked along its bottom edge.
fn live_canvas(state: &State, deck: usize, accent: Color) -> El {
    let live_on = state.deck_live_is_on(deck);
    let muted = state.deck_input_muted[deck];
    let wave_color = if !live_on {
        accent.alpha(0.18)
    } else if muted {
        accent.alpha(0.35)
    } else {
        accent.alpha(0.92)
    };
    // Paint-time reads come from the shared sample ring gated by the per-deck live revision, so
    // incoming LIVE waveform updates repaint the canvas without rebuilding the view tree.
    let samples_arc = Arc::clone(&state.live_input_waveform_shared[deck]);
    canvas_with_live(
        &state.live_input_wave_rev[deck],
        move |[width, height], _scale, shape| {
            let samples = samples_arc
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            draw_live_waveform_into(shape, &samples, width, height, wave_color)
        },
    )
    .key(format!("deck-{deck}-live-wave-canvas"))
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.))
    .inert()
}

pub(super) fn live_wave_canvas(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    el().key(format!("deck-{deck}-live-wave"))
        .w_full()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1., p.line)
        .clip_y()
        .child(live_canvas(state, deck, accent))
}

pub(super) fn live_meters(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    row()
        .key(format!("deck-{deck}-live-meter-dock"))
        .w_full()
        .px(6.)
        .items_center()
        .gap(6.0)
        .child(
            col()
                .key(format!("deck-{deck}-input-meter"))
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .items_center()
                .child(live_meter_bar(state, deck, 0))
                .child(live_meter_bar(state, deck, 1)),
        )
        .child(live_clip_pill(state, deck))
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1., p.line)
}

pub(super) fn live_wave_slot(state: &State, deck: usize, accent: Color, wave_height: f32) -> El {
    col()
        .w_full()
        .h(wave_height)
        .child(live_wave_canvas(state, deck, accent).grow(1.))
        .child(live_meters(state, deck).h(LIVE_METER_DOCK_H))
}

/// Reclaimed LIVE transport row: IN label + capped device selector, stream readout, health badge,
/// ON / OFF power switch and MUTE, all on one CONTROL_H_SMALL row.
pub(super) fn live_control_bar(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    let live_on = state.deck_live_is_on(deck);
    let muted = state.deck_input_muted[deck];
    let power = tiny_button(
        p,
        format!("deck-{deck}-live-power"),
        if live_on { "ON" } else { "OFF" },
        live_on,
        p.green,
        move |state| state.toggle_live_enabled(deck),
    )
    .role("switch")
    .checked(live_on)
    .h(CONTROL_H_SMALL)
    .shrink_by(0.0)
    .center()
    .label(if live_on {
        "Live input ON; activate to turn OFF (standby)"
    } else {
        "Live input OFF (standby); activate to turn ON"
    })
    .help(if live_on {
        "Turn live input OFF (standby)"
    } else {
        "Turn live input ON"
    });
    let mute = tiny_button(
        p,
        format!("deck-{deck}-live-mute"),
        "MUTE",
        live_on && muted,
        p.amber,
        move |state| {
            if state.deck_live_is_on(deck) {
                state.toggle_live_mute(deck);
            }
        },
    )
    .h(CONTROL_H_SMALL)
    .shrink_by(0.0)
    .center()
    .label(if !live_on {
        "Live input OFF (standby); turn ON to enable MUTE"
    } else if muted {
        "Live input muted; activate to unmute"
    } else {
        "Mute live input"
    })
    .help(if !live_on {
        "MUTE is available when the live input is ON"
    } else {
        "Silence this deck's live input while keeping the capture stream warm"
    })
    .disabled(!live_on)
    .opacity(if live_on { 1.0 } else { LIVE_DISABLED_OPACITY });
    let device = dropdown_trigger(state, p, DropdownId::DeckInput(deck), accent, 280.0)
        .h(CONTROL_H_SMALL)
        .min_h(CONTROL_H_SMALL)
        .w_frac(
            if state.compact() && state.settings.layout == LayoutMode::DualDeck {
                0.45
            } else {
                0.5
            },
        )
        .max_w(280.)
        .min_w(0.0)
        .shrink_by(1.0);
    let info_text = text(state.live_input_info[deck].get().to_string())
        .key(format!("deck-{deck}-input-info"))
        .font(
            TextStyle::new(TYPE_META - 1.0, 600.0)
                .mono()
                .features("'tnum' 1"),
        )
        .color(p.ink)
        .min_w(0.0)
        .shrink_by(0.0)
        .live_text(&state.live_input_info[deck]);
    // Keep the stream readout, health badge, ON/OFF switch and MUTE at full content width; the IN
    // selector (capped at 50% via w_frac) gives up width first so metadata never turns into an ellipsis.
    let right = row()
        .grow(1.0)
        .min_w(0.0)
        .shrink_by(0.0)
        .items_center()
        .justify_end()
        .gap(5.0)
        .child(info_text)
        .child(live_health_badge(state, deck))
        .child(power)
        .child(mute);
    row()
        .key(format!("deck-{deck}-live-controls"))
        .w_full()
        .h(CONTROL_H_SMALL)
        .min_h(CONTROL_H_SMALL)
        .items_center()
        .gap(4.0)
        .child(label("IN", TYPE_META, 800.0, p.dim).shrink_by(0.0))
        .child(device)
        .child(right)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiveKnobKind {
    Gain,
    Hpf,
    Width,
    Buf,
}

const LIVE_KNOB_TEXT_SIZE: f32 = 8.0;

fn live_gain_fraction(db: f32) -> f32 {
    let db = if db.is_finite() { db } else { 0.0 };
    ((db - LIVE_GAIN_MIN_DB) / (LIVE_GAIN_MAX_DB - LIVE_GAIN_MIN_DB)).clamp(0.0, 1.0)
}

fn live_gain_from_fraction(fraction: f32) -> f32 {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.5
    };
    (LIVE_GAIN_MIN_DB + fraction * (LIVE_GAIN_MAX_DB - LIVE_GAIN_MIN_DB))
        .clamp(LIVE_GAIN_MIN_DB, LIVE_GAIN_MAX_DB)
}

fn live_hpf_fraction(hz: f32) -> f32 {
    if !hz.is_finite() || hz <= 0.0 {
        0.0
    } else {
        let span = MAX_LIVE_HPF_HZ - MIN_LIVE_HPF_HZ;
        let fraction = (hz.clamp(MIN_LIVE_HPF_HZ, MAX_LIVE_HPF_HZ) - MIN_LIVE_HPF_HZ) / span;
        LIVE_HPF_OFF_FRACTION + fraction * (1.0 - LIVE_HPF_OFF_FRACTION)
    }
}

fn live_hpf_from_fraction(fraction: f32) -> f32 {
    if !fraction.is_finite() || fraction < LIVE_HPF_OFF_FRACTION {
        return 0.0;
    }
    let fraction =
        ((fraction - LIVE_HPF_OFF_FRACTION) / (1.0 - LIVE_HPF_OFF_FRACTION)).clamp(0.0, 1.0);
    MIN_LIVE_HPF_HZ + fraction * (MAX_LIVE_HPF_HZ - MIN_LIVE_HPF_HZ)
}

fn live_width_fraction(pct: f32) -> f32 {
    if pct.is_finite() {
        (pct / 100.0).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn live_width_from_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0) * 100.0
    } else {
        100.0
    }
}

fn live_buf_fraction(ms: f32) -> f32 {
    if ms.is_finite() {
        ((ms - MIN_LIVE_BUFFER_MS) / (MAX_LIVE_BUFFER_MS - MIN_LIVE_BUFFER_MS)).clamp(0.0, 1.0)
    } else {
        (crate::audio::input::DEFAULT_LIVE_BUFFER_MS - MIN_LIVE_BUFFER_MS)
            / (MAX_LIVE_BUFFER_MS - MIN_LIVE_BUFFER_MS)
    }
}

fn live_buf_from_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        MIN_LIVE_BUFFER_MS + fraction.clamp(0.0, 1.0) * (MAX_LIVE_BUFFER_MS - MIN_LIVE_BUFFER_MS)
    } else {
        crate::audio::input::DEFAULT_LIVE_BUFFER_MS
    }
}

fn live_gain_text(db: f32) -> String {
    let db = if db.is_finite() { db } else { 0.0 };
    let db = if db.abs() < 0.05 { 0.0 } else { db };
    format!("{db:+.1} dB")
}

/// Self-contained runtime live knob: local dial icons, drag saved in drag.data with dy/150 like
/// the ParamId-bound controls, and double-click reset to the locked default.
#[allow(clippy::too_many_arguments)]
fn live_knob(
    state: &State,
    deck: usize,
    key: String,
    caption: &'static str,
    kind: LiveKnobKind,
    fraction: f32,
    display: String,
    accent: Color,
    dial: f32,
    label_width: f32,
) -> El {
    let p = palette(state.settings.theme);
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let sweep = std::f32::consts::FRAC_PI_4 * 3.0;
    let angle = (fraction * 2.0 - 1.0) * sweep;
    let dial_el = el()
        .size(dial, dial)
        .shrink_by(0.0)
        .child(
            icon(&LIVE_KNOB_SCALE, dial)
                .color(p.muted.alpha(0.6))
                .absolute(0.0, 0.0),
        )
        .child(
            icon(&LIVE_KNOB_FACE, dial)
                .color(p.panel_hi)
                .absolute(0.0, 0.0),
        )
        .child(
            icon(&LIVE_KNOB_POINTER, dial)
                .color(accent)
                .absolute(0.0, 0.0)
                .origin(0.5, 0.5)
                .rotate(angle),
        );
    col()
        .key(key)
        .role("slider")
        .label(format!(
            "Deck {} live {caption}",
            if deck == 0 { "A" } else { "B" }
        ))
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .cursor(Cursor::Pointer)
        .child(dial_el)
        .child(
            label(caption, LIVE_KNOB_TEXT_SIZE, 700.0, p.muted)
                .truncate()
                .max_w(label_width),
        )
        .child(
            text(display)
                .font(
                    TextStyle::new(LIVE_KNOB_TEXT_SIZE, 600.0)
                        .mono()
                        .features("'tnum' 1"),
                )
                .color(p.ink)
                .truncate()
                .max_w(label_width),
        )
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = fraction;
            }
            let next = (drag.data - drag.dy / LIVE_KNOB_TRAVEL).clamp(0.0, 1.0);
            match kind {
                LiveKnobKind::Gain => {
                    state.set_param(ParamId::DECK_GAINS[deck], live_gain_from_fraction(next))
                }
                LiveKnobKind::Hpf => state.set_live_hpf_hz(deck, live_hpf_from_fraction(next)),
                LiveKnobKind::Width => {
                    state.set_live_width_pct(deck, live_width_from_fraction(next))
                }
                LiveKnobKind::Buf => state.set_live_buf_ms(deck, live_buf_from_fraction(next)),
            }
        })
        .on_double_press(move |state: &mut State| match kind {
            LiveKnobKind::Gain => state.set_param(ParamId::DECK_GAINS[deck], 0.0),
            LiveKnobKind::Hpf => state.set_live_hpf_hz(deck, 0.0),
            LiveKnobKind::Width => state.set_live_width_pct(deck, 100.0),
            LiveKnobKind::Buf => state.set_live_buf_ms(deck, 25.0),
        })
}

/// 2x2 live knob block: GAIN / HPF on the top row, WIDTH / BUF on the bottom row, separated by
/// a single subtle 1 pt horizontal rule. Dials size to the available cell so captions never
/// overflow.
fn live_dials(state: &State, deck: usize, accent: Color, dial: f32, label_width: f32) -> [El; 4] {
    let p = palette(state.settings.theme);
    let gain = state.param(ParamId::DECK_GAINS[deck]);
    let hpf = state.live_hpf_hz[deck];
    let width_pct = state.live_width_pct[deck];
    let buf = state.live_buf_ms[deck];
    [
        live_knob(
            state,
            deck,
            format!("deck-{deck}-live-gain"),
            "GAIN",
            LiveKnobKind::Gain,
            live_gain_fraction(gain),
            live_gain_text(gain),
            accent,
            dial,
            label_width,
        ),
        live_knob(
            state,
            deck,
            format!("deck-{deck}-live-hpf"),
            "HPF",
            LiveKnobKind::Hpf,
            live_hpf_fraction(hpf),
            crate::live_hpf_text(hpf),
            p.amber,
            dial,
            label_width,
        ),
        live_knob(
            state,
            deck,
            format!("deck-{deck}-live-width"),
            "WIDTH",
            LiveKnobKind::Width,
            live_width_fraction(width_pct),
            format!(
                "{:.0}%",
                if width_pct.abs() < 0.05 {
                    0.0
                } else {
                    width_pct
                }
            ),
            p.violet,
            dial,
            label_width,
        ),
        live_knob(
            state,
            deck,
            format!("deck-{deck}-live-buf"),
            "BUF",
            LiveKnobKind::Buf,
            live_buf_fraction(buf),
            format!("{:.0} ms", buf),
            p.blue,
            dial,
            label_width,
        ),
    ]
}

pub(super) fn live_knob_column(state: &State, deck: usize, accent: Color, width: f32) -> El {
    col()
        .w(width)
        .h_full()
        .shrink_by(0.)
        .items_center()
        .justify_between()
        .children(live_dials(state, deck, accent, 28., width).map(|dial| dial.grow(0.).w_full()))
}

pub(super) fn live_knob_grid(
    state: &State,
    deck: usize,
    accent: Color,
    width: f32,
    height: f32,
) -> El {
    let p = palette(state.settings.theme);
    let cell_w = width.max(0.0) * 0.5;
    let label_width = (cell_w - 2.0).max(18.0);
    let cell_h = ((height - 1.0) * 0.5).max(24.0);
    let text_block = 2.0 * LIVE_KNOB_TEXT_SIZE * 1.25 + 1.0;
    // Roughly 4 pt smaller than the previous fill to match the Master's secondary dials
    // (SWEEP/THRESH/CUE MIX), leaving breathing room around the labels and divider.
    let dial = (cell_h - text_block - 4.0).clamp(14.0, 32.0);
    let [gain, hpf, width_control, buf] = live_dials(state, deck, accent, dial, label_width);
    let pair = |a, b| {
        row()
            .w_full()
            .grow(1.)
            .min_h(0.)
            .items_center()
            .child(a)
            .child(b)
    };
    let top = pair(gain, hpf);
    let bottom = pair(width_control, buf);
    col()
        .w(width)
        .h(height)
        .shrink_by(0.0)
        .items_center()
        .child(top)
        .child(el().w_full().h(1.0).shrink_by(0.0).fill(p.line))
        .child(bottom)
}

/// Dual-deck LIVE side panel with the exact width and height of the FILE GAIN/PITCH panel.
fn live_knob_panel(state: &State, deck: usize, accent: Color, wave_height: f32) -> El {
    let side_w = side_panel_width(wave_height);
    let height = wave_height + DECK_ROW_GAP + CONTROL_H_SMALL;
    live_knob_grid(state, deck, accent, side_w, height).key(format!("deck-{deck}-live-knob-panel"))
}

/// Single-deck LIVE knob panel matching the FILE dedicated panel footprint.
fn single_live_control_panel(state: &State, deck: usize, accent: Color, height: f32) -> El {
    let p = palette(state.settings.theme);
    let content_w = SINGLE_DECK_CONTROL_W - 16.0;
    let content_h = (height - 4.0).max(0.0);
    row()
        .key(format!("deck-{deck}-live-knob-panel"))
        .w(SINGLE_DECK_CONTROL_W)
        .h(height)
        .shrink_by(0.0)
        .px(7.0)
        .py(1.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(live_knob_grid(state, deck, accent, content_w, content_h))
}

/// One quick Live Input Preset pad matching the FILE hot-cue pad anatomy: the square slot
/// number badge is vertically centered on the left, with the preset title and compact
/// `BUF · HPF · WIDTH` readout stacked to its right. Inactive pads stay dark neutral with a
/// hollow slot-colored number outline; the active pad carries a subtle tinted fill, a
/// full-perimeter slot-colored border and a solid filled number badge.
fn live_preset_pad(state: &State, deck: usize, slot: usize) -> El {
    let p = palette(state.settings.theme);
    let preset = state.live_presets[deck][slot];
    let color = p.slot_accents[slot];
    let compact_pad =
        state.settings.layout == LayoutMode::DualDeck && state.window_size()[0] < 1560.;
    let pad_label = match preset.label {
        "STREAM / CABLE" if compact_pad => "STREAM/CABLE",
        name => name,
    };
    let active = state.live_preset_active[deck] == Some(slot);
    let save_armed = state.live_preset_save_armed[deck];
    let subline = crate::live_preset_values_text(preset.buf_ms, preset.hpf_hz, preset.width_pct);
    let badge_fill = if active { color } else { p.panel_hi };
    let badge_ink = if active { p.well } else { color };
    let deck_tag = if deck == 0 { "A" } else { "B" };
    let accessible = format!(
        "Deck {deck_tag} live input preset {}: {} ({subline}).{}",
        slot + 1,
        preset.label,
        if save_armed {
            " Save armed: click to overwrite with current settings."
        } else {
            ""
        }
    );
    el().key(format!("deck-{deck}-live-preset-{slot}"))
        .role("button")
        .label(accessible)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(HOT_CUE_STRIP_H)
        .px(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active { color.alpha(0.18) } else { p.well })
        .border(1.0, if active { color } else { p.line })
        .hover_fill(if active {
            color.alpha(0.28)
        } else {
            p.control_hover
        })
        .hover_border(if active { color } else { color.alpha(0.75) })
        .cursor(Cursor::Pointer)
        .help(if save_armed {
            format!(
                "Overwrite live preset {} ({}) with the current BUF/HPF/WIDTH.",
                slot + 1,
                preset.label
            )
        } else {
            format!(
                "Recall live preset {}: {} ({subline}).",
                slot + 1,
                preset.label
            )
        })
        .on_press(move |state: &mut State| state.press_live_preset(deck, slot))
        .child(
            row()
                .w_full()
                .h(HOT_CUE_STRIP_H)
                .items_center()
                .gap(4.0)
                .child(
                    el().w(17.0)
                        .h(16.0)
                        .shrink_by(0.0)
                        .radius(2.0)
                        .fill(badge_fill)
                        .border(1.0, color)
                        .center()
                        .child(label(&format!("{}", slot + 1), TYPE_META, 800.0, badge_ink)),
                )
                .child(
                    label(
                        pad_label,
                        if compact_pad { 8. } else { TYPE_META },
                        700.,
                        if active { p.ink } else { p.muted },
                    )
                    .truncate()
                    .grow(1.)
                    .min_w(0.),
                ),
        )
}

/// Four quick Live Input Preset pads occupying the waveform container's width.
fn live_preset_strip(state: &State, deck: usize) -> El {
    let mut strip = row()
        .key(format!("deck-{deck}-live-presets"))
        .h(HOT_CUE_STRIP_H)
        .min_h(HOT_CUE_STRIP_H)
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .items_center();
    for slot in 0..4 {
        strip = strip.child(live_preset_pad(state, deck, slot));
    }
    strip
}

/// SAVE + RESET replace the FILE beat-jump buttons. SAVE uses the native active
/// amber button state while overwrite arming is armed; RESET returns the live knobs to flat
/// defaults and clears the active preset selection, dimming only when everything is flat and
/// no preset is selected.
fn live_preset_actions(state: &State, deck: usize, width: f32) -> El {
    let p = palette(state.settings.theme);
    let save_armed = state.live_preset_save_armed[deck];
    let can_reset = state.live_reset_available(deck);
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let action = |key: String,
                  caption: &'static str,
                  glyph: &'static Icon,
                  active: bool,
                  accent: Color| {
        row()
            .key(key)
            .role("button")
            .focusable(true)
            .cursor(Cursor::Pointer)
            .fill(if active { accent } else { p.panel_hi })
            .border(1., p.line)
            .radius(HARDWARE_RADIUS)
            .hover_border(accent)
            .gap(5.)
            .child(icon(glyph, super::theme::ICON_LG).color(if active { p.bg } else { p.muted }))
            .children(single.then(|| {
                label(
                    caption,
                    TYPE_META,
                    700.,
                    if active { p.bg } else { p.muted },
                )
            }))
    };
    let save=action(format!("deck-{deck}-live-preset-save"),"SAVE",&super::icons::PRESET,save_armed,p.amber)
    .on_press(move|state:&mut State|state.toggle_live_preset_save(deck))
    .grow(1.0)
    .min_w(0.0)
    .h(HOT_CUE_STRIP_H)
    .px(1.0)
    .py(0.0)
    .center()
    .label("Save current live settings to a preset")
    .help(if save_armed {
        "Preset save armed: click a pad to overwrite it with the current BUF/HPF/WIDTH. Click SAVE again to cancel."
    } else {
        "Arm preset overwrite: the next pad click stores current BUF/HPF/WIDTH in that slot."
    });
    let reset = action(
        format!("deck-{deck}-live-preset-reset"),
        "RESET",
        &super::icons::RESET,
        false,
        p.blue,
    )
    .on_press(move |state: &mut State| {
        if state.live_reset_available(deck) {
            state.reset_live_knobs(deck)
        }
    })
    .grow(1.0)
    .min_w(0.0)
    .h(HOT_CUE_STRIP_H)
    .px(1.0)
    .py(0.0)
    .center()
    .label("Reset live knobs to flat defaults and clear preset selection")
    .help(if can_reset {
        "Reset GAIN +0.0 dB, HPF OFF, WIDTH 100%, BUF 25 ms and clear the active preset."
    } else {
        "Reset is available when a live knob is off its flat default or a preset is selected."
    })
    .disabled(!can_reset)
    .opacity(if can_reset { 1.0 } else { 0.42 });
    row()
        .key(format!("deck-{deck}-live-preset-actions"))
        .w(width)
        .h(HOT_CUE_STRIP_H)
        .min_h(HOT_CUE_STRIP_H)
        .shrink_by(0.0)
        .gap(3.)
        .items_center()
        .child(save)
        .child(reset)
}

/// LIVE bottom row: the four preset pads match the waveform container width, while SAVE/RESET
/// occupy the FILE beat-jump slots.
pub(super) fn live_bottom_row(state: &State, deck: usize, actions_width: f32) -> El {
    row()
        .key(format!("deck-{deck}-live-bottom"))
        .w_full()
        .h(HOT_CUE_STRIP_H)
        .min_h(HOT_CUE_STRIP_H)
        .gap(3.)
        .items_center()
        .child(live_preset_strip(state, deck))
        .child(live_preset_actions(state, deck, actions_width))
}

fn deck_identity(state: &State, deck: usize, accent: Color) -> El {
    let p = palette(state.settings.theme);
    let live = state.deck_source_live(deck);
    let live_identity = state.live_input_identity(deck);
    let live_active =
        crate::live_input_identity_from_status(&state.deck_input_status[deck]).is_some();
    let title = if live {
        live_identity.as_str()
    } else {
        deck_name(state, deck)
    };
    let title_color = if live {
        if live_active { p.ink } else { p.muted }
    } else if state.deck_names[deck].is_empty() {
        p.dim
    } else {
        p.ink
    };
    row()
        .w_full()
        .items_center()
        .gap(5.0)
        .child(deck_record(state, deck, accent))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .gap(5.0)
                .child(label(
                    if deck == 0 { "DECK A" } else { "DECK B" },
                    TYPE_DECK,
                    850.0,
                    accent,
                ))
                .child(
                    label(title, TYPE_TRACK, 600.0, title_color)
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

fn deck_readout(state: &State, deck: usize, _compact: bool, wave_height: f32) -> El {
    let accent = deck_accent(palette(state.settings.theme), deck);
    if state.deck_source_live(deck) {
        live_wave_slot(state, deck, accent, wave_height)
    } else {
        progress_row(state, deck, accent, wave_height)
    }
}

/// Reclaimed transport row: LIVE gets the single-row input control bar, FILE keeps its full
/// PLAY/CUE/SET/PRV/NXT/LOOP/A/B transport untouched.
fn deck_controls_row(state: &State, deck: usize, accent: Color) -> El {
    if state.deck_source_live(deck) {
        live_control_bar(state, deck, accent)
    } else {
        transport_buttons(state, deck, accent)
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
    let live = state.deck_source_live(0);
    let readout = deck_readout(state, 0, false, wave_height);
    let row_h = wave_height + DECK_ROW_GAP + CONTROL_H_SMALL;
    let side_panel = if live {
        single_live_control_panel(state, 0, accent, row_h)
    } else {
        single_deck_control_panel(state, 0, accent, row_h)
    };
    let bottom = if live {
        live_bottom_row(state, 0, SINGLE_DECK_CONTROL_W)
    } else {
        row().w_full().justify_start().child(hot_cue_grid_strip(
            state,
            0,
            accent,
            Some(SINGLE_HOT_CUE_STRIP_W),
        ))
    };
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
                        .child(deck_controls_row(state, 0, accent)),
                )
                .child(side_panel),
        )
        .child(bottom)
}

fn deck_transport(state: &State, deck: usize, compact: bool, wave_height: f32) -> El {
    let p = palette(state.settings.theme);
    let accent = deck_accent(p, deck);
    let live = state.deck_source_live(deck);
    let readout = deck_readout(state, deck, compact, wave_height);
    let side_panel = if live {
        live_knob_panel(state, deck, accent, wave_height)
    } else {
        deck_side_controls(state, deck, accent, wave_height)
    };
    let bottom = if live {
        live_bottom_row(state, deck, side_panel_width(wave_height))
    } else {
        hot_cue_grid_strip(state, deck, accent, None)
    };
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
                        .child(deck_controls_row(state, deck, accent)),
                )
                .child(side_panel),
        )
        .child(bottom)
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
#[allow(dead_code)]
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
#[allow(dead_code)]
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
    fn grid_marker_thinning_scales_with_track_length_and_width() {
        let analysis = constant_analysis(140.0, 0.2, 0.2);
        let short = resolve_grid_markers(&analysis, 30.0);
        let short_visible = visible_grid_markers(&short, 30.0, 600.0);
        assert_eq!(
            short_visible.len(),
            short.markers.len(),
            "short tracks show every beat and bar"
        );
        assert!(
            short_visible.iter().filter(|m| m.downbeat).count() >= 6,
            "short tracks keep readable bars"
        );

        let long = resolve_grid_markers(&analysis, 900.0);
        let long_bars = long.markers.iter().filter(|m| m.downbeat).count();
        let long_beats = long.markers.iter().filter(|m| !m.downbeat).count();
        let visible = visible_grid_markers(&long, 900.0, 600.0);
        let visible_bars = visible.iter().filter(|m| m.downbeat).count();
        let visible_beats = visible.iter().filter(|m| !m.downbeat).count();
        assert!(long_bars > 100, "long fixture resolves enough bars");
        assert!(long_beats > 100, "long fixture resolves enough beats");
        assert!(visible_bars > 0, "phrase bars stay visible");
        assert!(
            visible_bars <= long_bars / 3 + 2,
            "bars thin to every fourth phrase mark: {} of {long_bars}",
            visible_bars
        );
        assert!(
            visible_beats < long_beats / 4,
            "sub-bar beats are thinned on long tracks: {} of {long_beats}",
            visible_beats
        );
        assert!(
            visible.len() < 250,
            "thinned overlay stays legible: {}",
            visible.len()
        );

        let dense_analysis = constant_analysis(140.0, 0.0, 0.0);
        // 45 s at 600 px: beats are too dense, so keep every other one; bars stay readable.
        let medium = resolve_grid_markers(&dense_analysis, 45.0);
        let medium_visible = visible_grid_markers(&medium, 45.0, 600.0);
        let medium_beats = medium.markers.iter().filter(|m| !m.downbeat).count();
        let medium_visible_beats = medium_visible.iter().filter(|m| !m.downbeat).count();
        assert_eq!(
            medium_visible_beats,
            medium_beats.div_ceil(2),
            "dense beats are thinned by half at medium zoom"
        );
        assert_eq!(
            medium_visible.iter().filter(|m| m.downbeat).count(),
            medium.markers.iter().filter(|m| m.downbeat).count(),
            "readable bars are not phrased yet"
        );

        // 120 s at 400 px: bars become dense too and keep every fourth phrase mark.
        let dense = resolve_grid_markers(&dense_analysis, 120.0);
        let dense_visible = visible_grid_markers(&dense, 120.0, 400.0);
        let dense_bars = dense.markers.iter().filter(|m| m.downbeat).count();
        let dense_visible_bars = dense_visible.iter().filter(|m| m.downbeat).count();
        assert!(
            dense_visible_bars <= dense_bars.div_ceil(4),
            "dense bars thin to every fourth phrase mark: {dense_visible_bars} of {dense_bars}"
        );
        assert!(
            dense_visible.iter().filter(|m| !m.downbeat).count() > 0,
            "dense tracks still show some beats"
        );
    }

    #[test]
    fn hot_cue_overlays_map_positions_and_resolve_colors() {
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
        let p = palette(crate::preset::Theme::default());
        let cues = cue_overlays(&analysis, 10.0, p);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].slot, 0);
        assert!((cues[0].fraction - 0.25).abs() < 1.0e-6);
        assert_eq!(cues[0].color, packed_cue_color(0x22E55E).unwrap());
        assert_eq!(cues[1].slot, 3);
        assert!((cues[1].fraction - 0.75).abs() < 1.0e-6);
        assert_eq!(cues[1].color, p.slot_accents[3]);
    }

    #[test]
    fn live_knob_ranges_map_between_fractions_and_values() {
        assert!((live_gain_from_fraction(0.0) - (-12.0)).abs() < 1.0e-6);
        assert!((live_gain_from_fraction(0.5) - 0.0).abs() < 1.0e-6);
        assert!((live_gain_from_fraction(1.0) - 12.0).abs() < 1.0e-6);
        assert!((live_gain_fraction(-12.0) - 0.0).abs() < 1.0e-6);
        assert!((live_gain_fraction(0.0) - 0.5).abs() < 1.0e-6);
        assert!((live_gain_fraction(12.0) - 1.0).abs() < 1.0e-6);
        assert_eq!(live_gain_text(0.0), "+0.0 dB");
        assert_eq!(live_gain_text(-0.04), "+0.0 dB");
        assert_eq!(live_gain_text(-6.26), "-6.3 dB");
        assert_eq!(live_gain_text(f32::NAN), "+0.0 dB");

        // HPF: OFF at the bottom of the sweep, then 20..=150 Hz.
        assert_eq!(live_hpf_from_fraction(0.0), 0.0);
        assert_eq!(live_hpf_from_fraction(0.04), 0.0);
        assert!((live_hpf_from_fraction(0.05) - 20.0).abs() < 1.0e-6);
        assert_eq!(live_hpf_from_fraction(0.049), 0.0);
        assert!((live_hpf_fraction(0.0) - 0.0).abs() < 1.0e-6);
        for hz in [20.0, 35.0, 100.0, 150.0] {
            let round_trip = live_hpf_from_fraction(live_hpf_fraction(hz));
            assert!(
                (round_trip - hz).abs() < 0.01,
                "HPF round trip for {hz}: {round_trip}"
            );
        }
        assert!((live_hpf_from_fraction(1.0) - 150.0).abs() < 1.0e-6);

        assert!((live_width_from_fraction(0.0) - 0.0).abs() < 1.0e-6);
        assert!((live_width_from_fraction(1.0) - 100.0).abs() < 1.0e-6);
        assert!((live_width_fraction(100.0) - 1.0).abs() < 1.0e-6);
        assert!((live_width_fraction(0.0) - 0.0).abs() < 1.0e-6);
        assert!((live_buf_from_fraction(0.0) - MIN_LIVE_BUFFER_MS).abs() < 1.0e-6);
        assert!((live_buf_from_fraction(1.0) - MAX_LIVE_BUFFER_MS).abs() < 1.0e-6);
        assert!(
            (live_buf_fraction(25.0)
                - (25.0 - MIN_LIVE_BUFFER_MS) / (MAX_LIVE_BUFFER_MS - MIN_LIVE_BUFFER_MS))
                .abs()
                < 1.0e-6
        );
        assert!((live_buf_from_fraction(live_buf_fraction(25.0)) - 25.0).abs() < 0.01);
        assert_eq!(live_buf_from_fraction(f32::NAN), 25.0);
    }

    #[test]
    fn live_waveform_bins_are_sanitized_and_mirrored() {
        assert_eq!(INPUT_WAVEFORM_BINS, 192);
        assert_eq!(live_wave_peak(0.5), 0.5);
        assert_eq!(live_wave_peak(-0.25), 0.25);
        assert_eq!(live_wave_peak(2.0), 1.0);
        assert_eq!(live_wave_peak(f32::NAN), 0.0);
        let max_half = 20.0;
        assert_eq!(live_wave_bar_half(0.0, max_half), 0.6);
        assert_eq!(live_wave_bar_half(1.0, max_half), max_half);
        let quarter = live_wave_bar_half(0.25, max_half);
        assert!(quarter > 0.6 && quarter < max_half);
    }

    #[test]
    fn live_side_panel_matches_file_side_panel_width() {
        assert!((side_panel_width(WAVE_HEIGHT) - DECK_SIDE_W).abs() < 1.0e-6);
        let taller = side_panel_width(WAVE_HEIGHT + 20.0);
        assert!(taller > DECK_SIDE_W);
        // The LIVE side panel uses the exact helper so toggling modes never changes width.
        assert!((side_panel_width(WAVE_HEIGHT + 20.0) - taller).abs() < 1.0e-6);
        assert_eq!(
            CONTROL_H_SMALL, 24.0,
            "LIVE control bar and FILE transport row share the small control height"
        );
    }
}
