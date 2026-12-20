//! DJ Mode deck panels: compact two-deck hardware strips with zoomed scrolling beatgrid
//! waveforms, a slim full overview, transport, hot cues and identical right-hand control
//! columns on both decks.

use super::controls::{custom_stacked_compact_knob, stacked_compact_knob, tiny_button};
use super::deck::{self, ResolvedGrid};
use super::learn::LearnControl;
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_META, TYPE_TRACK, label, palette, panel_col,
};
use crate::State;
use crate::audio::clock::ClockFrame;
use crate::audio::track::{ENGINE_RATE, ZOOM_PEAK_STRIDE_FRAMES};

use crate::params::ParamId;
use rune::{
    Color, Cursor, Drag, El, Phase, Shape, TextStyle, canvas_with, canvas_with_live, col, el, row,
    text,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Compact header row height (source switches, deck tag and track title).
const HEADER_ROW_H: f32 = 22.0;
/// Metadata row height (artist/time pair, BPM/key, beat pulse and sync controls).
const META_ROW_H: f32 = 22.0;
/// Zoomed scrolling beatgrid waveform well.
const ZOOM_WAVE_H: f32 = 74.0;
/// Slim full-overview waveform well.
const OVERVIEW_WAVE_H: f32 = 38.0;
/// Top/bottom indicator bands that keep overview bars crisp and centered.
const OVERVIEW_BAND: f32 = 4.0;
/// Overview hardware columns (three of the engine's 384 buckets each).
const OVERVIEW_COLUMNS: usize = 128;
/// Compact FILE / LIVE / NEXT source switches.
const HEADER_BUTTON_W: f32 = 38.0;
const HEADER_BUTTON_H: f32 = 20.0;
const HEADER_BUTTON_GAP: f32 = 3.0;
/// Shared right-hand vertical control column.
const RIGHT_COLUMN_W: f32 = 60.0;
const RIGHT_KNOB_SLOT_W: f32 = 56.0;
const RIGHT_DIAL_SIZE: f32 = 28.0;
/// Slim beat-phase micro-meter track width.
const PULSE_TRACK_W: f32 = 24.0;
/// Tuned LIVE mode footprint that keeps the deck within the compact DJ deck height.
const LIVE_WAVE_H: f32 = 84.0;
const LIVE_KNOB_GRID_W: f32 = 280.0;
const LIVE_KNOB_GRID_H: f32 = 96.0;
const LIVE_PRESET_ACTIONS_W: f32 = 110.0;
/// Vertical rhythm shared by the panel, its columns and the transport stack.
const DECK_GAP: f32 = 4.0;

/// A pre-resolved hot-cue marker for the zoomed beatgrid waveform.
#[derive(Clone, Copy)]
struct ZoomCue {
    seconds: f64,
    color: Color,
    slot: usize,
}

/// Everything the zero-rebuild zoomed waveform canvas needs, captured once per view build.
struct ZoomWave {
    duration: f64,
    zoom_secs: f64,
    peaks: Option<Arc<[f32]>>,
    grid: ResolvedGrid,
    cues: Vec<ZoomCue>,
    playhead: Arc<AtomicU64>,
    accent: Color,
    ink: Color,
    badge_text: Color,
}

/// One deck's compact DJ Mode panel: header, metadata/sync row, waveform/transport body and
/// the shared GAIN / PITCH / nudge / ZOOM control column on the right.
pub(crate) fn dj_deck_panel(state: &State, deck: usize) -> El {
    let deck = deck.min(1);
    let p = palette(state.settings.theme);
    let accent = deck::deck_accent(p, deck);
    let panel = panel_col(p)
        .key(format!("dj-deck-{deck}-panel"))
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(6.0)
        .gap(DECK_GAP)
        .child(
            row()
                .w_full()
                .h_full()
                .gap(6.0)
                .items_stretch()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(DECK_GAP)
                        .child(
                            row()
                                .w_full()
                                .gap(5.0)
                                .items_center()
                                .child(
                                    el().size(44.0, 44.0)
                                        .center()
                                        .shrink_by(0.0)
                                        .child(deck::record_marker(state, deck, accent, 34.0)),
                                )
                                .child(
                                    col()
                                        .grow(1.0)
                                        .min_w(0.0)
                                        .gap(2.0)
                                        .child(dj_header_row(state, p, deck, accent))
                                        .child(dj_metadata_row(state, p, deck, accent)),
                                ),
                        )
                        .child(dj_main_column(state, p, deck, accent)),
                )
                .child(dj_side_controls(state, p, deck, accent)),
        );
    super::probe(
        panel,
        if deck == 0 {
            "dj-deck-panel-a"
        } else {
            "dj-deck-panel-b"
        },
    )
}

/// Row 1: record marker, deck tag, track title and FILE / LIVE / NEXT source switches.
fn dj_header_row(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    let empty_name =
        state.deck_names[deck].is_empty() || state.deck_names[deck] == "No track loaded";
    let title_color = if empty_name { p.dim } else { p.ink };
    row()
        .key(format!("dj-deck-{deck}-header"))
        .w_full()
        .h(HEADER_ROW_H)
        .min_h(HEADER_ROW_H)
        .items_center()
        .gap(5.0)
        .child(
            label(
                if deck == 0 { "DECK A" } else { "DECK B" },
                TYPE_TRACK,
                850.0,
                accent,
            )
            .shrink_by(0.0),
        )
        .child(
            label(deck::deck_name(state, deck), TYPE_TRACK, 650.0, title_color)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .children(state.deck_loading[deck].then(|| {
            deck::badge("LOADING", p.panel_hi, p.amber).key(format!("dj-deck-{deck}-loading"))
        }))
        .child(dj_header_controls(state, p, deck, accent))
}

/// FILE, LIVE and NEXT source switches. DJ Mode drops the LOAD button completely.
fn dj_header_controls(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    let live = state.deck_source_live(deck);

    row()
        .gap(HEADER_BUTTON_GAP)
        .items_center()
        .shrink_by(0.0)
        .children(
            [
                tiny_button(
                    p,
                    format!("dj-deck-{deck}-source-file"),
                    "FILE",
                    !live,
                    accent,
                    move |state| state.set_deck_source(deck, false),
                ),
                tiny_button(
                    p,
                    format!("dj-deck-{deck}-source-live"),
                    "LIVE",
                    live,
                    accent,
                    move |state| state.set_deck_source(deck, true),
                ),
                tiny_button(
                    p,
                    format!("dj-deck-{deck}-next"),
                    "NEXT",
                    false,
                    accent,
                    move |s| s.deck_next(deck),
                )
                .help(format!(
                    "Load next track on deck {}",
                    if deck == 0 { "A (F3)" } else { "B (F4)" }
                )),
            ]
            .map(|button| {
                button
                    .size(HEADER_BUTTON_W, HEADER_BUTTON_H)
                    .px(0.0)
                    .py(0.0)
                    .center()
            }),
        )
}

/// Artist and time, followed by phase, tempo, key and Q / KEY / SYNC / MASTER.
fn dj_metadata_row(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    let clock = state.clock_frame();
    let index = deck.min(1);
    let is_master = clock.active_master == index as u8;
    let locked = clock.phase_locked[index];
    let warning = state.deck_time_warning[deck];

    let mut live_time = text(state.live_time_pair[deck].get().to_string())
        .font(TextStyle::new(9.0, 650.0).mono().features("'tnum' 1"))
        .color(if warning { p.red } else { p.muted })
        .live_text(&state.live_time_pair[deck])
        .shrink_by(0.0);
    if warning {
        live_time = live_time.live_opacity(&state.live_time_warning[deck]);
    }

    let artist = state.deck_artist(deck);
    let mut left = row().grow(1.0).min_w(0.0).clip_x().items_center().gap(2.0);
    if !artist.is_empty() {
        left = left
            .child(
                label(artist, 9.0, 600.0, p.muted)
                    .truncate()
                    .shrink_by(1.0)
                    .min_w(0.0),
            )
            .child(label("|", TYPE_META, 700.0, p.dim).shrink_by(0.0));
    }
    left = left.child(live_time);

    let key_badge = match state.deck_analysis(deck).and_then(|analysis| analysis.key) {
        Some(key) => {
            let notation = key.notation(state.settings.key_notation);
            el().px(2.0)
                .h(20.0)
                .center()
                .shrink_by(0.0)
                .radius(HARDWARE_RADIUS)
                .fill(p.amber.alpha(0.12))
                .border(1.0, p.amber.alpha(0.5))
                .child(label(&notation, TYPE_META, 800.0, p.amber))
        }
        None => el()
            .px(2.0)
            .h(20.0)
            .center()
            .shrink_by(0.0)
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, p.line)
            .child(label("--", TYPE_META, 700.0, p.dim)),
    };

    let bpm = text(state.live_clock_bpm[deck].get().to_string())
        .key(format!("dj-deck-{deck}-bpm"))
        .font(TextStyle::new(TYPE_META, 700.0).mono().features("'tnum' 1"))
        .color(if is_master { accent } else { p.muted })
        .live_text(&state.live_clock_bpm[deck])
        .shrink_by(0.0);

    let readouts = row()
        .items_center()
        .gap(3.0)
        .shrink_by(0.0)
        .child(dj_beat_pulse_indicator(state, p, deck, accent, &clock))
        .child(bpm)
        .child(key_badge);

    let sync = state.params.get_bool(ParamId::DECK_SYNCS[deck]);
    let key_lock = state.params.get_bool(ParamId::DECK_KEY_LOCKS[deck]);
    let master = state.params.get_bool(ParamId::DECK_MASTERS[deck]);
    let buttons = row()
        .items_center()
        .gap(2.0)
        .shrink_by(0.0)
        .child(
            tiny_button(
                p,
                format!("dj-deck-{deck}-quantize"),
                "Q",
                state.deck_quantize[deck],
                p.amber,
                move |state| {
                    if state.shift_held {
                        state.set_deck_downbeat(deck);
                    } else {
                        state.deck_quantize[deck] = !state.deck_quantize[deck];
                    }
                },
            )
            .size(20.0, 20.0)
            .px(0.0)
            .py(0.0)
            .center()
            .label("Quantize cues and loops (Shift: set downbeat)")
            .disabled(state.deck_source_live(deck)),
        )
        .child(
            tiny_button(
                p,
                format!("dj-deck-{deck}-key-lock"),
                "KEY",
                key_lock,
                p.amber,
                move |state| state.toggle_param(ParamId::DECK_KEY_LOCKS[deck]),
            )
            .px(2.0)
            .py(0.0)
            .h(20.0)
            .min_h(20.0)
            .center()
            .label("Key lock")
            .learn_press(state, ParamId::DECK_KEY_LOCKS[deck]),
        )
        .child(
            tiny_button(
                p,
                format!("dj-deck-{deck}-sync"),
                "SYNC",
                sync,
                if locked { p.green } else { accent },
                move |state| state.toggle_param(ParamId::DECK_SYNCS[deck]),
            )
            .px(2.0)
            .py(0.0)
            .h(20.0)
            .min_h(20.0)
            .center()
            .label("Tempo and phase sync")
            .learn_press(state, ParamId::DECK_SYNCS[deck]),
        )
        .child(
            tiny_button(
                p,
                format!("dj-deck-{deck}-master"),
                "MASTER",
                master,
                accent,
                move |state| state.toggle_deck_master(deck),
            )
            .px(2.0)
            .py(0.0)
            .h(20.0)
            .min_h(20.0)
            .center()
            .label("Master clock")
            .learn_press(state, ParamId::DECK_MASTERS[deck]),
        );

    row()
        .key(format!("dj-deck-{deck}-metadata"))
        .w_full()
        .h(META_ROW_H)
        .min_h(META_ROW_H)
        .items_center()
        .justify_between()
        .gap(3.0)
        .child(left)
        .child(
            row()
                .items_center()
                .gap(3.0)
                .shrink_by(0.0)
                .child(readouts)
                .child(buttons),
        )
}

/// Flat hardware micro-meter: downbeat pulse dot, slim beat-phase sweep track and lock lamp.
fn dj_beat_pulse_indicator(
    state: &State,
    p: &Palette,
    deck: usize,
    accent: Color,
    clock: &ClockFrame,
) -> El {
    let index = deck.min(1);
    let available = clock.deck_phase_available[index];
    let locked = clock.phase_locked[index];
    let is_master = clock.active_master == index as u8;
    let bar_color = if !available {
        p.dim
    } else if locked {
        p.green
    } else if is_master {
        accent
    } else {
        p.muted
    };
    let dot_color = if !available {
        p.dim
    } else if is_master {
        accent
    } else {
        p.amber
    };
    let lamp_color = if !available {
        p.line
    } else if locked {
        p.green
    } else if is_master {
        accent
    } else {
        p.dim
    };
    let description = if !available {
        "Beat phase inactive"
    } else if locked {
        "Beat phase locked"
    } else if is_master {
        "Master beat phase"
    } else {
        "Beat phase"
    };
    row()
        .key(format!("dj-deck-{deck}-beat-pulse"))
        .role("img")
        .label(description)
        .h(20.0)
        .min_h(20.0)
        .shrink_by(0.0)
        .px(2.0)
        .gap(2.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(
            1.0,
            if available && locked {
                p.green.alpha(0.7)
            } else {
                p.line
            },
        )
        .opacity(if available { 1.0 } else { 0.55 })
        .child(
            el().size(3.5, 3.5)
                .shrink_by(0.0)
                .radius(1.75)
                .fill(dot_color)
                .live_opacity(&state.live_deck_downbeat_pulse[deck]),
        )
        .child(
            el().w(PULSE_TRACK_W)
                .h(4.0)
                .shrink_by(0.0)
                .radius(1.0)
                .fill(p.line.alpha(0.6))
                .child(
                    el().w_full()
                        .h_full()
                        .radius(1.0)
                        .fill(bar_color)
                        .origin(0.0, 0.5)
                        .live_w_frac(&state.live_deck_beat_phase[deck]),
                ),
        )
        .child(
            el().w(2.5)
                .h(8.0)
                .shrink_by(0.0)
                .radius(1.25)
                .fill(lamp_color),
        )
}

/// Left main column: FILE gets the zoomed waveform, transport, slim overview and hot cues;
/// LIVE keeps the scrolling input waveform, control bar, 2x2 knobs and quick presets.
fn dj_main_column(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    if state.deck_source_live(deck) {
        dj_live_column(state, deck, accent)
    } else {
        dj_file_column(state, p, deck, accent)
    }
}

fn dj_file_column(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    col()
        .key(format!("dj-deck-{deck}-file-column"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(DECK_GAP)
        .child(dj_zoom_wave(state, p, deck, accent))
        .child(
            row()
                .w_full()
                .h(CONTROL_H_SMALL)
                .min_h(CONTROL_H_SMALL)
                .items_center()
                .child(deck::transport_buttons(state, deck, accent)),
        )
        .child(dj_overview_wave(state, p, deck, accent))
        .child(deck::hot_cue_grid_strip(state, deck, accent, None))
}

/// Zoomed, playhead-centered scrolling beatgrid waveform. Playhead movement only bumps the
/// live revision, so the Shape recycles and repaints without rebuilding the view.
fn dj_zoom_wave(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    let duration = state.deck_durations[deck];
    let zoom_secs = state.deck_wave_zoom(deck).max(2.0);
    let (grid, cues) = match deck::wave_overlay(state, deck, duration) {
        Some(overlay) => {
            let cues = overlay
                .cues
                .iter()
                .filter_map(|cue| {
                    let seconds = f64::from(cue.fraction) * duration;
                    seconds.is_finite().then_some(ZoomCue {
                        seconds,
                        color: cue.color,
                        slot: cue.slot,
                    })
                })
                .collect();
            (overlay.grid, cues)
        }
        None => (ResolvedGrid::default(), Vec::new()),
    };
    let data = ZoomWave {
        duration,
        zoom_secs: f64::from(zoom_secs),
        peaks: state.deck_zoom_peaks(deck),
        grid,
        cues,
        playhead: state.live_playhead_seconds[deck].clone(),
        accent,
        ink: p.ink,
        badge_text: p.bg,
    };
    let canvas = canvas_with_live(
        &state.live_zoom_wave_rev[deck],
        move |[width, height], _scale, shape| draw_zoom_wave(shape, width, height, &data),
    )
    .key(format!("dj-deck-{deck}-zoom-canvas"))
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
    .inert();
    let mut well = el()
        .key(format!("dj-deck-{deck}-zoom-wave"))
        .role("slider")
        .label(format!(
            "Deck {} zoomed waveform",
            if deck == 0 { "A" } else { "B" }
        ))
        .focusable(true)
        .w_full()
        .grow(2.0)
        .min_h(ZOOM_WAVE_H)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .clip_x()
        .clip_y()
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = state.deck_positions[deck] as f32;
            }
            let duration = state.deck_durations[deck];
            if drag.w > 0.0 && duration > 0.0 {
                let delta = -f64::from(drag.dx / drag.w) * f64::from(zoom_secs);
                let target = f64::from(drag.data) + delta;
                let fraction = (target / duration).clamp(0.0, 1.0) as f32;
                state.seek_fraction(deck, fraction);
            }
        })
        .child(canvas);
    if duration <= 0.0 && !state.deck_loading[deck] {
        well = well.child(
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
    well
}

/// Paints the zoomed scrolling waveform, beatgrid ticks, hot-cue flags and centered playhead.
fn draw_zoom_wave(mut shape: Shape, width: f32, height: f32, data: &ZoomWave) -> Shape {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return shape;
    }
    let duration = if data.duration.is_finite() && data.duration > 0.0 {
        data.duration
    } else {
        0.0
    };
    let zoom_secs = if data.zoom_secs.is_finite() && data.zoom_secs > 0.0 {
        data.zoom_secs
    } else {
        8.0
    };
    let raw_playhead = f64::from_bits(data.playhead.load(Ordering::Relaxed));
    let playhead = if raw_playhead.is_finite() {
        raw_playhead.clamp(0.0, duration)
    } else {
        0.0
    };
    let half_span = zoom_secs * 0.5;
    let t0 = playhead - half_span;
    let t1 = playhead + half_span;
    let to_x = |seconds: f64| -> f32 { (((seconds - t0) / zoom_secs) as f32) * width };

    // Crisp hardware bars sampled from the 128-frame zoom peak envelope. Played bars sit dimmer
    // to the left of center; the upcoming region stays crisp in the deck accent.
    if let Some(peaks) = data.peaks.as_deref()
        && !peaks.is_empty()
        && duration > 0.0
    {
        let bucket_secs = ZOOM_PEAK_STRIDE_FRAMES as f64 / f64::from(ENGINE_RATE);
        let pitch = 3.0_f32;
        let bar_w = 2.0_f32;
        let count = ((width + (pitch - bar_w)) / pitch).floor().max(1.0) as usize;
        let used = count as f32 * pitch - (pitch - bar_w);
        let x0 = ((width - used) * 0.5).max(0.0);
        let center = height * 0.5;
        let max_half = (height * 0.5 - 4.0).max(1.0);
        let played_color = data.accent.alpha(0.34);
        let future_color = data.accent.alpha(0.92);
        for bar in 0..count {
            let x = x0 + bar as f32 * pitch;
            let time_start = t0 + f64::from(x / width) * zoom_secs;
            let time_end = t0 + f64::from((x + bar_w) / width) * zoom_secs;
            if time_end <= 0.0 || time_start >= duration {
                continue;
            }
            let start_secs = time_start.max(0.0);
            let end_secs = time_end.min(duration).max(start_secs);
            let first = ((start_secs / bucket_secs).floor() as usize).min(peaks.len());
            let last = (((end_secs / bucket_secs).ceil() as usize).max(first + 1)).min(peaks.len());
            if first >= last {
                continue;
            }
            let peak = peaks[first..last]
                .iter()
                .copied()
                .filter(|sample| sample.is_finite())
                .fold(0.0_f32, f32::max)
                .clamp(0.0, 1.0);
            if peak <= 0.001 {
                continue;
            }
            let half = (peak.sqrt() * max_half).max(0.8);
            let center_time = t0 + f64::from((x + bar_w * 0.5) / width) * zoom_secs;
            let color = if center_time < playhead {
                played_color
            } else {
                future_color
            };
            shape = shape.rect([x, center - half, bar_w, half * 2.0], color);
        }
    }

    // Beat and downbeat phrase lines across the visible zoomed window.
    let markers = &data.grid.markers;
    if !markers.is_empty() && duration > 0.0 {
        let first = markers.partition_point(|marker| marker.seconds < t0);
        let beat_line = data.ink.alpha(0.10);
        let beat_tick = data.ink.alpha(0.30);
        let bar_line = data.ink.alpha(0.22);
        let bar_tick = data.ink.alpha(0.65);
        for marker in &markers[first..] {
            if marker.seconds > t1 {
                break;
            }
            if !marker.seconds.is_finite() {
                continue;
            }
            let x = to_x(marker.seconds);
            if !x.is_finite() || x < -2.0 || x > width + 2.0 {
                continue;
            }
            if marker.downbeat {
                let line_w = 1.5_f32.min(width);
                let line_left = (x - line_w * 0.5).clamp(0.0, (width - line_w).max(0.0));
                shape = shape.rect([line_left, 0.0, line_w, height], bar_line);
                let tick_w = 2.0_f32.min(width);
                let tick_left = (x - tick_w * 0.5).clamp(0.0, (width - tick_w).max(0.0));
                let tick_h = 8.0_f32.min(height * 0.5);
                shape = shape.rect([tick_left, 0.0, tick_w, tick_h], bar_tick);
                shape = shape.rect([tick_left, height - tick_h, tick_w, tick_h], bar_tick);
            } else {
                let line_w = 1.0_f32.min(width);
                let line_left = (x - line_w * 0.5).clamp(0.0, (width - line_w).max(0.0));
                shape = shape.rect([line_left, 0.0, line_w, height], beat_line);
                let tick_h = 4.0_f32.min(height * 0.5);
                shape = shape.rect([line_left, 0.0, line_w, tick_h], beat_tick);
                shape = shape.rect([line_left, height - tick_h, line_w, tick_h], beat_tick);
            }
        }
    }

    // Hot cues: vertical marker plus a top flag carrying the pad slot digit.
    let badge = deck::HOT_CUE_FLAG_SIZE;
    for cue in &data.cues {
        if duration <= 0.0 || cue.seconds < t0 || cue.seconds > t1 {
            continue;
        }
        let x = to_x(cue.seconds);
        if !x.is_finite() || x < -badge || x > width + badge {
            continue;
        }
        let line_w = 2.0_f32.min(width);
        let line_left = (x - line_w * 0.5).clamp(0.0, (width - line_w).max(0.0));
        shape = shape.rect([line_left, 0.0, line_w, height], cue.color.alpha(0.88));
        if width >= badge + 4.0 && height >= badge + 4.0 {
            let preferred = if x + 3.0 + badge <= width - 2.0 {
                x + 3.0
            } else {
                x - badge - 3.0
            };
            let badge_x = preferred.clamp(2.0, (width - badge - 2.0).max(2.0));
            let badge_y = 2.0_f32;
            shape = shape.rounded_rect([badge_x, badge_y, badge, badge], 2.0, cue.color);
            let digit_x = badge_x + (badge - 3.0 * 1.35) * 0.5;
            let digit_y = badge_y + (badge - 5.0 * 1.35) * 0.5;
            shape = deck::draw_slot_digit(shape, cue.slot, digit_x, digit_y, data.badge_text);
        }
    }

    // Center playhead line: the zoomed window is always centered on the playhead.
    let line_w = 2.0_f32.min(width);
    let line_left = ((width - line_w) * 0.5).max(0.0);
    shape.rect([line_left, 0.0, line_w, height], data.ink)
}

/// Slim full-overview waveform for the compact DJ deck: the same 128 hardware columns and
/// wave overlay as the full progress bar, but with 4 pt indicator bands so bars fill ~30 pt.
fn dj_overview_wave(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    let duration = state.deck_durations[deck];
    let overview = state.deck_overview(deck);
    let mut wave = row()
        .key(format!("dj-deck-{deck}-overview-wave"))
        .pin(
            Some(1.0),
            Some(OVERVIEW_BAND),
            Some(1.0),
            Some(OVERVIEW_BAND),
        )
        .items_center()
        .gap(0.5);
    for column in 0..OVERVIEW_COLUMNS {
        let value = overview
            .as_ref()
            .map(|buckets| {
                let count = buckets.len();
                let start = column * count / OVERVIEW_COLUMNS;
                let end = ((column + 1) * count / OVERVIEW_COLUMNS).max(start + 1);
                buckets[start.min(count.saturating_sub(1))..end.min(count)]
                    .iter()
                    .copied()
                    .fold(0.0_f32, f32::max)
            })
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        wave = wave.child(
            col()
                .key(format!("dj-deck-{deck}-overview-col-{column}"))
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .justify_center()
                .child(
                    el().w_full()
                        .h_frac(value.max(0.04))
                        .fill(if overview.is_some() {
                            accent.alpha(0.52)
                        } else {
                            p.line
                        }),
                ),
        );
    }

    let mut well = el()
        .key(format!("dj-deck-{deck}-overview"))
        .role("slider")
        .label(format!(
            "Deck {} overview position",
            if deck == 0 { "A" } else { "B" }
        ))
        .focusable(true)
        .w_full()
        .grow(1.0)
        .min_h(OVERVIEW_WAVE_H)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .clip_x()
        .clip_y()
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.w > 0.0 {
                state.seek_fraction(deck, (drag.x / drag.w).clamp(0.0, 1.0));
            }
        })
        .child(wave)
        .child(
            el().key(format!("dj-deck-{deck}-overview-center"))
                .pin(Some(1.0), Some(0.0), Some(1.0), Some(0.0))
                .center()
                .inert()
                .child(el().w_full().h(1.0).fill(p.line.alpha(0.8))),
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
    if duration > 0.0 && state.params.get_bool(ParamId::DECK_LOOP_ABS[deck]) {
        let loop_start = f64::from(state.param(ParamId::DECK_LOOP_STARTS[deck]));
        let loop_end = f64::from(state.param(ParamId::DECK_LOOP_ENDS[deck]));
        if loop_end > loop_start + 0.05 {
            let start = (loop_start / duration).clamp(0.0, 1.0) as f32;
            let end = (loop_end / duration).clamp(0.0, 1.0) as f32;
            let span = (end - start).max(0.004);
            let tail = (1.0 - (start + span)).max(0.0);
            well = well.child(
                row()
                    .key(format!("dj-deck-{deck}-overview-loop"))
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
                    .key(format!("dj-deck-{deck}-overview-cue"))
                    .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                    .items_center()
                    .child(el().grow(position.max(0.0001)))
                    .child(el().w(2.0).h_full().fill(p.amber))
                    .child(el().grow((1.0 - position).max(0.0001))),
            );
        }
    }
    well = well.child(
        el().key(format!("dj-deck-{deck}-overview-played"))
            .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
            .fill(accent.alpha(0.22))
            .origin(0.0, 0.5)
            .live_w_frac(&state.live_progress[deck])
            .border_sides([0.0, 1.0, 0.0, 0.0], p.ink.alpha(0.85)),
    );
    if let Some(overlay) = deck::wave_overlay(state, deck, duration) {
        well = well.child(
            canvas_with(move |[width, height], _scale| {
                deck::draw_wave_overlay(&overlay, width, height)
            })
            .key(format!("dj-deck-{deck}-overview-overlay"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .inert(),
        );
    }
    well
}

/// LIVE mode keeps its full waveform, input bar, 2x2 knobs and quick presets inside the compact
/// left column: knobs stack above a full-width preset/action row so no pad or label clips.
fn dj_live_column(state: &State, deck: usize, accent: Color) -> El {
    col()
        .key(format!("dj-deck-{deck}-live-column"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(DECK_GAP)
        .child(deck::live_wave_slot(state, deck, accent, LIVE_WAVE_H))
        .child(deck::live_control_bar(state, deck, accent))
        .child(col().w_full().items_center().child(deck::live_knob_grid(
            state,
            deck,
            accent,
            LIVE_KNOB_GRID_W,
            LIVE_KNOB_GRID_H,
        )))
        .child(deck::live_bottom_row(state, deck, LIVE_PRESET_ACTIONS_W))
}

/// Identical right-hand vertical control column for both Deck A and Deck B: GAIN, PITCH,
/// nudge minus/plus and ZOOM, with all captions centered directly under each dial.
fn dj_side_controls(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    col()
        .key(format!("dj-deck-{deck}-side-controls"))
        .w(RIGHT_COLUMN_W)
        .h_full()
        .min_h(0.0)
        .shrink_by(0.0)
        .items_center()
        .justify_between()
        .gap(DECK_GAP)
        .child(stacked_compact_knob(
            state,
            format!("dj-deck-{deck}-gain"),
            "GAIN",
            ParamId::DECK_GAINS[deck],
            accent,
            RIGHT_DIAL_SIZE,
            RIGHT_KNOB_SLOT_W,
        ))
        .child(
            col()
                .w_full()
                .grow(2.0)
                .min_h(0.0)
                .h(ZOOM_WAVE_H - 14.0)
                .items_center()
                .child(pitch_fader(state, p, deck))
                .child(super::theme::mono(
                    format!("{:+.1}%", state.param(ParamId::DECK_PITCHES[deck])),
                    9.0,
                    600.0,
                    p.dim,
                )),
        )
        .child(deck::nudge_group(state, deck, accent, RIGHT_KNOB_SLOT_W))
        .child(
            row()
                .items_center()
                .gap(3.0)
                .child(el().w(11.0).h(1.0).fill(p.dim))
                .child(label("Pitch", 8.0, 700.0, p.muted))
                .child(el().w(11.0).h(1.0).fill(p.dim)),
        )
        .child(
            col()
                .w_full()
                .grow(1.0)
                .h(OVERVIEW_WAVE_H + 28.0)
                .items_center()
                .justify_center()
                .child(custom_stacked_compact_knob(
                    p,
                    format!("dj-deck-{deck}-zoom"),
                    "ZOOM",
                    format!("{:.1}s", state.deck_wave_zoom(deck)),
                    state.deck_wave_zoom_fraction(deck),
                    accent,
                    RIGHT_DIAL_SIZE,
                    RIGHT_KNOB_SLOT_W,
                    move |state: &mut State, fraction: f32| {
                        state.set_deck_wave_zoom_fraction(deck, fraction);
                    },
                    move |state: &mut State| state.reset_deck_wave_zoom(deck),
                )),
        )
}

fn pitch_fader(state: &State, p: &Palette, deck: usize) -> El {
    let id = ParamId::DECK_PITCHES[deck];
    let pitch = state.param(id);
    let wide = state.wide_pitch[deck] || pitch.abs() > 8.0;
    let range = if wide { 12.0 } else { 8.0 };
    let fraction = 0.5 + pitch / (2.0 * range);
    let slider = el()
        .key(format!("dj-deck-{deck}-pitch"))
        .role("slider")
        .label("Pitch percentage")
        .focusable(true)
        .w(26.0)
        .h_full()
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = state.param(id);
                state.wide_pitch[deck] = wide;
            }
            state.set_param(
                id,
                (drag.data - 2.0 * range * drag.dy / (drag.h - 10.0).max(1.0)).clamp(-range, range),
            );
        })
        .on_double_press(move |state: &mut State| state.set_param(id, 0.0))
        .child(
            el().absolute(10.0, 0.0)
                .w(6.0)
                .h_full()
                .radius(3.0)
                .fill(p.well)
                .border(1.0, p.line),
        )
        .children((0..=10).map(|i| {
            col()
                .pin(Some(5.0), Some(5.0), None, Some(5.0))
                .w(4.0)
                .justify_end()
                .child(
                    el().h_frac((i as f32 / 10.0).max(0.001))
                        .child(el().w_full().h(1.0).fill(p.line)),
                )
        }))
        .child(
            col()
                .pin(Some(12.0), Some(5.0), None, Some(5.0))
                .w(2.0)
                .justify_end()
                .child(
                    el().h_frac(fraction.max(0.001)).child(
                        el().absolute(-10.0, -5.0)
                            .size(22.0, 10.0)
                            .radius(2.0)
                            .fill(p.panel_hi)
                            .border(1.0, p.control_hover_line)
                            .center()
                            .child(el().size(16.0, 1.0).fill(p.ink)),
                    ),
                ),
        )
        .learn_area(super::learn::selection(state, id));
    row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .child(
            super::header::keycap(
                p,
                format!("pitch-range-{deck}"),
                if wide { "±12%" } else { "±8%" },
                None,
                false,
                p.muted,
                25.,
            )
            .on_press(move |state: &mut State| {
                if state.param(id).abs() <= 8.0 {
                    state.wide_pitch[deck] = !wide;
                } else {
                    state.status = "Return pitch to ±8% before narrowing the range".into();
                }
            })
            .size(25.0, 14.0)
            .px(0.0)
            .py(0.0)
            .center(),
        )
        .child(slider)
        .child(
            col()
                .h_full()
                .justify_between()
                .children(["+%", "0%", "−%"].map(|t| label(t, 7.0, 600.0, p.dim))),
        )
}
