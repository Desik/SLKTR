//! DJ Mode deck panels: compact two-deck hardware strips with zoomed scrolling beatgrid
//! waveforms, a slim full overview, transport, hot cues and identical right-hand control
//! columns on both decks.

use super::controls::{
    WheelControl, bare_knob, custom_stacked_compact_knob, deck_button_colors, deck_state_button,
    tiny_button, wheel_moved,
};
use super::deck::{self, DvsSignal, ResolvedGrid};
use super::dvs_transport::{SIGNAL_METER_BAR_COUNT, SignalSlotState, signal_meter_lit_bars};
use super::learn::LearnControl;
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META,
    TYPE_PANEL_TITLE, TYPE_TRACK, label, mono, palette, panel_col,
};
use super::tooltip::TooltipExt;
use crate::audio::clock::ClockFrame;
use crate::autodj::{HandoffDirection, NextArmState, SingleDeckMixState};
use crate::drop_files::{DropTarget, TrackDragPayload, TrackDropTarget, accepts_folder_or_audio};
use crate::params::{IsolatorMode, ParamId};
use crate::preset::DeckKnobMode;
use crate::{DropdownId, LayoutMode, State};
use rune::{
    Align, Color, Cursor, Drag, El, Phase, Shape, TextStyle, canvas_with, canvas_with_live, col,
    el, row, text,
};
use slktr_core::audio::dvs::DvsMode;
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_core::waveform::{WaveformCache, WaveformPeakCol};
use slktr_ui::waveform::{
    WaveformColumn, WaveformMode, WaveformSpec, WaveformStyle, draw_waveform,
};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Compact header row height (source switches, track title and the 54 pt platter rail).
const HEADER_ROW_H: f32 = 26.0;
/// Metadata row height (artist/time pair, DVS mode, BPM/key, beat pulse and toggles).
const META_ROW_H: f32 = 26.0;
/// Zoomed scrolling beatgrid waveform well.
const ZOOM_WAVE_H: f32 = 92.0;
/// Slim full-overview waveform well.
const OVERVIEW_WAVE_H: f32 = 42.0;
/// Top/bottom indicator bands that keep overview bars crisp and centered.
const OVERVIEW_BAND: f32 = 4.0;
/// Inset of the zoomed waveform canvas inside its 1 px well border, leaving a crisp gap so
/// painting never overlaps the container edge.
const WAVE_WELL_INSET: f32 = 1.0;
/// Inset of the slim overview wave, shading and marker layers inside the 1 px well border.
const OVERVIEW_CONTENT_INSET: f32 = 2.0;
/// Overview hardware columns (three of the engine's 384 buckets each).
const OVERVIEW_COLUMNS: usize = 128;
/// Compact FILE / LIVE / handoff / swap source switches.
const HEADER_BUTTON_W: f32 = 44.0;
const HEADER_BUTTON_H: f32 = 20.0;
const HEADER_BUTTON_GAP: f32 = 4.0;
/// Narrower FILE / LIVE / DVS mode switches in dual-deck view (< 1700 px).
const HEADER_BUTTON_NARROW_W: f32 = 42.0;
/// Compact signal readout beside the Row 2 beat pulse and BPM.
const DVS_SIGNAL_W: f32 = 42.0;
const DVS_TEXT: f32 = 8.5;
/// Recessed 5-bar DVS signal quality meter geometry and palette: dark well `#090B0C`, muted
/// full-perimeter `#22282C` border and `#1C2226` unlit bars.
const DVS_METER_WELL: Color = Color {
    r: 0.002_732,
    g: 0.003_347,
    b: 0.003_677,
    a: 1.0,
};
const DVS_METER_BORDER: Color = Color {
    r: 0.015_996,
    g: 0.021_219,
    b: 0.025_187,
    a: 1.0,
};
const DVS_METER_HOVER: Color = Color {
    r: 0.005_182,
    g: 0.006_995,
    b: 0.008_023,
    a: 1.0,
};
const DVS_METER_UNLIT: Color = Color {
    r: 0.011_612,
    g: 0.015_996,
    b: 0.019_382,
    a: 1.0,
};
const DVS_METER_BAR_W: f32 = 3.0;
const DVS_METER_BAR_GAP: f32 = 2.0;
const DVS_METER_BAR_HEIGHTS: [f32; SIGNAL_METER_BAR_COUNT] = [4.0, 6.0, 8.0, 10.0, 12.0];
const DVS_METER_BAR_HEIGHT_MAX: f32 = 12.0;
const DVS_METER_W: f32 = DVS_METER_BAR_W * SIGNAL_METER_BAR_COUNT as f32
    + DVS_METER_BAR_GAP * (SIGNAL_METER_BAR_COUNT - 1) as f32;
/// Live-lit bar overlay span; the 3 px bar slot clips it so the bound quality crosses each
/// bar's threshold in the same left-to-right order as `signal_meter_lit_bars`.
const DVS_METER_LIVE_SPAN: f32 = 1000.0;
/// Fixed width for the Row 2 musical key slot so 1-char (`C`), 2-char (`Am`) and 3-char
/// (`F#m`, `12A`, `12m`) keys never shift the BPM or beat pulse beside them.
const KEY_READOUT_W: f32 = 28.0;
/// Below this window width, two-deck panels cannot fit the artist, the DVS mode control and the
/// toggles on one row. The artist then follows the title.
const NARROW_DUAL_W: f32 = 1700.0;
/// Wider gap separating the FILE / LIVE / Instant Double group from the handoff / swap cluster.
const HEADER_CLUSTER_GAP: f32 = 10.0;
/// Compact directional handoff (`→●` / `●←`) and standby-swap (`↻`) icon button widths.
const HEADER_HANDOFF_W: f32 = 36.0;
const HEADER_SWAP_W: f32 = 24.0;
/// Compact Instant Double icon button width (matches `HEADER_HANDOFF_W`).
const HEADER_DOUBLE_W: f32 = HEADER_HANDOFF_W;
/// Shared right-hand vertical control column.
const RIGHT_COLUMN_W: f32 = 60.0;
const RIGHT_KNOB_SLOT_W: f32 = 56.0;
/// Fixed right-column dial sizes: GAIN matches the mixer channel knobs and ZOOM stays a visibly
/// smaller secondary dial.
const GAIN_DIAL_SIZE: f32 = 21.0;
const ZOOM_DIAL_SIZE: f32 = 18.0;
/// Slim beat-phase micro-meter track width.
const PULSE_TRACK_W: f32 = 24.0;
const DECK_GAP: f32 = 4.0;
/// Playing-deck drop confirmation modal card and action button dimensions.
const DECK_DROP_MODAL_WIDTH: f32 = 430.0;
const DECK_DROP_BUTTON_W: f32 = 96.0;
const DECK_DROP_BUTTON_H: f32 = 30.0;

/// Paint-time title marquee timing: hold at 0, scroll left at constant speed, then repeat.
const TITLE_MARQUEE_HOLD_SECS: f32 = 1.8;
const TITLE_MARQUEE_SPEED: f32 = 30.0;
const TITLE_MARQUEE_GAP: f32 = 48.0;
/// Unified rotating vinyl platter spanning both header rows in compact and wide windows.
/// The 54 pt box matches `HEADER_ROW_H + HEADER_STACK_GAP + META_ROW_H`.
const WIDE_PLATTER_BOX: f32 = 54.0;
const WIDE_RECORD_SIZE: f32 = 52.0;
/// Below 1480 px the identity rail narrows to stack the deck letter above a compact platter.
const NARROW_IDENTITY_W: f32 = 30.0;
const NARROW_PLATTER_BOX: f32 = 26.0;
const NARROW_RECORD_SIZE: f32 = 24.0;
/// Shared row gap inside the deck header stack so row 1/row 2 align across both columns.
const HEADER_STACK_GAP: f32 = 2.0;

/// A single deck's hardware-style title marquee state. Driven only by the UI poll clock and
/// pure geometry; `offset` stays at `0.0` when the title fits or the run is headless.
#[derive(Clone, Debug, Default)]
pub(crate) struct TitleMarquee {
    title: String,
    generation: u64,
    window_width: f32,
    text_width: f32,
    container_width: f32,
    elapsed: f32,
}

impl TitleMarquee {
    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn text_width(&self) -> f32 {
        self.text_width
    }

    /// Syncs the title identity, load generation, window width and measured text width.
    /// Returns `true` when any of them changed and the scroll clock was reset to the hold phase.
    pub(crate) fn sync(
        &mut self,
        title: &str,
        generation: u64,
        window_width: f32,
        text_width: f32,
    ) -> bool {
        let window_width = if window_width.is_finite() {
            window_width.max(0.0)
        } else {
            0.0
        };
        let text_width = if text_width.is_finite() {
            text_width.max(0.0)
        } else {
            0.0
        };
        let reset = self.title != title
            || self.generation != generation
            || self.window_width != window_width
            || self.text_width != text_width;
        if reset {
            self.title.clear();
            self.title.push_str(title);
            self.generation = generation;
            self.window_width = window_width;
            self.text_width = text_width;
            self.elapsed = 0.0;
        }
        reset
    }

    /// Updates the measured title container width. Returns `true` when it changed and the
    /// scroll clock was reset to the initial hold position.
    pub(crate) fn set_container_width(&mut self, width: f32) -> bool {
        if !width.is_finite() {
            return false;
        }
        let width = width.max(0.0);
        if self.container_width == width {
            return false;
        }
        self.container_width = width;
        self.elapsed = 0.0;
        true
    }

    fn overflows(&self) -> bool {
        self.container_width > 0.0 && self.text_width > self.container_width
    }

    fn cycle_distance(&self) -> f32 {
        self.text_width + TITLE_MARQUEE_GAP
    }

    fn cycle_duration(&self) -> f32 {
        TITLE_MARQUEE_HOLD_SECS + self.cycle_distance() / TITLE_MARQUEE_SPEED
    }

    /// Advances the UI-only scroll clock by one poll frame. Fitting titles, headless runs and
    /// invalid deltas never move.
    pub(crate) fn advance(&mut self, dt: f32, headless: bool) {
        if headless || !self.overflows() || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let duration = self.cycle_duration();
        if duration.is_finite() && duration > 0.0 {
            self.elapsed = (self.elapsed + dt) % duration;
        }
    }

    /// Horizontal scroll distance in points (`>= 0.0`, leftward). Zero while holding or fitting;
    /// always zero in headless mode.
    pub(crate) fn offset(&self, headless: bool) -> f32 {
        if headless || !self.overflows() {
            return 0.0;
        }
        let cycle = self.cycle_distance();
        let duration = self.cycle_duration();
        if !duration.is_finite() || duration <= 0.0 {
            return 0.0;
        }
        let elapsed = if self.elapsed.is_finite() && self.elapsed > 0.0 {
            self.elapsed % duration
        } else {
            0.0
        };
        if elapsed <= TITLE_MARQUEE_HOLD_SECS {
            return 0.0;
        }
        ((elapsed - TITLE_MARQUEE_HOLD_SECS) * TITLE_MARQUEE_SPEED).clamp(0.0, cycle)
    }
}

fn title_text_style() -> TextStyle {
    TextStyle::new(TYPE_TRACK, 650.0)
}

/// Single-line Row 1 / Row 2 readout in a fixed `cell_h` cell. Every label uses the same
/// text-metric vertical centering (`align_y`) so mixed sizes share the row centerline.
fn row_text(value: &str, size: f32, weight: f32, color: Color, cell_h: f32) -> El {
    text(value.to_owned())
        .font(TextStyle::new(size, weight))
        .color(color)
        .h(cell_h)
        .min_h(cell_h)
        .align_y(Align::Center)
}

/// Whether the two-deck header is too narrow for the artist and the DVS mode control to share row 2.
fn narrow_dual(state: &State) -> bool {
    state.settings.dvs_enabled
        && state.settings.layout == LayoutMode::DualDeck
        && state.window_size()[0] < NARROW_DUAL_W
}

/// Current Row 1 title text for a deck: VINYL THRU or LIVE input hardware readout, or the loaded
/// file name. Narrow two-deck panels append the artist, whose place on row 2 goes to the DVS control.
pub(crate) fn deck_header_title(state: &State, deck: usize) -> String {
    if state.dvs_thru_selected(deck) {
        state.dvs_thru_title(deck)
    } else if state.deck_source_live(deck) {
        state.live_input_title(deck)
    } else {
        let name = deck::deck_name(state, deck);
        let artist = state.deck_artist(deck);
        if narrow_dual(state) && !artist.is_empty() {
            format!("{name} · {artist}")
        } else {
            name.to_owned()
        }
    }
}

/// Measures a track title with the same font used by the header label.
pub(crate) fn measure_title_width(title: &str) -> f32 {
    rune::text::measure(title, &[], title_text_style(), None).0
}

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
    cache: Option<Arc<WaveformCache>>,
    mode: WaveformMode,
    style: WaveformStyle,
    band_gains: [f32; 4],
    band_muted: [bool; 4],
    raw_scratch: RefCell<Vec<WaveformPeakCol>>,
    col_scratch: RefCell<Vec<WaveformColumn>>,
    grid: Arc<ResolvedGrid>,
    cues: Vec<ZoomCue>,
    cue_bounds: Option<crate::autodj::AutoCueBounds>,
    loop_range: Option<(f64, f64)>,
    playhead: Arc<AtomicU64>,
    accent: Color,
    layers: [Color; 4],
    ghost_alpha: f32,
    ink: Color,
    badge_text: Color,
    palette: &'static Palette,
}

/// One deck's compact DJ Mode panel: header, metadata/sync row, waveform/transport body and
/// the shared GAIN / PITCH / nudge / ZOOM control column on the right.
pub(crate) fn dj_deck_panel(state: &State, deck: usize) -> El {
    let deck = deck.min(1);
    let p = palette(state.settings.theme);
    let accent = deck::deck_accent(p, deck);
    let compact = state.window_size()[0] < 1480.0;
    let hovered = state.is_deck_any_drag_hovered(deck);
    let mut panel = panel_col(p)
        .key(format!("dj-deck-{deck}-panel"))
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(6.0)
        .gap(DECK_GAP)
        .accepts_payload(|_: &State, payload: &rune::DragPayload| payload.is::<TrackDragPayload>())
        .on_payload_hover(
            move |state: &mut State, hover: &rune::PayloadHover, _: &mut rune::Tx| {
                let target = if deck == 0 {
                    TrackDropTarget::DeckA
                } else {
                    TrackDropTarget::DeckB
                };
                if hover.over() {
                    state.set_track_drag_hover(Some(target));
                } else if state.is_deck_track_drag_hovered(deck) {
                    state.set_track_drag_hover(None);
                }
            },
        )
        .on_payload_drop_as(
            move |state: &mut State, payload: &TrackDragPayload, _, _: &mut rune::Tx| {
                let target = if deck == 0 {
                    TrackDropTarget::DeckA
                } else {
                    TrackDropTarget::DeckB
                };
                state.handle_track_drop(payload.clone(), target);
            },
        )
        .accepts_drag(|_: &State, paths: &[std::path::PathBuf]| {
            paths.iter().any(|path| accepts_folder_or_audio(path))
        })
        .on_drop_files(
            move |state: &mut State, paths: &[std::path::PathBuf], _: &mut rune::Tx| {
                state.handle_file_drop(DropTarget::Deck(deck), paths);
            },
        )
        .on_drop_rejected(
            move |state: &mut State, paths: &[std::path::PathBuf], _: &mut rune::Tx| {
                state.handle_rejected_drop(DropTarget::Deck(deck), paths);
            },
        )
        .on_drop_hover(move |state: &mut State, over: bool, _: &mut rune::Tx| {
            state.set_drag_hover(DropTarget::Deck(deck), over);
        })
        .child(if state.deck_source_live(deck) {
            let mut live_knobs = deck::live_knob_column(state, deck, accent, RIGHT_COLUMN_W);
            if state.hidden_fader_low(deck) {
                // In the free space between the GAIN and HPF knobs.
                live_knobs = live_knobs.child(
                    row()
                        .absolute(0.0, LIVE_PILL_Y)
                        .w(RIGHT_COLUMN_W)
                        .justify_center()
                        .child(hidden_fader_pill(state, p, deck)),
                );
            }
            row()
                .w_full()
                .h_full()
                .gap(8.0)
                .items_stretch()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(DECK_GAP)
                        .child(dj_header_block(state, p, deck, accent, compact))
                        .child(dj_live_column(state, deck, accent)),
                )
                .child(live_knobs)
        } else {
            dj_aligned_deck_body(state, p, deck, accent, compact)
        });
    if hovered {
        panel = panel.child(super::library_table::drop_highlight(
            p,
            format!("dj-deck-{deck}-drop-highlight"),
            accent,
            Some(if deck == 0 {
                "DROP TO LOAD DECK A"
            } else {
                "DROP TO LOAD DECK B"
            }),
        ));
    }
    super::probe(
        panel,
        if deck == 0 {
            "dj-deck-panel-a"
        } else {
            "dj-deck-panel-b"
        },
    )
}

/// Left deck-identity rail spanning both header rows. Wide panels center the 52 pt platter in a
/// 54 pt rail beside the inline `DECK A` / `DECK B` label; narrow panels divide the same 54 pt
/// rail into exact `26 + 2 + 26` cells: a 26 pt letter cell aligned with Row 1, the 2 pt stack
/// gap, and a 26 pt platter cell aligned with Row 2. Both modes depend only on window width, so
/// toggling DVS never shifts the header.
fn dj_identity_rail(state: &State, deck: usize, accent: Color, compact: bool) -> El {
    let rail_h = HEADER_ROW_H + META_ROW_H + HEADER_STACK_GAP;
    if compact {
        let letter_cell = row()
            .key(format!("dj-deck-{deck}-letter-cell"))
            .w(NARROW_IDENTITY_W)
            .min_w(NARROW_IDENTITY_W)
            .h(HEADER_ROW_H)
            .min_h(HEADER_ROW_H)
            .shrink_by(0.0)
            .center()
            .child(
                row_text(
                    if deck == 0 { "A" } else { "B" },
                    TYPE_TRACK,
                    850.0,
                    accent,
                    HEADER_ROW_H,
                )
                .key(format!("dj-deck-{deck}-narrow-letter"))
                .nowrap()
                .shrink_by(0.0),
            );
        let platter_cell = row()
            .key(format!("dj-deck-{deck}-platter-cell"))
            .w(NARROW_IDENTITY_W)
            .min_w(NARROW_IDENTITY_W)
            .h(META_ROW_H)
            .min_h(META_ROW_H)
            .shrink_by(0.0)
            .center()
            .child(
                row()
                    .key(format!("dj-deck-{deck}-platter-box"))
                    .size(NARROW_PLATTER_BOX, NARROW_PLATTER_BOX)
                    .shrink_by(0.0)
                    .center()
                    .child(deck::record_marker(state, deck, accent, NARROW_RECORD_SIZE)),
            );
        col()
            .key(format!("dj-deck-{deck}-identity-rail"))
            .w(NARROW_IDENTITY_W)
            .h(rail_h)
            .min_h(rail_h)
            .shrink_by(0.0)
            .items_center()
            .gap(HEADER_STACK_GAP)
            .child(letter_cell)
            .child(platter_cell)
    } else {
        col()
            .key(format!("dj-deck-{deck}-identity-rail"))
            .w(WIDE_PLATTER_BOX)
            .h(rail_h)
            .min_h(rail_h)
            .shrink_by(0.0)
            .items_center()
            .justify_center()
            .child(
                row()
                    .key(format!("dj-deck-{deck}-platter-box"))
                    .size(WIDE_PLATTER_BOX, WIDE_PLATTER_BOX)
                    .shrink_by(0.0)
                    .center()
                    .child(deck::record_marker(state, deck, accent, WIDE_RECORD_SIZE)),
            )
    }
}

/// Row 1: clipped scrolling track title, badges and FILE / LIVE / handoff / swap controls.
fn dj_header_row(state: &State, p: &Palette, deck: usize, accent: Color, compact: bool) -> El {
    let empty_name =
        state.deck_names[deck].is_empty() || state.deck_names[deck] == "No track loaded";
    let live = state.deck_ui_live(deck);
    let title_color = if !live && empty_name { p.dim } else { p.ink };
    let title_text = deck_header_title(state, deck);
    let scrolling = state.deck_title_marquees[deck].offset(rune::is_headless()) > 0.0;
    let visual = state.cached_autodj_visual();
    let up_next = visual.up_next_deck == Some(deck.min(1)) && !state.deck_loading(deck);
    let handoff = visual.handoff[deck.min(1)];
    let single_mix = visual
        .single_deck_mix
        .as_ref()
        .filter(|_| state.settings.layout == LayoutMode::SingleDeck);
    let title_clip = row()
        .key(format!("dj-deck-{deck}-title-clip"))
        .grow(1.0)
        .min_w(0.0)
        .h(HEADER_ROW_H)
        .min_h(HEADER_ROW_H)
        .items_center()
        .clip_x()
        .dynamic_tooltip(title_text.clone(), None)
        .on_layout(move |state: &mut State, rect: [f32; 4]| {
            state.set_deck_title_container_width(deck, rect[2]);
        })
        .child(dj_title_marquee(
            state,
            deck,
            &title_text,
            title_color,
            scrolling,
        ));
    row()
        .key(format!("dj-deck-{deck}-header"))
        .w_full()
        .h(HEADER_ROW_H)
        .min_h(HEADER_ROW_H)
        .items_center()
        .gap(5.0)
        .children((!compact).then(|| {
            row_text(
                if deck == 0 { "DECK A" } else { "DECK B" },
                TYPE_TRACK,
                850.0,
                accent,
                HEADER_ROW_H,
            )
            .key(format!("dj-deck-{deck}-wide-label"))
            .nowrap()
            .shrink_by(0.0)
        }))
        .child(title_clip)
        .children(state.deck_loading(deck).then(|| {
            deck::badge("LOADING", p.panel_hi, p.amber).key(format!("dj-deck-{deck}-loading"))
        }))
        .children(up_next.then(|| {
            deck::badge("UP NEXT", p.green.alpha(0.18), p.green)
                .key(format!("dj-deck-{deck}-up-next"))
                .border(1.0, p.green.alpha(0.65))
                .shrink_by(0.0)
        }))
        .children(
            handoff
                .countdown_beat
                .map(|active_beat| deck_countdown_pill(p, deck, active_beat)),
        )
        .children(single_mix.map(|mix| single_deck_mix_badge(p, deck, mix)))
        .child(dj_header_controls(state, p, deck, accent))
}

/// Horizontally clipped title track. At rest a long title ends in an ellipsis. While it scrolls, a
/// second copy sits one gap (`text_w + 48.0`) to the right and the track moves left via a live
/// offset bound to the UI poll clock, so badging and controls to the right are never overlapped.
fn dj_title_marquee(
    state: &State,
    deck: usize,
    title_text: &str,
    title_color: Color,
    scrolling: bool,
) -> El {
    if !scrolling {
        return row_text(title_text, TYPE_TRACK, 650.0, title_color, HEADER_ROW_H)
            .key(format!("dj-deck-{deck}-title"))
            .truncate()
            .min_w(0.0);
    }
    let title_label = |suffix: &'static str| {
        row_text(title_text, TYPE_TRACK, 650.0, title_color, HEADER_ROW_H)
            .key(format!("dj-deck-{deck}-title-{suffix}"))
            .nowrap()
            .shrink_by(0.0)
    };
    row()
        .key(format!("dj-deck-{deck}-title-track"))
        .items_center()
        .gap(TITLE_MARQUEE_GAP)
        .shrink_by(0.0)
        .live_offset(&state.live_deck_title_offset[deck])
        .child(title_label("a"))
        .child(title_label("b"))
}

/// Compact per-deck `4 · 3 · 2 · 1` final-bar countdown pill beside the handoff control.
fn deck_countdown_pill(p: &Palette, deck: usize, active_beat: u8) -> El {
    let mut pill = row()
        .key(format!("dj-deck-{deck}-countdown"))
        .role("img")
        .label(format!("Handoff countdown: {active_beat}"))
        .h(HEADER_BUTTON_H)
        .min_h(HEADER_BUTTON_H)
        .items_center()
        .justify_center()
        .gap(1.5)
        .px(3.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.green.alpha(0.65));
    for (index, beat) in [4u8, 3, 2, 1].into_iter().enumerate() {
        if index > 0 {
            pill = pill.child(mono("·".to_owned(), 8.0, 800.0, p.dim).shrink_by(0.0));
        }
        let active = beat == active_beat;
        pill = pill.child(
            mono(
                beat.to_string(),
                if active { 8.5 } else { 8.0 },
                if active { 800.0 } else { 600.0 },
                if active { p.green } else { p.dim },
            )
            .shrink_by(0.0),
        );
    }
    pill
}

/// Compact no-flip shadow-deck transition badge shown in the 1-Deck header beside the handoff
/// controls: `Mixing to <Next Track>` plus a slim horizontal progress track.
fn single_deck_mix_badge(p: &Palette, deck: usize, mix: &SingleDeckMixState) -> El {
    let title = mix.incoming_title.as_deref().unwrap_or("Next Track");
    let progress = if mix.progress.is_finite() {
        mix.progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    row()
        .key(format!("dj-deck-{deck}-single-mix-badge"))
        .role("status")
        .label(format!("Mixing to {title}"))
        .h(HEADER_BUTTON_H)
        .min_h(HEADER_BUTTON_H)
        .items_center()
        .gap(5.0)
        .px(6.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.amber.alpha(0.14))
        .border(1.0, p.amber.alpha(0.65))
        .child(
            mono(format!("Mixing to {title}"), 8.5, 750.0, p.amber)
                .truncate()
                .max_w(136.0),
        )
        .child(
            el().w(44.0)
                .min_w(44.0)
                .h(5.0)
                .shrink_by(0.0)
                .radius(1.5)
                .fill(p.well)
                .border(1.0, p.amber.alpha(0.25))
                .clip_x()
                .child(el().h_full().w_frac(progress).fill(p.amber)),
        )
}

/// Segmented FILE / LIVE source switch, then after a spacer gap the action cluster: Instant
/// Double, a 1×12 hairline buffer, directional deck handoff (`→●` / `●←`) and standby-swap (`↻`).
/// DJ Mode drops the LOAD button completely.
fn dj_header_controls(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    let live = state.deck_ui_live(deck);
    let handoff = state.cached_autodj_visual().handoff[deck.min(1)];
    let mixing = handoff.arm_state == NextArmState::Mixing;
    let interactive = handoff.enabled && !mixing;
    let engaged = handoff.arm_state != NextArmState::Idle;
    let dimmed = !interactive && !mixing;
    let tooltip = if mixing && state.settings.layout == LayoutMode::SingleDeck {
        "Handing off to next track".to_owned()
    } else if handoff.arm_state == NextArmState::Idle && handoff.enabled {
        if state.settings.layout == LayoutMode::SingleDeck {
            "Handoff to next track".to_owned()
        } else {
            match handoff.direction {
                HandoffDirection::ToRight => "Handoff to Deck B".to_owned(),
                HandoffDirection::ToLeft => "Handoff to Deck A".to_owned(),
            }
        }
    } else {
        handoff.tooltip(deck)
    };

    let target_accent = deck::deck_accent(p, 1 - deck.min(1));
    let handoff_colors = deck_button_colors(p, target_accent, engaged, dimmed);
    let (face_fill, border_color, icon_color) = (
        handoff_colors.fill,
        handoff_colors.border,
        handoff_colors.ink,
    );
    let armed_pulse_color = if !interactive {
        None
    } else {
        match handoff.arm_state {
            NextArmState::ArmedWaitingDownbeat => Some(if engaged { p.bg } else { target_accent }),
            NextArmState::Decoding => Some(p.amber),
            NextArmState::Idle | NextArmState::Mixing => None,
        }
    };
    let handoff_glyph = match handoff.direction {
        HandoffDirection::ToRight => row()
            .items_center()
            .gap(1.5)
            .shrink_by(0.0)
            .child(rune::icon(&super::icons::ARROW_RIGHT_BOLD, 11.0).color(icon_color))
            .child(rune::icon(&super::icons::ALBUM_DISC, 13.0).color(icon_color)),
        HandoffDirection::ToLeft => row()
            .items_center()
            .gap(1.5)
            .shrink_by(0.0)
            .child(rune::icon(&super::icons::ALBUM_DISC, 13.0).color(icon_color))
            .child(rune::icon(&super::icons::ARROW_LEFT_BOLD, 11.0).color(icon_color)),
    };
    let mut next_button = el()
        .key(format!("dj-deck-{deck}-next"))
        .role("button")
        .label(tooltip.clone())
        .checked(engaged)
        .focusable(interactive)
        .size(HEADER_HANDOFF_W, HEADER_BUTTON_H)
        .px(0.0)
        .py(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(face_fill)
        .border(1.0, border_color)
        .hover_fill(handoff_colors.hover_fill)
        .hover_border(handoff_colors.hover_border)
        .tooltip_with_note(TooltipId::DeckHandoff, tooltip)
        .disabled(!interactive);
    if mixing && handoff.pulsing {
        next_button = next_button.live_opacity(&state.live_autodj_pulse);
    } else {
        next_button = next_button.opacity(if dimmed { 0.45 } else { 1.0 });
    }
    if interactive {
        next_button = next_button
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State| {
                if handoff.enabled && !s.autodj.is_busy() {
                    s.handoff_press(deck);
                }
            });
    }
    if let Some(pulse_color) = armed_pulse_color {
        next_button = next_button.child(
            el().pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                .radius(1.0)
                .fill(pulse_color.alpha(0.7))
                .live_opacity(&state.live_autodj_pulse)
                .inert(),
        );
    }
    next_button = next_button.child(handoff_glyph);

    let swap_disabled = !handoff.can_swap_standby;
    let swap_tooltip = if swap_disabled {
        "Swap unavailable".to_owned()
    } else if state.settings.layout == LayoutMode::SingleDeck {
        "Swap UP NEXT shadow track".to_owned()
    } else {
        "Swap standby track for next candidate".to_owned()
    };
    let mut swap_button = el()
        .key(format!("dj-deck-{deck}-swap"))
        .role("button")
        .label(swap_tooltip.clone())
        .focusable(true)
        .size(HEADER_SWAP_W, HEADER_BUTTON_H)
        .px(0.0)
        .py(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(if swap_disabled {
            p.panel_hi
        } else {
            p.control_hover
        })
        .hover_border(if swap_disabled {
            p.line
        } else {
            p.control_hover_line
        })
        .tooltip_with_note(TooltipId::DeckSwap, swap_tooltip)
        .disabled(swap_disabled)
        .opacity(if swap_disabled { 0.45 } else { 1.0 });
    if !swap_disabled {
        swap_button = swap_button
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State| {
                if handoff.can_swap_standby {
                    s.swap_standby_press(deck);
                }
            });
    }
    swap_button = swap_button.child(
        rune::icon(&super::icons::SWAP_DISC, 15.0).color(if swap_disabled {
            p.dim
        } else {
            p.muted
        }),
    );

    let can_double = state.deck_can_instant_double(deck);
    let double_active = state.instant_double_flash[deck] > 0.0;
    let double_tooltip = if !can_double {
        "Instant Double unavailable".to_owned()
    } else if deck == 0 {
        "Instant Double -> Deck B (Alt+Right)".to_owned()
    } else {
        "Instant Double -> Deck A (Alt+Left)".to_owned()
    };
    let double_colors = deck_button_colors(p, target_accent, double_active, !can_double);
    let mut double_button = el()
        .key(format!("dj-deck-{deck}-double"))
        .role("button")
        .label(double_tooltip.clone())
        .checked(double_active)
        .focusable(true)
        .size(HEADER_DOUBLE_W, HEADER_BUTTON_H)
        .px(0.0)
        .py(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(double_colors.fill)
        .border(1.0, double_colors.border)
        .hover_fill(double_colors.hover_fill)
        .hover_border(double_colors.hover_border)
        .tooltip_with_note(TooltipId::DeckInstantDoubles, double_tooltip)
        .disabled(!can_double);
    if double_active {
        double_button = double_button.live_opacity(&state.live_autodj_pulse);
    }
    if can_double {
        double_button = double_button
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut State| {
                s.instant_double(deck);
            });
    }
    double_button =
        double_button.child(rune::icon(&super::icons::DOUBLE_DISCS, 20.0).color(double_colors.ink));

    // When DVS is enabled on this deck, the colored Row 1 DVS mode dropdown replaces `[FILE | LIVE]`
    // so it is the sole source selector and track titles recover ~85–90 px of horizontal width.
    // When DVS is disabled on this deck, keep `[FILE | LIVE]` visible as normal.
    let source_w = if narrow_dual(state) {
        HEADER_BUTTON_NARROW_W
    } else {
        HEADER_BUTTON_W
    };
    let source_cluster =
        if let Some(dvs_dropdown) = dvs_mode_dropdown(state, p, deck, accent, source_w) {
            row()
                .gap(4.0)
                .items_center()
                .shrink_by(0.0)
                .child(dvs_dropdown)
        } else {
            let source_group = row().gap(2.0).items_center().shrink_by(0.0).children(
                [
                    deck_state_button(
                        p,
                        format!("dj-deck-{deck}-source-file"),
                        "FILE",
                        !live,
                        false,
                        accent,
                        move |state| state.deck_file_source_press(deck),
                    )
                    .tooltip(TooltipId::DeckSourceFile),
                    deck_state_button(
                        p,
                        format!("dj-deck-{deck}-source-live"),
                        "LIVE",
                        live,
                        false,
                        accent,
                        move |state| state.deck_live_source_press(deck),
                    )
                    .tooltip(TooltipId::DeckSourceLive),
                ]
                .map(|button| {
                    button
                        .size(source_w, HEADER_BUTTON_H)
                        .px(0.0)
                        .py(0.0)
                        .center()
                }),
            );
            row()
                .gap(4.0)
                .items_center()
                .shrink_by(0.0)
                .child(source_group)
        };
    // Cross-deck actions sit after a clear spacer gap: Instant Double, a slim visual hairline
    // buffer, then Handoff + Swap, so reaching for Instant Double cannot hit Handoff or Swap.
    let handoff_group = row()
        .gap(HEADER_BUTTON_GAP)
        .items_center()
        .shrink_by(0.0)
        .child(next_button)
        .child(swap_button);
    let mut action_group = row().gap(HEADER_BUTTON_GAP).items_center().shrink_by(0.0);
    if state.settings.layout == LayoutMode::DualDeck {
        action_group = action_group.child(double_button).child(
            el().key(format!("dj-deck-{deck}-action-divider"))
                .w(1.0)
                .h(12.0)
                .shrink_by(0.0)
                .fill(p.line),
        );
    }
    action_group = action_group.child(handoff_group);
    row()
        .gap(HEADER_CLUSTER_GAP)
        .items_center()
        .shrink_by(0.0)
        .child(source_cluster)
        .child(action_group)
}

/// How the selected mode's signal state reads to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DvsPill {
    Off,
    Active,
    /// Chosen, but a cue jump switched the deck to REL.
    SwitchedFrom,
    /// REL, in use after that switch.
    SwitchedTo,
    Stopped,
    Acquiring,
    Lost,
}

impl DvsPill {
    fn classify(mode: DvsMode, wanted: DvsMode, effective: DvsMode, signal: DvsSignal) -> Self {
        let switched = wanted == DvsMode::Abs && effective == DvsMode::Rel;
        if mode == wanted {
            match signal {
                DvsSignal::Acquiring => Self::Acquiring,
                DvsSignal::Coasting | DvsSignal::Fallback => Self::Lost,
                _ if switched => Self::SwitchedFrom,
                DvsSignal::Stopped => Self::Stopped,
                DvsSignal::Good => Self::Active,
            }
        } else if switched && mode == effective {
            Self::SwitchedTo
        } else {
            Self::Off
        }
    }
}

fn dvs_pill_help(mode: DvsMode, pill: DvsPill, signal: DvsSignal) -> &'static str {
    match (pill, signal) {
        (_, DvsSignal::Coasting) if pill == DvsPill::Lost => {
            "Signal lost · running at the last speed"
        }
        (DvsPill::Lost, _) => "Signal lost · fallback to INT",
        (DvsPill::Acquiring, _) => "Acquiring timecode...",
        (DvsPill::Stopped, _) => "Record stopped, or no signal",
        (DvsPill::SwitchedFrom, _) => "A cue jump switched to REL · Press to return to the needle",
        (DvsPill::SwitchedTo, _) => "In use since the last cue jump · Press to stay in REL",
        (DvsPill::Off | DvsPill::Active, _) => match mode {
            DvsMode::Int => "INT: SLKTR controls the deck",
            DvsMode::Abs => "ABS: the deck follows the needle position",
            DvsMode::Rel => "REL: the deck follows the record speed",
            DvsMode::Thru => "THRU: pass the record straight to the mixer",
        },
    }
}

/// Compact `INT ▾` / `ABS ▾` / `REL ▾` / `THRU ▾` dropdown trigger for one deck. It wears the
/// active mode's color (deck accent for ABS/REL, amber for THRU, lit neutral for INT) and stays
/// strictly static: never pulses and never takes a fault tint. Opens the shared floating menu.
fn dvs_mode_dropdown(
    state: &State,
    p: &Palette,
    deck: usize,
    accent: Color,
    width: f32,
) -> Option<El> {
    if !state.dvs_deck_enabled(deck) {
        return None;
    }
    let wanted = state.dvs_settings(deck).mode;
    let effective = state.dvs_effective_mode(deck);
    let signal = DvsSignal::of(state, deck);
    let pill = DvsPill::classify(wanted, wanted, effective, signal);
    let help = dvs_pill_help(wanted, pill, signal);
    let caption = super::dvs_transport::dvs_mode_caption(wanted);
    let tip = super::dvs_transport::mode_dropdown_tooltip();
    let id = DropdownId::DvsMode(deck);
    let open = state.dropdown_is_open(id);
    let visual = super::dvs_transport::resolve_dvs_mode_trigger_visual(p, accent, wanted, open);
    let mut trigger = el()
        .key(format!("dj-deck-{deck}-dvs-mode"))
        .role("button")
        .label(format!("DVS mode {caption}. {help}"))
        .focusable(true)
        .h(HEADER_BUTTON_H)
        .min_h(HEADER_BUTTON_H)
        .w(width)
        .min_w(width)
        .px(0.0)
        .py(0.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(visual.fill)
        .border(1.0, visual.border)
        .hover_fill(visual.hover_fill)
        .hover_border(visual.hover_border)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.toggle_dropdown(id))
        .on_layout(move |state: &mut State, rect: [f32; 4]| {
            state.set_dropdown_anchor(id, rect);
        })
        .child(
            label(&format!("{caption} ▾"), DVS_TEXT, 800.0, visual.ink)
                .nowrap()
                .shrink_by(0.0),
        );
    // Only a signal state adds anything to what the mode itself already says.
    trigger = if matches!(pill, DvsPill::Off | DvsPill::Active) {
        trigger.tooltip(tip)
    } else {
        trigger.tooltip_with_note(tip, help)
    };
    Some(
        row()
            .key(format!("dj-deck-{deck}-dvs-modes"))
            .items_center()
            .shrink_by(0.0)
            .child(trigger),
    )
}

/// Five ascending vertical bars (`3 px` wide, `4/6/8/10/12 px` tall, `2 px` gaps) bottom-aligned
/// inside the recessed DVS signal well. Unlit bars stay `#1C2226`; in `QualityBar` each bar has a
/// live deck-accent overlay bound to the live timecode quality so bars light left to right.
fn dvs_signal_meter(state: &State, deck: usize, slot_state: SignalSlotState, accent: Color) -> El {
    let mut meter = row()
        .key(format!("dj-deck-{deck}-dvs-meter"))
        .w(DVS_METER_W)
        .h(DVS_METER_BAR_HEIGHT_MAX)
        .shrink_by(0.0)
        .items_end()
        .gap(DVS_METER_BAR_GAP);
    for (index, height) in DVS_METER_BAR_HEIGHTS.iter().copied().enumerate() {
        let mut bar = el()
            .key(format!("dj-deck-{deck}-dvs-bar-{index}"))
            .w(DVS_METER_BAR_W)
            .h(height)
            .shrink_by(0.0)
            .fill(DVS_METER_UNLIT)
            .clip_x();
        if slot_state == SignalSlotState::QualityBar {
            let threshold = index as f32 / SIGNAL_METER_BAR_COUNT as f32;
            bar = bar.child(
                el().key(format!("dj-deck-{deck}-dvs-meter-lit-{index}"))
                    .absolute(-threshold * DVS_METER_LIVE_SPAN, 0.0)
                    .w(DVS_METER_LIVE_SPAN)
                    .h(height)
                    .shrink_by(0.0)
                    .fill(accent)
                    .origin(0.0, 0.5)
                    .live_w_frac(&state.live_dvs_quality[deck]),
            );
        }
        meter = meter.child(bar);
    }
    meter
}

/// Compact clickable Row 2 signal meter. Meter-only: shows a live five-bar quality meter when
/// locked and spinning, or all five bars unlit in `INT` (idle), when stopped (`0 RPM`), on signal
/// loss, or in `FALLBACK INT` (never text badges like `0 RPM` or `NO SIG`). Hidden in `THRU`,
/// `LIVE`, or when DVS is off. Clicking it opens that deck's DVS Scope & Calibration modal at any
/// time.
fn dvs_signal_readout(state: &State, deck: usize, accent: Color) -> Option<El> {
    let slot_state = deck::dvs_presentation(state, deck).signal_slot;
    if !slot_state.is_visible() {
        return None;
    }
    let signal = DvsSignal::of(state, deck);
    let lit_bars = signal_meter_lit_bars(slot_state, state.live_dvs_quality[deck].get());
    let accessible = match slot_state {
        SignalSlotState::QualityBar => {
            format!("Timecode signal locked, {lit_bars} of {SIGNAL_METER_BAR_COUNT} bars lit")
        }
        SignalSlotState::UnlitBar => {
            if signal == DvsSignal::Fallback {
                "Timecode signal meter unlit, fallback to internal control".to_owned()
            } else if signal == DvsSignal::Stopped {
                "Timecode signal meter unlit, record stopped".to_owned()
            } else {
                "Timecode signal meter unlit".to_owned()
            }
        }
        SignalSlotState::Hidden => return None,
    };
    let tight = narrow_dual(state);
    let slot_w = if tight { 36.0 } else { DVS_SIGNAL_W };
    Some(
        el().key(format!("dj-deck-{deck}-dvs-signal"))
            .role("button")
            .label(format!("{accessible}. Open DVS scope and calibration."))
            .focusable(true)
            .h(HEADER_BUTTON_H)
            .min_h(HEADER_BUTTON_H)
            .w(slot_w)
            .min_w(slot_w)
            .shrink_by(0.0)
            .px(0.0)
            .pb(2.0)
            .justify_center()
            .items_end()
            .radius(HARDWARE_RADIUS)
            .fill(DVS_METER_WELL)
            .border(1.0, DVS_METER_BORDER)
            .hover_fill(DVS_METER_HOVER)
            .hover_border(DVS_METER_BORDER)
            .cursor(Cursor::Pointer)
            .tooltip(TooltipId::DeckDvsSignal)
            .on_press(move |state: &mut State| state.open_dvs_calibration_modal(deck))
            .child(dvs_signal_meter(state, deck, slot_state, accent)),
    )
}

/// Artist, DVS mode, then phase, tempo, key and the shared Q / SYNC / MASTER toggle strip.
fn dj_metadata_row(state: &State, p: &Palette, deck: usize, accent: Color, compact: bool) -> El {
    if state.deck_source_live(deck) {
        let name = state.live_preset_active[deck].map_or_else(
            || "CUSTOM".to_owned(),
            |slot| format!("{:02} {}", slot + 1, state.live_presets[deck][slot].label),
        );
        let values = crate::live_preset_values_text(
            state.live_buf_ms[deck],
            state.live_hpf_hz[deck],
            state.live_width_pct[deck],
            state.live_riaa[deck],
        );
        let summary = format!("{name} · {values}");
        let live_on = state.deck_live_is_on(deck);
        let mut left = row()
            .h(META_ROW_H)
            .min_h(META_ROW_H)
            .min_w(0.0)
            .shrink_by(1.0)
            .clip_x()
            .items_center()
            .gap(4.0);
        if !live_on {
            left = left.child(
                el().key(format!("dj-deck-{deck}-standby"))
                    .role("status")
                    .label("Live input standby")
                    .h(16.0)
                    .px(4.0)
                    .shrink_by(0.0)
                    .radius(1.5)
                    .fill(p.well)
                    .border(1.0, p.line)
                    .center()
                    .child(label("STANDBY", 8.0, 800.0, p.muted)),
            );
        }
        left = left.child(
            row_text(
                &summary,
                TYPE_META,
                650.,
                if live_on { p.muted } else { p.dim },
                META_ROW_H,
            )
            .truncate()
            .min_w(0.),
        );
        return row()
            .w_full()
            .h(META_ROW_H)
            .min_h(META_ROW_H)
            .items_center()
            .gap(5.)
            .child(left.grow(1.0))
            .children(dvs_signal_readout(state, deck, accent))
            .child(
                text(state.live_input_stats[deck].get().to_string())
                    .font(TextStyle::new(9., 600.).mono())
                    .color(p.dim)
                    .h(META_ROW_H)
                    .min_h(META_ROW_H)
                    .align_y(Align::Center)
                    .live_text(&state.live_input_stats[deck])
                    .min_w(60.0)
                    .shrink_by(0.0)
                    .clip_x(),
            );
    }
    let clock = state.clock_frame();
    let index = deck.min(1);
    let is_master = clock.active_master == index as u8;
    let locked = clock.phase_locked[index];

    let artist = state.deck_artist(deck);
    let mut left = row()
        .h(META_ROW_H)
        .min_h(META_ROW_H)
        .grow(1.0)
        .min_w(0.0)
        .clip_x()
        .items_center()
        .gap(5.0);
    if !artist.is_empty() && !narrow_dual(state) {
        left = left.child(
            row()
                .h(META_ROW_H)
                .min_h(META_ROW_H)
                .min_w(0.0)
                .shrink_by(1.0)
                .clip_x()
                .items_center()
                .child(
                    row_text(artist, 9.0, 600.0, p.muted, META_ROW_H)
                        .truncate()
                        .min_w(0.0),
                ),
        );
    }

    // Read-only musical key is plain bold silkscreen beside the BPM, never a pill button, so
    // static metadata stays visually distinct from the interactive Q / SYNC / MASTER keys.
    // A fixed-width slot keeps BPM and neighbors stationary across 1-, 2- and 3-char keys.
    let key_label = match state.deck_analysis(deck).and_then(|analysis| analysis.key) {
        Some(key) => {
            let notation = key.notation(state.settings.key_notation);
            row_text(&notation, TYPE_META, 800.0, p.amber, META_ROW_H)
                .nowrap()
                .shrink_by(0.0)
        }
        None => row_text("--", TYPE_META, 700.0, p.dim, META_ROW_H)
            .nowrap()
            .shrink_by(0.0),
    };
    let key_readout = el()
        .key(format!("dj-deck-{deck}-key"))
        .h(META_ROW_H)
        .min_h(META_ROW_H)
        .w(KEY_READOUT_W)
        .min_w(KEY_READOUT_W)
        .shrink_by(0.0)
        .center()
        .child(key_label);

    let bpm = text(state.live_clock_bpm[deck].get().to_string())
        .key(format!("dj-deck-{deck}-bpm"))
        .font(TextStyle::new(TYPE_META, 700.0).mono().features("'tnum' 1"))
        .color(if is_master { accent } else { p.muted })
        .h(META_ROW_H)
        .min_h(META_ROW_H)
        .align_y(Align::Center)
        .live_text(&state.live_clock_bpm[deck])
        .shrink_by(0.0);

    let tight = narrow_dual(state);
    let cluster_gap = if tight {
        6.0
    } else if compact {
        7.0
    } else {
        8.0
    };
    let readouts = row()
        .h(META_ROW_H)
        .min_h(META_ROW_H)
        .items_center()
        .gap(cluster_gap)
        .shrink_by(0.0)
        .children(dj_beat_pulse_indicator(state, p, deck, accent, &clock))
        .child(
            row()
                .h(META_ROW_H)
                .min_h(META_ROW_H)
                .items_center()
                .gap(if tight { 4.0 } else { 6.0 })
                .shrink_by(0.0)
                .child(bpm)
                .child(key_readout),
        );

    let sync = state.params.get_bool(ParamId::DECK_SYNCS[deck]);
    let master = state.params.get_bool(ParamId::DECK_MASTERS[deck]);
    // Q, SYNC and MASTER are genuinely unavailable on an empty deck, while a LIVE or THRU deck
    // is hardware-fed and its transport lives outside the file controls.
    let empty_name =
        state.deck_names[deck].is_empty() || state.deck_names[deck] == "No track loaded";
    let unavailable = empty_name || state.deck_ui_live(deck);
    // A timecode deck follows the record, so SYNC disables while hardware owns transport (unless
    // this deck is the master clock or rescued into FALLBACK INT).
    let effective_control = super::dvs_transport::effective_control_mode(
        state.dvs_effective_mode(deck),
        deck::dvs_machine_state_for_ui(state, deck),
    );
    let sync_overridden = super::dvs_transport::is_sync_overridden(
        state.settings.dvs_enabled,
        state.dvs_settings(deck).mode,
        effective_control,
        master,
        state.deck_source_live(deck),
    );
    let toggles = dj_row2_toggles(
        state,
        p,
        deck,
        accent,
        sync,
        master,
        locked,
        sync_overridden,
        unavailable,
        tight,
    );

    row()
        .key(format!("dj-deck-{deck}-metadata"))
        .w_full()
        .h(META_ROW_H)
        .min_h(META_ROW_H)
        .items_center()
        .justify_between()
        .gap(6.0)
        .child(left)
        .child(
            row()
                .h(META_ROW_H)
                .min_h(META_ROW_H)
                .items_center()
                .gap(cluster_gap)
                .shrink_by(0.0)
                .children(dvs_signal_readout(state, deck, accent))
                .child(readouts)
                .child(toggles),
        )
}

/// One independent three-state Row 2 button (`Q`, `SYNC`, `MASTER`) with a full-perimeter
/// border: available keys show their accent outline and text, active keys fill with the accent,
/// and genuinely unavailable keys fall back to muted dark grey.
fn dj_row2_toggle(
    p: &Palette,
    key: String,
    caption: &'static str,
    active: bool,
    accent: Color,
    disabled: bool,
    pad: f32,
) -> El {
    let colors = deck_button_colors(p, accent, active, disabled);
    let mut button = el()
        .key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .h(20.0)
        .min_h(20.0)
        .px(pad)
        .py(0.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(colors.fill)
        .border(1.0, colors.border)
        .hover_fill(colors.hover_fill)
        .hover_border(colors.hover_border)
        .disabled(disabled)
        .child(label(caption, TYPE_BUTTON_SMALL, 750.0, colors.ink));
    if !disabled {
        button = button.cursor(Cursor::Pointer);
    }
    button
}

/// Three individual Row 2 toggles (`Q`, `SYNC`, `MASTER`) with accent borders. `KEY` lives in the
/// right-hand pitch column below the pitch readout.
#[allow(clippy::too_many_arguments)]
fn dj_row2_toggles(
    state: &State,
    p: &Palette,
    deck: usize,
    accent: Color,
    sync: bool,
    master: bool,
    locked: bool,
    sync_overridden: bool,
    unavailable: bool,
    tight: bool,
) -> El {
    let pad = if tight { 5.0 } else { 7.0 };
    let quantize = dj_row2_toggle(
        p,
        format!("dj-deck-{deck}-quantize"),
        "Q",
        state.deck_quantize[deck],
        p.amber,
        unavailable,
        pad,
    )
    .label("Quantize cues and loops (Shift: set downbeat)")
    .tooltip_with_note(TooltipId::DeckQuantize, "Shift: set the downbeat.")
    .on_press(move |state: &mut State| {
        if state.shift_held {
            state.set_deck_downbeat(deck);
        } else {
            state.deck_quantize[deck] = !state.deck_quantize[deck];
        }
    });
    let sync_button = dj_row2_toggle(
        p,
        format!("dj-deck-{deck}-sync"),
        "SYNC",
        sync,
        if locked { p.green } else { accent },
        unavailable || sync_overridden,
        pad,
    )
    .label("Tempo and phase sync")
    .on_press(move |state: &mut State| state.toggle_param(ParamId::DECK_SYNCS[deck]))
    .learn_press(state, ParamId::DECK_SYNCS[deck])
    .tooltip(TooltipId::DeckSync)
    .opacity(if sync_overridden {
        super::dvs_transport::DVS_OVERRIDE_OPACITY
    } else {
        1.0
    });
    let master_button = dj_row2_toggle(
        p,
        format!("dj-deck-{deck}-master"),
        "MASTER",
        master,
        accent,
        unavailable,
        pad,
    )
    .label("Master clock")
    .on_press(move |state: &mut State| state.toggle_deck_master(deck))
    .learn_press(state, ParamId::DECK_MASTERS[deck])
    .dynamic_tooltip(
        "Tempo master",
        Some("Make this deck set the tempo that synced decks follow.".to_owned()),
    );
    row()
        .key(format!("dj-deck-{deck}-toggles"))
        .h(20.0)
        .min_h(20.0)
        .items_center()
        .shrink_by(0.0)
        .gap(3.0)
        .child(quantize)
        .child(sync_button)
        .child(master_button)
}

/// Flat hardware micro-meter: downbeat pulse dot, slim beat-phase sweep track and lock lamp.
/// Returned only when beat phase is actually available and the deck is not in vinyl THRU, so no
/// phantom empty box sits beside `-- BPM`.
fn dj_beat_pulse_indicator(
    state: &State,
    p: &Palette,
    deck: usize,
    accent: Color,
    clock: &ClockFrame,
) -> Option<El> {
    let index = deck.min(1);
    if !clock.deck_phase_available[index] || state.dvs_thru_selected(deck) {
        return None;
    }
    let locked = clock.phase_locked[index];
    let is_master = clock.active_master == index as u8;
    let bar_color = if locked {
        p.green
    } else if is_master {
        accent
    } else {
        p.muted
    };
    let dot_color = if is_master { accent } else { p.amber };
    let lamp_color = if locked {
        p.green
    } else if is_master {
        accent
    } else {
        p.dim
    };
    let description = if locked {
        "Beat phase locked"
    } else if is_master {
        "Master beat phase"
    } else {
        "Beat phase"
    };
    Some(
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
            .border(1.0, if locked { p.green.alpha(0.7) } else { p.line })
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
            ),
    )
}

fn dj_header_block(state: &State, p: &Palette, deck: usize, accent: Color, compact: bool) -> El {
    row()
        .w_full()
        .gap(if compact { 4.0 } else { 5.0 })
        .items_start()
        .child(dj_identity_rail(state, deck, accent, compact))
        .child(
            col()
                .key(format!("dj-deck-{deck}-header-content"))
                .grow(1.0)
                .min_w(0.0)
                .gap(HEADER_STACK_GAP)
                .child(dj_header_row(state, p, deck, accent, compact))
                .child(dj_metadata_row(state, p, deck, accent, compact)),
        )
}

/// File & DVS THRU deck body composed in three horizontal bands so `PITCH ±8%` / `PITCH ±12%`
/// always shares the exact vertical band and height of the transport row at every deck height.
fn dj_aligned_deck_body(
    state: &State,
    p: &Palette,
    deck: usize,
    accent: Color,
    compact: bool,
) -> El {
    let thru = state.dvs_thru_selected(deck);
    let (zoom_well, overview_well) = if thru {
        let letter = if deck == 0 { "A" } else { "B" };
        let detail = state.dvs_thru_detail(deck);
        let zoom = el()
            .key(format!("dj-deck-{deck}-zoom-wave"))
            .role("img")
            .label(format!("Deck {letter} vinyl passthrough"))
            .w_full()
            .grow(1.0)
            .min_h(ZOOM_WAVE_H)
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, p.amber.alpha(0.45))
            .clip_x()
            .clip_y()
            .center()
            .child(
                col()
                    .key(format!("dj-deck-{deck}-thru-indicator"))
                    .items_center()
                    .gap(3.0)
                    .child(
                        row()
                            .items_center()
                            .gap(6.0)
                            .child(
                                rune::icon(&super::icons::DECK_RECORD_MARK, 18.0)
                                    .color(accent)
                                    .shrink_by(0.0),
                            )
                            .child(
                                label("VINYL THRU", TYPE_TRACK, 850.0, accent)
                                    .nowrap()
                                    .shrink_by(0.0),
                            ),
                    )
                    .child(
                        label(
                            &format!("PASSTHROUGH · {detail}"),
                            TYPE_META,
                            650.0,
                            p.muted,
                        )
                        .nowrap()
                        .shrink_by(0.0),
                    ),
            );
        let overview = el()
            .key(format!("dj-deck-{deck}-overview"))
            .role("img")
            .label(format!("Deck {letter} vinyl passthrough overview"))
            .w_full()
            .grow(1.0)
            .min_h(OVERVIEW_WAVE_H)
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, p.line)
            .clip_x()
            .clip_y()
            .center()
            .child(
                label(
                    "DIRECT TO MIXER · DECK TRANSPORT BYPASSED",
                    9.0,
                    700.0,
                    p.muted,
                )
                .nowrap(),
            );
        (zoom, overview)
    } else {
        (
            dj_zoom_wave(state, p, deck, accent),
            dj_overview_wave(state, p, deck, accent),
        )
    };
    let (side_top, side_range, side_bottom) = dj_side_bands(state, p, deck, accent);
    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(DECK_GAP)
        .child(
            row()
                .w_full()
                .grow(2.0)
                .min_h(0.0)
                .gap(8.0)
                .items_stretch()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .min_h(0.0)
                        .gap(DECK_GAP)
                        .child(dj_header_block(state, p, deck, accent, compact))
                        .child(zoom_well),
                )
                .child(side_top),
        )
        .child(
            row()
                .w_full()
                .h(deck::DECK_TRANSPORT_ROW_H)
                .min_h(deck::DECK_TRANSPORT_ROW_H)
                .shrink_by(0.0)
                .gap(8.0)
                .items_center()
                .child(
                    row()
                        .key(format!("dj-deck-{deck}-transport-row"))
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .clip_y()
                        .items_center()
                        .child(deck::transport_buttons(state, deck, accent)),
                )
                .child(side_range),
        )
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(8.0)
                .items_stretch()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .h_full()
                        .min_h(0.0)
                        .gap(DECK_GAP)
                        .child(overview_well)
                        .child(deck::hot_cue_grid_strip(state, deck, accent, None)),
                )
                .child(side_bottom),
        )
}

/// Active loop bounds in seconds for `deck`: explicit A/B loop bounds take priority over the
/// full-track loop switch. Returns `None` when no loop is active or the deck has no duration.
fn active_loop_range(state: &State, deck: usize, duration: f64) -> Option<(f64, f64)> {
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    if state.params.get_bool(ParamId::DECK_LOOP_ABS[deck]) {
        let start = f64::from(state.param(ParamId::DECK_LOOP_STARTS[deck]));
        let end = f64::from(state.param(ParamId::DECK_LOOP_ENDS[deck]));
        if start.is_finite() && end.is_finite() && end > start {
            let start = start.clamp(0.0, duration);
            let end = end.clamp(0.0, duration);
            if end > start {
                return Some((start, end));
            }
        }
    }
    if state.params.get_bool(ParamId::DECK_LOOPS[deck]) {
        return Some((0.0, duration));
    }
    None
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
        None => (Arc::new(ResolvedGrid::default()), Vec::new()),
    };
    let mode = state.waveform_mode;
    let (band_gains, band_muted) = if mode == WaveformMode::Freq3Band {
        // Waveform layers are Low, Mid and High. Each isolator mode maps its bands to them.
        let kill = |band: usize| state.params.effective_band_killed(deck, band);
        match state.params.isolator_mode() {
            IsolatorMode::SoundSystem => {
                // Four bands into three layers: one of SUB/BASS killed dims the low layer to
                // 45%; both mute it.
                let sub_kill = kill(0);
                let bass_kill = kill(1);
                let low_muted = sub_kill && bass_kill;
                let low_gain = if sub_kill ^ bass_kill { 0.45 } else { 1.0 };
                (
                    [low_gain, 1.0, 1.0, 1.0],
                    [low_muted, kill(2), kill(3), false],
                )
            }
            IsolatorMode::Standard => {
                // LOW is already the shared low band; a LOW kill mutes the low layer.
                ([1.0; 4], [kill(1), kill(2), kill(3), false])
            }
            IsolatorMode::Club => {
                // LOW is the low layer, LO-MID and HI-MID share the mid layer, HIGH is the top.
                let lo_mid = kill(1);
                let hi_mid = kill(2);
                let mids_muted = lo_mid && hi_mid;
                let mids_gain = if lo_mid ^ hi_mid { 0.45 } else { 1.0 };
                (
                    [1.0, mids_gain, 1.0, 1.0],
                    [kill(0), mids_muted, kill(3), false],
                )
            }
        }
    } else {
        ([1.0; 4], [false; 4])
    };
    let data = ZoomWave {
        duration,
        zoom_secs: f64::from(zoom_secs),
        cache: state.deck_waveform_cache(deck),
        mode,
        style: state.waveform_style,
        band_gains,
        band_muted,
        raw_scratch: RefCell::new(Vec::new()),
        col_scratch: RefCell::new(Vec::new()),
        grid,
        cues,
        cue_bounds: state.cached_autodj_visual().cue_bounds[deck.min(1)],
        loop_range: active_loop_range(state, deck, duration),
        playhead: state.live_playhead_seconds[deck].clone(),
        accent,
        layers: state.active_waveform_layer_colors(),
        ghost_alpha: state.waveform_ghost_alpha(),
        ink: p.ink,
        badge_text: p.bg,
        palette: palette(state.settings.theme),
    };
    let canvas = canvas_with_live(
        &state.live_zoom_wave_rev[deck],
        move |[width, height], _scale, shape| draw_zoom_wave(shape, width, height, &data),
    )
    .key(format!("dj-deck-{deck}-zoom-canvas"))
    .pin(
        Some(WAVE_WELL_INSET),
        Some(WAVE_WELL_INSET),
        Some(WAVE_WELL_INSET),
        Some(WAVE_WELL_INSET),
    )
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
        .clip_rounded(HARDWARE_RADIUS)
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
        .child(canvas)
        .child(
            el().key(format!("dj-deck-{deck}-wave-elapsed"))
                .pin(Some(4.0), None, None, Some(4.0))
                .px(5.0)
                .py(1.5)
                .radius(3.0)
                .fill(p.bg.alpha(0.90))
                .inert()
                .child(
                    text(state.live_elapsed_tenths[deck].get().to_string())
                        .font(TextStyle::new(9.0, 650.0).mono().features("'tnum' 1"))
                        .color(p.muted)
                        .live_text(&state.live_elapsed_tenths[deck]),
                ),
        )
        .child(
            el().key(format!("dj-deck-{deck}-wave-remaining"))
                .pin(None, None, Some(4.0), Some(4.0))
                .px(5.0)
                .py(1.5)
                .radius(3.0)
                .fill(p.bg.alpha(0.90))
                .inert()
                .child(
                    text(state.live_remaining_tenths[deck].get().to_string())
                        .font(TextStyle::new(9.0, 650.0).mono().features("'tnum' 1"))
                        .color(p.ink)
                        .live_text(&state.live_remaining_tenths[deck])
                        .live_opacity(&state.live_time_warning[deck]),
                ),
        );
    if let Some(alert) = deck::dvs_wave_alert(state, p, deck) {
        well = well.child(alert);
    } else if let Some(zero_rpm) = deck::dvs_wave_zero_rpm(state, p, deck) {
        well = well.child(zero_rpm);
    }
    if duration <= 0.0 && !state.deck_loading(deck) && !deck::wave_alert(state, deck).is_visible() {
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
    let loop_x = data.loop_range.map(|(start, end)| (to_x(start), to_x(end)));

    // Fixed-grid sub-pixel scrolling waveform via `slktr_ui::waveform`. Samples are anchored to
    // track time so column heights never boil as the playhead moves; only `subpixel_offset`
    // advances smoothly between grid steps.
    if let Some(cache) = data.cache.as_deref()
        && !cache.is_empty()
        && duration > 0.0
    {
        let target_cols = match data.style {
            WaveformStyle::Continuous => (width * 0.5).round().clamp(64.0, 480.0) as usize,
            WaveformStyle::Bars => (width / 3.0).floor().clamp(32.0, 320.0) as usize,
        };
        let mut raw = data.raw_scratch.borrow_mut();
        let (subpixel_offset, visible_columns) =
            cache.sample_window(playhead, zoom_secs, target_cols, &mut raw);
        let mut cols = data.col_scratch.borrow_mut();
        cols.clear();
        cols.extend(raw.iter().map(|c| WaveformColumn {
            peaks: c.peaks,
            rms: c.rms,
        }));
        let spec = WaveformSpec {
            columns: &cols,
            subpixel_offset,
            visible_columns,
            playhead_fraction: Some(0.5),
            mode: data.mode,
            style: data.style,
            gains: data.band_gains,
            muted: data.band_muted,
            soloed: [false; 4],
            ghost_muted: true,
            ghost_alpha: data.ghost_alpha,
            accent: data.accent,
            layers: data.layers,
            ink: data.ink,
            well: data.palette.well,
            line: data.palette.line,
        };
        shape = draw_waveform(shape, width, height, &spec);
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

    // Active loop window: tint the looped span and subtly veil the rest of the visible waveform
    // so the active region reads immediately while outside bars stay legible.
    if let Some((x_start, x_end)) = loop_x {
        shape = draw_loop_shading(
            shape,
            width,
            height,
            x_start,
            x_end,
            data.accent,
            data.palette.bg.alpha(0.38),
        );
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

    if let Some(bounds) = data.cue_bounds {
        shape = deck::draw_auto_cue_zoom_overlay(
            shape,
            width,
            height,
            t0,
            t1,
            duration,
            bounds,
            data.palette,
        );
    }

    // Loop boundary rails sit above cues and AutoDJ trim shading but below the playhead.
    if let Some((x_start, x_end)) = loop_x {
        shape = draw_loop_rails(shape, width, height, x_start, x_end, data.accent);
    }

    // Center playhead line: the zoomed window is always centered on the playhead.
    let line_w = 2.0_f32.min(width);
    let line_left = ((width - line_w) * 0.5).max(0.0);
    shape.rect([line_left, 0.0, line_w, height], data.ink)
}

/// Paints the active loop window shading: a translucent accent band over `[x_start, x_end]`
/// plus a subtle contrast veil over the waveform outside the loop. Pixel bounds may extend
/// past `0..width` when the loop is partially scrolled off-screen.
fn draw_loop_shading(
    mut shape: Shape,
    width: f32,
    height: f32,
    x_start: f32,
    x_end: f32,
    accent: Color,
    veil: Color,
) -> Shape {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return shape;
    }
    if !x_start.is_finite() || !x_end.is_finite() || x_end <= x_start {
        return shape;
    }
    let visible_start = x_start.clamp(0.0, width);
    let visible_end = x_end.clamp(0.0, width);
    if visible_start > 0.0 {
        shape = shape.rect([0.0, 0.0, visible_start, height], veil);
    }
    if visible_end < width {
        shape = shape.rect([visible_end, 0.0, width - visible_end, height], veil);
    }
    if visible_end > visible_start {
        shape = shape.rect(
            [visible_start, 0.0, visible_end - visible_start, height],
            accent.alpha(0.18),
        );
    }
    shape
}

/// Paints crisp 2 px vertical rails at the visible loop boundaries plus inward-pointing 6 × 2 px
/// top bracket caps (`┌` at loop start, `┐` at loop end) clamped to the loop span. Boundaries
/// scrolled off-screen are skipped so a partial loop never fakes a rail at the viewport edge.
fn draw_loop_rails(
    mut shape: Shape,
    width: f32,
    height: f32,
    x_start: f32,
    x_end: f32,
    accent: Color,
) -> Shape {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return shape;
    }
    if !x_start.is_finite() || !x_end.is_finite() || x_end <= x_start {
        return shape;
    }
    let rail_w = 2.0_f32.min(width);
    let cap_h = 2.0_f32.min(height);
    let color = accent.alpha(0.95);
    if (0.0..=width).contains(&x_start) {
        let rail_left = x_start.clamp(0.0, (width - rail_w).max(0.0));
        shape = shape.rect([rail_left, 0.0, rail_w, height], color);
        let cap_right = (x_start + 6.0).min(x_end).min(width);
        let cap_w = (cap_right - x_start).max(0.0);
        if cap_w > 0.0 {
            shape = shape.rect([x_start, 0.0, cap_w, cap_h], color);
        }
    }
    if (0.0..=width).contains(&x_end) {
        let rail_left = (x_end - rail_w).clamp(0.0, (width - rail_w).max(0.0));
        shape = shape.rect([rail_left, 0.0, rail_w, height], color);
        let cap_left = (x_end - 6.0).max(x_start).max(0.0);
        let cap_w = (x_end - cap_left).max(0.0);
        if cap_w > 0.0 {
            shape = shape.rect([cap_left, 0.0, cap_w, cap_h], color);
        }
    }
    shape
}

/// Slim full-overview waveform for the compact DJ deck: the same 128 hardware columns and
/// wave overlay as the full progress bar, but with 4 pt indicator bands so bars fill ~30 pt.
fn dj_overview_wave(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    let duration = state.deck_durations[deck];
    let overview = state.deck_overview(deck);
    let loop_fractions = active_loop_range(state, deck, duration).map(|(start, end)| {
        (
            (start / duration).clamp(0.0, 1.0) as f32,
            (end / duration).clamp(0.0, 1.0) as f32,
        )
    });
    let mut wave = row()
        .key(format!("dj-deck-{deck}-overview-wave"))
        .pin(
            Some(OVERVIEW_CONTENT_INSET),
            Some(OVERVIEW_BAND),
            Some(OVERVIEW_CONTENT_INSET),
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
        .clip_rounded(HARDWARE_RADIUS)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.w > 0.0 {
                state.seek_fraction(deck, (drag.x / drag.w).clamp(0.0, 1.0));
            }
        })
        .child(wave)
        .child(
            el().key(format!("dj-deck-{deck}-overview-center"))
                .pin(
                    Some(OVERVIEW_CONTENT_INSET),
                    Some(OVERVIEW_CONTENT_INSET),
                    Some(OVERVIEW_CONTENT_INSET),
                    Some(OVERVIEW_CONTENT_INSET),
                )
                .center()
                .inert()
                .child(el().w_full().h(1.0).fill(p.line.alpha(0.8))),
        );

    if duration > 0.0 && state.params.get_bool(ParamId::DECK_LOOP_ABS[deck]) {
        let cue = f64::from(state.param(ParamId::DECK_CUE_POINTS[deck]));
        if cue > 0.05 {
            let position = (cue / duration).clamp(0.0, 1.0) as f32;
            well = well.child(
                row()
                    .key(format!("dj-deck-{deck}-overview-cue"))
                    .pin(
                        Some(OVERVIEW_CONTENT_INSET),
                        Some(OVERVIEW_CONTENT_INSET),
                        Some(OVERVIEW_CONTENT_INSET),
                        Some(OVERVIEW_CONTENT_INSET),
                    )
                    .items_center()
                    .child(el().grow(position.max(0.0001)))
                    .child(el().w(2.0).h_full().fill(p.amber))
                    .child(el().grow((1.0 - position).max(0.0001))),
            );
        }
    }
    well = well.child(
        el().key(format!("dj-deck-{deck}-overview-played"))
            .pin(
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
            )
            .fill(accent.alpha(0.22))
            .origin(0.0, 0.5)
            .live_w_frac(&state.live_progress[deck])
            .border_sides([0.0, 1.0, 0.0, 0.0], p.ink.alpha(0.85)),
    );
    if let Some((start, end)) = loop_fractions {
        let veil = p.bg.alpha(0.38);
        well = well.child(
            canvas_with(move |[width, height], _scale| {
                draw_loop_shading(
                    Shape::new(),
                    width,
                    height,
                    start * width,
                    end * width,
                    accent,
                    veil,
                )
            })
            .key(format!("dj-deck-{deck}-overview-loop-band"))
            .pin(
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
            )
            .inert(),
        );
    }
    if let Some(overlay) = deck::wave_overlay(state, deck, duration) {
        well = well.child(
            canvas_with(move |[width, height], _scale| {
                deck::draw_wave_overlay(&overlay, width, height)
            })
            .key(format!("dj-deck-{deck}-overview-overlay"))
            .pin(
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
            )
            .inert(),
        );
    }
    if let Some(layer) = deck::auto_cue_overview_layer(state, p, deck, duration) {
        well = well.child(layer);
    }
    if let Some((start, end)) = loop_fractions {
        well = well.child(
            canvas_with(move |[width, height], _scale| {
                draw_loop_rails(
                    Shape::new(),
                    width,
                    height,
                    start * width,
                    end * width,
                    accent,
                )
            })
            .key(format!("dj-deck-{deck}-overview-loop-rails"))
            .pin(
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
            )
            .inert(),
        );
    }
    if duration > 0.0
        && let Some(marker) = state.cached_autodj_visual().mix_out
        && marker.deck == deck.min(1)
        && marker.position.is_finite()
    {
        let position = marker.position.clamp(0.0, 1.0);
        let color = p.green.alpha(0.85);
        well = well.child(
            canvas_with(move |[width, height], _scale| {
                draw_overview_mix_out(width, height, position, color)
            })
            .role("img")
            .label("AutoDJ mix-out point")
            .key(format!("dj-deck-{deck}-overview-mixout"))
            .pin(
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
                Some(OVERVIEW_CONTENT_INSET),
            )
            .inert(),
        );
    }
    well
}

/// Paints the AutoDJ mix-out marker as crisp dashed vertical line with a small top cap.
fn draw_overview_mix_out(width: f32, height: f32, position: f32, color: Color) -> Shape {
    let mut shape = Shape::new();
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return shape;
    }
    let line_w = 2.0_f32.min(width);
    let x = (position * width - line_w * 0.5).clamp(0.0, (width - line_w).max(0.0));
    let dash = 4.0_f32;
    let gap = 3.0_f32;
    let mut y = 0.0_f32;
    while y < height {
        let h = dash.min(height - y);
        if h > 0.0 {
            shape = shape.rect([x, y, line_w, h], color);
        }
        y += dash + gap;
    }
    if width >= 4.0 && height >= 4.0 {
        let cx = (position * width).clamp(2.0, width - 2.0);
        shape = shape.fill(
            [[cx, 0.0], [cx + 2.0, 2.0], [cx, 4.0], [cx - 2.0, 2.0]],
            color,
        );
    }
    shape
}

fn dj_live_column(state: &State, deck: usize, accent: Color) -> El {
    let single = state.settings.layout == LayoutMode::SingleDeck;
    col()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(DECK_GAP)
        .child(
            deck::live_wave_canvas(state, deck, accent)
                .grow(2.)
                .min_h(ZOOM_WAVE_H),
        )
        .child(deck::live_control_bar(state, deck, accent).shrink_by(0.))
        .child(
            deck::live_meters(state, deck)
                .grow(1.)
                .min_h(OVERVIEW_WAVE_H),
        )
        .child(deck::live_bottom_row(state, deck, if single { 155. } else { 59. }).shrink_by(0.))
}

/// One half of the deck knob's `GAIN | VOL` switch: the deck colour when active, grey when not.
/// VOL turns yellow while its fader is down and out of sight. A double-tap sets it to 0 dB.
fn knob_mode_button(
    state: &State,
    p: &Palette,
    deck: usize,
    mode: DeckKnobMode,
    accent: Color,
) -> El {
    let active = state.settings.deck_knob_mode[deck] == mode;
    let warning = mode == DeckKnobMode::Vol && state.hidden_fader_low(deck);
    let accent = if warning { p.amber } else { accent };
    let lit = active || warning;
    let letter = if deck == 0 { "A" } else { "B" };
    let (key, caption, accessible, tip) = match mode {
        DeckKnobMode::Gain => (
            format!("dj-deck-{deck}-knob-mode-gain"),
            "GAIN",
            format!("Deck {letter} knob: gain (trim)"),
            TooltipId::DeckKnobGain,
        ),
        DeckKnobMode::Vol => (
            format!("dj-deck-{deck}-knob-mode-vol"),
            "VOL",
            format!("Deck {letter} knob: volume (channel fader)"),
            TooltipId::DeckKnobVol,
        ),
    };
    let button = el()
        .key(key)
        .role("button")
        .label(accessible)
        .checked(active)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(20.0)
        .min_h(20.0)
        .px(0.0)
        .py(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if lit { accent } else { p.panel_hi })
        .border(1.0, if lit { accent } else { p.line })
        .hover_fill(if lit { accent } else { p.control_hover })
        .hover_border(if lit { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.set_deck_knob_mode(deck, mode))
        .child(
            label(caption, 8.5, 800.0, if lit { p.bg } else { p.muted })
                .nowrap()
                .shrink_by(0.0),
        );
    let button = if mode == DeckKnobMode::Vol {
        button.on_double_press(move |state: &mut State| {
            state.set_param(ParamId::DECK_FADERS[deck], 0.0);
        })
    } else {
        button
    };
    if !warning {
        return button.tooltip(tip);
    }
    let button =
        button.tooltip_with_note(TooltipId::DeckHiddenFader, hidden_fader_note(state, deck));
    if hidden_fader_pulses(state, deck) {
        button.live_opacity(&state.live_pulse)
    } else {
        button
    }
}

/// The level of a hidden channel fader and how to bring it back.
fn hidden_fader_note(state: &State, deck: usize) -> String {
    let level = compact_fader_level(state.param(ParamId::DECK_FADERS[deck]));
    let letter = if deck == 0 { "A" } else { "B" };
    match state.settings.locale {
        Locale::En => format!("{letter} VOL {level}. Click to show it."),
        Locale::Es => format!("{letter} VOL {level}. Haz clic para mostrarlo."),
    }
}

/// The warning pulses while the deck plays. On a paused deck or during a mix, another control
/// already pulses.
fn hidden_fader_pulses(state: &State, deck: usize) -> bool {
    let sounding = if state.deck_source_live(deck) {
        state.deck_live_is_on(deck)
    } else {
        state.deck_playing[deck]
    };
    sounding && !state.autodj.is_busy()
}

/// Top of the hidden-fader pill in a LIVE deck's knob column, just below the GAIN readout.
const LIVE_PILL_Y: f32 = 54.0;

/// Short level for the hidden-fader pill: whole dB, one decimal just below 0 dB, or MUTE.
fn compact_fader_level(db: f32) -> String {
    if db <= -59.5 {
        "MUTE".to_owned()
    } else if db > -1.0 {
        format!("{db:.1}")
    } else {
        format!("{db:.0}")
    }
}

/// The hidden-fader warning of a LIVE deck, which has no GAIN | VOL switch: a yellow `A VOL`.
/// Pressing it closes the library to show the fader.
fn hidden_fader_pill(state: &State, p: &Palette, deck: usize) -> El {
    let note = hidden_fader_note(state, deck);
    let pill = el()
        .key(format!("dj-deck-{deck}-hidden-fader-pill"))
        .role("button")
        .label(note.clone())
        .focusable(true)
        .h(11.0)
        .px(3.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.amber)
        .border(1.0, p.amber)
        .hover_border(p.ink)
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.library_visible = false)
        .tooltip_with_note(TooltipId::DeckHiddenFader, note)
        .child(label(if deck == 0 { "A VOL" } else { "B VOL" }, 7.0, 800.0, p.bg).nowrap());
    if hidden_fader_pulses(state, deck) {
        pill.live_opacity(&state.live_pulse)
    } else {
        pill
    }
}

fn dj_side_bands(state: &State, p: &Palette, deck: usize, accent: Color) -> (El, El, El) {
    let id = ParamId::DECK_PITCHES[deck];
    let pitch = state.param(id);
    let pitch_zero = pitch.abs() < 0.0005;
    let wide = state.wide_pitch[deck] || pitch.abs() > 8.;
    let key_lock = state.params.get_bool(ParamId::DECK_KEY_LOCKS[deck]);
    let effective_control = super::dvs_transport::effective_control_mode(
        state.dvs_effective_mode(deck),
        deck::dvs_machine_state_for_ui(state, deck),
    );
    let pitch_overridden = super::dvs_transport::is_pitch_overridden(
        state.settings.dvs_enabled,
        state.dvs_settings(deck).mode,
        effective_control,
        state.deck_source_live(deck),
    );
    let pitch_opacity = if pitch_overridden {
        super::dvs_transport::DVS_OVERRIDE_OPACITY
    } else {
        1.0
    };
    let step = |direction: i8| {
        let up = direction > 0;
        super::controls::icon_momentary_button(
            p,
            format!("deck-{deck}-nudge-{direction}"),
            if up {
                "Increase pitch"
            } else {
                "Decrease pitch"
            },
            if up {
                &super::controls::PLUS_ICON
            } else {
                &super::controls::MINUS_ICON
            },
            false,
            accent,
            move |s, down| s.pitch_press(deck, direction, down),
        )
        .size(26., 26.)
        .tooltip_with_note(
            if up {
                TooltipId::DeckNudgeForward
            } else {
                TooltipId::DeckNudgeBack
            },
            "Click: step pitch 0.1% · Hold: repeat · Shift+hold: nudge",
        )
    };
    let reset = tiny_button(
        p,
        format!("pitch-zero-{deck}"),
        "0%",
        false,
        accent,
        move |s| s.set_param(id, 0.),
    )
    .size(26., 26.)
    .px(0.)
    .py(0.)
    .center()
    .tooltip(TooltipId::DeckPitchReset);
    let range = super::header::keycap(
        p,
        format!("pitch-range-{deck}"),
        if wide { "PITCH ±12%" } else { "PITCH ±8%" },
        None,
        false,
        p.muted,
        RIGHT_COLUMN_W,
    )
    .size(RIGHT_COLUMN_W, CONTROL_H_SMALL)
    .min_w(RIGHT_COLUMN_W)
    .shrink_by(0.0)
    .px(0.)
    .center()
    .tooltip(TooltipId::DeckPitchRange)
    .on_press(move |s: &mut State| {
        if s.param(id).abs() <= 8. {
            s.wide_pitch[deck] = !wide;
        } else {
            s.status = "Return pitch to ±8% before narrowing the range".into();
        }
    })
    .opacity(pitch_opacity);
    let zoom = custom_stacked_compact_knob(
        p,
        format!("dj-deck-{deck}-zoom"),
        "ZOOM",
        format!("{:.1}s", state.deck_wave_zoom(deck)),
        state.deck_wave_zoom_fraction(deck),
        accent,
        ZOOM_DIAL_SIZE,
        RIGHT_KNOB_SLOT_W,
        move |s: &mut State, f| s.set_deck_wave_zoom_fraction(deck, f),
        move |s: &mut State| s.reset_deck_wave_zoom(deck),
    )
    .wheel_position(
        move |s| s.deck_wave_zoom_fraction(deck),
        move |s, f| s.set_deck_wave_zoom_fraction(deck, f),
    )
    .dynamic_tooltip(
        "Waveform zoom",
        Some("Set how much of the track the large waveform shows.".to_owned()),
    )
    .shrink_by(0.0);
    let gain_container_h = HEADER_ROW_H + META_ROW_H + HEADER_STACK_GAP;
    let knob_mode = state.settings.deck_knob_mode[deck];
    let (knob_id, knob_key, knob_accent, knob_label) = match knob_mode {
        DeckKnobMode::Gain => (
            ParamId::DECK_GAINS[deck],
            // Kept for the GAIN knob because existing tests and screenshots locate it by this key.
            format!("dj-deck-{deck}-gain"),
            accent,
            format!("Deck {} gain (trim)", if deck == 0 { "A" } else { "B" }),
        ),
        DeckKnobMode::Vol => (
            ParamId::DECK_FADERS[deck],
            format!("dj-deck-{deck}-vol"),
            accent,
            format!("Deck {} volume", if deck == 0 { "A" } else { "B" }),
        ),
    };
    let mode_switch = row()
        .w(RIGHT_COLUMN_W)
        .h(20.0)
        .min_h(20.0)
        .shrink_by(0.0)
        .gap(2.0)
        .items_center()
        .children(
            [DeckKnobMode::Gain, DeckKnobMode::Vol]
                .map(|mode| knob_mode_button(state, p, deck, mode, accent)),
        );
    // The dial and value fill the title row; the switch lines up with SYNC and MASTER.
    let knob_container = el()
        .w(RIGHT_COLUMN_W)
        .h(gain_container_h)
        .min_h(gain_container_h)
        .shrink_by(0.)
        .child(
            bare_knob(
                state,
                knob_key,
                &knob_label,
                knob_id,
                knob_accent,
                GAIN_DIAL_SIZE,
                RIGHT_COLUMN_W,
            )
            .absolute(0.0, -1.0),
        )
        .child(mode_switch.absolute(0.0, HEADER_ROW_H + HEADER_STACK_GAP + 3.0));
    let top = col()
        .w(RIGHT_COLUMN_W)
        .shrink_by(0.)
        .h_full()
        .min_h(0.0)
        .items_center()
        .gap(DECK_GAP)
        .child(knob_container)
        .child(
            // Fits the three 26 pt nudge / reset keys with their 6 pt gaps without shrinking.
            row()
                .grow(1.)
                .min_h(90.0)
                .w_full()
                .items_center()
                .justify_between()
                .opacity(pitch_opacity)
                .child(pitch_fader(state, p, deck))
                .child(
                    col()
                        .gap(6.)
                        .items_center()
                        .child(step(1))
                        .child(reset)
                        .child(step(-1)),
                ),
        );
    let bottom = col()
        .w(RIGHT_COLUMN_W)
        .shrink_by(0.)
        .h_full()
        .min_h(0.0)
        .items_center()
        .justify_between()
        .gap(4.0)
        .child(
            col()
                .grow(1.)
                .min_h(0.0)
                .w_full()
                .items_center()
                .justify_center()
                .gap(2.0)
                .child(
                    super::theme::mono(
                        format!("{:+.1}%", if pitch_zero { 0.0 } else { pitch }),
                        11.0,
                        700.0,
                        if pitch_zero { p.muted } else { accent },
                    )
                    .opacity(pitch_opacity),
                )
                .child(
                    deck_state_button(
                        p,
                        format!("dj-deck-{deck}-key-lock"),
                        "KEY",
                        key_lock,
                        false,
                        p.amber,
                        move |state| state.toggle_param(ParamId::DECK_KEY_LOCKS[deck]),
                    )
                    .w(44.0)
                    .h(18.0)
                    .min_h(18.0)
                    .px(0.0)
                    .py(0.0)
                    .center()
                    .label("Key lock")
                    .learn_press(state, ParamId::DECK_KEY_LOCKS[deck])
                    .tooltip(TooltipId::DeckKeyLock),
                ),
        )
        .child(zoom);
    (top, range, bottom)
}

/// Pitch moves by percentage rather than fader travel: one notch is one press of the +/- buttons.
fn wheel_pitch(state: &mut State, deck: usize, notches: f32) -> bool {
    const PERCENT_PER_NOTCH: f32 = 0.1;
    let id = ParamId::DECK_PITCHES[deck];
    let pitch = state.param(id);
    let wide = state.wide_pitch[deck] || pitch.abs() > 8.0;
    let range = if wide { 12.0 } else { 8.0 };
    let next = wheel_moved(pitch, notches * PERCENT_PER_NOTCH, -range, range);
    if next == pitch {
        return false;
    }
    // As with a drag, passing back under 8% must not change the fader's scale mid-gesture.
    state.wide_pitch[deck] = wide;
    state.set_param(id, next);
    true
}

fn pitch_fader(state: &State, p: &Palette, deck: usize) -> El {
    let id = ParamId::DECK_PITCHES[deck];
    let pitch = state.param(id);
    let wide = state.wide_pitch[deck] || pitch.abs() > 8.0;
    let range = if wide { 12.0 } else { 8.0 };
    let fraction = 0.5 + pitch / (2.0 * range);
    el().key(format!("dj-deck-{deck}-pitch"))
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
        .wheel_edit(move |state, notches| wheel_pitch(state, deck, notches))
        .tooltip(TooltipId::DeckPitchFader)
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
                .pin(
                    Some(if i == 5 { 0. } else { 5. }),
                    Some(5.0),
                    None,
                    Some(5.0),
                )
                .w(if i == 5 { 26. } else { 4. })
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
        .learn_area(super::learn::selection(state, id))
}

fn deck_drop_button(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    accent: Color,
    primary: bool,
) -> El {
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .h(DECK_DROP_BUTTON_H)
        .min_h(DECK_DROP_BUTTON_H)
        .w(DECK_DROP_BUTTON_W)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if primary { accent } else { p.panel_hi })
        .border(1.0, if primary { accent } else { p.line })
        .hover_fill(if primary {
            accent.alpha(0.86)
        } else {
            p.control_hover
        })
        .hover_border(if primary { accent } else { p.muted })
        .press_fill(if primary { accent.alpha(0.82) } else { p.well })
        .cursor(Cursor::Pointer)
        .child(label(
            caption,
            TYPE_BUTTON,
            800.0,
            if primary { p.bg } else { p.ink },
        ))
}

/// Confirmation dialog when a dragged track is dropped onto a deck that is currently playing.
/// Styled like the shared Stop/Exit modal: dimmed backdrop, centered flat hardware card.
pub(crate) fn pending_deck_drop_modal(state: &State) -> Option<El> {
    let pending = state.pending_deck_drop()?;
    let p = palette(state.settings.theme);
    let deck = pending.deck.min(1);
    let deck_letter = if deck == 0 { "A" } else { "B" };
    let accent = deck::deck_accent(p, deck);
    let (title, question) = if pending.was_live {
        (
            "SWITCH TO FILE & LOAD?",
            format!(
                "Deck {deck_letter} currently has a LIVE input active. Switch to FILE and load '{}'?",
                pending.title
            ),
        )
    } else {
        (
            "LOAD ON PLAYING DECK?",
            format!(
                "Deck {deck_letter} is currently playing. Load '{}' anyway?",
                pending.title
            ),
        )
    };

    let header = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(el().size(8.0, 8.0).shrink_by(0.0).radius(1.0).fill(p.amber))
                .child(label(title, TYPE_PANEL_TITLE, 800.0, p.ink)),
        );
    let body = col().w_full().gap(7.0).child(
        label(&question, TYPE_BUTTON, 600.0, p.muted)
            .wrap()
            .w_full(),
    );

    let cancel = deck_drop_button(p, "deck-drop-cancel", "CANCEL", accent, false)
        .label("Cancel loading track (Esc)")
        .dynamic_tooltip("Keep the current track (Esc)", None)
        .autofocus()
        .on_press(|state: &mut State| state.cancel_pending_deck_drop());
    let load = deck_drop_button(p, "deck-drop-confirm", "LOAD", accent, true)
        .label("Load track")
        .dynamic_tooltip("Replace the playing track", None)
        .on_press(|state: &mut State| state.confirm_pending_deck_drop());
    let actions = row()
        .w_full()
        .items_center()
        .justify_end()
        .gap(8.0)
        .child(cancel)
        .child(load);

    let card = col()
        .key("deck-drop-card")
        .role("dialog")
        .label(title)
        .w(DECK_DROP_MODAL_WIDTH)
        .px(20.0)
        .py(18.0)
        .gap(12.0)
        .items_start()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel)
        .border(1.0, p.line)
        .shadow(6.0, 24.0, Color::BLACK.alpha(0.55))
        // Keep the app behind the modal inert; Escape cancels, outside clicks do nothing.
        .modal(false, |state: &mut State| state.cancel_pending_deck_drop())
        .child(header)
        .child(body)
        .child(el().w_full().h(1.0).shrink_by(0.0).fill(p.line))
        .child(actions);

    Some(
        el().key("deck-drop-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .w_full()
            .h_full()
            .center()
            .px(24.0)
            .py(24.0)
            .fill(Color::BLACK.alpha(0.72))
            .on_background_press(|_: &mut State| {})
            .child(card),
    )
}

/// Confirmation dialog when switching a playing FILE deck to LIVE, or an active LIVE deck to FILE.
pub(crate) fn pending_source_switch_modal(state: &State) -> Option<El> {
    let pending = state.pending_source_switch()?;
    let p = palette(state.settings.theme);
    let deck = pending.deck.min(1);
    let deck_letter = if deck == 0 { "A" } else { "B" };
    let accent = deck::deck_accent(p, deck);
    let (title, question, confirm_caption) = if pending.target_live {
        (
            "SWITCH TO LIVE?",
            format!("Deck {deck_letter} is currently playing. Switch to LIVE input anyway?"),
            "SWITCH",
        )
    } else {
        (
            "SWITCH TO FILE?",
            format!("Deck {deck_letter} currently has a LIVE input active. Switch to FILE anyway?"),
            "SWITCH",
        )
    };

    let header = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(el().size(8.0, 8.0).shrink_by(0.0).radius(1.0).fill(p.amber))
                .child(label(title, TYPE_PANEL_TITLE, 800.0, p.ink)),
        );
    let body = col().w_full().gap(7.0).child(
        label(&question, TYPE_BUTTON, 600.0, p.muted)
            .wrap()
            .w_full(),
    );

    let cancel = deck_drop_button(p, "source-switch-cancel", "CANCEL", accent, false)
        .label("Cancel source switch (Esc)")
        .dynamic_tooltip("Keep the current deck source (Esc)", None)
        .autofocus()
        .on_press(|state: &mut State| state.cancel_pending_source_switch());
    let confirm = deck_drop_button(p, "source-switch-confirm", confirm_caption, accent, true)
        .label("Confirm source switch")
        .dynamic_tooltip("Switch the deck source", None)
        .on_press(|state: &mut State| state.confirm_pending_source_switch());
    let actions = row()
        .w_full()
        .items_center()
        .justify_end()
        .gap(8.0)
        .child(cancel)
        .child(confirm);

    let card = col()
        .key("source-switch-card")
        .role("dialog")
        .label(title)
        .w(DECK_DROP_MODAL_WIDTH)
        .px(20.0)
        .py(18.0)
        .gap(12.0)
        .items_start()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel)
        .border(1.0, p.line)
        .shadow(6.0, 24.0, Color::BLACK.alpha(0.55))
        .modal(false, |state: &mut State| {
            state.cancel_pending_source_switch();
        })
        .child(header)
        .child(body)
        .child(el().w_full().h(1.0).shrink_by(0.0).fill(p.line))
        .child(actions);

    Some(
        el().key("source-switch-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .w_full()
            .h_full()
            .center()
            .px(24.0)
            .py(24.0)
            .fill(Color::BLACK.alpha(0.72))
            .on_background_press(|_: &mut State| {})
            .child(card),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_core::audio::dvs::{DvsMachineState, LockState};

    const EPS: f32 = 1.0e-3;

    #[test]
    fn dvs_pills_separate_auto_switch_from_signal_loss() {
        use DvsMode::{Abs, Int, Rel, Thru};
        let signal = DvsSignal::classify;
        let pill = DvsPill::classify;
        let locked = DvsMachineState::Locked;

        // REL follows speed alone; ABS also needs the position on the record.
        assert_eq!(
            signal(Rel, Rel, locked, LockState::Unlocked),
            DvsSignal::Good
        );
        assert_eq!(
            signal(Abs, Abs, locked, LockState::Unlocked),
            DvsSignal::Acquiring
        );
        // A cue jump in ABS is not a fault, even before the position is found again.
        let jumped = signal(Abs, Rel, locked, LockState::Unlocked);
        assert_eq!(jumped, DvsSignal::Good);
        assert_eq!(pill(Abs, Abs, Rel, jumped), DvsPill::SwitchedFrom);
        assert_eq!(pill(Rel, Abs, Rel, jumped), DvsPill::SwitchedTo);

        // Losing the signal marks the chosen pill and never lights another one.
        let lost = signal(Rel, Rel, DvsMachineState::FallbackInt, LockState::Unlocked);
        assert_eq!(pill(Rel, Rel, Rel, lost), DvsPill::Lost);
        assert_eq!(pill(Int, Rel, Rel, lost), DvsPill::Off);
        assert_eq!(pill(Abs, Rel, Rel, lost), DvsPill::Off);

        // The audio thread has not taken up the new mode yet.
        let idle = DvsMachineState::Idle;
        assert_eq!(
            signal(Abs, Int, idle, LockState::Unlocked),
            DvsSignal::Acquiring
        );
        for mode in [Int, Thru] {
            let none = signal(mode, Int, idle, LockState::Unlocked);
            assert_eq!(pill(mode, mode, Int, none), DvsPill::Active);
        }
    }

    #[test]
    fn title_marquee_holds_scrolls_wraps_resets_and_pins_headless() {
        let mut marquee = TitleMarquee::default();
        let text_w = 200.0;
        let cycle = text_w + TITLE_MARQUEE_GAP;

        // Fits: static left-aligned text, no scrolling regardless of elapsed time.
        assert!(marquee.sync("Short", 1, 1600.0, 80.0));
        assert!(marquee.set_container_width(120.0));
        marquee.advance(5.0, false);
        assert_eq!(marquee.offset(false), 0.0);

        // Overflow: holds at 0 for 1.8 s, then scrolls left at 30 px/s.
        assert!(marquee.sync("A very long track title", 2, 1600.0, text_w));
        assert_eq!(marquee.offset(false), 0.0);
        marquee.advance(TITLE_MARQUEE_HOLD_SECS, false);
        assert_eq!(marquee.offset(false), 0.0);
        marquee.advance(0.5, false);
        assert!((marquee.offset(false) - 15.0).abs() < EPS);

        // Scroll distance is text_w + 48; reaching it wraps cleanly into another 1.8 s hold.
        let remaining = cycle / TITLE_MARQUEE_SPEED - 0.5;
        marquee.advance(remaining - 0.05, false);
        assert!(marquee.offset(false) > cycle - 2.0);
        assert!(marquee.offset(false) < cycle);
        marquee.advance(0.05, false);
        assert_eq!(marquee.offset(false), 0.0);
        marquee.advance(1.0, false);
        assert_eq!(marquee.offset(false), 0.0);
        marquee.advance(0.9, false);
        assert!((marquee.offset(false) - 3.0).abs() < EPS);

        // Headless pins the visible offset to zero while the UI clock is running.
        assert_eq!(marquee.offset(true), 0.0);
        marquee.advance(3.0, true);
        assert_eq!(marquee.offset(true), 0.0);

        // Title and generation changes reset scroll back to the initial hold.
        marquee.advance(4.0, false);
        assert!(marquee.offset(false) > 0.0);
        assert!(marquee.sync("Another long track title", 3, 1600.0, text_w));
        assert_eq!(marquee.offset(false), 0.0);

        // Container and window width changes also reset to 0.
        marquee.advance(TITLE_MARQUEE_HOLD_SECS + 1.0, false);
        assert!((marquee.offset(false) - 30.0).abs() < EPS);
        assert!(marquee.set_container_width(100.0));
        assert_eq!(marquee.offset(false), 0.0);
        marquee.advance(TITLE_MARQUEE_HOLD_SECS + 1.0, false);
        assert!(marquee.offset(false) > 0.0);
        assert!(marquee.sync("Another long track title", 3, 1500.0, text_w));
        assert_eq!(marquee.offset(false), 0.0);
    }
}
