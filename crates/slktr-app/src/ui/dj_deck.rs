//! DJ Mode deck panels: compact two-deck hardware strips with zoomed scrolling beatgrid
//! waveforms, a slim full overview, transport, hot cues and identical right-hand control
//! columns on both decks.

use super::controls::{
    WheelControl, bare_knob, custom_stacked_compact_knob, deck_button_colors, deck_state_button,
    tiny_button, wheel_moved,
};
use super::deck::{self, DvsSignal, ResolvedGrid};
use super::dvs_transport::{SIGNAL_METER_BAR_COUNT, SignalSlotState, signal_meter_lit_bars};
use super::learn::{KeyModeControl, LearnControl};
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_META, TYPE_PANEL_TITLE,
    TYPE_TRACK, label, panel_col,
};
use super::tooltip::{TooltipExt, tr};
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
use slktr_core::actions::ActionId;
use slktr_core::audio::dvs::DvsMode;
use slktr_core::i18n::Text;
use slktr_core::i18n::TextKey;
use slktr_core::say;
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
const HEADER_SWAP_W: f32 = HEADER_HANDOFF_W;
/// Compact Instant Double icon button width (matches `HEADER_HANDOFF_W`).
const HEADER_DOUBLE_W: f32 = HEADER_HANDOFF_W;
/// Shared right-hand vertical control column.
const RIGHT_COLUMN_W: f32 = 60.0;
const RIGHT_KNOB_SLOT_W: f32 = 56.0;
/// Fixed right-column dial sizes: GAIN matches the mixer channel knobs and ZOOM stays a visibly
/// smaller secondary dial.
const GAIN_DIAL_SIZE: f32 = 21.0;
const ZOOM_DIAL_SIZE: f32 = 18.0;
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
    super::theme::reading_style(14.0, 600.0)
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
    palette: Palette,
}

/// Whether this deck lays its controls out as the mirror image of Deck A. Only Deck B does;
/// waveforms never flip.
pub(super) fn mirrored(state: &State, deck: usize) -> bool {
    deck == 1 && state.settings.layout_config.mirrored_decks
}

/// Appends `children` to `row` in Deck A's left to right order, or reversed for a mirrored deck.
pub(super) fn sided(row: El, mirrored: bool, children: impl IntoIterator<Item = El>) -> El {
    let mut children: Vec<El> = children.into_iter().collect();
    if mirrored {
        children.reverse();
    }
    row.children(children)
}

/// One deck's compact DJ Mode panel: header, metadata/sync row, waveform/transport body and
/// the shared GAIN / PITCH / nudge / ZOOM control column on the right.
pub(crate) fn dj_deck_panel(state: &State, deck: usize) -> El {
    let deck = deck.min(1);
    let p = &state.active_palette;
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
            sided(
                row().w_full().h_full().gap(8.0).items_stretch(),
                mirrored(state, deck),
                [
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(DECK_GAP)
                        .child(dj_header_block(state, p, deck, accent, compact))
                        .child(dj_live_column(state, deck, accent)),
                    live_knobs,
                ],
            )
        } else {
            dj_aligned_deck_body(state, p, deck, accent, compact)
        });
    if hovered {
        panel = panel.child(super::library_table::drop_highlight(
            p,
            format!("dj-deck-{deck}-drop-highlight"),
            accent,
            Some(if deck == 0 {
                TextKey::UiDropToLoadDeckACaps.text(state.settings.locale)
            } else {
                TextKey::UiDropToLoadDeckBCaps.text(state.settings.locale)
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
                    14.0,
                    900.0,
                    accent,
                    HEADER_ROW_H,
                )
                .font(TextStyle::new(14.0, 900.0).family(rune::Family::Named("SLKTR Deck")))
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
    let mirror = mirrored(state, deck);
    let mut title_clip = row()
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
    // A resting title hugs the identity rail; a scrolling one starts at the left edge.
    if mirror && !scrolling {
        title_clip = title_clip.justify_end();
    }
    let wide_label = (!compact).then(|| {
        row_text(
            if deck == 0 {
                TextKey::UiDeckACaps.text(state.settings.locale)
            } else {
                TextKey::UiDeckBCaps.text(state.settings.locale)
            },
            14.0,
            900.0,
            accent,
            HEADER_ROW_H,
        )
        .font(TextStyle::new(14.0, 900.0).family(rune::Family::Named("SLKTR Deck")))
        .key(format!("dj-deck-{deck}-wide-label"))
        .nowrap()
        .shrink_by(0.0)
    });
    let loading = state.deck_loading(deck).then(|| {
        slktr_ui::badge::deck_tag(
            TextKey::UiLoadingCaps2.text(state.settings.locale),
            p.panel_hi,
            p.amber,
        )
        .key(format!("dj-deck-{deck}-loading"))
    });
    let up_next = up_next.then(|| {
        slktr_ui::badge::deck_tag(
            TextKey::UiUpNextCaps.text(state.settings.locale),
            p.green.alpha(0.18),
            p.green,
        )
        .key(format!("dj-deck-{deck}-up-next"))
        .border(1.0, p.green.alpha(0.65))
        .shrink_by(0.0)
    });
    let countdown = handoff.countdown_beat.map(|active_beat| {
        slktr_ui::deck::countdown_pill(
            p,
            format!("dj-deck-{deck}-countdown"),
            TextKey::UiHandoffCountdown.with(state.settings.locale, &[&active_beat.to_string()]),
            active_beat,
        )
    });
    let mix_badge =
        single_mix.map(|mix| single_deck_mix_badge(state.settings.locale, p, deck, mix));
    sided(
        row()
            .key(format!("dj-deck-{deck}-header"))
            .w_full()
            .h(HEADER_ROW_H)
            .min_h(HEADER_ROW_H)
            .items_center()
            .gap(5.0),
        mirror,
        wide_label
            .into_iter()
            .chain([title_clip])
            .chain(loading)
            .chain(up_next)
            .chain(countdown)
            .chain(mix_badge)
            .chain([dj_header_controls(state, p, deck, accent)]),
    )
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
    let title = || {
        text(title_text.to_owned())
            .font(title_text_style())
            .color(title_color)
            .h(HEADER_ROW_H)
            .min_h(HEADER_ROW_H)
            .align_y(Align::Center)
    };
    if !scrolling {
        return title()
            .key(format!("dj-deck-{deck}-title"))
            .truncate()
            .min_w(0.0);
    }
    let title_label = |suffix: &'static str| {
        title()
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

/// Compact no-flip shadow-deck transition badge shown in the 1-Deck header beside the handoff
/// controls: `Mixing to <Next Track>` plus a slim horizontal progress track.
fn single_deck_mix_badge(locale: Locale, p: &Palette, deck: usize, mix: &SingleDeckMixState) -> El {
    let title = mix
        .incoming_title
        .as_deref()
        .unwrap_or(TextKey::UiNextTrack.text(locale));
    slktr_ui::deck::mix_badge(
        p,
        format!("dj-deck-{deck}-single-mix-badge"),
        TextKey::UiMixingTo.with(locale, &[title]),
        mix.progress,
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
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let handoff_note: Text = if mixing && single {
        TextKey::UiHandingOffToNextTrack.into()
    } else if handoff.arm_state == NextArmState::Idle && handoff.enabled {
        if single {
            TextKey::UiHandoffToNextTrack.into()
        } else {
            let other = match handoff.direction {
                HandoffDirection::ToRight => 1,
                HandoffDirection::ToLeft => 0,
            };
            say!(TextKey::UiHandoffTo, crate::deck_text(other))
        }
    } else {
        handoff.tooltip(deck)
    };
    let tooltip = handoff_note.get(state.settings.locale).to_owned();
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
    let mut next_button = slktr_ui::toggle::icon_tile_face(slktr_ui::toggle::IconTileSpec {
        key: format!("dj-deck-{deck}-next"),
        accessible: tooltip.clone(),
        checked: Some(engaged),
        focusable: interactive,
        width: HEADER_HANDOFF_W,
        height: HEADER_BUTTON_H,
        fill: face_fill,
        border: border_color,
        hover_fill: handoff_colors.hover_fill,
        hover_border: handoff_colors.hover_border,
        disabled: !interactive,
        opacity: if mixing && handoff.pulsing {
            None
        } else {
            Some(if dimmed { 0.45 } else { 1.0 })
        },
        pulse: if mixing && handoff.pulsing {
            Some(&state.live_autodj_pulse)
        } else {
            None
        },
    })
    .tooltip_with_note(TooltipId::DeckHandoff, handoff_note);
    if interactive {
        next_button = next_button.on_press(move |s: &mut State| {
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
    // 1-Deck mode binds the Deck A key, which acts on the visible deck.
    let handoff_key = if state.settings.layout == LayoutMode::SingleDeck {
        0
    } else {
        deck as u8
    };
    // The KEY mode cover goes over the arrow, so a click on it picks the control.
    next_button = next_button
        .child(handoff_glyph)
        .key_mode_press(state, ActionId::DeckHandoff(handoff_key));

    let swap_disabled = !handoff.can_swap_standby;
    let (swap_tooltip, swap_spanish) = if swap_disabled {
        ("Swap unavailable", "No se puede cambiar la pista")
    } else if state.settings.layout == LayoutMode::SingleDeck {
        (
            "Swap UP NEXT shadow track",
            "Cambiar la pista SIGUIENTE en espera",
        )
    } else {
        (
            "Swap standby track for next candidate",
            "Cambiar la pista en espera por la siguiente candidata",
        )
    };
    let mut swap_button = slktr_ui::toggle::icon_tile_face(slktr_ui::toggle::IconTileSpec {
        key: format!("dj-deck-{deck}-swap"),
        accessible: tr(swap_tooltip, swap_spanish)
            .get(state.settings.locale)
            .to_owned(),
        checked: None,
        focusable: true,
        width: HEADER_SWAP_W,
        height: HEADER_BUTTON_H,
        fill: p.panel_hi,
        border: p.line,
        hover_fill: if swap_disabled {
            p.panel_hi
        } else {
            p.control_hover
        },
        hover_border: if swap_disabled {
            p.line
        } else {
            p.control_hover_line
        },
        disabled: swap_disabled,
        opacity: Some(if swap_disabled { 0.45 } else { 1.0 }),
        pulse: None,
    })
    .tooltip_with_note(TooltipId::DeckSwap, tr(swap_tooltip, swap_spanish));
    if !swap_disabled {
        swap_button = swap_button.on_press(move |s: &mut State| {
            if handoff.can_swap_standby {
                s.swap_standby_press(deck);
            }
        });
    }
    swap_button = swap_button.child(
        rune::icon(&super::icons::SWAP_DISC, 22.0).color(if swap_disabled {
            p.dim
        } else {
            p.muted
        }),
    );

    let can_double = state.deck_can_instant_double(deck);
    let double_active = state.instant_double_flash[deck] > 0.0;
    let (double_tooltip, double_spanish) = if !can_double {
        ("Instant Double unavailable", "Instant Double no disponible")
    } else if deck == 0 {
        ("Instant Double -> Deck B", "Instant Double -> plato B")
    } else {
        ("Instant Double -> Deck A", "Instant Double -> plato A")
    };
    let double_colors = deck_button_colors(p, target_accent, double_active, !can_double);
    let mut double_button = slktr_ui::toggle::icon_tile_face(slktr_ui::toggle::IconTileSpec {
        key: format!("dj-deck-{deck}-double"),
        accessible: tr(double_tooltip, double_spanish)
            .get(state.settings.locale)
            .to_owned(),
        checked: Some(double_active),
        focusable: true,
        width: HEADER_DOUBLE_W,
        height: HEADER_BUTTON_H,
        fill: double_colors.fill,
        border: double_colors.border,
        hover_fill: double_colors.hover_fill,
        hover_border: double_colors.hover_border,
        disabled: !can_double,
        opacity: None,
        pulse: if double_active {
            Some(&state.live_autodj_pulse)
        } else {
            None
        },
    })
    .tooltip_with_note(
        TooltipId::DeckInstantDoubles,
        tr(double_tooltip, double_spanish),
    );
    if can_double {
        double_button = double_button.on_press(move |s: &mut State| {
            s.instant_double(deck);
        });
    }
    double_button = double_button
        .child(rune::icon(&super::icons::DOUBLE_DISCS, 20.0).color(double_colors.ink))
        .key_mode_press(state, ActionId::DeckInstantDouble(deck as u8));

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
    let mirror = mirrored(state, deck);
    let handoff_group = sided(
        row().gap(HEADER_BUTTON_GAP).items_center().shrink_by(0.0),
        mirror,
        [next_button, swap_button],
    );
    let mut actions = Vec::with_capacity(3);
    if state.settings.layout == LayoutMode::DualDeck {
        actions.push(double_button);
        actions.push(
            el().key(format!("dj-deck-{deck}-action-divider"))
                .w(1.0)
                .h(12.0)
                .shrink_by(0.0)
                .fill(p.line),
        );
    }
    actions.push(handoff_group);
    let action_group = sided(
        row().gap(HEADER_BUTTON_GAP).items_center().shrink_by(0.0),
        mirror,
        actions,
    );
    let controls = sided(
        row().gap(HEADER_CLUSTER_GAP).items_center().shrink_by(0.0),
        mirror,
        [source_cluster, action_group],
    );
    let inset = (54.0 - HEADER_SWAP_W) / 2.0; // Center Swap over MASTER.
    if mirror {
        controls.ml(inset)
    } else {
        controls.mr(inset)
    }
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

fn dvs_pill_help(mode: DvsMode, pill: DvsPill, signal: DvsSignal) -> (&'static str, &'static str) {
    match (pill, signal) {
        (_, DvsSignal::Coasting) if pill == DvsPill::Lost => (
            "Signal lost · running at the last speed",
            "Señal perdida · sigue a la última velocidad",
        ),
        (DvsPill::Lost, _) => (
            "Signal lost · fallback to INT",
            "Señal perdida · vuelve a INT",
        ),
        (DvsPill::Acquiring, _) => ("Acquiring timecode...", "Buscando el timecode..."),
        (DvsPill::Stopped, _) => ("Record stopped, or no signal", "Disco parado, o sin señal"),
        (DvsPill::SwitchedFrom, _) => (
            "A cue jump switched to REL · Press to return to the needle",
            "Un salto de cue cambió a REL · Pulsa para volver a la aguja",
        ),
        (DvsPill::SwitchedTo, _) => (
            "In use since the last cue jump · Press to stay in REL",
            "En uso desde el último salto de cue · Pulsa para quedarte en REL",
        ),
        (DvsPill::Off | DvsPill::Active, _) => match mode {
            DvsMode::Int => (
                "INT: SLKTR controls the deck",
                "INT: SLKTR controla el plato",
            ),
            DvsMode::Abs => (
                "ABS: the deck follows the needle position",
                "ABS: el plato sigue la posición de la aguja",
            ),
            DvsMode::Rel => (
                "REL: the deck follows the record speed",
                "REL: el plato sigue la velocidad del disco",
            ),
            DvsMode::Thru => (
                "THRU: pass the record straight to the mixer",
                "THRU: el disco pasa directo al mezclador",
            ),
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
    let (help, ayuda) = dvs_pill_help(wanted, pill, signal);
    let caption = super::dvs_transport::dvs_mode_caption(wanted);
    let tip = super::dvs_transport::mode_dropdown_tooltip();
    let id = DropdownId::DvsMode(deck);
    let open = state.dropdown_is_open(id);
    let visual = super::dvs_transport::resolve_dvs_mode_trigger_visual(p, accent, wanted, open);
    let mut trigger = el()
        .key(format!("dj-deck-{deck}-dvs-mode"))
        .role("button")
        .label(TextKey::UiDvsMode2.with(state.settings.locale, &[caption, help]))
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
        trigger.tooltip_with_note(tip, tr(help, ayuda))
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
/// inside the recessed DVS signal well. Unlit bars use the skin's unlit meter token; in `QualityBar` each bar has a
/// live deck-accent overlay bound to the live timecode quality so bars light left to right.
fn dvs_signal_meter(state: &State, deck: usize, slot_state: SignalSlotState, accent: Color) -> El {
    slktr_ui::deck::signal_meter(
        &state.active_palette,
        &format!("dj-deck-{deck}"),
        slot_state == SignalSlotState::QualityBar,
        &state.live_dvs_quality[deck],
        accent,
    )
}

/// Compact clickable Row 2 signal meter. Meter-only: shows a live five-bar quality meter when
/// locked and spinning, or all five bars unlit in `INT` (idle), when stopped (`0 RPM`), on signal
/// loss, or in `FALLBACK INT` (never text badges like `0 RPM` or `NO SIG`). Hidden in `THRU`,
/// `LIVE`, or when DVS is off. Clicking it opens the DVS settings at any
/// time.
fn dvs_signal_readout(state: &State, deck: usize, accent: Color) -> Option<El> {
    let slot_state = deck::dvs_presentation(state, deck).signal_slot;
    if !slot_state.is_visible() {
        return None;
    }
    let signal = DvsSignal::of(state, deck);
    let lit_bars = signal_meter_lit_bars(slot_state, state.live_dvs_quality[deck].get());
    let accessible = match slot_state {
        SignalSlotState::QualityBar => TextKey::UiTimecodeSignalLockedOfBarsLit.with(
            state.settings.locale,
            &[&lit_bars.to_string(), &SIGNAL_METER_BAR_COUNT.to_string()],
        ),
        SignalSlotState::UnlitBar => {
            if signal == DvsSignal::Fallback {
                TextKey::UiTimecodeSignalMeterUnlitFallbackTo
                    .text(state.settings.locale)
                    .to_owned()
            } else if signal == DvsSignal::Stopped {
                TextKey::UiTimecodeSignalMeterUnlitRecordStopped
                    .text(state.settings.locale)
                    .to_owned()
            } else {
                TextKey::UiTimecodeSignalMeterUnlit
                    .text(state.settings.locale)
                    .to_owned()
            }
        }
        SignalSlotState::Hidden => return None,
    };
    let p = &state.active_palette;
    let tight = narrow_dual(state);
    let slot_w = if tight { 36.0 } else { DVS_SIGNAL_W };
    Some(
        el().key(format!("dj-deck-{deck}-dvs-signal"))
            .role("button")
            .label(
                TextKey::UiOpenDvsScopeAndCalibration2
                    .with(state.settings.locale, &[&accessible.to_string()]),
            )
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
            .fill(p.dvs_meter_well)
            .border(1.0, p.line)
            .hover_fill(p.panel)
            .hover_border(p.line)
            .cursor(Cursor::Pointer)
            .tooltip(TooltipId::DeckDvsSignal)
            .on_press(move |state: &mut State| {
                state.open_settings(crate::ui::settings::SettingsTab::Dvs)
            })
            .child(dvs_signal_meter(state, deck, slot_state, accent)),
    )
}

/// Artist, DVS mode, then phase, tempo, key and the shared Q / SYNC / MASTER toggle strip.
fn dj_metadata_row(state: &State, p: &Palette, deck: usize, accent: Color, compact: bool) -> El {
    if state.deck_source_live(deck) {
        let name = state.live_preset_active[deck].map_or_else(
            || TextKey::UiCustomCaps.text(state.settings.locale).to_owned(),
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
        let mirror = mirrored(state, deck);
        if mirror {
            left = left.justify_end();
        }
        let mut status = Vec::with_capacity(2);
        if !live_on {
            status.push(
                el().key(format!("dj-deck-{deck}-standby"))
                    .role("status")
                    .label(TextKey::UiLiveInputStandby.text(state.settings.locale))
                    .h(16.0)
                    .px(4.0)
                    .shrink_by(0.0)
                    .radius(1.5)
                    .fill(p.well)
                    .border(1.0, p.line)
                    .center()
                    .child(label(
                        TextKey::UiStandbyCaps.text(state.settings.locale),
                        8.0,
                        800.0,
                        p.muted,
                    )),
            );
        }
        status.push(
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
        let left = sided(left, mirror, status);
        let stats = text(state.live_input_stats[deck].get().to_string())
            .font(TextStyle::new(9., 600.).mono())
            .color(p.dim)
            .h(META_ROW_H)
            .min_h(META_ROW_H)
            .align_y(Align::Center)
            .live_text(&state.live_input_stats[deck])
            .min_w(60.0)
            .shrink_by(0.0)
            .clip_x();
        return sided(
            row()
                .w_full()
                .h(META_ROW_H)
                .min_h(META_ROW_H)
                .items_center()
                .gap(5.),
            mirror,
            [left.grow(1.0)]
                .into_iter()
                .chain(dvs_signal_readout(state, deck, accent))
                .chain([stats]),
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
                    super::theme::reading_label(artist, 10.5, 600.0, p.muted)
                        .h(META_ROW_H)
                        .align_y(Align::Center)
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
            row_text(&notation, 11.5, 800.0, p.amber, META_ROW_H)
                .nowrap()
                .shrink_by(0.0)
        }
        None => row_text("--", 11.5, 700.0, p.dim, META_ROW_H)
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
        .font(TextStyle::new(11.5, 700.0).mono().features("'tnum' 1"))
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
    let mirror = mirrored(state, deck);
    if mirror {
        left = left.justify_end();
    }
    let tempo = sided(
        row()
            .h(META_ROW_H)
            .min_h(META_ROW_H)
            .items_center()
            .gap(if tight { 4.0 } else { 6.0 })
            .shrink_by(0.0),
        mirror,
        [bpm, key_readout],
    );
    let readouts = sided(
        row()
            .h(META_ROW_H)
            .min_h(META_ROW_H)
            .items_center()
            .gap(cluster_gap)
            .shrink_by(0.0),
        mirror,
        dj_beat_pulse_indicator(state, p, deck, accent, &clock)
            .into_iter()
            .chain([tempo]),
    );

    let sync = state.params.get_bool(ParamId::DECK_SYNCS[deck]);
    let master = state.params.get_bool(ParamId::DECK_MASTERS[deck]);
    let unavailable = file_controls_unavailable(state, deck);
    let sync_overridden = sync_overridden(state, deck);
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

    let right = sided(
        row()
            .h(META_ROW_H)
            .min_h(META_ROW_H)
            .items_center()
            .gap(cluster_gap)
            .shrink_by(0.0),
        mirror,
        dvs_signal_readout(state, deck, accent)
            .into_iter()
            .chain([readouts, toggles]),
    );
    sided(
        row()
            .key(format!("dj-deck-{deck}-metadata"))
            .w_full()
            .h(META_ROW_H)
            .min_h(META_ROW_H)
            .items_center()
            .justify_between()
            .gap(6.0),
        mirror,
        [left, right],
    )
}

/// A timecode deck follows the record, so SYNC disables while hardware owns transport (unless
/// this deck is the master clock or rescued into FALLBACK INT).
fn sync_overridden(state: &State, deck: usize) -> bool {
    let effective_control = super::dvs_transport::effective_control_mode(
        state.dvs_effective_mode(deck),
        deck::dvs_machine_state_for_ui(state, deck),
    );
    super::dvs_transport::is_sync_overridden(
        state.settings.dvs_enabled,
        state.dvs_settings(deck).mode,
        effective_control,
        state.params.get_bool(ParamId::DECK_MASTERS[deck]),
        state.deck_source_live(deck),
    )
}

/// Q, SYNC and MASTER are genuinely unavailable on an empty deck, while a LIVE or THRU deck
/// is hardware-fed and its transport lives outside the file controls.
fn file_controls_unavailable(state: &State, deck: usize) -> bool {
    let empty_name =
        state.deck_names[deck].is_empty() || state.deck_names[deck] == "No track loaded";
    empty_name || state.deck_ui_live(deck)
}

/// Whether the SYNC button is greyed out.
pub(crate) fn sync_blocked(state: &State, deck: usize) -> bool {
    file_controls_unavailable(state, deck) || sync_overridden(state, deck)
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
    slktr_ui::toggle::toggle_face(
        p,
        slktr_ui::toggle::ToggleSpec {
            key,
            caption,
            active,
            accent,
            disabled,
            pad,
        },
    )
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
    .label(TextKey::UiQuantizeCuesAndLoopsShiftSet.text(state.settings.locale))
    .tooltip_with_note(
        TooltipId::DeckQuantize,
        tr(
            "Shift: set the downbeat.",
            "Shift: fija el primer tiempo del compás.",
        ),
    )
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
    .label(TextKey::UiTempoAndPhaseSync.text(state.settings.locale))
    .on_press(move |state: &mut State| state.toggle_param(ParamId::DECK_SYNCS[deck]))
    .learn_press(state, ParamId::DECK_SYNCS[deck])
    .tooltip(TooltipId::DeckSync)
    .opacity(if sync_overridden {
        super::dvs_transport::DVS_OVERRIDE_OPACITY
    } else {
        1.0
    })
    .key_mode_press(state, ActionId::DeckSync(deck_key(state, deck)));
    let master_button = dj_row2_toggle(
        p,
        format!("dj-deck-{deck}-master"),
        "MASTER",
        master,
        accent,
        unavailable,
        pad,
    )
    .label(TextKey::UiMasterClock.text(state.settings.locale))
    .on_press(move |state: &mut State| state.toggle_deck_master(deck))
    .learn_press(state, ParamId::DECK_MASTERS[deck])
    .text_tooltip(
        tr("Tempo master", "Máster de tempo"),
        Some(tr(
            "Make this deck set the tempo that synced decks follow.",
            "Este plato marca el tempo que siguen los platos sincronizados.",
        )),
    );
    sided(
        row()
            .key(format!("dj-deck-{deck}-toggles"))
            .h(20.0)
            .min_h(20.0)
            .items_center()
            .shrink_by(0.0)
            .gap(3.0),
        mirrored(state, deck),
        [quantize, sync_button, master_button],
    )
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
        TextKey::UiBeatPhaseLocked.text(state.settings.locale)
    } else if is_master {
        TextKey::UiMasterBeatPhase.text(state.settings.locale)
    } else {
        TextKey::UiBeatPhase.text(state.settings.locale)
    };
    Some(slktr_ui::deck::beat_pulse_indicator(
        p,
        slktr_ui::deck::BeatPulseSpec {
            key: format!("dj-deck-{deck}-beat-pulse"),
            accessible: description.to_owned(),
            border: if locked { p.green.alpha(0.7) } else { p.line },
            dot_color,
            bar_color,
            lamp_color,
            pulse: &state.live_deck_downbeat_pulse[deck],
            phase: &state.live_deck_beat_phase[deck],
        },
    ))
}

fn dj_header_block(state: &State, p: &Palette, deck: usize, accent: Color, compact: bool) -> El {
    let content = col()
        .key(format!("dj-deck-{deck}-header-content"))
        .grow(1.0)
        .min_w(0.0)
        .gap(HEADER_STACK_GAP)
        .child(dj_header_row(state, p, deck, accent, compact))
        .child(dj_metadata_row(state, p, deck, accent, compact));
    sided(
        row()
            .w_full()
            .gap(if compact { 4.0 } else { 5.0 })
            .items_start(),
        mirrored(state, deck),
        [dj_identity_rail(state, deck, accent, compact), content],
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
            .label(TextKey::UiDeckVinylPassthrough.with(state.settings.locale, &[letter]))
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
                            &TextKey::UiPassthroughCaps
                                .with(state.settings.locale, &[&detail.to_string()]),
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
            .label(TextKey::UiDeckVinylPassthroughOverview.with(state.settings.locale, &[letter]))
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
                    TextKey::UiDirectToMixerDeckTransportBypassed.text(state.settings.locale),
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
    let mirror = mirrored(state, deck);
    let top = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(DECK_GAP)
        .child(dj_header_block(state, p, deck, accent, compact))
        .child(zoom_well);
    let transport = row()
        .key(format!("dj-deck-{deck}-transport-row"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .clip_y()
        .items_center()
        .child(deck::transport_buttons(state, deck, accent));
    let bottom = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(DECK_GAP)
        .child(overview_well)
        .child(deck::hot_cue_grid_strip(state, deck, accent, None));
    col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(DECK_GAP)
        .child(sided(
            row().w_full().grow(2.0).min_h(0.0).gap(8.0).items_stretch(),
            mirror,
            [top, side_top],
        ))
        .child(sided(
            row()
                .w_full()
                .h(deck::DECK_TRANSPORT_ROW_H)
                .min_h(deck::DECK_TRANSPORT_ROW_H)
                .shrink_by(0.0)
                .gap(8.0)
                .items_center(),
            mirror,
            [transport, side_range],
        ))
        .child(sided(
            row().w_full().grow(1.0).min_h(0.0).gap(8.0).items_stretch(),
            mirror,
            [bottom, side_bottom],
        ))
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
        palette: state.active_palette,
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
        .label(TextKey::UiDeckZoomedWaveform.with(
            state.settings.locale,
            &[(if deck == 0 { "A" } else { "B" })],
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
                    TextKey::UiDropAudioHereCaps.text(state.settings.locale),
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
            &data.palette,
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
        .label(TextKey::UiDeckOverviewPosition.with(
            state.settings.locale,
            &[(if deck == 0 { "A" } else { "B" })],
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
            .label(TextKey::UiAutoDJMixOutPoint.text(state.settings.locale))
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
    let letter = if deck == 0 { "A" } else { "B" };
    let (key, caption, accessible, tip) = match mode {
        DeckKnobMode::Gain => (
            format!("dj-deck-{deck}-knob-mode-gain"),
            "GAIN",
            TextKey::UiDeckKnobGainTrim.with(state.settings.locale, &[letter]),
            TooltipId::DeckKnobGain,
        ),
        DeckKnobMode::Vol => (
            format!("dj-deck-{deck}-knob-mode-vol"),
            "VOL",
            TextKey::UiDeckKnobVolumeChannelFader.with(state.settings.locale, &[letter]),
            TooltipId::DeckKnobVol,
        ),
    };
    let tone = if warning {
        slktr_ui::toggle::SegmentTone::Warning
    } else if active {
        slktr_ui::toggle::SegmentTone::Active
    } else {
        slktr_ui::toggle::SegmentTone::Idle
    };
    let pulse = if warning && hidden_fader_pulses(state, deck) {
        Some(&state.live_pulse)
    } else {
        None
    };
    let button = slktr_ui::toggle::segment_face(
        p,
        slktr_ui::toggle::SegmentSpec {
            key,
            caption,
            accessible,
            tone,
            accent,
            checked: active,
            pulse,
        },
    )
    .on_press(move |state: &mut State| state.set_deck_knob_mode(deck, mode));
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
    button.tooltip_with_note(TooltipId::DeckHiddenFader, hidden_fader_note(state, deck))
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
    let pulse = if hidden_fader_pulses(state, deck) {
        Some(&state.live_pulse)
    } else {
        None
    };
    slktr_ui::toggle::warning_pill(
        p,
        slktr_ui::toggle::WarningPillSpec {
            key: format!("dj-deck-{deck}-hidden-fader-pill"),
            caption: if deck == 0 { "A VOL" } else { "B VOL" },
            accessible: note.clone(),
            pulse,
        },
    )
    .on_press(|state: &mut State| state.library_visible = false)
    .tooltip_with_note(TooltipId::DeckHiddenFader, note)
}

/// The deck number in this deck's shortcuts: 1-Deck mode shows either deck under Deck A's keys.
fn deck_key(state: &State, deck: usize) -> u8 {
    if state.settings.layout == LayoutMode::SingleDeck {
        0
    } else {
        deck as u8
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
                TextKey::UiIncreasePitch.text(state.settings.locale)
            } else {
                TextKey::UiDecreasePitch.text(state.settings.locale)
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
            tr(
                "Click: step pitch 0.1% · Hold: repeat · Shift+hold: nudge",
                "Clic: ajusta el pitch 0,1 % · Mantén: repite · Shift+mantén: empujón",
            ),
        )
        .key_mode_press(
            state,
            if up {
                ActionId::DeckNudgeForward(deck as u8)
            } else {
                ActionId::DeckNudgeBack(deck as u8)
            },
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
            s.status = TextKey::SayReturnPitchTo8BeforeNarrowing.into();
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
    .text_tooltip(
        tr("Waveform zoom", "Zoom de la forma de onda"),
        Some(tr(
            "Set how much of the track the large waveform shows.",
            "Elige cuánta pista muestra la forma de onda grande.",
        )),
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
            TextKey::UiDeckGainTrim.with(
                state.settings.locale,
                &[(if deck == 0 { "A" } else { "B" })],
            ),
        ),
        DeckKnobMode::Vol => (
            ParamId::DECK_FADERS[deck],
            format!("dj-deck-{deck}-vol"),
            accent,
            TextKey::UiDeckVolume.with(
                state.settings.locale,
                &[(if deck == 0 { "A" } else { "B" })],
            ),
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
            sided(
                row()
                    .grow(1.)
                    .min_h(90.0)
                    .w_full()
                    .items_center()
                    .justify_between()
                    .opacity(pitch_opacity),
                mirrored(state, deck),
                [
                    pitch_fader(state, p, deck),
                    col()
                        .gap(6.)
                        .items_center()
                        .child(step(1))
                        .child(reset)
                        .child(step(-1)),
                ],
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
                    .label(TextKey::KeyActionKeyLock.text(state.settings.locale))
                    .learn_press(state, ParamId::DECK_KEY_LOCKS[deck])
                    .tooltip(TooltipId::DeckKeyLock)
                    .key_mode_press(state, ActionId::DeckKeyLock(deck_key(state, deck))),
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
    // Short ticks sit left of the track, or right of it on a mirrored deck.
    let tick_left = if mirrored(state, deck) { 17.0 } else { 5.0 };
    el().key(format!("dj-deck-{deck}-pitch"))
        .role("slider")
        .label(TextKey::UiPitchPercentage.text(state.settings.locale))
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
        .children((0..=10).map(move |i| {
            col()
                .pin(
                    Some(if i == 5 { 0. } else { tick_left }),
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
    let locale = state.settings.locale;
    let pending = state.pending_deck_drop()?;
    let p = &state.active_palette;
    let deck = pending.deck.min(1);
    let deck_letter = if deck == 0 { "A" } else { "B" };
    let accent = deck::deck_accent(p, deck);
    let (title, question) = if pending.was_live {
        (
            TextKey::DeckSwitchFileLoad.text(locale),
            TextKey::DeckLiveLoadQuestion.with(locale, &[deck_letter, &pending.title]),
        )
    } else {
        (
            TextKey::DeckReplaceDuringPlay.text(locale),
            TextKey::DeckLoadPlayingQuestion.with(locale, &[deck_letter, &pending.title]),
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
        super::theme::reading_label(&question, TYPE_BUTTON, 600.0, p.muted)
            .wrap()
            .w_full(),
    );

    let cancel = deck_drop_button(
        p,
        "deck-drop-cancel",
        TextKey::CancelButton.text(locale),
        accent,
        false,
    )
    .label(TextKey::DeckCancelReplacing.text(locale))
    .text_tooltip(
        tr(
            "Keep the current track (Esc)",
            "Conservar la pista actual (Esc)",
        ),
        None,
    )
    .autofocus()
    .on_press(|state: &mut State| state.cancel_pending_deck_drop());
    let load = deck_drop_button(
        p,
        "deck-drop-confirm",
        TextKey::LibraryColumnLoad.text(locale),
        accent,
        true,
    )
    .label(TextKey::DeckLoadTrack.text(locale))
    .text_tooltip(
        tr("Replace the playing track", "Sustituir la pista que suena"),
        None,
    )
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
    let locale = state.settings.locale;
    let pending = state.pending_source_switch()?;
    let p = &state.active_palette;
    let deck = pending.deck.min(1);
    let deck_letter = if deck == 0 { "A" } else { "B" };
    let accent = deck::deck_accent(p, deck);
    let (title, question, confirm_caption) = if pending.target_live {
        (
            TextKey::DeckSwitchLive.text(locale),
            TextKey::DeckSwitchLiveQuestion.with(locale, &[deck_letter]),
            TextKey::DeckSwitchAction.text(locale),
        )
    } else {
        (
            TextKey::DeckSwitchFile.text(locale),
            TextKey::DeckSwitchFileQuestion.with(locale, &[deck_letter]),
            TextKey::DeckSwitchAction.text(locale),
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
        super::theme::reading_label(&question, TYPE_BUTTON, 600.0, p.muted)
            .wrap()
            .w_full(),
    );

    let cancel = deck_drop_button(
        p,
        "source-switch-cancel",
        TextKey::CancelButton.text(locale),
        accent,
        false,
    )
    .label(TextKey::DeckCancelSwitch.text(locale))
    .text_tooltip(
        tr(
            "Keep the current deck source (Esc)",
            "Conservar la fuente actual del plato (Esc)",
        ),
        None,
    )
    .autofocus()
    .on_press(|state: &mut State| state.cancel_pending_source_switch());
    let confirm = deck_drop_button(p, "source-switch-confirm", confirm_caption, accent, true)
        .label(TextKey::DeckConfirmSwitch.text(locale))
        .text_tooltip(
            tr("Switch the deck source", "Cambiar la fuente del plato"),
            None,
        )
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
mod tests {}
