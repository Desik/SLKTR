//! AutoDJ transition executor and automatic queue scheduler.
//!
//! The whole module runs on the UI/control thread. `State` calls [`AutoDjEngine::tick`] from its
//! 30 Hz poll with elapsed *rendered* audio time, so a stalled mixer advances no macro time. MIX
//! armed A/B buttons call [`AutoDjEngine::trigger`], while the unarmed buttons keep the plain
//! [`crate::AutoCrossfade`] ramp. Every parameter write here bypasses the manual-learning State
//! setters; manual State handlers call [`AutoDjEngine::disengage_manual_override`] instead.

use crate::State;
use crate::params::{ParamId, ParamStore};
use crate::track_meta::{LibraryTrackStatus, TrackAnalysis, is_valid_bpm, path_cache_key};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionStyle {
    Blend,
    BassSwap,
    EchoOut,
    FilterWash,
    QuickCut,
}
impl TransitionStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Blend => "BLEND",
            Self::BassSwap => "BASS",
            Self::EchoOut => "ECHO",
            Self::FilterWash => "FILTER",
            Self::QuickCut => "CUT",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Blend => Self::BassSwap,
            Self::BassSwap => Self::EchoOut,
            Self::EchoOut => Self::FilterWash,
            Self::FilterWash => Self::QuickCut,
            Self::QuickCut => Self::Blend,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BpmMatchWindow {
    Percent8,
    Percent12,
    Off,
}
impl BpmMatchWindow {
    pub fn label(self) -> &'static str {
        match self {
            Self::Percent8 => "±8%",
            Self::Percent12 => "±12%",
            Self::Off => "OFF",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransitionLength {
    Beats(u32),
    Seconds(f32),
}
impl TransitionLength {
    pub fn label(self) -> String {
        match self {
            Self::Beats(n) => format!("{n}B"),
            Self::Seconds(n) => format!("{n}s"),
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct AutoDjConfig {
    pub style: TransitionStyle,
    pub length: TransitionLength,
    pub bpm_window: BpmMatchWindow,
    pub mix_armed: bool,
    pub auto_enabled: bool,
}
impl Default for AutoDjConfig {
    fn default() -> Self {
        Self {
            style: TransitionStyle::BassSwap,
            length: TransitionLength::Beats(8),
            bpm_window: BpmMatchWindow::Percent8,
            mix_armed: false,
            auto_enabled: false,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AutoDjPhase {
    #[default]
    Idle,
    Armed,
    Preloading,
    Transitioning {
        elapsed_sec: f32,
        total_sec: f32,
        source_deck: usize,
        target_deck: usize,
    },
}

/// 0 = Deck A, 1 = Deck B.
pub type DeckId = usize;

/// Per-deck visual state of the hardware `NEXT` transport button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NextArmState {
    #[default]
    Idle,
    /// Armed and waiting for the next 1-bar downbeat on the live deck.
    ArmedWaitingDownbeat,
    /// Preloading/decoding the next track before firing.
    Decoding,
    /// Active crossfade sweep in progress.
    Mixing,
}

/// Direction of an active or planned AutoDJ crossfader sweep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossfadeDirection {
    /// Deck A -> Deck B (`A > B`)
    AToB,
    /// Deck B -> Deck A (`A < B`)
    BToA,
}

/// Top-row queue item preload progression (`NEXT` -> `LOADING` -> `READY [A/B]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QueuePreloadBadge {
    #[default]
    Next,
    Loading,
    Ready(DeckId),
}

/// Planned mix-out marker on the playing deck's overview waveform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MixOutMarker {
    pub deck: DeckId,
    /// Normalized track position in `0.0..=1.0`.
    pub position: f32,
}

/// Read-only visual telemetry snapshot computed by [`AutoDjEngine`] for UI rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AutoDjVisualState {
    /// Per-deck `NEXT` button state (`[Deck A, Deck B]`).
    pub deck_next: [NextArmState; 2],
    /// Pre-transition beat countdown (`Some(4)` down to `Some(1)`) during the final bar
    /// before a transition fires (when `NEXT` is armed or `AUTO` enters the final bar).
    pub countdown_beat: Option<u8>,
    /// Planned mix-out marker on the playing deck's overview waveform when `AUTO` is active.
    pub mix_out: Option<MixOutMarker>,
    /// True whenever `AUTO` actively owns the crossfader.
    pub auto_owns_crossfader: bool,
    /// Active or planned crossfader sweep direction (`AToB` or `BToA`).
    pub sweep_direction: Option<CrossfadeDirection>,
    /// Standby deck that has a preloaded track ready (`UP NEXT` pill in deck header).
    pub up_next_deck: Option<DeckId>,
    /// Top queue item's preload progression (`Next` -> `Loading` -> `Ready(deck)`).
    pub queue_badge: QueuePreloadBadge,
}

/// Neutral fallback tempo used only when a `Beats` length has neither a valid BPM nor a grid.
/// Four beats therefore fall back to two seconds, and Quick Cut falls back to half a second.
const FALLBACK_BEAT_SECONDS: f32 = 0.5;
/// Fallback duration for an invalid/non-positive `Seconds` length.
const DEFAULT_TRANSITION_SECONDS: f32 = 4.0;
/// Smallest transition length accepted, so a zero/negative setting can never divide by zero.
const MIN_TRANSITION_SECONDS: f32 = 0.05;
/// Leading portion of Echo Out spent ramping the outgoing echo send before the fader moves.
const ECHO_LEAD_FRACTION: f32 = 0.25;
/// Bass Swap's centre-swap time is clamped to this fraction of the transition so both glides
/// remain audible even with a sparse or badly aligned downbeat grid.
const BASS_SWAP_MIN_FRACTION: f32 = 0.2;
const BASS_SWAP_MAX_FRACTION: f32 = 0.8;
/// Incoming/outgoing low-band fader position during a Bass Swap dip (bottom of the isolator).
const BASS_DIP_DB: f32 = -60.0;
/// Deepest and brightest points of the outgoing deck's deck-local high-pass wash.
const FILTER_HP_START_HZ: f32 = 20.0;
const FILTER_HP_END_HZ: f32 = 12_000.0;
/// AUTO starts its transition this much before the eventual end of the outgoing track, after the
/// transition duration itself, so the blend finishes with a short safety tail before the outro.
const AUTO_OUTRO_BUFFER_SECONDS: f32 = 0.5;
const PRELOAD_LEAD_SECONDS: f64 = 8.0;
/// Neutral 120 BPM four-beat bar used only to cap a quantized `NEXT` wait when no BPM/grid exists.
const FALLBACK_BAR_SECONDS: f32 = 2.0;
/// Tight window around the bar downbeat where an armed `NEXT` may fire immediately.
const DOWNBEAT_WINDOW_PHASE: f32 = 0.02;
/// Footer takeover notice lifetime after a manual crossfader touch releases AUTO.
const MANUAL_TAKEOVER_NOTICE_SECONDS: f32 = 3.0;

// ── Shared geometry / timing helpers ───────────────────────────────────────────────────────

#[inline]
fn smoothstep(value: f32) -> f32 {
    let t = value.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp(from: f32, to: f32, amount: f32) -> f32 {
    from + (to - from) * amount
}

/// Writes a parameter only when its clamped value differs from the stored value, so stalled
/// transition ticks never rewrite unchanged macro values.
fn write_param_if_changed(params: &ParamStore, id: ParamId, value: f32) -> bool {
    let clamped = id.spec().clamp(value);
    if params.get(id).to_bits() == clamped.to_bits() {
        return false;
    }
    params.set(id, clamped);
    true
}

/// Deck A sits at -1.0 (left) and Deck B at +1.0 (right) on the crossfader.
#[inline]
fn crossfader_side(deck: usize) -> f32 {
    if deck == 0 { -1.0 } else { 1.0 }
}

/// Smooth crossfader travel from the outgoing side to the incoming side. With the forced Blend
/// curve the mixer converts this position into equal-power `cos`/`sin` gains.
#[inline]
fn blend_position(origin: f32, target_deck: usize, progress: f32) -> f32 {
    lerp(origin, crossfader_side(target_deck), smoothstep(progress))
}

/// Bass Swap travels from the outgoing side to exact centre over the first `swap_fraction`, swaps
/// the low bands there, then eases from centre to the incoming side.
fn bass_swap_position(origin: f32, target_deck: usize, swap_fraction: f32, progress: f32) -> f32 {
    let split = swap_fraction.clamp(BASS_SWAP_MIN_FRACTION, BASS_SWAP_MAX_FRACTION);
    let progress = progress.clamp(0.0, 1.0);
    if progress <= split {
        lerp(origin, 0.0, smoothstep(progress / split))
    } else {
        lerp(
            0.0,
            crossfader_side(target_deck),
            smoothstep((progress - split) / (1.0 - split)),
        )
    }
}

/// Beat duration in track time derived from a valid effective BPM, then a grid BPM/interval.
fn analysis_beat_seconds(analysis: &TrackAnalysis) -> Option<f32> {
    if let Some(bpm) = analysis.effective_bpm().filter(|bpm| is_valid_bpm(*bpm)) {
        let seconds = 60.0 / bpm;
        if seconds.is_finite() && seconds > 0.0 {
            return Some(seconds as f32);
        }
    }
    let grid = analysis.beat_grid.as_ref()?;
    if is_valid_bpm(grid.bpm) {
        let seconds = 60.0 / grid.bpm;
        if seconds.is_finite() && seconds > 0.0 {
            return Some(seconds as f32);
        }
    }
    grid.beat_interval_seconds()
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(|seconds| seconds as f32)
}

/// Beat duration in rendered audio time after the outgoing deck's varispeed pitch.
fn deck_beat_seconds(analysis: Option<&TrackAnalysis>, source_pitch_pct: f32) -> Option<f32> {
    let track_seconds = analysis_beat_seconds(analysis?)? as f64;
    let rate = 1.0 + f64::from(source_pitch_pct) / 100.0;
    if !rate.is_finite() || rate <= 0.25 {
        return None;
    }
    let rendered = track_seconds / rate;
    (rendered.is_finite() && rendered > 0.0).then_some(rendered as f32)
}

/// Beat and bar duration in rendered seconds from a deck's BPM/beat grid after varispeed pitch.
fn rendered_beat_bar_seconds(state: &State, deck: usize) -> Option<(f32, f32)> {
    let analysis = state.deck_analysis(deck)?;
    let pitch = state.params.get(ParamId::DECK_PITCHES[deck]);
    let beat = deck_beat_seconds(Some(analysis), pitch)?;
    let beats_per_bar = analysis
        .beat_grid
        .as_ref()
        .map(|grid| grid.beats_per_bar())
        .filter(|bars| bars.is_finite() && *bars > 0.0)
        .unwrap_or(4.0) as f32;
    let bar = beat * beats_per_bar;
    (bar.is_finite() && bar > 0.0).then_some((beat, bar))
}

/// Resolves a configured style/length into rendered seconds.
///
/// Quick Cut ignores the length chips and uses one source beat, or half a second when no valid
/// BPM/grid exists. Other styles use `Beats(n)` with valid BPM/grid (falling back to the neutral
/// half-second beat) or `Seconds(s)` directly.
fn transition_total_seconds(
    style: TransitionStyle,
    length: TransitionLength,
    analysis: Option<&TrackAnalysis>,
    source_pitch_pct: f32,
) -> f32 {
    let seconds = match style {
        TransitionStyle::QuickCut => {
            deck_beat_seconds(analysis, source_pitch_pct).unwrap_or(FALLBACK_BEAT_SECONDS)
        }
        _ => match length {
            TransitionLength::Beats(beats) => {
                let count = beats.max(1) as f32;
                count
                    * deck_beat_seconds(analysis, source_pitch_pct).unwrap_or(FALLBACK_BEAT_SECONDS)
            }
            TransitionLength::Seconds(seconds) => {
                if seconds.is_finite() && seconds > 0.0 {
                    seconds
                } else {
                    DEFAULT_TRANSITION_SECONDS
                }
            }
        },
    };
    if seconds.is_finite() {
        seconds.max(MIN_TRANSITION_SECONDS)
    } else {
        DEFAULT_TRANSITION_SECONDS
    }
}

/// Nearest bar downbeat to `position` in track seconds. Explicit variable-grid downbeats win;
/// otherwise the anchor is `downbeat_offset` with `beats_per_bar()` spacing (four by default).
fn nearest_downbeat_seconds(analysis: &TrackAnalysis, position: f64) -> Option<f64> {
    if !position.is_finite() {
        return None;
    }
    if let Some(grid) = analysis.beat_grid.as_ref() {
        let mut best: Option<f64> = None;
        for downbeat in &grid.downbeats {
            if !downbeat.is_finite() {
                continue;
            }
            if best.is_none_or(|current| (downbeat - position).abs() < (current - position).abs()) {
                best = Some(*downbeat);
            }
        }
        if best.is_some() {
            return best;
        }
    }
    let beat = analysis_beat_seconds(analysis)? as f64;
    let beats_per_bar = analysis
        .beat_grid
        .as_ref()
        .map(|grid| grid.beats_per_bar())
        .filter(|bars| bars.is_finite() && *bars > 0.0)
        .unwrap_or(4.0);
    let bar_seconds = beat * beats_per_bar;
    let anchor = analysis.downbeat_offset;
    if !bar_seconds.is_finite() || bar_seconds <= 0.0 || !anchor.is_finite() {
        return None;
    }
    let bars = ((position - anchor) / bar_seconds).round();
    let downbeat = anchor + bars * bar_seconds;
    downbeat.is_finite().then_some(downbeat)
}

/// Where the Bass Swap centre-swap lands in the transition, expressed as a `0..1` fraction.
fn bass_swap_swap_fraction(
    analysis: Option<&TrackAnalysis>,
    source_position_sec: f64,
    source_pitch_pct: f32,
    total_sec: f32,
) -> f32 {
    if !total_sec.is_finite() || total_sec <= 0.0 {
        return 0.5;
    }
    let Some(analysis) = analysis.filter(|a| a.beat_grid.is_some()) else {
        return 0.5;
    };
    let rate = (1.0 + f64::from(source_pitch_pct) / 100.0).clamp(0.25, 4.0);
    let nominal_midpoint = source_position_sec + f64::from(total_sec) * 0.5 * rate;
    let Some(downbeat) = nearest_downbeat_seconds(analysis, nominal_midpoint) else {
        return 0.5;
    };
    let swap_elapsed = (downbeat - source_position_sec) / rate;
    if !swap_elapsed.is_finite() {
        return 0.5;
    }
    (swap_elapsed as f32 / total_sec).clamp(BASS_SWAP_MIN_FRACTION, BASS_SWAP_MAX_FRACTION)
}

// ── BPM matching ────────────────────────────────────────────────────────────────────────────

fn analysis_bpm(analysis: &TrackAnalysis) -> Option<f64> {
    if let Some(bpm) = analysis.effective_bpm().filter(|bpm| is_valid_bpm(*bpm)) {
        return Some(bpm);
    }
    let grid = analysis.beat_grid.as_ref()?;
    if is_valid_bpm(grid.bpm) {
        return Some(grid.bpm);
    }
    let interval = grid.beat_interval_seconds()?;
    if interval.is_finite() && interval > 0.0 {
        let bpm = 60.0 / interval;
        if is_valid_bpm(bpm) {
            return Some(bpm);
        }
    }
    None
}

fn bpm_window_fraction(window: BpmMatchWindow) -> Option<f64> {
    match window {
        BpmMatchWindow::Percent8 => Some(0.08),
        BpmMatchWindow::Percent12 => Some(0.12),
        BpmMatchWindow::Off => None,
    }
}

/// Required target pitch percent to match `source_bpm` at 1x, 0.5x or 2x target tempo.
///
/// The octave-aware candidate with the smallest absolute adjustment inside the selected window
/// wins. Returns `None` when matching is Off, inputs are invalid, or no octave candidate fits —
/// callers must leave the target pitch untouched in that case.
pub(crate) fn matched_pitch_percent(
    source_bpm: f64,
    target_bpm: f64,
    window: BpmMatchWindow,
) -> Option<f32> {
    let tolerance = bpm_window_fraction(window)?;
    if !source_bpm.is_finite()
        || source_bpm <= 0.0
        || !target_bpm.is_finite()
        || target_bpm <= 0.0
        || !tolerance.is_finite()
    {
        return None;
    }
    let mut best: Option<f64> = None;
    for octave in [0.5, 1.0, 2.0] {
        let ratio = source_bpm / (target_bpm * octave) - 1.0;
        if !ratio.is_finite() || ratio.abs() > tolerance + 1.0e-9 {
            continue;
        }
        if best.is_none_or(|current| ratio.abs() < current.abs()) {
            best = Some(ratio);
        }
    }
    best.map(|ratio| {
        let percent = (ratio * 100.0).clamp(-12.0, 12.0);
        if percent.abs() < 1.0e-6 {
            0.0
        } else {
            percent as f32
        }
    })
}

/// Pure pitch-match writer: reads nothing from State and only writes the target pitch when a fit
/// exists inside the active window. Off and out-of-window matches are exact no-ops.
fn apply_target_pitch(
    params: &ParamStore,
    target_pitch: ParamId,
    source_bpm: f64,
    source_pitch_pct: f32,
    target_bpm: f64,
    window: BpmMatchWindow,
) -> bool {
    if bpm_window_fraction(window).is_none() {
        return false;
    }
    let source_rate = 1.0 + f64::from(source_pitch_pct) / 100.0;
    if !source_rate.is_finite() || source_rate <= 0.0 {
        return false;
    }
    let source_output_bpm = source_bpm * source_rate;
    let Some(percent) = matched_pitch_percent(source_output_bpm, target_bpm, window) else {
        return false;
    };
    write_param_if_changed(params, target_pitch, percent);
    true
}

fn apply_pitch_match(
    state: &mut State,
    source_deck: usize,
    target_deck: usize,
    window: BpmMatchWindow,
) {
    if bpm_window_fraction(window).is_none() {
        return;
    }
    let source_bpm = state.deck_analysis(source_deck).and_then(analysis_bpm);
    let target_bpm = state.deck_analysis(target_deck).and_then(analysis_bpm);
    let (Some(source_bpm), Some(target_bpm)) = (source_bpm, target_bpm) else {
        return;
    };
    let source_pitch = state.params.get(ParamId::DECK_PITCHES[source_deck]);
    apply_target_pitch(
        &state.params,
        ParamId::DECK_PITCHES[target_deck],
        source_bpm,
        source_pitch,
        target_bpm,
        window,
    );
}

// ── Macro runtime ───────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
struct SavedEq {
    source_deck: usize,
    target_deck: usize,
    source_lows: [f32; 2],
    target_lows: [f32; 2],
}

/// Values temporarily overridden by a macro. Restoration happens only from the post-mute
/// cleanup path; a manual takeover drops this record so the current values stay frozen.
#[derive(Clone, Debug, Default)]
struct SavedParams {
    crossfader_curve: Option<f32>,
    eq: Option<SavedEq>,
    echo_send: Option<(usize, f32)>,
}

impl SavedParams {
    fn restore(&self, params: &ParamStore) {
        if let Some(curve) = self.crossfader_curve {
            write_param_if_changed(params, ParamId::CROSSFADER_CURVE, curve);
        }
        if let Some(eq) = self.eq.as_ref() {
            for (deck, lows) in [
                (eq.source_deck, eq.source_lows),
                (eq.target_deck, eq.target_lows),
            ] {
                for (band, value) in lows.into_iter().enumerate() {
                    write_param_if_changed(params, ParamId::BAND_GAINS[deck][band], value);
                }
            }
        }
        if let Some((deck, send)) = self.echo_send {
            write_param_if_changed(params, ParamId::DECK_ECHO_SENDS[deck], send);
        }
    }
}

struct MacroRuntime {
    origin: f32,
    style: TransitionStyle,
    source_deck: usize,
    target_deck: usize,
    total_sec: f32,
    swap_fraction: f32,
    bass_swapped: bool,
    last_wash_hz: Option<f32>,
    saved: SavedParams,
}

impl MacroRuntime {
    /// Captures temporary values and prepares the forced equal-power curve/incoming low dip.
    /// Call `apply(params, 0.0)` for the initial frame.
    fn start(
        params: &ParamStore,
        style: TransitionStyle,
        source_deck: usize,
        target_deck: usize,
        total_sec: f32,
        swap_fraction: f32,
    ) -> Self {
        let mut saved = SavedParams {
            crossfader_curve: Some(params.get(ParamId::CROSSFADER_CURVE)),
            ..SavedParams::default()
        };
        // Every macro glides with the engine's equal-power Blend curve; the user's curve returns
        // after the outgoing side is muted so the parked target edge is unchanged.
        write_param_if_changed(params, ParamId::CROSSFADER_CURVE, 0.0);
        match style {
            TransitionStyle::BassSwap => {
                let source_lows = [
                    params.get(ParamId::BAND_GAINS[source_deck][0]),
                    params.get(ParamId::BAND_GAINS[source_deck][1]),
                ];
                let target_lows = [
                    params.get(ParamId::BAND_GAINS[target_deck][0]),
                    params.get(ParamId::BAND_GAINS[target_deck][1]),
                ];
                saved.eq = Some(SavedEq {
                    source_deck,
                    target_deck,
                    source_lows,
                    target_lows,
                });
                write_param_if_changed(params, ParamId::BAND_GAINS[target_deck][0], BASS_DIP_DB);
                write_param_if_changed(params, ParamId::BAND_GAINS[target_deck][1], BASS_DIP_DB);
            }
            TransitionStyle::EchoOut => {
                saved.echo_send = Some((
                    source_deck,
                    params.get(ParamId::DECK_ECHO_SENDS[source_deck]),
                ));
            }
            TransitionStyle::Blend | TransitionStyle::FilterWash | TransitionStyle::QuickCut => {}
        }
        Self {
            origin: params.get(ParamId::CROSSFADER),
            style,
            source_deck,
            target_deck,
            total_sec: total_sec.max(MIN_TRANSITION_SECONDS),
            swap_fraction: swap_fraction.clamp(BASS_SWAP_MIN_FRACTION, BASS_SWAP_MAX_FRACTION),
            bass_swapped: false,
            last_wash_hz: None,
            saved,
        }
    }

    fn wash_deck(&self) -> Option<usize> {
        (self.style == TransitionStyle::FilterWash).then_some(self.source_deck)
    }

    /// Applies the macro at normalized `progress`. Returns the deck-local high-pass cutoff when
    /// the caller should update the mixer wash target.
    fn apply(&mut self, params: &ParamStore, progress: f32) -> Option<f32> {
        let progress = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let source_side = self.origin;
        let target_side = crossfader_side(self.target_deck);
        let mut wash_hz = None;

        let position = match self.style {
            TransitionStyle::Blend | TransitionStyle::QuickCut => {
                blend_position(self.origin, self.target_deck, progress)
            }
            TransitionStyle::BassSwap => {
                if !self.bass_swapped && progress + 1.0e-6 >= self.swap_fraction {
                    if let Some(eq) = self.saved.eq.as_ref() {
                        write_param_if_changed(
                            params,
                            ParamId::BAND_GAINS[eq.source_deck][0],
                            BASS_DIP_DB,
                        );
                        write_param_if_changed(
                            params,
                            ParamId::BAND_GAINS[eq.source_deck][1],
                            BASS_DIP_DB,
                        );
                        write_param_if_changed(
                            params,
                            ParamId::BAND_GAINS[eq.target_deck][0],
                            eq.target_lows[0],
                        );
                        write_param_if_changed(
                            params,
                            ParamId::BAND_GAINS[eq.target_deck][1],
                            eq.target_lows[1],
                        );
                    }
                    self.bass_swapped = true;
                }
                bass_swap_position(self.origin, self.target_deck, self.swap_fraction, progress)
            }
            TransitionStyle::EchoOut => {
                let original = self.saved.echo_send.map_or(0.0, |(_, original)| original);
                let echo_progress = progress / ECHO_LEAD_FRACTION;
                let send = lerp(original, 1.0, smoothstep(echo_progress));
                write_param_if_changed(params, ParamId::DECK_ECHO_SENDS[self.source_deck], send);
                let fade_progress = (progress - ECHO_LEAD_FRACTION) / (1.0 - ECHO_LEAD_FRACTION);
                lerp(source_side, target_side, smoothstep(fade_progress))
            }
            TransitionStyle::FilterWash => {
                let swept = smoothstep(progress);
                let hz = FILTER_HP_START_HZ * (FILTER_HP_END_HZ / FILTER_HP_START_HZ).powf(swept);
                if self
                    .last_wash_hz
                    .is_none_or(|previous| previous.to_bits() != hz.to_bits())
                {
                    self.last_wash_hz = Some(hz);
                    wash_hz = Some(hz);
                }
                blend_position(self.origin, self.target_deck, progress)
            }
        };
        write_param_if_changed(params, ParamId::CROSSFADER, position);
        wash_hz
    }
}

// ── Queue selection ─────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CandidateOrigin {
    Prepare,
    Library,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CandidateInfo {
    path: PathBuf,
    title: String,
    origin: CandidateOrigin,
}

#[derive(Clone, Debug)]
struct PrepareMeta {
    title: String,
    missing: bool,
    played: bool,
}

#[derive(Clone, Debug)]
struct QueueRow {
    path: PathBuf,
    title: String,
    missing: bool,
    played: bool,
    active: bool,
}

fn normalize_title(title: &str, path: &Path) -> String {
    if !title.trim().is_empty() {
        return title.to_owned();
    }
    path.file_stem().map_or_else(
        || path.to_string_lossy().into_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    )
}

/// Drains the Prepare FIFO (when `drain_prepare`) then scans active library rows, skipping
/// played, missing, active and previously failed paths. With `drain_prepare == false` the
/// Prepare list is only inspected, which keeps `next_label` read-only.
fn select_candidate<P, R>(
    prepare: &mut Vec<PathBuf>,
    drain_prepare: bool,
    mut prepare_meta: P,
    rows: R,
    active_keys: &HashSet<String>,
    failed_keys: &HashSet<String>,
) -> Option<CandidateInfo>
where
    P: FnMut(&Path) -> PrepareMeta,
    R: IntoIterator<Item = QueueRow>,
{
    let mut consumed = 0;
    let mut found = None;
    for (index, path) in prepare.iter().enumerate() {
        let key = path_cache_key(path);
        consumed = index + 1;
        if active_keys.contains(&key) || failed_keys.contains(&key) {
            continue;
        }
        let meta = prepare_meta(path);
        if meta.missing || meta.played {
            continue;
        }
        found = Some(CandidateInfo {
            path: path.clone(),
            title: normalize_title(&meta.title, path),
            origin: CandidateOrigin::Prepare,
        });
        break;
    }
    if drain_prepare && consumed > 0 {
        prepare.drain(0..consumed);
    }
    if found.is_some() {
        return found;
    }
    for row in rows {
        let key = path_cache_key(&row.path);
        if row.missing
            || row.played
            || row.active
            || active_keys.contains(&key)
            || failed_keys.contains(&key)
        {
            continue;
        }
        return Some(CandidateInfo {
            path: row.path.clone(),
            title: normalize_title(&row.title, &row.path),
            origin: CandidateOrigin::Library,
        });
    }
    None
}

fn format_next_label(candidate: &CandidateInfo) -> String {
    let title = normalize_title(&candidate.title, &candidate.path);
    match candidate.origin {
        CandidateOrigin::Prepare => format!("NEXT: {title} (PREPARE)"),
        CandidateOrigin::Library => format!("NEXT: {title}"),
    }
}

fn prepare_meta(state: &State, path: &Path) -> PrepareMeta {
    let key = path_cache_key(path);
    let mut title = String::new();
    let mut missing = false;
    if let Some(entry) = state
        .library
        .entries
        .iter()
        .find(|entry| path_cache_key(&entry.path) == key)
    {
        title = entry.title.clone();
    }
    for virtual_crate in &state.library.virtual_crates {
        for playlist in &virtual_crate.playlists {
            for track in playlist.all_tracks() {
                if path_cache_key(&track.path) != key {
                    continue;
                }
                if title.trim().is_empty() {
                    title = track.title.clone();
                }
                missing |= track.missing;
            }
        }
    }
    PrepareMeta {
        title,
        missing,
        played: state.library.is_played(path),
    }
}

fn queue_rows(state: &State, source: usize) -> impl Iterator<Item = QueueRow> + '_ {
    (0..state.library_view_cache.rows.len()).filter_map(move |index| {
        let row = state.library_row_view(index)?;
        let active = matches!(
            (row.status, source),
            (LibraryTrackStatus::DeckA, 0)
                | (LibraryTrackStatus::DeckB, 1)
                | (LibraryTrackStatus::BothDecks, _)
        );
        let missing = row.missing || row.status == LibraryTrackStatus::Missing;
        let played = row.status == LibraryTrackStatus::Played || state.library.is_played(&row.path);
        Some(QueueRow {
            path: row.path,
            title: row.title,
            missing,
            played,
            active,
        })
    })
}

fn fallback_library_rows<'a>(
    state: &'a State,
    active_keys: &'a HashSet<String>,
) -> impl Iterator<Item = QueueRow> + 'a {
    state.library.entries.iter().map(move |entry| {
        let key = path_cache_key(&entry.path);
        QueueRow {
            path: entry.path.clone(),
            title: entry.title.clone(),
            missing: false,
            played: state.library.is_played(&entry.path),
            active: active_keys.contains(&key),
        }
    })
}

// ── Preload / cleanup bookkeeping ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreloadStatus {
    Loading,
    Ready,
    Failed,
}

/// Generation-guarded readiness for an asynchronous paused preload. A superseded path or a
/// completed worker that did not advance the generation is a failure, never a ready target.
fn preload_status(
    start_generation: u64,
    current_generation: u64,
    loading: bool,
    path_matches: bool,
) -> PreloadStatus {
    if !path_matches {
        return PreloadStatus::Failed;
    }
    if loading {
        return PreloadStatus::Loading;
    }
    if current_generation != start_generation {
        PreloadStatus::Ready
    } else {
        PreloadStatus::Failed
    }
}

/// Read-only generation-guarded progress for a pending paused preload.
fn preload_progress_status(state: &State, preload: &PreloadState) -> PreloadStatus {
    let path_matches = state.deck_load_request_id[preload.target_deck] == preload.request_id
        && state.deck_track_paths[preload.target_deck].as_deref()
            == Some(preload.candidate.path.as_path());
    preload_status(
        preload.start_generation,
        state.engine.deck_load_generation(preload.target_deck),
        state.engine.deck_loading(preload.target_deck),
        path_matches,
    )
}

/// Temporary parameter restoration is withheld until the mixer confirms exact deck silence.
/// An engine that has never rendered a frame (headless/test) has no audible tail to protect.
fn cleanup_allowed(fader_muted: bool, rendered_seconds: f64) -> bool {
    fader_muted || !(rendered_seconds.is_finite() && rendered_seconds > 0.0)
}

#[derive(Clone, Debug)]
struct CleanupRestore {
    saved: SavedParams,
    wash_deck: Option<usize>,
}

#[derive(Clone, Debug)]
struct CleanupPending {
    source_deck: usize,
    restore: CleanupRestore,
}

struct ActiveTransition {
    runtime: MacroRuntime,
    candidate: Option<CandidateInfo>,
}

struct PreloadState {
    candidate: CandidateInfo,
    source_deck: usize,
    target_deck: usize,
    start_generation: u64,
    request_id: u64,
    ready_notified: bool,
    trigger_immediately: bool,
}

/// Pending quantized `NEXT` transport trigger waiting on preload readiness and/or bar downbeat.
#[derive(Clone, Debug)]
struct ArmedDeckNext {
    source_deck: usize,
    target_deck: usize,
    /// Deck button that originated the arm; cancellation targets either deck while armed.
    button_deck: DeckId,
    /// Last observed source bar phase, used to detect the 1.0 -> 0.0 downbeat wrap.
    last_bar_phase: Option<f32>,
    /// Set once a downbeat arrived while the target was still decoding/loading.
    downbeat_passed: bool,
    /// Rendered audio time spent armed, capped at one source bar.
    waited_sec: f32,
    /// One-bar wait cap so a stalled/absent phase never hangs the trigger.
    max_wait_sec: f32,
}

/// Deferred standby preload swap while the deck is still decoding a previous request.
#[derive(Clone, Debug)]
struct PendingSwap {
    deck: DeckId,
    source_deck: usize,
    candidate: CandidateInfo,
}

#[derive(Clone, Debug)]
struct NextLabelCache {
    view_revision: u64,
    label_generation: u64,
    auto_enabled: bool,
    prepare_len: usize,
    played_len: usize,
    block_reason: Option<&'static str>,
    label: String,
}

impl NextLabelCache {
    fn matches(
        &self,
        view_revision: u64,
        label_generation: u64,
        auto_enabled: bool,
        prepare_len: usize,
        played_len: usize,
        block_reason: Option<&'static str>,
    ) -> bool {
        self.view_revision == view_revision
            && self.label_generation == label_generation
            && self.auto_enabled == auto_enabled
            && self.prepare_len == prepare_len
            && self.played_len == played_len
            && self.block_reason == block_reason
    }
}

fn same_phase_structure(before: AutoDjPhase, after: AutoDjPhase) -> bool {
    match (before, after) {
        (
            AutoDjPhase::Transitioning {
                total_sec: before_total,
                source_deck: before_source,
                target_deck: before_target,
                ..
            },
            AutoDjPhase::Transitioning {
                total_sec: after_total,
                source_deck: after_source,
                target_deck: after_target,
                ..
            },
        ) => {
            before_total.to_bits() == after_total.to_bits()
                && before_source == after_source
                && before_target == after_target
        }
        (AutoDjPhase::Idle, AutoDjPhase::Idle)
        | (AutoDjPhase::Armed, AutoDjPhase::Armed)
        | (AutoDjPhase::Preloading, AutoDjPhase::Preloading) => true,
        _ => false,
    }
}

#[derive(Default)]
pub struct AutoDjEngine {
    pub config: AutoDjConfig,
    pub phase: AutoDjPhase,
    active_transition: Option<ActiveTransition>,
    preload: Option<PreloadState>,
    armed_next: Option<ArmedDeckNext>,
    pending_swap: Option<PendingSwap>,
    cleanup: Option<CleanupPending>,
    failed_preloads: HashSet<String>,
    label_generation: u64,
    next_label_cache: RefCell<Option<NextLabelCache>>,
    manual_takeover_released: bool,
    takeover_notice_secs: f32,
    auto_enabled_last: bool,
    last_visual: Option<AutoDjVisualState>,
}

impl AutoDjEngine {
    fn resting_phase(&self) -> AutoDjPhase {
        if self.config.mix_armed && !self.config.auto_enabled {
            AutoDjPhase::Armed
        } else {
            AutoDjPhase::Idle
        }
    }

    fn invalidate_label_cache(&mut self) {
        self.label_generation = self.label_generation.wrapping_add(1);
        self.next_label_cache.borrow_mut().take();
    }

    fn cached_next_label(&self) -> Option<String> {
        self.next_label_cache
            .borrow()
            .as_ref()
            .map(|cache| cache.label.clone())
    }

    /// Manual takeover: drops the pending macro and disables AUTO without writing any automated
    /// value back. Temporary EQ/FX/crossfader curve and the outgoing wash stay frozen where they
    /// are; a pending post-mute cleanup also loses its restoration record.
    pub fn disengage_manual_override(&mut self) {
        self.config.auto_enabled = false;
        self.phase = AutoDjPhase::Idle;
        self.active_transition = None;
        self.preload = None;
        self.armed_next = None;
        self.pending_swap = None;
        self.failed_preloads.clear();
        self.cleanup = None;
        self.manual_takeover_released = true;
        self.auto_enabled_last = false;
        self.invalidate_label_cache();
    }

    pub fn is_transitioning(&self) -> bool {
        self.active_transition.is_some() || matches!(self.phase, AutoDjPhase::Transitioning { .. })
    }

    pub fn clear_preload_for_deck(&mut self, deck: usize) {
        if self
            .pending_swap
            .as_ref()
            .is_some_and(|pending| pending.deck == deck)
        {
            self.pending_swap = None;
        }
        if self.preload.as_ref().is_some_and(|p| p.target_deck == deck) {
            self.preload = None;
            if self.phase == AutoDjPhase::Preloading {
                self.phase = self.resting_phase();
            }
            self.invalidate_label_cache();
        }
    }

    pub fn preloading_path(&self) -> Option<&Path> {
        self.preload
            .as_ref()
            .map(|preload| preload.candidate.path.as_path())
            .or_else(|| {
                self.pending_swap
                    .as_ref()
                    .map(|pending| pending.candidate.path.as_path())
            })
    }

    /// Concise status reason when AUTO is enabled but genuinely blocked from scheduling or
    /// firing a transition. Returns `None` when AUTO is off, actively transitioning/preloading,
    /// or armed and ready for the outro window.
    pub fn block_reason(&self, state: &State) -> Option<&'static str> {
        if !self.config.auto_enabled
            || self.active_transition.is_some()
            || self.armed_next.is_some()
            || self.pending_swap.is_some()
            || self.preload.is_some()
            || self.cleanup.is_some()
        {
            return None;
        }
        if state.params.get_bool(ParamId::SINGLE_DECK_MODE) {
            return Some("AUTO: 1-DECK MODE");
        }
        let source_deck = self.active_auto_deck(state);
        let target_deck = 1 - source_deck;
        if state.deck_source_live(source_deck) || state.deck_source_live(target_deck) {
            return Some("AUTO: LIVE INPUT");
        }
        if state.params.get_bool(ParamId::DECK_LOOPS[source_deck])
            || state.params.get_bool(ParamId::DECK_LOOP_ABS[source_deck])
        {
            return Some("AUTO: LOOP ACTIVE");
        }
        if state.engine.is_playing_deck(source_deck) && state.engine.is_playing_deck(target_deck) {
            return Some("AUTO: BOTH DECKS PLAYING");
        }
        if !state.engine.is_playing_deck(source_deck) {
            return Some("AUTO: DECK PAUSED");
        }
        if self.peek_next_candidate(state).is_none() {
            return Some("AUTO: NO NEXT TRACK");
        }
        None
    }

    /// Concise footer badge text when AUTO is blocked or preloading.
    pub fn footer_status(&self, state: &State) -> Option<(String, bool)> {
        if self.takeover_notice_secs > 0.0 && !(self.config.auto_enabled && !self.auto_enabled_last)
        {
            return Some(("AUTO: MANUAL TAKEOVER".to_owned(), true));
        }
        if let Some(reason) = self.block_reason(state) {
            return Some((reason.to_owned(), true));
        }
        if let Some(preload) = self.preload.as_ref() {
            let title = normalize_title(&preload.candidate.title, &preload.candidate.path);
            let prefix = if preload.trigger_immediately {
                "NEXT: PRELOADING"
            } else {
                "AUTO: PRELOADING"
            };
            return Some((format!("{prefix} {title}"), false));
        }
        None
    }

    fn active_deck_keys(&self, state: &State) -> HashSet<String> {
        state.deck_track_paths[self.active_auto_deck(state)]
            .iter()
            .map(|path| path_cache_key(path))
            .collect()
    }

    fn peek_next_candidate(&self, state: &State) -> Option<CandidateInfo> {
        if state.library.prepare.is_empty()
            && state.library_view_cache.rows.is_empty()
            && state.library.entries.is_empty()
        {
            return None;
        }
        let active_keys = self.active_deck_keys(state);
        let mut prepare = state.library.prepare.clone();
        let candidate = select_candidate(
            &mut prepare,
            false,
            |path| prepare_meta(state, path),
            queue_rows(state, self.active_auto_deck(state)),
            &active_keys,
            &self.failed_preloads,
        );
        if candidate.is_some() {
            return candidate;
        }
        if state.library_selection == crate::track_meta::LibrarySidebarSelection::Prepare
            || state.library_view_cache.rows.is_empty()
        {
            let mut empty = Vec::new();
            return select_candidate(
                &mut empty,
                false,
                |path| prepare_meta(state, path),
                fallback_library_rows(state, &active_keys),
                &active_keys,
                &self.failed_preloads,
            );
        }
        None
    }

    pub(crate) fn take_deck_path(&mut self, state: &mut State) -> Option<PathBuf> {
        self.take_next_candidate(state)
            .map(|candidate| candidate.path)
    }
    fn take_next_candidate(&mut self, state: &mut State) -> Option<CandidateInfo> {
        let active_keys = self.active_deck_keys(state);
        let mut prepare = std::mem::take(&mut state.library.prepare);
        let before = prepare.len();
        let mut candidate = select_candidate(
            &mut prepare,
            true,
            |path| prepare_meta(state, path),
            queue_rows(state, self.active_auto_deck(state)),
            &active_keys,
            &self.failed_preloads,
        );
        state.library.prepare = prepare;
        if before != state.library.prepare.len() {
            state.library.invalidate_indexes();
            self.invalidate_label_cache();
            state.save_crate();
        }
        if candidate.is_none()
            && (state.library_selection == crate::track_meta::LibrarySidebarSelection::Prepare
                || state.library_view_cache.rows.is_empty())
        {
            let mut empty = Vec::new();
            candidate = select_candidate(
                &mut empty,
                false,
                |path| prepare_meta(state, path),
                fallback_library_rows(state, &active_keys),
                &active_keys,
                &self.failed_preloads,
            );
        }
        candidate
    }

    /// Chooses the outgoing deck for AUTO. A single playing deck wins; when both play the
    /// crossfader side decides; with neither playing, the only loaded deck or parked side wins.
    fn active_auto_deck(&self, state: &State) -> usize {
        let crossfader = state.params.get(ParamId::CROSSFADER);
        let playing = [
            state.engine.is_playing_deck(0),
            state.engine.is_playing_deck(1),
        ];
        let loaded = [
            state.engine.duration_deck_seconds(0) > 0.0,
            state.engine.duration_deck_seconds(1) > 0.0,
        ];
        match (playing[0], playing[1]) {
            (true, false) => 0,
            (false, true) => 1,
            (true, true) => usize::from(crossfader >= 0.0),
            (false, false) => match (loaded[0], loaded[1]) {
                (true, false) => 0,
                (false, true) => 1,
                _ => usize::from(crossfader > 0.0),
            },
        }
    }

    fn begin_transition(
        &mut self,
        state: &mut State,
        source_deck: usize,
        target_deck: usize,
        candidate: Option<CandidateInfo>,
    ) {
        let style = self.config.style;
        let length = self.config.length;
        let source_pitch = state.params.get(ParamId::DECK_PITCHES[source_deck]);
        let source_position = state.engine.position_deck_seconds(source_deck);
        let (total_sec, swap_fraction) = {
            let analysis = state.deck_analysis(source_deck);
            let total = transition_total_seconds(style, length, analysis, source_pitch);
            let swap = if style == TransitionStyle::BassSwap {
                bass_swap_swap_fraction(analysis, source_position, source_pitch, total)
            } else {
                0.5
            };
            (total, swap)
        };

        // Match the paused target's pitch before it is started/audible.
        apply_pitch_match(state, source_deck, target_deck, self.config.bpm_window);

        self.armed_next = None;
        self.manual_takeover_released = false;
        self.takeover_notice_secs = 0.0;

        // Clear any stale frozen deck wash from an earlier manual takeover before this new
        // automation takes ownership of the temporary FX.
        state.engine.set_transition_highpass(0, 0.0);
        state.engine.set_transition_highpass(1, 0.0);

        let mut runtime = MacroRuntime::start(
            &state.params,
            style,
            source_deck,
            target_deck,
            total_sec,
            swap_fraction,
        );
        let wash = runtime.apply(&state.params, 0.0);
        if let Some(hz) = wash {
            state.engine.set_transition_highpass(source_deck, hz);
        }

        state.engine.play_deck(target_deck);
        state.sound_preset_active = None;
        state.deck_playing[target_deck] = true;
        for deck in [source_deck, target_deck] {
            if let Some(path) = state.deck_track_paths[deck].clone() {
                state.library.mark_played(&path);
            }
        }

        state.rebuild_library_cache();
        let total_sec = runtime.total_sec;
        self.preload = None;
        self.active_transition = Some(ActiveTransition { runtime, candidate });
        self.phase = AutoDjPhase::Transitioning {
            elapsed_sec: 0.0,
            total_sec,
            source_deck,
            target_deck,
        };
        self.invalidate_label_cache();
    }

    /// MIX armed A/B trigger. Only valid while MIX is armed and for target Deck A (0) or B (1).
    pub fn trigger(&mut self, state: &mut State, target: usize) {
        if !self.config.mix_armed || target > 1 || state.params.get_bool(ParamId::SINGLE_DECK_MODE)
        {
            return;
        }
        if self.active_transition.is_some()
            || matches!(self.phase, AutoDjPhase::Transitioning { .. })
            || self.cleanup.is_some()
        {
            return;
        }
        let target_deck = target;
        let source_deck = 1 - target_deck;
        if state.engine.deck_loading(source_deck)
            || state.engine.deck_loading(target_deck)
            || state.deck_loading[source_deck]
            || state.deck_loading[target_deck]
        {
            return;
        }
        if state.deck_source_live(source_deck)
            || state.deck_source_live(target_deck)
            || state.engine.duration_deck_seconds(source_deck) <= 0.0
            || state.engine.duration_deck_seconds(target_deck) <= 0.0
        {
            return;
        }
        let candidate = self
            .preload
            .take()
            .filter(|preload| preload.target_deck == target_deck)
            .map(|preload| preload.candidate);
        self.begin_transition(state, source_deck, target_deck, candidate);
    }

    fn advance_transition(&mut self, state: &mut State, elapsed: f32) -> bool {
        let Some(active) = self.active_transition.as_ref() else {
            return false;
        };
        let source_deck = active.runtime.source_deck;
        let target_deck = active.runtime.target_deck;
        let total_sec = active.runtime.total_sec;
        let previous_elapsed = match self.phase {
            AutoDjPhase::Transitioning {
                elapsed_sec,
                source_deck: phase_source,
                target_deck: phase_target,
                ..
            } if phase_source == source_deck && phase_target == target_deck => elapsed_sec,
            _ => 0.0,
        };
        let elapsed = if elapsed.is_finite() && elapsed > 0.0 {
            elapsed
        } else {
            0.0
        };
        let elapsed_sec = (previous_elapsed + elapsed).min(total_sec);
        let progress = if total_sec > 0.0 {
            (elapsed_sec / total_sec).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let wash = {
            let active = self.active_transition.as_mut().expect("active transition");
            active.runtime.apply(&state.params, progress)
        };
        if let Some(hz) = wash {
            state.engine.set_transition_highpass(source_deck, hz);
        }
        if progress >= 1.0 {
            let active = self.active_transition.take().expect("active transition");
            let wash_deck = active.runtime.wash_deck();
            let saved = active.runtime.saved;
            self.cleanup = Some(CleanupPending {
                source_deck,
                restore: CleanupRestore { saved, wash_deck },
            });
            self.phase = self.resting_phase();
            self.invalidate_label_cache();
            return true;
        }
        self.phase = AutoDjPhase::Transitioning {
            elapsed_sec,
            total_sec,
            source_deck,
            target_deck,
        };
        false
    }

    fn process_cleanup(&mut self, state: &mut State) -> bool {
        let Some(cleanup) = self.cleanup.as_ref() else {
            return false;
        };
        let source_deck = cleanup.source_deck;
        if !cleanup_allowed(
            state.engine.fader_muted(source_deck),
            state.engine.rendered_seconds(),
        ) {
            return false;
        }
        let cleanup = self.cleanup.take().expect("cleanup pending");
        state.engine.pause_deck(cleanup.source_deck);
        state.deck_playing[cleanup.source_deck] = false;
        if let Some(deck) = cleanup.restore.wash_deck {
            state.engine.set_transition_highpass(deck, 0.0);
        }
        cleanup.restore.saved.restore(&state.params);
        self.invalidate_label_cache();
        true
    }

    /// Immediate NEXT trigger: transitions right now to the next track in PREPARE (FIFO) or the
    /// active library view using the selected MIX style, length and BPM window. If the track is
    /// already preloaded on the opposite deck it fires immediately; otherwise it starts an async
    /// preload onto the opposite deck and fires the instant decode completes.
    pub fn trigger_next_now(&mut self, state: &mut State) -> bool {
        if state.params.get_bool(ParamId::SINGLE_DECK_MODE) {
            state.status = "NEXT: 1-DECK MODE".into();
            return false;
        }
        if self.active_transition.is_some()
            || matches!(self.phase, AutoDjPhase::Transitioning { .. })
            || self.cleanup.is_some()
        {
            return false;
        }
        self.armed_next = None;
        self.manual_takeover_released = false;
        self.takeover_notice_secs = 0.0;
        let source_deck = self.active_auto_deck(state);
        let target_deck = 1 - source_deck;
        if state.deck_source_live(source_deck) || state.deck_source_live(target_deck) {
            state.status = "NEXT: LIVE INPUT".into();
            return false;
        }
        if state.engine.is_playing_deck(target_deck) {
            state.status = "NEXT: BOTH DECKS PLAYING".into();
            return false;
        }
        if state.engine.duration_deck_seconds(source_deck) <= 0.0 {
            state.status = "NEXT: NO SOURCE TRACK".into();
            return false;
        }

        if let Some(mut preload) = self.preload.take()
            && preload.target_deck == target_deck
        {
            let path_matches = state.deck_load_request_id[preload.target_deck]
                == preload.request_id
                && state.deck_track_paths[preload.target_deck].as_deref()
                    == Some(preload.candidate.path.as_path());
            match preload_status(
                preload.start_generation,
                state.engine.deck_load_generation(preload.target_deck),
                state.engine.deck_loading(preload.target_deck),
                path_matches,
            ) {
                PreloadStatus::Ready => {
                    state.deck_loading[preload.target_deck] = false;
                    self.begin_transition(state, source_deck, target_deck, Some(preload.candidate));
                    return true;
                }
                PreloadStatus::Loading => {
                    preload.source_deck = source_deck;
                    preload.trigger_immediately = true;
                    self.preload = Some(preload);
                    self.phase = AutoDjPhase::Preloading;
                    self.invalidate_label_cache();
                    return true;
                }
                PreloadStatus::Failed => {
                    self.failed_preloads
                        .insert(path_cache_key(&preload.candidate.path));
                }
            }
        }

        let Some(candidate) = self.take_next_candidate(state) else {
            state.status = "NEXT: NO NEXT TRACK".into();
            self.phase = self.resting_phase();
            self.invalidate_label_cache();
            return false;
        };

        let already_loaded = !state.engine.deck_loading(target_deck)
            && !state.deck_loading[target_deck]
            && state.engine.duration_deck_seconds(target_deck) > 0.0
            && state.deck_track_paths[target_deck].as_deref() == Some(candidate.path.as_path());
        if already_loaded {
            self.begin_transition(state, source_deck, target_deck, Some(candidate));
            return true;
        }

        let start_generation = state.engine.deck_load_generation(target_deck);
        let path = candidate.path.clone();
        state.load_track_internal(target_deck, path);
        self.preload = Some(PreloadState {
            candidate,
            source_deck,
            target_deck,
            start_generation,
            request_id: state.deck_load_request_id[target_deck],
            ready_notified: false,
            trigger_immediately: true,
        });
        self.phase = AutoDjPhase::Preloading;
        self.invalidate_label_cache();
        true
    }

    fn advance_preload(&mut self, state: &mut State) -> Option<bool> {
        let mut preload = self.preload.take()?;
        let path_matches = state.deck_load_request_id[preload.target_deck] == preload.request_id
            && state.deck_track_paths[preload.target_deck].as_deref()
                == Some(preload.candidate.path.as_path());
        let status = preload_status(
            preload.start_generation,
            state.engine.deck_load_generation(preload.target_deck),
            state.engine.deck_loading(preload.target_deck),
            path_matches,
        );
        match status {
            PreloadStatus::Loading => {
                self.preload = Some(preload);
                self.phase = AutoDjPhase::Preloading;
                Some(false)
            }
            PreloadStatus::Failed => {
                self.failed_preloads
                    .insert(path_cache_key(&preload.candidate.path));
                self.phase = self.resting_phase();
                self.invalidate_label_cache();
                Some(true)
            }
            PreloadStatus::Ready => {
                state.deck_loading[preload.target_deck] = false;
                let ready_changed = !preload.ready_notified;
                preload.ready_notified = true;
                let source_deck = preload.source_deck;
                let source_pitch = state.params.get(ParamId::DECK_PITCHES[source_deck]);
                let total_sec = {
                    let analysis = state.deck_analysis(source_deck);
                    transition_total_seconds(
                        self.config.style,
                        self.config.length,
                        analysis,
                        source_pitch,
                    )
                };
                let duration = state.engine.duration_deck_seconds(source_deck);
                let position = state.engine.position_deck_seconds(source_deck);
                let rate = (1.0 + f64::from(source_pitch) / 100.0).max(0.25);
                let remaining = (duration - position).max(0.0) / rate;
                let trigger_now = preload.trigger_immediately
                    || (duration > 0.0
                        && remaining
                            <= f64::from(total_sec) + f64::from(AUTO_OUTRO_BUFFER_SECONDS));
                if trigger_now {
                    let source_deck = preload.source_deck;
                    let target_deck = preload.target_deck;
                    let candidate = preload.candidate;
                    self.begin_transition(state, source_deck, target_deck, Some(candidate));
                    return Some(true);
                }
                self.preload = Some(preload);
                self.phase = AutoDjPhase::Preloading;
                Some(ready_changed)
            }
        }
    }

    fn run_auto(&mut self, state: &mut State, ended: [bool; 2]) -> bool {
        if self.cleanup.is_some() {
            self.phase = self.resting_phase();
            return false;
        }
        if let Some(changed) = self.advance_preload(state) {
            return changed;
        }

        let source_deck = self.active_auto_deck(state);
        let target_deck = 1 - source_deck;
        if state.engine.deck_loading(target_deck) || state.deck_loading[target_deck] {
            self.phase = AutoDjPhase::Preloading;
            return false;
        }
        if state.deck_source_live(source_deck) || state.deck_source_live(target_deck) {
            self.phase = self.resting_phase();
            return false;
        }
        let duration = state.engine.duration_deck_seconds(source_deck);
        let position = state.engine.position_deck_seconds(source_deck);
        let pitch = state.params.get(ParamId::DECK_PITCHES[source_deck]);
        let rate = (1.0 + f64::from(pitch) / 100.0).max(0.25);
        let remaining = (duration - position).max(0.0) / rate;
        let total = transition_total_seconds(
            self.config.style,
            self.config.length,
            state.deck_analysis(source_deck),
            pitch,
        );
        let source_ended = ended[source_deck];
        if (!state.engine.is_playing_deck(source_deck) && !source_ended)
            || state.engine.is_playing_deck(target_deck)
            || state.deck_loading[source_deck]
            || duration <= 0.0
            || state.params.get_bool(ParamId::DECK_LOOPS[source_deck])
            || state.params.get_bool(ParamId::DECK_LOOP_ABS[source_deck])
            || (!source_ended
                && remaining > f64::from(total + AUTO_OUTRO_BUFFER_SECONDS) + PRELOAD_LEAD_SECONDS)
        {
            self.phase = self.resting_phase();
            return false;
        }
        let Some(candidate) = self.take_next_candidate(state) else {
            state.status = "AUTO: NO NEXT TRACK".into();
            self.phase = self.resting_phase();
            self.invalidate_label_cache();
            return true;
        };
        let already_loaded = !state.engine.deck_loading(target_deck)
            && !state.deck_loading[target_deck]
            && state.engine.duration_deck_seconds(target_deck) > 0.0
            && state.deck_track_paths[target_deck].as_deref() == Some(candidate.path.as_path());
        if already_loaded {
            if source_ended || remaining <= f64::from(total) + f64::from(AUTO_OUTRO_BUFFER_SECONDS)
            {
                self.begin_transition(state, source_deck, target_deck, Some(candidate));
                return true;
            }
            let current_generation = state.engine.deck_load_generation(target_deck);
            self.preload = Some(PreloadState {
                candidate,
                source_deck,
                target_deck,
                start_generation: current_generation.wrapping_sub(1),
                request_id: state.deck_load_request_id[target_deck],
                ready_notified: true,
                trigger_immediately: false,
            });
            self.phase = AutoDjPhase::Preloading;
            self.invalidate_label_cache();
            return true;
        }
        let start_generation = state.engine.deck_load_generation(target_deck);
        let path = candidate.path.clone();
        state.load_track_internal(target_deck, path);
        self.preload = Some(PreloadState {
            candidate,
            source_deck,
            target_deck,
            start_generation,
            request_id: state.deck_load_request_id[target_deck],
            ready_notified: false,
            trigger_immediately: source_ended,
        });
        self.phase = AutoDjPhase::Preloading;
        self.invalidate_label_cache();
        true
    }

    /// Advances the unified AUTO/MIX executor. `elapsed` is rendered audio seconds from the
    /// State poll; invalid or negative values are treated as no time passing. Returns true only
    /// for structural changes (phase, NEXT label, queue or auto/preload state), never for
    /// transition motion alone.
    #[cfg(test)]
    pub fn tick(&mut self, state: &mut State, elapsed: f32) -> bool {
        self.tick_with_ended(state, elapsed, [false, false])
    }

    pub fn tick_with_ended(&mut self, state: &mut State, elapsed: f32, ended: [bool; 2]) -> bool {
        let previous_label = self
            .cached_next_label()
            .unwrap_or_else(|| self.next_label(state));
        let phase_before = self.phase;
        let auto_before = self.config.auto_enabled;
        let prepare_before = state.library.prepare.len();
        let mut changed = false;

        if self.takeover_notice_secs > 0.0 {
            let dt = if elapsed.is_finite() && elapsed > 0.0 {
                elapsed
            } else {
                0.0
            };
            if dt > 0.0 {
                let before = self.takeover_notice_secs;
                self.takeover_notice_secs = (self.takeover_notice_secs - dt).max(0.0);
                if before > 0.0 && self.takeover_notice_secs <= 0.0 {
                    changed = true;
                }
            }
        }
        if self.config.auto_enabled && !self.auto_enabled_last {
            if self.manual_takeover_released || self.takeover_notice_secs > 0.0 {
                changed = true;
            }
            self.manual_takeover_released = false;
            self.takeover_notice_secs = 0.0;
        }
        self.auto_enabled_last = self.config.auto_enabled;

        changed |= self.process_cleanup(state);
        if self.pending_swap.is_some() {
            changed |= self.process_pending_swap(state);
        }
        if (!self.config.auto_enabled || state.params.get_bool(ParamId::SINGLE_DECK_MODE))
            && self.armed_next.is_some()
        {
            changed |= self.cancel_armed_next();
        }
        if self.active_transition.is_some() {
            changed |= self.advance_transition(state, elapsed);
        } else if self.config.auto_enabled && !state.params.get_bool(ParamId::SINGLE_DECK_MODE) {
            if self.armed_next.is_some() {
                changed |= self.advance_armed_next(state, elapsed);
            } else {
                changed |= self.run_auto(state, ended);
            }
        } else if self
            .preload
            .as_ref()
            .is_some_and(|preload| preload.trigger_immediately)
            && !state.params.get_bool(ParamId::SINGLE_DECK_MODE)
        {
            if let Some(preload_changed) = self.advance_preload(state) {
                changed |= preload_changed;
            }
        } else {
            let phase = if self.config.mix_armed {
                AutoDjPhase::Armed
            } else {
                AutoDjPhase::Idle
            };
            if self.phase != phase {
                self.phase = phase;
                changed = true;
            }
        }
        changed |= !same_phase_structure(phase_before, self.phase);
        changed |= auto_before != self.config.auto_enabled;
        changed |= prepare_before != state.library.prepare.len();
        let current_label = self.next_label(state);
        changed |= current_label != previous_label;
        let visual_after = self.visual_state(state);
        if let Some(previous_visual) = self.last_visual {
            changed |= previous_visual != visual_after;
        }
        self.last_visual = Some(visual_after);
        changed
    }

    pub fn next_label(&self, state: &crate::State) -> String {
        let view_revision = state.library_view_revision;
        let auto_enabled = self.config.auto_enabled;
        let prepare_len = state.library.prepare.len();
        let played_len = state.library.played_tracks.len();
        let block_reason = self.block_reason(state);
        let cached = self
            .next_label_cache
            .borrow()
            .as_ref()
            .filter(|cache| {
                cache.matches(
                    view_revision,
                    self.label_generation,
                    auto_enabled,
                    prepare_len,
                    played_len,
                    block_reason,
                )
            })
            .map(|cache| cache.label.clone());
        if let Some(label) = cached {
            return label;
        }
        let label = self.compute_next_label(state, block_reason);
        *self.next_label_cache.borrow_mut() = Some(NextLabelCache {
            view_revision,
            label_generation: self.label_generation,
            auto_enabled,
            prepare_len,
            played_len,
            block_reason,
            label: label.clone(),
        });
        label
    }

    fn compute_next_label(
        &self,
        state: &crate::State,
        block_reason: Option<&'static str>,
    ) -> String {
        if let Some(reason) = block_reason {
            return reason.to_owned();
        }
        if !self.config.auto_enabled {
            return "NEXT: IDLE".into();
        }
        let candidate = self
            .preload
            .as_ref()
            .map(|p| p.candidate.clone())
            .or_else(|| {
                self.active_transition
                    .as_ref()
                    .and_then(|a| a.candidate.clone())
            })
            .or_else(|| self.peek_next_candidate(state));
        let Some(candidate) = candidate else {
            return "NEXT: IDLE".into();
        };
        let label = format_next_label(&candidate);
        if candidate.origin == CandidateOrigin::Prepare {
            return label;
        }
        use crate::track_meta::LibrarySidebarSelection::*;
        let scope = match &state.library_selection {
            AllTracks | Prepare => "ALL TRACKS".to_owned(),
            CustomCrate(name) => name.clone(),
            Folder(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            ImportedCrate { crate_id, .. } => state
                .library_imported_items()
                .into_iter()
                .find(|item| item.selection == state.library_selection)
                .map_or_else(|| crate_id.clone(), |item| item.label),
        };
        format!("{label} ({scope})")
    }

    /// Clears an armed quantized `NEXT` without firing; an already-started preload stays alive
    /// as an ordinary paused preload for AUTO to use later.
    fn cancel_armed_next(&mut self) -> bool {
        let Some(armed) = self.armed_next.take() else {
            return false;
        };
        if let Some(preload) = self.preload.as_mut()
            && preload.target_deck == armed.target_deck
        {
            preload.trigger_immediately = false;
            preload.ready_notified = false;
        }
        self.phase = self.resting_phase();
        self.invalidate_label_cache();
        true
    }

    fn process_pending_swap(&mut self, state: &mut State) -> bool {
        let Some(pending) = self.pending_swap.as_ref() else {
            return false;
        };
        let deck = pending.deck;
        if state.engine.deck_loading(deck) {
            return false;
        }
        state.deck_loading[deck] = false;
        let pending = self.pending_swap.take().expect("pending swap");
        let candidate = pending.candidate;
        self.start_preload(state, pending.source_deck, deck, candidate, false);
        self.phase = if state.engine.deck_loading(deck)
            || state.deck_loading[deck]
            || self.config.auto_enabled
        {
            AutoDjPhase::Preloading
        } else {
            self.resting_phase()
        };
        self.invalidate_label_cache();
        true
    }

    fn start_preload(
        &mut self,
        state: &mut State,
        source_deck: usize,
        target_deck: usize,
        candidate: CandidateInfo,
        trigger_immediately: bool,
    ) {
        let start_generation = state.engine.deck_load_generation(target_deck);
        let path = candidate.path.clone();
        state.load_track_internal(target_deck, path);
        self.preload = Some(PreloadState {
            candidate,
            source_deck,
            target_deck,
            start_generation,
            request_id: state.deck_load_request_id[target_deck],
            ready_notified: false,
            trigger_immediately,
        });
    }

    /// Arms a quantized `NEXT` from `source_deck` into `target_deck`, loading the next eligible
    /// queued/library track when the target is empty or its preload failed.
    fn arm_deck_next(
        &mut self,
        state: &mut State,
        source_deck: usize,
        target_deck: usize,
        button_deck: DeckId,
    ) -> bool {
        let mut failed_preload = false;
        if let Some(preload) = self.preload.as_mut()
            && preload.target_deck == target_deck
        {
            match preload_progress_status(state, preload) {
                PreloadStatus::Loading => {
                    preload.source_deck = source_deck;
                    preload.trigger_immediately = true;
                }
                PreloadStatus::Ready => {
                    state.deck_loading[target_deck] = false;
                    preload.ready_notified = true;
                    preload.source_deck = source_deck;
                    preload.trigger_immediately = true;
                }
                PreloadStatus::Failed => {
                    let path = preload.candidate.path.clone();
                    self.failed_preloads.insert(path_cache_key(&path));
                    self.preload = None;
                    failed_preload = true;
                }
            }
        }
        let has_target_preload = self
            .preload
            .as_ref()
            .is_some_and(|preload| preload.target_deck == target_deck);
        let loading_target =
            state.engine.deck_loading(target_deck) || state.deck_loading[target_deck];
        let ready_loaded = !failed_preload
            && !loading_target
            && state.engine.duration_deck_seconds(target_deck) > 0.0;
        if !has_target_preload && !loading_target && !ready_loaded {
            let Some(candidate) = self.take_next_candidate(state) else {
                state.status = "NEXT: NO NEXT TRACK".into();
                self.phase = self.resting_phase();
                self.invalidate_label_cache();
                return false;
            };
            self.start_preload(state, source_deck, target_deck, candidate, true);
        }

        let clock = state.clock_frame();
        let last_bar_phase = clock.deck_phase_available[source_deck]
            .then(|| clock.deck_bar_phase[source_deck].clamp(0.0, 0.9999));
        let max_wait_sec = rendered_beat_bar_seconds(state, source_deck)
            .map(|(_, bar)| bar)
            .filter(|bar| bar.is_finite() && *bar > 0.0)
            .unwrap_or(FALLBACK_BAR_SECONDS);
        let decoding = self.preload.as_ref().is_some_and(|preload| {
            preload.target_deck == target_deck
                && preload_progress_status(state, preload) == PreloadStatus::Loading
        }) || state.engine.deck_loading(target_deck)
            || state.deck_loading[target_deck];
        self.armed_next = Some(ArmedDeckNext {
            source_deck,
            target_deck,
            button_deck,
            last_bar_phase,
            downbeat_passed: false,
            waited_sec: 0.0,
            max_wait_sec,
        });
        self.phase = if decoding {
            AutoDjPhase::Preloading
        } else {
            AutoDjPhase::Armed
        };
        self.manual_takeover_released = false;
        self.takeover_notice_secs = 0.0;
        self.invalidate_label_cache();
        let has_bpm = state
            .deck_analysis(source_deck)
            .and_then(analysis_bpm)
            .is_some();
        if !decoding && !clock.deck_phase_available[source_deck] && !has_bpm {
            self.advance_armed_next(state, 0.0);
        }
        true
    }

    /// Advances an armed quantized `NEXT`: retries failed preloads, waits for decode completion
    /// and the next source 1-bar downbeat (or fires immediately when no BPM/phase exists).
    fn advance_armed_next(&mut self, state: &mut State, elapsed: f32) -> bool {
        let Some(mut armed) = self.armed_next.take() else {
            return false;
        };
        let source_deck = armed.source_deck;
        let target_deck = armed.target_deck;
        if state.params.get_bool(ParamId::SINGLE_DECK_MODE)
            || state.deck_source_live(source_deck)
            || state.deck_source_live(target_deck)
            || self.active_transition.is_some()
            || matches!(self.phase, AutoDjPhase::Transitioning { .. })
            || self.cleanup.is_some()
        {
            if let Some(preload) = self.preload.as_mut()
                && preload.target_deck == target_deck
            {
                preload.trigger_immediately = false;
            }
            self.phase = self.resting_phase();
            self.invalidate_label_cache();
            return true;
        }

        let mut changed = false;
        if elapsed.is_finite() && elapsed > 0.0 {
            armed.waited_sec = (armed.waited_sec + elapsed).min(1.0e9);
        }

        let mut target_ready = false;
        let mut target_decoding = false;
        let mut failed_preload = false;
        if let Some(preload) = self.preload.as_ref()
            && preload.target_deck == target_deck
        {
            match preload_progress_status(state, preload) {
                PreloadStatus::Loading => {
                    target_decoding = true;
                }
                PreloadStatus::Ready => {
                    target_ready = true;
                }
                PreloadStatus::Failed => {
                    failed_preload = true;
                }
            }
        }
        if failed_preload {
            if let Some(preload) = self.preload.take() {
                self.failed_preloads
                    .insert(path_cache_key(&preload.candidate.path));
            }
            changed = true;
        }
        if target_ready
            && let Some(preload) = self.preload.as_mut()
            && preload.target_deck == target_deck
        {
            state.deck_loading[target_deck] = false;
            if !preload.ready_notified {
                preload.ready_notified = true;
                changed = true;
            }
        }
        let has_target_preload = self
            .preload
            .as_ref()
            .is_some_and(|preload| preload.target_deck == target_deck);
        if !target_ready && !has_target_preload {
            let loading_target =
                state.engine.deck_loading(target_deck) || state.deck_loading[target_deck];
            if loading_target {
                target_decoding = true;
            } else if !failed_preload && state.engine.duration_deck_seconds(target_deck) > 0.0 {
                target_ready = true;
            } else {
                let Some(candidate) = self.take_next_candidate(state) else {
                    state.status = "NEXT: NO NEXT TRACK".into();
                    self.phase = self.resting_phase();
                    self.invalidate_label_cache();
                    return true;
                };
                self.start_preload(state, source_deck, target_deck, candidate, true);
                target_decoding = true;
                changed = true;
            }
        }

        let clock = state.clock_frame();
        let phase_available = clock.deck_phase_available[source_deck];
        let has_bpm = state
            .deck_analysis(source_deck)
            .and_then(analysis_bpm)
            .is_some();
        let zero_quantize = !phase_available && !has_bpm;
        let mut downbeat_now = false;
        if phase_available {
            let current = clock.deck_bar_phase[source_deck].clamp(0.0, 0.9999);
            let wrapped = armed
                .last_bar_phase
                .is_some_and(|previous| current < previous);
            let in_window = current <= DOWNBEAT_WINDOW_PHASE;
            armed.last_bar_phase = Some(current);
            downbeat_now = wrapped || in_window;
        }
        if zero_quantize || armed.waited_sec >= armed.max_wait_sec {
            downbeat_now = true;
        }
        if downbeat_now {
            armed.downbeat_passed = true;
        }

        if target_ready && (downbeat_now || armed.downbeat_passed || zero_quantize) {
            let candidate = match self.preload.take() {
                Some(preload) if preload.target_deck == target_deck => Some(preload.candidate),
                Some(preload) => {
                    self.preload = Some(preload);
                    loaded_candidate(state, target_deck)
                }
                None => loaded_candidate(state, target_deck),
            };
            self.armed_next = None;
            self.begin_transition(state, source_deck, target_deck, candidate);
            return true;
        }

        let new_phase = if target_decoding {
            AutoDjPhase::Preloading
        } else {
            AutoDjPhase::Armed
        };
        if self.phase != new_phase {
            self.phase = new_phase;
            changed = true;
        }
        self.armed_next = Some(armed);
        if changed {
            self.invalidate_label_cache();
        }
        changed
    }

    /// Read-only visual telemetry for the deck `NEXT` buttons, header countdown,
    /// overview waveform mix-out marker, crossfader auto-control, and queue badge.
    pub fn visual_state(&self, state: &crate::State) -> AutoDjVisualState {
        let mut visual = AutoDjVisualState::default();
        let transition = self.transition_decks();
        let live_source =
            transition.map_or_else(|| self.active_auto_deck(state), |(source, _)| source);
        let armed_decoding = self.armed_next.as_ref().is_some_and(|armed| {
            self.preload.as_ref().is_some_and(|preload| {
                preload.target_deck == armed.target_deck
                    && preload_progress_status(state, preload) == PreloadStatus::Loading
            }) || state.engine.deck_loading(armed.target_deck)
                || state.deck_loading[armed.target_deck]
        });

        if let Some((source_deck, target_deck)) = transition {
            visual.deck_next[source_deck] = NextArmState::Mixing;
            visual.deck_next[target_deck] = NextArmState::Mixing;
        } else if let Some(armed) = self.armed_next.as_ref() {
            let arm_state = if armed_decoding {
                NextArmState::Decoding
            } else {
                NextArmState::ArmedWaitingDownbeat
            };
            visual.deck_next[armed.button_deck] = arm_state;
            visual.deck_next[armed.source_deck] = arm_state;
            visual.deck_next[armed.target_deck] = arm_state;
        }

        let clock = state.clock_frame();
        if let Some(armed) = self.armed_next.as_ref()
            && !armed_decoding
            && clock.deck_phase_available[armed.source_deck]
        {
            let bar_phase = clock.deck_bar_phase[armed.source_deck].clamp(0.0, 0.9999);
            let beat = 4u8
                .saturating_sub((bar_phase * 4.0).floor() as u8)
                .clamp(1, 4);
            visual.countdown_beat = Some(beat);
        }

        let single_deck = state.params.get_bool(ParamId::SINGLE_DECK_MODE);
        let duration = state.engine.duration_deck_seconds(live_source);
        let marker_allowed = self.config.auto_enabled
            && !single_deck
            && transition.is_none()
            && duration > 0.0
            && !state.deck_source_live(live_source);
        if marker_allowed {
            let pitch = state.params.get(ParamId::DECK_PITCHES[live_source]);
            let total_sec = transition_total_seconds(
                self.config.style,
                self.config.length,
                state.deck_analysis(live_source),
                pitch,
            );
            let rate = (1.0 + f64::from(pitch) / 100.0).max(0.25);
            let mix_out_track_sec = (duration
                - f64::from(total_sec + AUTO_OUTRO_BUFFER_SECONDS) * rate)
                .clamp(0.0, duration);
            let position = (mix_out_track_sec / duration).clamp(0.0, 1.0) as f32;
            visual.mix_out = Some(MixOutMarker {
                deck: live_source,
                position,
            });
            if visual.countdown_beat.is_none()
                && let Some((beat_sec, bar_sec)) = rendered_beat_bar_seconds(state, live_source)
            {
                let track_position = state.engine.position_deck_seconds(live_source);
                let remaining_track = (mix_out_track_sec - track_position).max(0.0);
                let remaining_rendered = remaining_track / rate;
                if remaining_rendered > 0.0 && remaining_rendered <= f64::from(bar_sec) {
                    let beats_left = (remaining_rendered / f64::from(beat_sec))
                        .ceil()
                        .clamp(1.0, 4.0) as u8;
                    visual.countdown_beat = Some(beats_left);
                }
            }
        }

        let reenabled_auto = self.config.auto_enabled && !self.auto_enabled_last;
        let manual_released = self.manual_takeover_released && !reenabled_auto;
        let auto_owns = self.active_transition.is_some()
            || (self.config.auto_enabled && !manual_released && !single_deck);
        visual.auto_owns_crossfader = auto_owns;
        visual.sweep_direction = if let Some((_, target_deck)) = transition {
            Some(if target_deck == 1 {
                CrossfadeDirection::AToB
            } else {
                CrossfadeDirection::BToA
            })
        } else if auto_owns {
            let active_deck = self.active_auto_deck(state);
            Some(if active_deck == 0 {
                CrossfadeDirection::AToB
            } else {
                CrossfadeDirection::BToA
            })
        } else {
            None
        };

        if let Some(preload) = self.preload.as_ref()
            && preload_progress_status(state, preload) == PreloadStatus::Ready
        {
            visual.up_next_deck = Some(preload.target_deck);
        }

        let standby_deck = transition
            .map(|(_, target)| target)
            .unwrap_or_else(|| 1 - self.active_auto_deck(state));
        let mut badge = QueuePreloadBadge::Next;
        if let Some(preload) = self.preload.as_ref() {
            let matches_top = state.library.prepare.first().is_some_and(|path| {
                path_cache_key(path) == path_cache_key(&preload.candidate.path)
            });
            let auto_next_active = self.config.auto_enabled
                || self.armed_next.is_some()
                || preload.trigger_immediately;
            if matches_top || auto_next_active {
                match preload_progress_status(state, preload) {
                    PreloadStatus::Loading => badge = QueuePreloadBadge::Loading,
                    PreloadStatus::Ready => {
                        badge = QueuePreloadBadge::Ready(preload.target_deck);
                    }
                    PreloadStatus::Failed => {}
                }
            }
        }
        if badge == QueuePreloadBadge::Next && self.pending_swap.is_some() {
            badge = QueuePreloadBadge::Loading;
        }
        if badge == QueuePreloadBadge::Next
            && self.config.auto_enabled
            && let Some(top) = state.library.prepare.first()
        {
            let top_key = path_cache_key(top);
            let loaded_on_standby = state.deck_track_paths[standby_deck]
                .as_deref()
                .is_some_and(|path| path_cache_key(path) == top_key);
            if loaded_on_standby
                && !state.engine.deck_loading(standby_deck)
                && !state.deck_loading[standby_deck]
                && state.engine.duration_deck_seconds(standby_deck) > 0.0
                && !state.engine.is_playing_deck(standby_deck)
            {
                badge = QueuePreloadBadge::Ready(standby_deck);
                if visual.up_next_deck.is_none() && transition.is_none() {
                    visual.up_next_deck = Some(standby_deck);
                }
            }
        }
        visual.queue_badge = badge;
        visual
    }

    fn transition_decks(&self) -> Option<(usize, usize)> {
        if let Some(active) = self.active_transition.as_ref() {
            return Some((active.runtime.source_deck, active.runtime.target_deck));
        }
        match self.phase {
            AutoDjPhase::Transitioning {
                source_deck,
                target_deck,
                ..
            } => Some((source_deck, target_deck)),
            _ => None,
        }
    }

    /// Quantized per-deck `NEXT` transport action when `AUTO` is ON (left-click).
    /// Arms a 1-bar quantized transition, or cancels if already armed on that deck.
    pub fn trigger_deck_next(&mut self, state: &mut crate::State, deck: DeckId) -> bool {
        if deck > 1 || !self.config.auto_enabled {
            return false;
        }
        if state.params.get_bool(ParamId::SINGLE_DECK_MODE)
            || self.active_transition.is_some()
            || matches!(self.phase, AutoDjPhase::Transitioning { .. })
            || self.cleanup.is_some()
        {
            return false;
        }
        let source_deck = self.active_auto_deck(state);
        let target_deck = 1 - source_deck;
        if state.deck_source_live(source_deck) || state.deck_source_live(target_deck) {
            return false;
        }
        if self.armed_next.is_some() {
            return self.cancel_armed_next();
        }
        self.manual_takeover_released = false;
        self.takeover_notice_secs = 0.0;
        self.arm_deck_next(state, source_deck, target_deck, deck)
    }

    /// Right-click on standby deck `NEXT`: swaps/skips the preloaded track on that deck
    /// for the next eligible track in the queue without firing a transition.
    pub fn swap_standby_preload(&mut self, state: &mut crate::State, deck: DeckId) -> bool {
        if deck > 1 {
            return false;
        }
        if self.is_transitioning() || self.cleanup.is_some() {
            return false;
        }
        let source_deck = self.active_auto_deck(state);
        let standby_deck = 1 - source_deck;
        if deck != standby_deck {
            return false;
        }
        if state.params.get_bool(ParamId::SINGLE_DECK_MODE)
            || state.engine.is_playing_deck(deck)
            || state.deck_source_live(source_deck)
            || state.deck_source_live(standby_deck)
        {
            return false;
        }
        if self.armed_next.is_some() {
            self.cancel_armed_next();
        }
        if let Some(pending) = self.pending_swap.take() {
            self.failed_preloads
                .insert(path_cache_key(&pending.candidate.path));
        }
        let mut skipped_keys = Vec::new();
        if let Some(preload) = self.preload.as_ref().filter(|p| p.target_deck == deck) {
            skipped_keys.push(path_cache_key(&preload.candidate.path));
        }
        if let Some(path) = state.deck_track_paths[deck].as_deref() {
            let key = path_cache_key(path);
            if !skipped_keys.contains(&key) {
                skipped_keys.push(key);
            }
        }
        let mut newly_inserted = Vec::new();
        for key in skipped_keys {
            if self.failed_preloads.insert(key.clone()) {
                newly_inserted.push(key);
            }
        }
        let Some(candidate) = self.take_next_candidate(state) else {
            for key in newly_inserted {
                self.failed_preloads.remove(&key);
            }
            state.status = "NEXT: NO NEXT TRACK".into();
            self.invalidate_label_cache();
            return false;
        };
        if self
            .preload
            .as_ref()
            .is_some_and(|preload| preload.target_deck == deck)
        {
            self.preload = None;
        }
        let loading = state.engine.deck_loading(deck) || state.deck_loading[deck];
        if loading {
            self.pending_swap = Some(PendingSwap {
                deck,
                source_deck,
                candidate,
            });
            self.phase = if self.config.auto_enabled {
                AutoDjPhase::Preloading
            } else {
                self.resting_phase()
            };
            self.invalidate_label_cache();
            return true;
        }
        self.start_preload(state, source_deck, deck, candidate, false);
        let loading_now = state.engine.deck_loading(deck) || state.deck_loading[deck];
        self.phase = if loading_now || self.config.auto_enabled {
            AutoDjPhase::Preloading
        } else {
            self.resting_phase()
        };
        self.invalidate_label_cache();
        true
    }

    /// Instant touch-to-override when the user drags the crossfader or moves MIDI CC.
    /// Returns `true` if `AUTO` owned the crossfader and was cleanly released.
    pub fn handle_manual_crossfader_touch(&mut self) -> bool {
        if !(self.config.auto_enabled
            || self.active_transition.is_some()
            || self.armed_next.is_some())
        {
            return false;
        }
        self.disengage_manual_override();
        self.manual_takeover_released = true;
        self.takeover_notice_secs = MANUAL_TAKEOVER_NOTICE_SECONDS;
        true
    }
}

fn loaded_candidate(state: &State, deck: usize) -> Option<CandidateInfo> {
    let path = state.deck_track_paths[deck].as_ref()?.clone();
    let key = path_cache_key(&path);
    let meta = prepare_meta(state, &path);
    let origin = if state
        .library
        .prepare
        .first()
        .is_some_and(|top| path_cache_key(top) == key)
    {
        CandidateOrigin::Prepare
    } else {
        CandidateOrigin::Library
    };
    Some(CandidateInfo {
        title: normalize_title(&meta.title, &path),
        path,
        origin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::BeatGrid;

    fn assert_close(actual: f32, expected: f32, label: &str) {
        assert!(
            (actual - expected).abs() < 1.0e-3,
            "{label}: expected {expected}, got {actual}"
        );
    }

    fn assert_pitch(actual: Option<f32>, expected: f32, label: &str) {
        let actual = actual.unwrap_or_else(|| panic!("{label}: expected a pitch match"));
        assert!(
            (actual - expected).abs() < 1.0e-3,
            "{label}: expected {expected}%, got {actual}%"
        );
    }

    fn bpm_analysis(bpm: f64) -> TrackAnalysis {
        let mut analysis = TrackAnalysis::default();
        analysis.set_bpm(bpm, 1.0);
        analysis
    }

    #[test]
    fn transition_style_next_cycles_all_styles_in_order() {
        let mut style = TransitionStyle::Blend;
        for expected in [
            TransitionStyle::Blend,
            TransitionStyle::BassSwap,
            TransitionStyle::EchoOut,
            TransitionStyle::FilterWash,
            TransitionStyle::QuickCut,
            TransitionStyle::Blend,
        ] {
            assert_eq!(style, expected);
            style = style.next();
        }
    }

    #[test]
    fn transition_duration_uses_bpm_grid_seconds_fallbacks_and_quick_cut() {
        let at_140 = bpm_analysis(140.0);
        let at_120 = bpm_analysis(120.0);
        let expected_140_eight = 8.0 * 60.0 / 140.0;
        assert_close(
            transition_total_seconds(
                TransitionStyle::Blend,
                TransitionLength::Beats(8),
                Some(&at_140),
                0.0,
            ),
            expected_140_eight,
            "8 beats at 140 BPM",
        );
        assert_close(
            transition_total_seconds(
                TransitionStyle::BassSwap,
                TransitionLength::Beats(4),
                Some(&at_120),
                0.0,
            ),
            2.0,
            "4 beats at 120 BPM",
        );
        assert_close(
            transition_total_seconds(
                TransitionStyle::EchoOut,
                TransitionLength::Seconds(5.0),
                Some(&at_140),
                0.0,
            ),
            5.0,
            "seconds length",
        );
        assert_close(
            transition_total_seconds(
                TransitionStyle::FilterWash,
                TransitionLength::Seconds(0.0),
                Some(&at_140),
                0.0,
            ),
            DEFAULT_TRANSITION_SECONDS,
            "non-positive seconds fallback",
        );
        assert_close(
            transition_total_seconds(
                TransitionStyle::FilterWash,
                TransitionLength::Seconds(f32::NAN),
                Some(&at_140),
                0.0,
            ),
            DEFAULT_TRANSITION_SECONDS,
            "NaN seconds fallback",
        );
        assert_close(
            transition_total_seconds(
                TransitionStyle::Blend,
                TransitionLength::Beats(8),
                None,
                0.0,
            ),
            4.0,
            "beats fallback without BPM/grid",
        );

        // Grid-only analysis is valid too.
        let grid_only = TrackAnalysis {
            beat_grid: BeatGrid::constant(100.0, 0.0),
            ..TrackAnalysis::default()
        };
        assert_close(
            transition_total_seconds(
                TransitionStyle::Blend,
                TransitionLength::Beats(4),
                Some(&grid_only),
                0.0,
            ),
            2.4,
            "grid-only beat length",
        );

        // Quick Cut ignores the length chips: one source beat, else 0.5 s.
        assert_close(
            transition_total_seconds(
                TransitionStyle::QuickCut,
                TransitionLength::Beats(16),
                Some(&at_120),
                0.0,
            ),
            0.5,
            "one beat quick cut at 120 BPM",
        );
        assert_close(
            transition_total_seconds(
                TransitionStyle::QuickCut,
                TransitionLength::Seconds(12.0),
                Some(&at_140),
                0.0,
            ),
            60.0 / 140.0,
            "quick cut one beat at 140 BPM",
        );
        assert_close(
            transition_total_seconds(
                TransitionStyle::QuickCut,
                TransitionLength::Beats(8),
                None,
                0.0,
            ),
            0.5,
            "quick cut fallback",
        );

        // Source pitch changes rendered beat length; invalid analyses fall back safely.
        let pitched = transition_total_seconds(
            TransitionStyle::Blend,
            TransitionLength::Beats(8),
            Some(&at_120),
            12.0,
        );
        assert_close(pitched, 4.0 / 1.12, "pitched beat length");
        let invalid = TrackAnalysis {
            bpm: Some(f64::NAN),
            ..TrackAnalysis::default()
        };
        assert_close(
            transition_total_seconds(
                TransitionStyle::Blend,
                TransitionLength::Beats(8),
                Some(&invalid),
                0.0,
            ),
            4.0,
            "invalid BPM fallback",
        );
        assert!(
            transition_total_seconds(
                TransitionStyle::Blend,
                TransitionLength::Seconds(f32::INFINITY),
                None,
                0.0
            ) >= MIN_TRANSITION_SECONDS
        );
        assert!(
            transition_total_seconds(
                TransitionStyle::Blend,
                TransitionLength::Beats(0),
                None,
                0.0
            ) > 0.0
        );
    }

    #[test]
    fn bpm_match_is_octave_aware_windowed_and_leaves_untouched_when_off_or_outside() {
        assert_pitch(
            matched_pitch_percent(140.0, 70.0, BpmMatchWindow::Percent8),
            0.0,
            "half-time target",
        );
        assert_pitch(
            matched_pitch_percent(70.0, 140.0, BpmMatchWindow::Percent8),
            0.0,
            "double-time target",
        );
        assert_pitch(
            matched_pitch_percent(140.0, 140.0, BpmMatchWindow::Percent8),
            0.0,
            "same tempo",
        );
        assert_pitch(
            matched_pitch_percent(140.0, 73.0, BpmMatchWindow::Percent8),
            (140.0 / 146.0 - 1.0) as f32 * 100.0,
            "73 BPM matched as double time",
        );
        assert_pitch(
            matched_pitch_percent(140.0, 149.0, BpmMatchWindow::Percent8),
            (140.0 / 149.0 - 1.0) as f32 * 100.0,
            "inside 8%",
        );
        assert_eq!(
            matched_pitch_percent(140.0, 154.0, BpmMatchWindow::Percent8),
            None,
            "outside 8%"
        );
        assert_pitch(
            matched_pitch_percent(140.0, 154.0, BpmMatchWindow::Percent12),
            (140.0 / 154.0 - 1.0) as f32 * 100.0,
            "inside 12%",
        );
        assert_eq!(
            matched_pitch_percent(140.0, 160.0, BpmMatchWindow::Percent12),
            None,
            "outside 12%"
        );
        assert_eq!(
            matched_pitch_percent(140.0, 175.0, BpmMatchWindow::Percent12),
            None,
            "175 against 140 is off tempo"
        );
        assert_pitch(
            matched_pitch_percent(140.0 * 1.08, 140.0, BpmMatchWindow::Percent8),
            8.0,
            "positive 8% boundary",
        );
        assert_eq!(
            matched_pitch_percent(140.0 * 1.0801, 140.0, BpmMatchWindow::Percent8),
            None,
            "past positive 8% boundary"
        );
        assert_pitch(
            matched_pitch_percent(140.0 * 0.92, 140.0, BpmMatchWindow::Percent8),
            -8.0,
            "negative 8% boundary",
        );
        assert_eq!(
            matched_pitch_percent(140.0, 140.0, BpmMatchWindow::Off),
            None,
            "Off never matches"
        );
        assert_eq!(
            matched_pitch_percent(140.0, 70.0, BpmMatchWindow::Off),
            None,
            "Off never matches half-time"
        );
        for (source, target) in [
            (0.0, 140.0),
            (140.0, 0.0),
            (f64::NAN, 140.0),
            (140.0, f64::NAN),
            (-140.0, 140.0),
        ] {
            assert_eq!(
                matched_pitch_percent(source, target, BpmMatchWindow::Percent12),
                None
            );
        }

        // State-facing writer: Off / out-of-window / invalid never change the target pitch.
        let params = ParamStore::new();
        let target_pitch = ParamId::DECK_PITCHES[1];
        params.set(target_pitch, 4.5);
        assert!(!apply_target_pitch(
            &params,
            target_pitch,
            140.0,
            0.0,
            140.0,
            BpmMatchWindow::Off
        ));
        assert_eq!(params.get(target_pitch), 4.5);
        assert!(!apply_target_pitch(
            &params,
            target_pitch,
            140.0,
            0.0,
            175.0,
            BpmMatchWindow::Percent12
        ));
        assert_eq!(params.get(target_pitch), 4.5);
        assert!(!apply_target_pitch(
            &params,
            target_pitch,
            0.0,
            0.0,
            140.0,
            BpmMatchWindow::Percent8
        ));
        assert_eq!(params.get(target_pitch), 4.5);

        // Source pitch is part of the source output tempo; a match writes absolute target pitch.
        assert!(apply_target_pitch(
            &params,
            target_pitch,
            140.0,
            5.0,
            140.0,
            BpmMatchWindow::Percent8
        ));
        assert_close(params.get(target_pitch), 5.0, "source +5% matched");
        assert!(apply_target_pitch(
            &params,
            target_pitch,
            140.0,
            0.0,
            73.0,
            BpmMatchWindow::Percent8
        ));
        assert_close(
            params.get(target_pitch),
            (140.0 / 146.0 - 1.0) as f32 * 100.0,
            "half-time written target pitch",
        );
    }

    #[test]
    fn blend_and_quick_cut_glide_smoothly_and_restore_the_user_curve() {
        for (style, total) in [
            (TransitionStyle::Blend, 4.0_f32),
            (TransitionStyle::QuickCut, 0.5_f32),
        ] {
            let params = ParamStore::new();
            params.set(ParamId::CROSSFADER_CURVE, 1.0);
            params.set(ParamId::CROSSFADER, -1.0);
            let mut runtime = MacroRuntime::start(&params, style, 0, 1, total, 0.5);
            assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 0.0);
            assert!(runtime.apply(&params, 0.0).is_none());
            assert_close(params.get(ParamId::CROSSFADER), -1.0, "start side");

            let mut previous = -1.0;
            for step in 1..=20 {
                let progress = step as f32 / 20.0;
                runtime.apply(&params, progress);
                let position = params.get(ParamId::CROSSFADER);
                assert!(
                    position >= previous,
                    "{} position must be monotonic",
                    style.label()
                );
                assert!(
                    (position - previous).abs() <= 0.15,
                    "{} must not step: {previous} -> {position}",
                    style.label()
                );
                previous = position;
            }
            assert_eq!(params.get(ParamId::CROSSFADER), 1.0);

            // The midpoint lands on exact centre; with the Blend curve both decks carry equal power.
            runtime.apply(&params, 0.5);
            assert!(params.get(ParamId::CROSSFADER).abs() < 1.0e-6);
            let angle = (params.get(ParamId::CROSSFADER) + 1.0) * std::f32::consts::FRAC_PI_4;
            assert_close(
                angle.cos(),
                std::f32::consts::FRAC_1_SQRT_2,
                "constant power A",
            );
            assert_close(
                angle.sin(),
                std::f32::consts::FRAC_1_SQRT_2,
                "constant power B",
            );

            runtime.apply(&params, 1.0);
            assert_eq!(params.get(ParamId::CROSSFADER), 1.0);
            let saved = runtime.saved.clone();
            saved.restore(&params);
            assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 1.0);
            assert_eq!(
                params.get(ParamId::CROSSFADER),
                1.0,
                "restoring the curve must not move the parked fader"
            );
        }
    }

    #[test]
    fn mix_does_not_jump_from_a_partial_fade_to_the_source_edge() {
        let params = ParamStore::new();
        params.set(ParamId::CROSSFADER, 0.32);
        let mut runtime = MacroRuntime::start(&params, TransitionStyle::Blend, 1, 0, 4.0, 0.5);
        runtime.apply(&params, 0.0);
        assert_eq!(params.get(ParamId::CROSSFADER), 0.32);
    }

    #[test]
    fn bass_swap_dips_incoming_glides_to_centre_swaps_lows_and_restores() {
        let params = ParamStore::new();
        params.set(ParamId::CROSSFADER, -1.0);
        params.set(ParamId::CROSSFADER_CURVE, 1.0);
        params.set(ParamId::BAND_GAINS[0][0], -1.0);
        params.set(ParamId::BAND_GAINS[0][1], 2.0);
        params.set(ParamId::BAND_GAINS[0][2], 3.5);
        params.set(ParamId::BAND_GAINS[1][0], 4.0);
        params.set(ParamId::BAND_GAINS[1][1], -2.0);
        params.set(ParamId::BAND_GAINS[1][2], 1.5);

        let mut runtime = MacroRuntime::start(&params, TransitionStyle::BassSwap, 0, 1, 4.0, 0.5);
        assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 0.0);
        runtime.apply(&params, 0.0);
        assert_eq!(params.get(ParamId::CROSSFADER), -1.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), -1.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[0][1]), 2.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), BASS_DIP_DB);
        assert_eq!(params.get(ParamId::BAND_GAINS[1][1]), BASS_DIP_DB);
        assert_eq!(params.get(ParamId::BAND_GAINS[1][2]), 1.5);

        runtime.apply(&params, 0.49);
        let before_swap = params.get(ParamId::CROSSFADER);
        assert!(before_swap < 0.0 && before_swap > -1.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), -1.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), BASS_DIP_DB);

        runtime.apply(&params, 0.5);
        assert!(params.get(ParamId::CROSSFADER).abs() < 1.0e-6);
        assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), BASS_DIP_DB);
        assert_eq!(params.get(ParamId::BAND_GAINS[0][1]), BASS_DIP_DB);
        assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), 4.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[1][1]), -2.0);
        assert_eq!(
            params.get(ParamId::BAND_GAINS[0][2]),
            3.5,
            "mid band stays untouched"
        );
        assert_eq!(params.get(ParamId::BAND_GAINS[1][2]), 1.5);

        runtime.apply(&params, 0.75);
        let after_swap = params.get(ParamId::CROSSFADER);
        assert!(after_swap > 0.0 && after_swap < 1.0);

        runtime.apply(&params, 1.0);
        assert_eq!(params.get(ParamId::CROSSFADER), 1.0);
        let saved = runtime.saved.clone();
        saved.restore(&params);
        assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 1.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), -1.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[0][1]), 2.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), 4.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[1][1]), -2.0);
        assert_eq!(params.get(ParamId::CROSSFADER), 1.0);
    }

    #[test]
    fn bass_swap_centre_targets_nearest_downbeat_and_falls_back_to_midpoint() {
        let grid = TrackAnalysis {
            beat_grid: BeatGrid::constant(120.0, 0.0),
            downbeat_offset: 0.0,
            ..TrackAnalysis::default()
        };
        // 120 BPM: one bar (4 beats) = 2 s. Midpoint of a 4 s mix from 0.5 s is 2.5 s;
        // the nearest downbeat is 2.0 s, 1.5 s later => 0.375 of the mix.
        assert_close(
            bass_swap_swap_fraction(Some(&grid), 0.5, 0.0, 4.0),
            0.375,
            "nearest downbeat centre",
        );
        assert_close(
            bass_swap_swap_fraction(Some(&grid), 0.0, 0.0, 4.0),
            0.5,
            "aligned midpoint",
        );
        // Source pitch changes how fast track time passes relative to rendered time.
        let pitched = bass_swap_swap_fraction(Some(&grid), 0.0, 10.0, 4.0);
        assert!(
            pitched < 0.5 && pitched > BASS_SWAP_MIN_FRACTION,
            "pitched downbeat centre {pitched}"
        );
        assert_eq!(bass_swap_swap_fraction(None, 0.0, 0.0, 4.0), 0.5);

        let mut variable = TrackAnalysis {
            bpm: Some(120.0),
            downbeat_offset: 1.0,
            ..TrackAnalysis::default()
        };
        variable.beat_grid = Some(BeatGrid::variable(
            120.0,
            0.0,
            vec![0.0, 0.5, 1.0],
            vec![1.0, 5.0],
            vec![1.0],
        ));
        // Midpoint 2 s is nearest the explicit 1 s downbeat => 1 s / 4 s = 0.25.
        assert_close(
            bass_swap_swap_fraction(Some(&variable), 0.0, 0.0, 4.0),
            0.25,
            "variable grid downbeat",
        );
        // A downbeat already behind the start clamps into the audible glide band.
        variable.beat_grid.as_mut().unwrap().downbeats = vec![0.0, 10.0];
        assert_eq!(
            bass_swap_swap_fraction(Some(&variable), 0.0, 0.0, 4.0),
            BASS_SWAP_MIN_FRACTION
        );
        // Invalid analysis falls back to the exact midpoint.
        let invalid = TrackAnalysis {
            bpm: Some(f64::NAN),
            ..TrackAnalysis::default()
        };
        assert_eq!(bass_swap_swap_fraction(Some(&invalid), 0.0, 0.0, 4.0), 0.5);
    }

    #[test]
    fn echo_out_ramps_outgoing_send_before_fader_and_restores_after_mute() {
        let params = ParamStore::new();
        params.set(ParamId::CROSSFADER, -1.0);
        params.set(ParamId::CROSSFADER_CURVE, 1.0);
        params.set(ParamId::DECK_ECHO_SENDS[0], 0.25);
        let target_send_before = params.get(ParamId::DECK_ECHO_SENDS[1]);
        let mut runtime = MacroRuntime::start(&params, TransitionStyle::EchoOut, 0, 1, 4.0, 0.5);
        runtime.apply(&params, 0.0);
        assert_close(params.get(ParamId::DECK_ECHO_SENDS[0]), 0.25, "start send");
        assert_eq!(params.get(ParamId::CROSSFADER), -1.0);

        // Inside the lead-in: send is rising while the outgoing fader has not moved yet.
        runtime.apply(&params, ECHO_LEAD_FRACTION * 0.5);
        let half_lead_send = params.get(ParamId::DECK_ECHO_SENDS[0]);
        assert!(
            half_lead_send > 0.25 && half_lead_send < 1.0,
            "send midway through lead: {half_lead_send}"
        );
        assert_close(half_lead_send, 0.625, "smoothstep half lead send");
        assert_eq!(params.get(ParamId::CROSSFADER), -1.0);
        assert_eq!(
            params.get(ParamId::DECK_ECHO_SENDS[1]),
            target_send_before,
            "incoming send untouched"
        );

        runtime.apply(&params, ECHO_LEAD_FRACTION);
        assert_eq!(params.get(ParamId::DECK_ECHO_SENDS[0]), 1.0);
        assert_eq!(params.get(ParamId::CROSSFADER), -1.0);

        runtime.apply(&params, 0.625);
        assert_eq!(params.get(ParamId::DECK_ECHO_SENDS[0]), 1.0);
        assert!(params.get(ParamId::CROSSFADER).abs() < 1.0e-6);

        runtime.apply(&params, 1.0);
        assert_eq!(params.get(ParamId::CROSSFADER), 1.0);
        assert_eq!(params.get(ParamId::DECK_ECHO_SENDS[0]), 1.0);

        let saved = runtime.saved.clone();
        // Before mute/cleanup the temporary send is deliberately still at its macro value.
        assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 0.0);
        saved.restore(&params);
        assert_close(
            params.get(ParamId::DECK_ECHO_SENDS[0]),
            0.25,
            "restored send",
        );
        assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 1.0);
        assert_eq!(params.get(ParamId::CROSSFADER), 1.0);
    }

    #[test]
    fn filter_wash_sweeps_outgoing_highpass_then_restores_curve() {
        let params = ParamStore::new();
        params.set(ParamId::CROSSFADER, -1.0);
        params.set(ParamId::CROSSFADER_CURVE, 1.0);
        let mut runtime = MacroRuntime::start(&params, TransitionStyle::FilterWash, 0, 1, 4.0, 0.5);
        let start_hz = runtime.apply(&params, 0.0).expect("wash start");
        assert_close(start_hz, FILTER_HP_START_HZ, "wash start hz");
        assert_eq!(params.get(ParamId::CROSSFADER), -1.0);

        let mid_hz = runtime.apply(&params, 0.5).expect("wash mid");
        let geometric_mid = (FILTER_HP_START_HZ * FILTER_HP_END_HZ).sqrt();
        assert_close(mid_hz, geometric_mid, "log sweep midpoint");
        assert!(mid_hz > start_hz && mid_hz < FILTER_HP_END_HZ);
        assert!(params.get(ParamId::CROSSFADER).abs() < 1.0e-6);

        let end_hz = runtime.apply(&params, 1.0).expect("wash end");
        assert_close(end_hz, FILTER_HP_END_HZ, "wash end hz");
        assert_eq!(params.get(ParamId::CROSSFADER), 1.0);
        assert_eq!(runtime.wash_deck(), Some(0));
        assert_eq!(
            MacroRuntime::start(&params, TransitionStyle::Blend, 0, 1, 4.0, 0.5).wash_deck(),
            None
        );

        let saved = runtime.saved.clone();
        saved.restore(&params);
        assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 1.0);
        assert_eq!(params.get(ParamId::CROSSFADER), 1.0);
    }

    #[test]
    fn cleanup_restore_waits_for_mixer_mute_and_is_dropped_by_override() {
        // Only a confirmed silent fader (or an engine that has never rendered) may restore.
        assert!(!cleanup_allowed(false, 12.0));
        assert!(cleanup_allowed(true, 12.0));
        assert!(cleanup_allowed(false, 0.0));

        // Post-mute cleanup restores every saved field exactly once.
        let params = ParamStore::new();
        params.set(ParamId::CROSSFADER, -1.0);
        params.set(ParamId::CROSSFADER_CURVE, 1.0);
        params.set(ParamId::DECK_ECHO_SENDS[0], 0.3);
        params.set(ParamId::BAND_GAINS[0][0], 1.5);
        params.set(ParamId::BAND_GAINS[1][1], -3.0);
        let mut echo = MacroRuntime::start(&params, TransitionStyle::EchoOut, 0, 1, 2.0, 0.5);
        echo.apply(&params, 0.5);
        let saved_echo = echo.saved.clone();
        assert!(params.get(ParamId::DECK_ECHO_SENDS[0]) > 0.3);
        let cleanup = CleanupRestore {
            saved: saved_echo,
            wash_deck: Some(0),
        };
        cleanup.saved.restore(&params);
        assert_close(
            params.get(ParamId::DECK_ECHO_SENDS[0]),
            0.3,
            "restored echo",
        );
        assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 1.0);

        // Freezing a pending cleanup on manual takeover drops its restoration record.
        let params = ParamStore::new();
        params.set(ParamId::CROSSFADER, -1.0);
        params.set(ParamId::CROSSFADER_CURVE, 1.0);
        let mut bass = MacroRuntime::start(&params, TransitionStyle::BassSwap, 0, 1, 4.0, 0.5);
        bass.apply(&params, 0.25);
        let saved_bass = bass.saved.clone();
        let pending = CleanupPending {
            source_deck: 0,
            restore: CleanupRestore {
                saved: saved_bass,
                wash_deck: Some(0),
            },
        };
        let mut dj = AutoDjEngine {
            cleanup: Some(pending),
            ..Default::default()
        };
        dj.disengage_manual_override();
        assert!(dj.cleanup.is_none());
        // Values stay frozen at the macro's current state instead of snapping back.
        assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 0.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), BASS_DIP_DB);
    }

    #[test]
    fn manual_override_freezes_partial_macro_and_disables_auto() {
        let params = ParamStore::new();
        params.set(ParamId::CROSSFADER, -1.0);
        params.set(ParamId::CROSSFADER_CURVE, 1.0);
        params.set(ParamId::BAND_GAINS[0][0], -1.0);
        params.set(ParamId::BAND_GAINS[1][0], 4.0);
        let mut runtime = MacroRuntime::start(&params, TransitionStyle::BassSwap, 0, 1, 4.0, 0.5);
        runtime.apply(&params, 0.25);
        let frozen_fader = params.get(ParamId::CROSSFADER);
        let frozen_target_low = params.get(ParamId::BAND_GAINS[1][0]);
        let frozen_source_low = params.get(ParamId::BAND_GAINS[0][0]);
        assert!(frozen_fader < 0.0 && frozen_fader > -1.0);
        assert_eq!(frozen_target_low, BASS_DIP_DB);
        assert_eq!(frozen_source_low, -1.0);

        let mut engine = AutoDjEngine {
            config: AutoDjConfig {
                auto_enabled: true,
                mix_armed: true,
                ..AutoDjConfig::default()
            },
            phase: AutoDjPhase::Transitioning {
                elapsed_sec: 1.0,
                total_sec: 4.0,
                source_deck: 0,
                target_deck: 1,
            },
            active_transition: Some(ActiveTransition {
                runtime,
                candidate: Some(CandidateInfo {
                    path: PathBuf::from("queue/next.wav"),
                    title: "Next".into(),
                    origin: CandidateOrigin::Prepare,
                }),
            }),
            preload: Some(PreloadState {
                candidate: CandidateInfo {
                    path: PathBuf::from("queue/preload.wav"),
                    title: "Preload".into(),
                    origin: CandidateOrigin::Library,
                },
                source_deck: 0,
                target_deck: 1,
                start_generation: 1,
                request_id: 1,
                ready_notified: false,
                trigger_immediately: false,
            }),
            cleanup: None,
            failed_preloads: HashSet::from([path_cache_key(Path::new("queue/failed.wav"))]),
            label_generation: 0,
            next_label_cache: RefCell::new(None),
            armed_next: None,
            pending_swap: None,
            manual_takeover_released: false,
            takeover_notice_secs: 0.0,
            auto_enabled_last: false,
            last_visual: None,
        };
        engine.disengage_manual_override();

        assert!(!engine.config.auto_enabled, "manual override disables AUTO");
        assert_eq!(engine.phase, AutoDjPhase::Idle);
        assert!(engine.active_transition.is_none());
        assert!(engine.preload.is_none());
        assert!(engine.failed_preloads.is_empty());
        // Frozen values: no old fader/curve/EQ value was written back.
        assert_eq!(params.get(ParamId::CROSSFADER), frozen_fader);
        assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 0.0);
        assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), frozen_source_low);
        assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), frozen_target_low);
    }

    fn queue_row(path: &str, title: &str, played: bool, missing: bool, active: bool) -> QueueRow {
        QueueRow {
            path: PathBuf::from(path),
            title: title.into(),
            missing,
            played,
            active,
        }
    }

    #[test]
    fn queue_drains_prepare_fifo_skips_invalid_and_falls_back_to_active_rows() {
        let p_played = "queue/played.wav";
        let p_active = "queue/active.wav";
        let p_missing = "queue/missing.wav";
        let p_failed = "queue/failed.wav";
        let p_prepare_one = "queue/prepare-one.wav";
        let p_prepare_two = "queue/prepare-two.wav";
        let p_row_active = "queue/row-active.wav";
        let p_row_missing = "queue/row-missing.wav";
        let p_row_played = "queue/row-played.wav";
        let p_row_failed = "queue/row-failed.wav";
        let p_row_one = "queue/row-one.wav";
        let p_row_two = "queue/row-two.wav";

        let mut prepare = vec![
            PathBuf::from(p_played),
            PathBuf::from(p_active),
            PathBuf::from(p_missing),
            PathBuf::from(p_prepare_one),
            PathBuf::from(p_prepare_two),
        ];
        let active_keys: HashSet<String> =
            [path_cache_key(Path::new(p_active))].into_iter().collect();
        let failed_keys: HashSet<String> = [
            path_cache_key(Path::new(p_failed)),
            path_cache_key(Path::new(p_row_failed)),
        ]
        .into_iter()
        .collect();
        let rows = vec![
            queue_row(p_row_active, "Row Active", false, false, true),
            queue_row(p_row_missing, "Row Missing", false, true, false),
            queue_row(p_row_played, "Row Played", true, false, false),
            queue_row(p_row_failed, "Row Failed", false, false, false),
            queue_row(p_row_one, "Row One", false, false, false),
            queue_row(p_row_two, "Row Two", false, false, false),
        ];
        let meta = |path: &Path| match path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("")
        {
            "played.wav" => PrepareMeta {
                title: "Played".into(),
                missing: false,
                played: true,
            },
            "missing.wav" => PrepareMeta {
                title: "Missing".into(),
                missing: true,
                played: false,
            },
            "prepare-one.wav" => PrepareMeta {
                title: "First Up".into(),
                missing: false,
                played: false,
            },
            "prepare-two.wav" => PrepareMeta {
                title: "Fallback Title".into(),
                missing: false,
                played: false,
            },
            _ => PrepareMeta {
                title: String::new(),
                missing: false,
                played: false,
            },
        };

        // Read-only peek (next_label) never drains the Prepare FIFO.
        let peek = select_candidate(
            &mut prepare,
            false,
            meta,
            rows.clone(),
            &active_keys,
            &failed_keys,
        )
        .expect("prepare peek");
        assert_eq!(peek.path, PathBuf::from(p_prepare_one));
        assert_eq!(peek.origin, CandidateOrigin::Prepare);
        assert_eq!(prepare.len(), 5, "peek must not drain");
        assert_eq!(format_next_label(&peek), "NEXT: First Up (PREPARE)");

        // Draining consumes skipped entries and the chosen head, leaving the rest in order.
        let first = select_candidate(
            &mut prepare,
            true,
            meta,
            rows.clone(),
            &active_keys,
            &failed_keys,
        )
        .expect("prepare first");
        assert_eq!(first.path, PathBuf::from(p_prepare_one));
        assert_eq!(first.title, "First Up");
        assert_eq!(prepare, vec![PathBuf::from(p_prepare_two)]);

        let second = select_candidate(
            &mut prepare,
            true,
            meta,
            rows.clone(),
            &active_keys,
            &failed_keys,
        )
        .expect("prepare second");
        assert_eq!(second.path, PathBuf::from(p_prepare_two));
        assert_eq!(format_next_label(&second), "NEXT: Fallback Title (PREPARE)");
        assert!(prepare.is_empty(), "Prepare FIFO fully drained");

        // Once Prepare is empty, active filtered library rows are used in table order.
        let first_row = select_candidate(
            &mut prepare,
            true,
            meta,
            rows.clone(),
            &active_keys,
            &failed_keys,
        )
        .expect("row first");
        assert_eq!(first_row.path, PathBuf::from(p_row_one));
        assert_eq!(first_row.origin, CandidateOrigin::Library);
        assert_eq!(format_next_label(&first_row), "NEXT: Row One");

        // Once a row candidate is loaded on a deck its path becomes active and is skipped.
        let mut active_after_row = active_keys.clone();
        active_after_row.insert(path_cache_key(Path::new(p_row_one)));
        let second_row = select_candidate(
            &mut prepare,
            true,
            meta,
            rows.clone(),
            &active_after_row,
            &failed_keys,
        )
        .expect("row second");
        assert_eq!(second_row.path, PathBuf::from(p_row_two));
        assert_eq!(format_next_label(&second_row), "NEXT: Row Two");

        // Failed paths are skipped as well; an empty queue reports no candidate / IDLE.
        let mut failed_rows = rows;
        failed_rows.retain(|row| row.path.as_path() == Path::new(p_row_failed));
        assert!(
            select_candidate(
                &mut prepare,
                true,
                meta,
                failed_rows,
                &active_keys,
                &failed_keys
            )
            .is_none()
        );

        // Empty titles fall back to the file stem for both sources.
        let mut fallback_prepare = vec![PathBuf::from("queue/Fallback Song.wav")];
        let fallback = select_candidate(
            &mut fallback_prepare,
            true,
            |_| PrepareMeta {
                title: String::new(),
                missing: false,
                played: false,
            },
            Vec::new(),
            &HashSet::new(),
            &HashSet::new(),
        )
        .expect("stem fallback");
        assert_eq!(
            format_next_label(&fallback),
            "NEXT: Fallback Song (PREPARE)"
        );
    }

    #[test]
    fn preload_generation_guard_waits_for_new_generation_and_rejects_failure_or_supersession() {
        assert_eq!(
            preload_status(5, 5, true, true),
            PreloadStatus::Loading,
            "still decoding"
        );
        assert_eq!(
            preload_status(5, 6, false, true),
            PreloadStatus::Ready,
            "new generation, paused and ready"
        );
        assert_eq!(
            preload_status(5, 5, false, true),
            PreloadStatus::Failed,
            "worker completed without publishing a new generation"
        );
        assert_eq!(
            preload_status(5, 6, false, false),
            PreloadStatus::Failed,
            "superseded path must not publish as ready"
        );
        assert_eq!(
            preload_status(5, 6, true, false),
            PreloadStatus::Failed,
            "newer request replaced the path while loading"
        );
    }

    #[test]
    fn unchanged_macro_writes_are_suppressed_and_wash_only_reports_changes() {
        let params = ParamStore::new();
        let id = ParamId::CROSSFADER;
        params.set(id, 0.25);
        assert!(
            !write_param_if_changed(&params, id, 0.25),
            "identical value must not be written"
        );
        assert!(
            write_param_if_changed(&params, id, 0.5),
            "changed value must be written"
        );

        // A stalled Echo Out/Blend tick keeps every macro parameter bit-identical.
        params.set(ParamId::CROSSFADER, -1.0);
        params.set(ParamId::CROSSFADER_CURVE, 1.0);
        params.set(ParamId::DECK_ECHO_SENDS[0], 0.4);
        let mut echo = MacroRuntime::start(&params, TransitionStyle::EchoOut, 0, 1, 4.0, 0.5);
        let _ = echo.apply(&params, 0.3);
        let settled = params.snapshot();
        let _ = echo.apply(&params, 0.3);
        assert_eq!(params.snapshot(), settled);

        // Filter Wash reports its cutoff only when it actually changes.
        params.set(ParamId::CROSSFADER, -1.0);
        let mut wash = MacroRuntime::start(&params, TransitionStyle::FilterWash, 0, 1, 4.0, 0.5);
        assert!(wash.apply(&params, 0.25).is_some());
        assert!(wash.apply(&params, 0.25).is_none());
        assert!(wash.apply(&params, 0.5).is_some());
    }

    #[test]
    fn tick_structure_detection_ignores_transition_motion_and_caches_by_revision() {
        let moving = AutoDjPhase::Transitioning {
            elapsed_sec: 1.0,
            total_sec: 4.0,
            source_deck: 0,
            target_deck: 1,
        };
        let moved = AutoDjPhase::Transitioning {
            elapsed_sec: 1.25,
            total_sec: 4.0,
            source_deck: 0,
            target_deck: 1,
        };
        assert!(same_phase_structure(moving, moved));
        assert!(!same_phase_structure(
            moving,
            AutoDjPhase::Transitioning {
                elapsed_sec: 1.0,
                total_sec: 4.0,
                source_deck: 1,
                target_deck: 0,
            }
        ));
        assert!(!same_phase_structure(moving, AutoDjPhase::Idle));

        let cached = NextLabelCache {
            view_revision: 7,
            label_generation: 2,
            auto_enabled: true,
            prepare_len: 3,
            played_len: 1,
            block_reason: None,
            label: "NEXT: One".into(),
        };
        assert!(cached.matches(7, 2, true, 3, 1, None));
        assert!(
            !cached.matches(8, 2, true, 3, 1, None),
            "view/queue/played revision"
        );
        assert!(
            !cached.matches(7, 3, true, 3, 1, None),
            "internal/preload generation"
        );
        assert!(!cached.matches(7, 2, false, 3, 1, None), "auto state");
        assert!(
            !cached.matches(7, 2, true, 4, 1, None),
            "prepare queue length"
        );
        assert!(!cached.matches(7, 2, true, 3, 2, None), "played set length");
        assert!(
            !cached.matches(7, 2, true, 3, 1, Some("AUTO: LOOP ACTIVE")),
            "block reason"
        );

        let mut engine = AutoDjEngine::default();
        *engine.next_label_cache.borrow_mut() = Some(cached);
        let generation = engine.label_generation;
        engine.disengage_manual_override();
        assert_ne!(engine.label_generation, generation);
        assert!(engine.next_label_cache.borrow().is_none());
    }
}
