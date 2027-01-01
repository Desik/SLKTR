//! AutoDJ transition executor and automatic queue scheduler.
//!
//! The whole module runs on the UI/control thread. `State` calls [`AutoDjEngine::tick`] from its
//! 30 Hz poll with elapsed *rendered* audio time, so a stalled mixer advances no macro time. MIX
//! armed A/B buttons call [`AutoDjEngine::trigger`], while the unarmed buttons keep the plain
//! [`crate::AutoCrossfade`] ramp. Every parameter write here bypasses the manual-learning State
//! setters; manual State handlers call [`AutoDjEngine::disengage_manual_override_with`] instead.

use crate::State;
use crate::audio::Engine;
use crate::audio::track::{ENGINE_RATE, ENGINE_RATES, ZOOM_PEAK_STRIDE_FRAMES};
use crate::params::{GAIN_MIN_DB, IsolatorMode, ParamId, ParamStore};
use crate::track_meta::{
    HotCue, ImportedPlaylist, ImportedTrack, LibraryRowId, TrackAnalysis, is_valid_bpm,
    path_cache_key,
};
use slktr_core::i18n::Text;
use slktr_core::i18n::{TextKey, say};
use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// Silence threshold in dBFS used by `trim_silence` to skip leading/trailing dead air.
pub const TRIM_SILENCE_THRESHOLD_DB: f32 = -48.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutomixType {
    #[default]
    Smart,
    TrimIntroOutro,
    FadeOutCutIn,
    BackToBack,
}

impl AutomixType {
    pub fn label(self) -> TextKey {
        match self {
            Self::Smart => TextKey::AutodjTypeSmart,
            Self::TrimIntroOutro => TextKey::AutodjTypeTrim,
            Self::FadeOutCutIn => TextKey::AutodjTypeFade,
            Self::BackToBack => TextKey::AutodjTypeBackToBack,
        }
    }
}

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
    pub automix_type: AutomixType,
    pub trim_silence: bool,
    pub style: TransitionStyle,
    pub length: TransitionLength,
    pub bpm_window: BpmMatchWindow,
    pub mix_armed: bool,
    pub auto_enabled: bool,
}
impl Default for AutoDjConfig {
    fn default() -> Self {
        Self {
            automix_type: AutomixType::Smart,
            trim_silence: true,
            style: TransitionStyle::BassSwap,
            length: TransitionLength::Beats(8),
            bpm_window: BpmMatchWindow::Percent8,
            mix_armed: false,
            auto_enabled: false,
        }
    }
}
/// What the executor is doing, derived by [`AutoDjEngine::phase`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AutoDjPhase {
    Idle,
    /// MIX is armed, or a `NEXT` waits for its downbeat.
    Armed,
    /// A track is being put on the target deck, or waits there for its moment.
    Preloading,
    Transitioning {
        elapsed_sec: f32,
        total_sec: f32,
        source_deck: usize,
        target_deck: usize,
    },
    /// The mix is over; the outgoing deck is stopped and its settings restored once it is silent.
    CleaningUp {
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

/// Directional arrow for a deck's handoff button (`→` on Deck A, `←` on Deck B).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HandoffDirection {
    #[default]
    ToRight,
    ToLeft,
}

/// View-model for one deck's directional handoff button (`→` on Deck A, `←` on Deck B).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeckHandoffState {
    pub direction: HandoffDirection,
    pub arm_state: NextArmState,
    /// True when clicking the handoff button can fire or cancel a handoff.
    /// False on the standby deck, during active transitions/cleanup, with LIVE input, or when no
    /// standby track / queue / library track is available.
    pub enabled: bool,
    /// True when this deck's button should appear lit in the target deck's accent color
    /// (ready to hand off, armed, or actively transitioning).
    pub active: bool,
    /// True when this deck's handoff button should pulse smoothly (armed, decoding, or actively
    /// transitioning / awaiting post-mute cleanup).
    pub pulsing: bool,
    /// True when this deck is the paused standby or incoming deck rather than the active source.
    pub is_standby: bool,
    /// Per-deck `4·3·2·1` beat countdown shown on the deck header while armed or in final bar.
    pub countdown_beat: Option<u8>,
    /// True when standby track swap is valid on this deck (paused standby only).
    pub can_swap_standby: bool,
}

impl DeckHandoffState {
    /// Dynamic tooltip and accessibility label derived from the live handler state.
    pub fn tooltip(&self, deck: DeckId) -> Text {
        let (this_deck, other_deck) = (crate::deck_text(deck), crate::deck_text(1 - deck.min(1)));
        match self.arm_state {
            NextArmState::Mixing => say::AutodjHandingOffTo { deck: other_deck }.say(),
            NextArmState::ArmedWaitingDownbeat | NextArmState::Decoding => {
                TextKey::AutodjCancelArmedHandoff.into()
            }
            NextArmState::Idle if self.is_standby => {
                say::AutodjDeckIsOnStandby { deck: this_deck }.say()
            }
            NextArmState::Idle if !self.enabled => TextKey::AutodjHandoffUnavailable.into(),
            NextArmState::Idle => say::CommonHandoffTo { deck: other_deck }.say(),
        }
    }
}

/// Reason why AutoDJ computed virtual trim/skip bounds on a deck.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrimReason {
    #[default]
    Silence,
    IntroOutro,
}

/// Virtual cue-in and mix-out bounds computed by AutoDJ for waveform visualization.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AutoCueBounds {
    /// Non-zero virtual entry point in track seconds (`0.0..cue_in_sec` skipped).
    pub cue_in_sec: Option<f64>,
    /// Early virtual exit point in track seconds (`mix_out_sec..duration` skipped).
    pub mix_out_sec: Option<f64>,
    pub reason: TrimReason,
}

/// Active transition status surfaced in 1-Deck mode while the hidden shadow deck mixes in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SingleDeckMixState {
    pub incoming_title: Option<String>,
    /// Normalized transition progress in `0.0..=1.0`.
    pub progress: f32,
}

/// Read-only visual telemetry snapshot computed by [`AutoDjEngine`] for UI rendering.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AutoDjVisualState {
    /// Per-deck `NEXT` button state (`[Deck A, Deck B]`).
    pub deck_next: [NextArmState; 2],
    /// Per-deck directional handoff button view-model (`[Deck A, Deck B]`).
    pub handoff: [DeckHandoffState; 2],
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
    /// Active shadow-deck mix status while a transition is running (used by 1-Deck header).
    pub single_deck_mix: Option<SingleDeckMixState>,
    /// Per-deck virtual cue-in / mix-out trim bounds for waveform skip overlays and IN/OUT markers.
    pub cue_bounds: [Option<AutoCueBounds>; 2],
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
/// Fraction of the reference windowed RMS below which an intro/outro counts as low energy.
const INTRO_OUTRO_RMS_FRACTION: f64 = 0.5;
/// Largest window used for intro/outro RMS analysis.
const INTRO_OUTRO_MAX_WINDOW_SECONDS: f64 = 0.25;
/// Number of windows to aim for when shrinking windows on very short tracks.
const INTRO_OUTRO_TARGET_WINDOWS: usize = 16;
/// Incoming target positions at or below this many seconds seek to the virtual cue-in.
const CUE_IN_NEAR_ZERO_SECONDS: f64 = 0.05;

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

/// Resolves a configured length directly (without Quick Cut's one-beat override) in rendered
/// seconds.
fn transition_length_seconds(
    length: TransitionLength,
    analysis: Option<&TrackAnalysis>,
    source_pitch_pct: f32,
) -> f32 {
    let seconds = match length {
        TransitionLength::Beats(beats) => {
            let count = beats.max(1) as f32;
            count * deck_beat_seconds(analysis, source_pitch_pct).unwrap_or(FALLBACK_BEAT_SECONDS)
        }
        TransitionLength::Seconds(seconds) => {
            if seconds.is_finite() && seconds > 0.0 {
                seconds
            } else {
                DEFAULT_TRANSITION_SECONDS
            }
        }
    };
    if seconds.is_finite() {
        seconds.max(MIN_TRANSITION_SECONDS)
    } else {
        DEFAULT_TRANSITION_SECONDS
    }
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
    match style {
        TransitionStyle::QuickCut => {
            let seconds =
                deck_beat_seconds(analysis, source_pitch_pct).unwrap_or(FALLBACK_BEAT_SECONDS);
            if seconds.is_finite() {
                seconds.max(MIN_TRANSITION_SECONDS)
            } else {
                DEFAULT_TRANSITION_SECONDS
            }
        }
        _ => transition_length_seconds(length, analysis, source_pitch_pct),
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

// ── Trim silence / intro-outro bounds ───────────────────────────────────────────────────────

/// Track seconds in one zoom-peak bucket: 128 frames at the track's own rate, which follows from
/// how many buckets cover its length.
fn zoom_peak_bucket_seconds(buckets: usize, duration_sec: f64) -> f64 {
    let stride = ZOOM_PEAK_STRIDE_FRAMES as f64;
    let miss = |rate: u32| (duration_sec * f64::from(rate) / stride - buckets as f64).abs();
    let rate = ENGINE_RATES
        .into_iter()
        .min_by(|a, b| miss(*a).total_cmp(&miss(*b)))
        .unwrap_or(ENGINE_RATE);
    stride / f64::from(rate)
}

fn valid_bounds(bounds: (f64, f64), duration: f64) -> bool {
    bounds.0.is_finite()
        && bounds.1.is_finite()
        && bounds.0 >= 0.0
        && bounds.1 <= duration + 1.0e-9
        && bounds.0 < bounds.1
}

/// Finds the audible region after skipping leading/trailing peaks below `threshold_db`.
///
/// `peaks` is the deck's zoom-peak envelope (one absolute peak per `ZOOM_PEAK_STRIDE_FRAMES`).
/// Returns `(cue_in, mix_out)` in track seconds and falls back to `(0.0, duration)` for invalid
/// durations, empty peaks or an entirely silent track.
pub(crate) fn compute_trim_silence_bounds(
    peaks: &[f32],
    duration_sec: f64,
    threshold_db: f32,
) -> (f64, f64) {
    if !duration_sec.is_finite() || duration_sec <= 0.0 {
        return (0.0, 0.0);
    }
    let fallback = (0.0, duration_sec);
    if peaks.is_empty() || !threshold_db.is_finite() {
        return fallback;
    }
    let threshold = 10_f32.powf(threshold_db / 20.0);
    let Some(first) = peaks
        .iter()
        .position(|peak| peak.is_finite() && peak.abs() >= threshold)
    else {
        return fallback;
    };
    let Some(last) = peaks
        .iter()
        .rposition(|peak| peak.is_finite() && peak.abs() >= threshold)
    else {
        return fallback;
    };
    let bucket_secs = zoom_peak_bucket_seconds(peaks.len(), duration_sec);
    let cue_in = (first as f64 * bucket_secs).clamp(0.0, duration_sec);
    let mix_out = ((last + 1) as f64 * bucket_secs).min(duration_sec);
    if !cue_in.is_finite() || !mix_out.is_finite() || cue_in >= mix_out {
        return fallback;
    }
    (cue_in, mix_out)
}

/// Resolves `(cue_in, mix_out)` for the Trim Intro/Outro automix type.
///
/// Hot cues take priority when present: the earliest cue sets the cue-in and a latest cue past
/// the track midpoint sets the mix-out. Without usable hot cues, windowed RMS energy over the
/// audible region finds where the intro rises above and the outro drops below half the reference
/// windowed RMS. `trim_silence` bounds are always respected and the result never collapses to an
/// empty span.
pub(crate) fn compute_intro_outro_bounds(
    peaks: &[f32],
    duration_sec: f64,
    hot_cues: &[HotCue],
    trim_silence: bool,
) -> (f64, f64) {
    if !duration_sec.is_finite() || duration_sec <= 0.0 {
        return (0.0, 0.0);
    }
    let fallback = (0.0, duration_sec);
    let trim_bounds = if trim_silence {
        compute_trim_silence_bounds(peaks, duration_sec, TRIM_SILENCE_THRESHOLD_DB)
    } else {
        fallback
    };
    let trim_bounds = if valid_bounds(trim_bounds, duration_sec) {
        trim_bounds
    } else {
        fallback
    };

    let mut earliest: Option<f64> = None;
    let mut latest: Option<f64> = None;
    for cue in hot_cues {
        let position = cue.position_seconds;
        if !position.is_finite() || position < 0.0 || position > duration_sec {
            continue;
        }
        earliest = Some(earliest.map_or(position, |current| current.min(position)));
        latest = Some(latest.map_or(position, |current| current.max(position)));
    }
    if let (Some(earliest), Some(latest)) = (earliest, latest) {
        let cue_in = trim_bounds.0.max(earliest);
        let mix_out = if latest > duration_sec * 0.5 {
            trim_bounds.1.min(latest)
        } else {
            trim_bounds.1
        };
        if valid_bounds((cue_in, mix_out), duration_sec) {
            return (cue_in, mix_out);
        }
        return trim_bounds;
    }

    if peaks.is_empty() {
        return trim_bounds;
    }
    let bucket_secs = zoom_peak_bucket_seconds(peaks.len(), duration_sec);
    let start_bucket = ((trim_bounds.0 / bucket_secs).floor().max(0.0) as usize).min(peaks.len());
    let end_bucket =
        ((trim_bounds.1 / bucket_secs).ceil().max(0.0) as usize).clamp(start_bucket, peaks.len());
    let region = &peaks[start_bucket..end_bucket];
    if region.len() < 2 {
        return trim_bounds;
    }
    let max_window = (INTRO_OUTRO_MAX_WINDOW_SECONDS / bucket_secs)
        .round()
        .max(1.0) as usize;
    let window = max_window
        .min((region.len() / INTRO_OUTRO_TARGET_WINDOWS).max(1))
        .max(1);
    let energies: Vec<f64> = region
        .chunks(window)
        .map(|chunk| {
            let sum_sq: f64 = chunk
                .iter()
                .map(|peak| {
                    let value = if peak.is_finite() {
                        f64::from(peak.abs())
                    } else {
                        0.0
                    };
                    value * value
                })
                .sum();
            (sum_sq / chunk.len() as f64).sqrt()
        })
        .collect();
    let max_energy = energies.iter().copied().fold(0.0_f64, f64::max);
    let mut sorted = energies.clone();
    sorted.sort_by(f64::total_cmp);
    let median = if sorted.len().is_multiple_of(2) {
        (sorted[sorted.len() / 2 - 1] + sorted[sorted.len() / 2]) * 0.5
    } else {
        sorted[sorted.len() / 2]
    };
    let reference = median.max(max_energy * 0.5);
    if !reference.is_finite() || reference <= 0.0 {
        return trim_bounds;
    }
    let threshold = reference * INTRO_OUTRO_RMS_FRACTION;
    let Some(first_audible) = energies.iter().position(|energy| *energy >= threshold) else {
        return trim_bounds;
    };
    let last_audible = energies
        .iter()
        .rposition(|energy| *energy >= threshold)
        .unwrap_or(first_audible);
    let found_in = (start_bucket as f64 + (first_audible * window) as f64) * bucket_secs;
    let region_end_buckets = ((last_audible + 1) * window).min(region.len());
    let found_out = (start_bucket as f64 + region_end_buckets as f64) * bucket_secs;
    let cue_in = found_in.clamp(trim_bounds.0, trim_bounds.1);
    let mix_out = found_out.clamp(trim_bounds.0, trim_bounds.1);
    if valid_bounds((cue_in, mix_out), duration_sec) {
        (cue_in, mix_out)
    } else {
        trim_bounds
    }
}

/// Projects raw `(cue_in, mix_out)` bounds onto the visual [`AutoCueBounds`] contract: either
/// boundary is only reported when it actually trims away at least 0.05 s, and `None` is returned
/// when nothing would be trimmed.
fn auto_cue_bounds_from_raw(
    bounds: (f64, f64),
    duration_sec: f64,
    reason: TrimReason,
) -> Option<AutoCueBounds> {
    let (cue_in, mix_out) = bounds;
    let cue_in_sec = (cue_in > 0.05).then_some(cue_in);
    let mix_out_sec = (mix_out + 0.05 < duration_sec).then_some(mix_out);
    if cue_in_sec.is_none() && mix_out_sec.is_none() {
        return None;
    }
    Some(AutoCueBounds {
        cue_in_sec,
        mix_out_sec,
        reason,
    })
}

/// Computes the virtual trim/skip bounds shown on a FILE deck's waveforms.
///
/// `TrimIntroOutro` takes priority; otherwise `trim_silence` uses the silence threshold. Either
/// boundary is only reported when it actually trims away at least 0.05 s, and `None` is returned
/// when nothing would be trimmed or the track has no peak envelope.
pub(crate) fn compute_auto_cue_bounds(
    peaks: &[f32],
    duration_sec: f64,
    hot_cues: &[HotCue],
    config: &AutoDjConfig,
) -> Option<AutoCueBounds> {
    if !duration_sec.is_finite() || duration_sec <= 0.0 || peaks.is_empty() {
        return None;
    }
    if config.automix_type == AutomixType::TrimIntroOutro {
        auto_cue_bounds_from_raw(
            compute_intro_outro_bounds(peaks, duration_sec, hot_cues, config.trim_silence),
            duration_sec,
            TrimReason::IntroOutro,
        )
    } else if config.trim_silence {
        auto_cue_bounds_from_raw(
            compute_trim_silence_bounds(peaks, duration_sec, TRIM_SILENCE_THRESHOLD_DB),
            duration_sec,
            TrimReason::Silence,
        )
    } else {
        None
    }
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

// ── Automix mode resolution ────────────────────────────────────────────────────────────────

/// Resolved runtime behavior for one transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffectiveMode {
    /// One of the selected transition styles (or the Smart fallback Blend crossfade).
    Style(TransitionStyle),
    /// Fade the outgoing deck to silence while cutting the incoming deck in at full gain.
    FadeOutCutIn,
    /// Instant zero-overlap cut at the outgoing track's effective end.
    BackToBack,
}

/// Pure automix-type resolution for a pair of tracks.
///
/// `Smart` runs the selected `style` only when `bpm_window` is enabled and both BPMs are valid
/// and match within the window after the source pitch. Otherwise it falls back to an equal-power
/// `Blend` crossfade. `TrimIntroOutro` uses the selected style around the intro/outro bounds;
/// `FadeOutCutIn` and `BackToBack` map to their dedicated runtime macros.
pub(crate) fn resolve_effective_mode(
    automix_type: AutomixType,
    style: TransitionStyle,
    bpm_window: BpmMatchWindow,
    source_bpm: Option<f64>,
    target_bpm: Option<f64>,
    source_pitch_percent: f32,
) -> EffectiveMode {
    match automix_type {
        AutomixType::FadeOutCutIn => EffectiveMode::FadeOutCutIn,
        AutomixType::BackToBack => EffectiveMode::BackToBack,
        AutomixType::TrimIntroOutro => EffectiveMode::Style(style),
        AutomixType::Smart => {
            let beatmatched = match (source_bpm, target_bpm) {
                (Some(source), Some(target)) if is_valid_bpm(source) && is_valid_bpm(target) => {
                    let rate = 1.0 + f64::from(source_pitch_percent) / 100.0;
                    bpm_window != BpmMatchWindow::Off
                        && rate.is_finite()
                        && rate > 0.0
                        && matched_pitch_percent(source * rate, target, bpm_window).is_some()
                }
                _ => false,
            };
            EffectiveMode::Style(if beatmatched {
                style
            } else {
                TransitionStyle::Blend
            })
        }
    }
}

fn resolved_mode_for_decks(
    state: &State,
    config: &AutoDjConfig,
    source_deck: usize,
    target_deck: usize,
) -> EffectiveMode {
    let source_bpm = state.deck_analysis(source_deck).and_then(analysis_bpm);
    let target_bpm = state.deck_analysis(target_deck).and_then(analysis_bpm);
    let source_pitch = state.params.get(ParamId::DECK_PITCHES[source_deck]);
    resolve_effective_mode(
        config.automix_type,
        config.style,
        config.bpm_window,
        source_bpm,
        target_bpm,
        source_pitch,
    )
}

fn resolved_total_seconds(
    mode: EffectiveMode,
    length: TransitionLength,
    analysis: Option<&TrackAnalysis>,
    source_pitch_pct: f32,
) -> f32 {
    match mode {
        EffectiveMode::Style(style) => {
            transition_total_seconds(style, length, analysis, source_pitch_pct)
        }
        EffectiveMode::FadeOutCutIn => {
            transition_length_seconds(length, analysis, source_pitch_pct)
        }
        EffectiveMode::BackToBack => MIN_TRANSITION_SECONDS,
    }
}

fn transition_outro_buffer_seconds(mode: EffectiveMode) -> f32 {
    match mode {
        EffectiveMode::BackToBack => 0.0,
        EffectiveMode::Style(_) | EffectiveMode::FadeOutCutIn => AUTO_OUTRO_BUFFER_SECONDS,
    }
}

// ── Macro runtime ───────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
struct SavedEq {
    source_deck: usize,
    target_deck: usize,
    bands: &'static [usize],
    source_lows: [f32; 2],
    target_lows: [f32; 2],
}

/// Bands Bass Swap dips and swaps for the isolator mode at transition start. In Club, band 1 is
/// LO-MID (250 to 1,000 Hz), so only band 0 takes part. Standard and Sound System keep both low
/// bands.
fn bass_swap_bands(params: &ParamStore) -> &'static [usize] {
    match params.isolator_mode() {
        IsolatorMode::Club => &[0],
        IsolatorMode::SoundSystem | IsolatorMode::Standard => &[0, 1],
    }
}

/// Values temporarily overridden by a macro. Restoration happens from the post-mute cleanup path
/// or from a manual takeover finalized with [`AutoDjEngine::disengage_manual_override_with`].
#[derive(Clone, Debug, Default)]
struct SavedParams {
    crossfader_curve: Option<f32>,
    eq: Option<SavedEq>,
    echo_send: Option<(usize, f32)>,
    source_fader: Option<(usize, f32)>,
}

impl SavedParams {
    fn restore(&self, params: &ParamStore) {
        if let Some(curve) = self.crossfader_curve {
            write_param_if_changed(params, ParamId::CROSSFADER_CURVE, curve);
        }
        if let Some(eq) = self.eq.as_ref() {
            for (position, &band) in eq.bands.iter().enumerate() {
                write_param_if_changed(
                    params,
                    ParamId::BAND_GAINS[eq.source_deck][band],
                    eq.source_lows[position],
                );
                write_param_if_changed(
                    params,
                    ParamId::BAND_GAINS[eq.target_deck][band],
                    eq.target_lows[position],
                );
            }
        }
        if let Some((deck, send)) = self.echo_send {
            write_param_if_changed(params, ParamId::DECK_ECHO_SENDS[deck], send);
        }
        if let Some((deck, fader)) = self.source_fader {
            write_param_if_changed(params, ParamId::DECK_FADERS[deck], fader);
        }
    }
}

struct MacroRuntime {
    origin: f32,
    mode: EffectiveMode,
    source_deck: usize,
    target_deck: usize,
    total_sec: f32,
    swap_fraction: f32,
    bass_swapped: bool,
    last_wash_hz: Option<f32>,
    saved: SavedParams,
}

impl MacroRuntime {
    /// Test/shared constructor for the classic style macros.
    #[cfg(test)]
    fn start(
        params: &ParamStore,
        style: TransitionStyle,
        source_deck: usize,
        target_deck: usize,
        total_sec: f32,
        swap_fraction: f32,
    ) -> Self {
        Self::start_mode(
            params,
            EffectiveMode::Style(style),
            source_deck,
            target_deck,
            total_sec,
            swap_fraction,
        )
    }

    /// Captures temporary values and prepares the forced curve/incoming low dip.
    /// Call `apply(params, 0.0)` for the initial frame.
    fn start_mode(
        params: &ParamStore,
        mode: EffectiveMode,
        source_deck: usize,
        target_deck: usize,
        total_sec: f32,
        swap_fraction: f32,
    ) -> Self {
        let mut saved = SavedParams {
            crossfader_curve: Some(params.get(ParamId::CROSSFADER_CURVE)),
            ..SavedParams::default()
        };
        // Style macros glide with the engine's equal-power Blend curve. Fade Out / Cut In forces
        // the Cut curve at centre so both decks stay at full gain while only the outgoing deck
        // fader fades. The user's curve returns in post-mute cleanup.
        let forced_curve = match mode {
            EffectiveMode::FadeOutCutIn => 1.0,
            EffectiveMode::Style(_) | EffectiveMode::BackToBack => 0.0,
        };
        write_param_if_changed(params, ParamId::CROSSFADER_CURVE, forced_curve);
        match mode {
            EffectiveMode::Style(TransitionStyle::BassSwap) => {
                let bands = bass_swap_bands(params);
                let mut source_lows = [0.0; 2];
                let mut target_lows = [0.0; 2];
                for (position, &band) in bands.iter().enumerate() {
                    source_lows[position] = params.get(ParamId::BAND_GAINS[source_deck][band]);
                    target_lows[position] = params.get(ParamId::BAND_GAINS[target_deck][band]);
                }
                saved.eq = Some(SavedEq {
                    source_deck,
                    target_deck,
                    bands,
                    source_lows,
                    target_lows,
                });
                for &band in bands {
                    write_param_if_changed(
                        params,
                        ParamId::BAND_GAINS[target_deck][band],
                        BASS_DIP_DB,
                    );
                }
            }
            EffectiveMode::Style(TransitionStyle::EchoOut) => {
                saved.echo_send = Some((
                    source_deck,
                    params.get(ParamId::DECK_ECHO_SENDS[source_deck]),
                ));
            }
            EffectiveMode::FadeOutCutIn => {
                saved.source_fader =
                    Some((source_deck, params.get(ParamId::DECK_FADERS[source_deck])));
            }
            EffectiveMode::Style(
                TransitionStyle::Blend | TransitionStyle::FilterWash | TransitionStyle::QuickCut,
            )
            | EffectiveMode::BackToBack => {}
        }
        Self {
            origin: params.get(ParamId::CROSSFADER),
            mode,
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
        (self.mode == EffectiveMode::Style(TransitionStyle::FilterWash)).then_some(self.source_deck)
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

        let position = match self.mode {
            EffectiveMode::Style(TransitionStyle::Blend | TransitionStyle::QuickCut) => {
                blend_position(self.origin, self.target_deck, progress)
            }
            EffectiveMode::Style(TransitionStyle::BassSwap) => {
                if !self.bass_swapped && progress + 1.0e-6 >= self.swap_fraction {
                    if let Some(eq) = self.saved.eq.as_ref() {
                        for (position, &band) in eq.bands.iter().enumerate() {
                            write_param_if_changed(
                                params,
                                ParamId::BAND_GAINS[eq.source_deck][band],
                                BASS_DIP_DB,
                            );
                            write_param_if_changed(
                                params,
                                ParamId::BAND_GAINS[eq.target_deck][band],
                                eq.target_lows[position],
                            );
                        }
                    }
                    self.bass_swapped = true;
                }
                bass_swap_position(self.origin, self.target_deck, self.swap_fraction, progress)
            }
            EffectiveMode::Style(TransitionStyle::EchoOut) => {
                let original = self.saved.echo_send.map_or(0.0, |(_, original)| original);
                let echo_progress = progress / ECHO_LEAD_FRACTION;
                let send = lerp(original, 1.0, smoothstep(echo_progress));
                write_param_if_changed(params, ParamId::DECK_ECHO_SENDS[self.source_deck], send);
                let fade_progress = (progress - ECHO_LEAD_FRACTION) / (1.0 - ECHO_LEAD_FRACTION);
                lerp(source_side, target_side, smoothstep(fade_progress))
            }
            EffectiveMode::Style(TransitionStyle::FilterWash) => {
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
            EffectiveMode::FadeOutCutIn => {
                if let Some((deck, saved_db)) = self.saved.source_fader {
                    let db = lerp(saved_db, GAIN_MIN_DB, smoothstep(progress));
                    write_param_if_changed(params, ParamId::DECK_FADERS[deck], db);
                }
                if progress >= 1.0 { target_side } else { 0.0 }
            }
            EffectiveMode::BackToBack => target_side,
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

/// Inspects the Prepare slice by reference then scans active library rows, skipping played,
/// missing, active and previously failed paths. Returns the chosen candidate and the number of
/// Prepare entries consumed (skipped entries plus the chosen head).
fn select_candidate_ref<P, R>(
    prepare: &[PathBuf],
    mut prepare_meta: P,
    rows: R,
    active_keys: &HashSet<String>,
    failed_keys: &HashSet<String>,
) -> (Option<CandidateInfo>, usize)
where
    P: FnMut(&Path) -> PrepareMeta,
    R: IntoIterator<Item = QueueRow>,
{
    let mut consumed = 0;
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
        return (
            Some(CandidateInfo {
                path: path.clone(),
                title: normalize_title(&meta.title, path),
                origin: CandidateOrigin::Prepare,
            }),
            consumed,
        );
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
        return (
            Some(CandidateInfo {
                path: row.path.clone(),
                title: normalize_title(&row.title, &row.path),
                origin: CandidateOrigin::Library,
            }),
            consumed,
        );
    }
    (None, consumed)
}

/// Drains the Prepare FIFO (when `drain_prepare`) then scans active library rows, skipping
/// played, missing, active and previously failed paths. With `drain_prepare == false` the
/// Prepare list is only inspected, which keeps `next_label` read-only.
#[cfg(test)]
fn select_candidate<P, R>(
    prepare: &mut Vec<PathBuf>,
    drain_prepare: bool,
    prepare_meta: P,
    rows: R,
    active_keys: &HashSet<String>,
    failed_keys: &HashSet<String>,
) -> Option<CandidateInfo>
where
    P: FnMut(&Path) -> PrepareMeta,
    R: IntoIterator<Item = QueueRow>,
{
    let (found, consumed) =
        select_candidate_ref(prepare, prepare_meta, rows, active_keys, failed_keys);
    if drain_prepare && consumed > 0 {
        prepare.drain(0..consumed);
    }
    found
}

fn format_next_label(candidate: &CandidateInfo) -> Text {
    let title = normalize_title(&candidate.title, &candidate.path);
    match candidate.origin {
        CandidateOrigin::Prepare => say::AutodjNextQueue { title }.say(),
        CandidateOrigin::Library => say::AutodjNext { title }.say(),
    }
}

fn playlist_has_missing_path(playlist: &ImportedPlaylist, key: &str) -> bool {
    playlist
        .tracks
        .iter()
        .any(|track| track.missing && path_cache_key(&track.path) == key)
        || playlist
            .children
            .iter()
            .any(|child| playlist_has_missing_path(child, key))
}

fn prepare_meta(state: &State, path: &Path) -> PrepareMeta {
    let key = path_cache_key(path);
    // Indexed O(1) title lookup across local entries and imported virtual tracks.
    let title = state.library.title_for_path(path);
    // Folder tracks are marked missing by the file check; imported tracks carry their own flag.
    let missing = state.library.missing_files.contains(&key)
        || state.library.virtual_crates.iter().any(|virtual_crate| {
            virtual_crate
                .playlists
                .iter()
                .any(|playlist| playlist_has_missing_path(playlist, &key))
        });
    PrepareMeta {
        title,
        missing,
        played: state.library.played_tracks.contains(&key),
    }
}

fn virtual_track_for_row<'a>(
    state: &'a State,
    crate_id: &str,
    playlist_path: &[usize],
    track_index: usize,
) -> Option<&'a ImportedTrack> {
    let virtual_crate = state
        .library
        .virtual_crates
        .iter()
        .find(|virtual_crate| virtual_crate.id == crate_id)?;
    let mut current = virtual_crate.playlists.get(*playlist_path.first()?)?;
    for &index in &playlist_path[1..] {
        current = current.children.get(index)?;
    }
    current.tracks.get(track_index)
}

fn queue_rows(state: &State, source: usize) -> impl Iterator<Item = QueueRow> + '_ {
    let source_key = if source == 0 {
        (!state.deck_source_live(0))
            .then(|| state.deck_track_paths[0].as_deref())
            .flatten()
            .map(path_cache_key)
    } else if state.settings.layout == crate::LayoutMode::SingleDeck || state.deck_source_live(1) {
        None
    } else {
        state.deck_track_paths[1].as_deref().map(path_cache_key)
    };
    state
        .library_view_cache
        .rows
        .iter()
        .filter_map(move |row_id| {
            let (path, title, missing) = match row_id {
                LibraryRowId::Local(index) => {
                    let entry = state.library.entries.get(*index)?;
                    (
                        entry.path.clone(),
                        normalize_title(&entry.title, &entry.path),
                        state.library.is_file_missing(&entry.path),
                    )
                }
                LibraryRowId::Virtual {
                    crate_id,
                    playlist,
                    track,
                } => {
                    let track = virtual_track_for_row(state, crate_id, playlist, *track)?;
                    (
                        track.path.clone(),
                        normalize_title(&track.title, &track.path),
                        track.missing,
                    )
                }
            };
            let key = path_cache_key(&path);
            let active = source_key.as_deref() == Some(key.as_str());
            let played = state.library.played_tracks.contains(&key);
            Some(QueueRow {
                path,
                title,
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
            missing: state.library.is_file_missing(&entry.path),
            played: state.library.played_tracks.contains(&key),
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

/// Readiness of an asynchronous paused preload. `unsettled` is the deck's newest load without an
/// adopted outcome and `loaded` the load its current track came from. A superseded, refused or
/// failed load is a failure, never a ready target.
fn preload_status(
    request: u64,
    unsettled: Option<u64>,
    loaded: u64,
    path_matches: bool,
) -> PreloadStatus {
    match unsettled {
        Some(current) if current == request => PreloadStatus::Loading,
        None if loaded == request && path_matches => PreloadStatus::Ready,
        _ => PreloadStatus::Failed,
    }
}

/// Read-only progress for a pending paused preload.
fn preload_progress_status(state: &State, preload: &PreloadState) -> PreloadStatus {
    let deck = preload.target_deck;
    preload_status(
        preload.request_id,
        state.engine.unsettled_deck_load(deck),
        state.deck_loaded_request[deck],
        state.deck_track_paths[deck].as_deref() == Some(preload.candidate.path.as_path()),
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
    target_deck: usize,
    restore: CleanupRestore,
}

struct ActiveTransition {
    runtime: MacroRuntime,
    elapsed_sec: f32,
    candidate: Option<CandidateInfo>,
}

struct PreloadState {
    candidate: CandidateInfo,
    source_deck: usize,
    target_deck: usize,
    /// The deck load this preload waits for, or that its already loaded track came from.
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
    /// True for an AUTO continuous handoff; false for a one-shot manual handoff.
    continuous: bool,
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
    block_reason: Option<TextKey>,
    label: Text,
}

impl NextLabelCache {
    fn matches(
        &self,
        view_revision: u64,
        label_generation: u64,
        auto_enabled: bool,
        prepare_len: usize,
        played_len: usize,
        block_reason: Option<TextKey>,
    ) -> bool {
        self.view_revision == view_revision
            && self.label_generation == label_generation
            && self.auto_enabled == auto_enabled
            && self.prepare_len == prepare_len
            && self.played_len == played_len
            && self.block_reason == block_reason
    }
}

const FNV1A_SEED: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv1a_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn fnv1a_path(hash: u64, path: &Path) -> u64 {
    fnv1a_bytes(hash, path.to_string_lossy().as_bytes())
}

fn hot_cues_hash(hot_cues: &[HotCue]) -> u64 {
    let mut hash = fnv1a_bytes(FNV1A_SEED, &(hot_cues.len() as u64).to_le_bytes());
    for cue in hot_cues {
        hash = fnv1a_bytes(hash, &[cue.index]);
        hash = fnv1a_bytes(hash, &cue.position_seconds.to_bits().to_le_bytes());
    }
    hash
}

/// Memoized `AutoCueBounds` entry for one deck, keyed by track identity + effective config.
#[derive(Clone, Copy, Debug)]
struct CachedCueBounds {
    track_gen: u64,
    duration_bits: u64,
    hot_cue_hash: u64,
    trim_silence: bool,
    automix_type: AutomixType,
    raw_bounds: (f64, f64),
    bounds: Option<AutoCueBounds>,
}

impl CachedCueBounds {
    fn matches(
        &self,
        track_gen: u64,
        duration_bits: u64,
        hot_cue_hash: u64,
        trim_silence: bool,
        automix_type: AutomixType,
    ) -> bool {
        self.track_gen == track_gen
            && self.duration_bits == duration_bits
            && self.hot_cue_hash == hot_cue_hash
            && self.trim_silence == trim_silence
            && self.automix_type == automix_type
    }
}

fn compute_cached_cue_bounds(
    peaks: Option<&[f32]>,
    duration_sec: f64,
    hot_cues: &[HotCue],
    config: &AutoDjConfig,
    track_gen: u64,
    duration_bits: u64,
    hot_cue_hash: u64,
) -> CachedCueBounds {
    let bounds = peaks
        .and_then(|peak_slice| compute_auto_cue_bounds(peak_slice, duration_sec, hot_cues, config));
    let raw_bounds = if config.automix_type == AutomixType::TrimIntroOutro {
        compute_intro_outro_bounds(
            peaks.unwrap_or(&[]),
            duration_sec,
            hot_cues,
            config.trim_silence,
        )
    } else if config.trim_silence {
        peaks.map_or((0.0, duration_sec), |peak_slice| {
            compute_trim_silence_bounds(peak_slice, duration_sec, TRIM_SILENCE_THRESHOLD_DB)
        })
    } else {
        (0.0, duration_sec)
    };
    CachedCueBounds {
        track_gen,
        duration_bits,
        hot_cue_hash,
        trim_silence: config.trim_silence,
        automix_type: config.automix_type,
        raw_bounds,
        bounds,
    }
}

/// Cache key for the peeked next candidate. Every input that can change candidate selection is
/// folded into one of these fields so a hit is always equivalent to recomputing the scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PeekCacheKey {
    library_view_version: u64,
    played_len: usize,
    prepare_len: usize,
    failed_len: usize,
    prepare_hash: u64,
    failed_hash: u64,
    deck_paths_hash: u64,
}

#[derive(Clone, Debug)]
struct PeekCache {
    key: PeekCacheKey,
    candidate: Option<CandidateInfo>,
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
        _ => before == after,
    }
}

/// Structural visual diff used outside Single-Deck layout: shadow-mix progress is animated
/// telemetry there, so only its incoming-title/visibility changes count as structural.
fn visual_structure_changed(before: &AutoDjVisualState, after: &AutoDjVisualState) -> bool {
    let before_mix = before
        .single_deck_mix
        .as_ref()
        .map(|mix| &mix.incoming_title);
    let after_mix = after
        .single_deck_mix
        .as_ref()
        .map(|mix| &mix.incoming_title);
    before.deck_next != after.deck_next
        || before.handoff != after.handoff
        || before.countdown_beat != after.countdown_beat
        || before.mix_out != after.mix_out
        || before.cue_bounds != after.cue_bounds
        || before.auto_owns_crossfader != after.auto_owns_crossfader
        || before.sweep_direction != after.sweep_direction
        || before.up_next_deck != after.up_next_deck
        || before.queue_badge != after.queue_badge
        || before_mix != after_mix
}

#[derive(Default)]
pub struct AutoDjEngine {
    pub config: AutoDjConfig,
    active_transition: Option<ActiveTransition>,
    preload: Option<PreloadState>,
    armed_next: Option<ArmedDeckNext>,
    pending_swap: Option<PendingSwap>,
    cleanup: Option<CleanupPending>,
    last_completed_target: Option<DeckId>,
    failed_preloads: HashSet<String>,
    label_generation: u64,
    next_label_cache: RefCell<Option<NextLabelCache>>,
    cue_bounds_cache: RefCell<[Option<CachedCueBounds>; 2]>,
    peek_cache: RefCell<Option<PeekCache>>,
    manual_takeover_released: bool,
    takeover_notice_secs: f32,
    auto_enabled_last: bool,
    last_visual: Option<AutoDjVisualState>,
}

impl AutoDjEngine {
    /// Read from the jobs themselves, in the order they take over from each other. A standby
    /// track loaded for later, with AUTO off, is not something in progress.
    pub fn phase(&self) -> AutoDjPhase {
        if let Some(active) = &self.active_transition {
            return AutoDjPhase::Transitioning {
                elapsed_sec: active.elapsed_sec,
                total_sec: active.runtime.total_sec,
                source_deck: active.runtime.source_deck,
                target_deck: active.runtime.target_deck,
            };
        }
        if let Some(cleanup) = &self.cleanup {
            return AutoDjPhase::CleaningUp {
                source_deck: cleanup.source_deck,
                target_deck: cleanup.target_deck,
            };
        }
        let auto = self.config.auto_enabled;
        if let Some(armed) = &self.armed_next {
            let decoding = self.preload.as_ref().is_some_and(|preload| {
                preload.target_deck == armed.target_deck && !preload.ready_notified
            });
            return if decoding {
                AutoDjPhase::Preloading
            } else {
                AutoDjPhase::Armed
            };
        }
        let preloading = self
            .preload
            .as_ref()
            .is_some_and(|preload| auto || preload.trigger_immediately);
        if preloading || (auto && self.pending_swap.is_some()) {
            AutoDjPhase::Preloading
        } else if self.config.mix_armed && !auto {
            AutoDjPhase::Armed
        } else {
            AutoDjPhase::Idle
        }
    }

    fn invalidate_label_cache(&mut self) {
        self.label_generation = self.label_generation.wrapping_add(1);
        self.next_label_cache.borrow_mut().take();
    }

    fn cached_next_label(&self) -> Option<Text> {
        self.next_label_cache
            .borrow()
            .as_ref()
            .map(|cache| cache.label.clone())
    }

    /// Drops all pending AutoDJ runtime state. Callers with engine/parameter access should use
    /// [`Self::disengage_manual_override_with`] so temporary macro values are restored and the
    /// outgoing deck is paused before this reset.
    fn clear_override_state(&mut self) {
        self.config.auto_enabled = false;
        self.active_transition = None;
        self.preload = None;
        self.armed_next = None;
        self.pending_swap = None;
        self.failed_preloads.clear();
        self.cleanup = None;
        self.manual_takeover_released = true;
        self.auto_enabled_last = false;
        self.invalidate_label_cache();
        self.last_visual = None;
        self.peek_cache.borrow_mut().take();
    }

    /// Legacy manual takeover: drops the pending macro and disables AUTO without touching mixer
    /// parameters or audio transport. Prefer [`Self::disengage_manual_override_with`] when
    /// `params`, `engine` and `deck_playing` are available.
    #[cfg(test)]
    pub fn disengage_manual_override(&mut self) {
        self.last_completed_target = None;
        self.clear_override_state();
    }

    /// Manual takeover / override teardown with mixer access: restores any temporary macro
    /// parameters, clears the outgoing deck's transition high-pass, pauses the outgoing source
    /// deck and disables AUTO. The crossfader position is left untouched.
    pub fn disengage_manual_override_with(
        &mut self,
        params: &ParamStore,
        engine: &Engine,
        deck_playing: &mut [bool; 2],
    ) {
        self.last_completed_target = None;
        if let Some(active) = self.active_transition.take() {
            let source_deck = active.runtime.source_deck;
            active.runtime.saved.restore(params);
            engine.set_transition_highpass(source_deck, 0.0);
            engine.pause_deck(source_deck);
            deck_playing[source_deck] = false;
        } else if let Some(cleanup) = self.cleanup.take() {
            let source_deck = cleanup.source_deck;
            cleanup.restore.saved.restore(params);
            engine.set_transition_highpass(source_deck, 0.0);
            engine.pause_deck(source_deck);
            deck_playing[source_deck] = false;
            self.last_completed_target = Some(cleanup.target_deck);
        }
        self.clear_override_state();
    }

    pub fn is_transitioning(&self) -> bool {
        self.active_transition.is_some()
    }

    /// Warns that the incoming deck's channel fader is turned down. AutoDJ never moves it.
    pub fn incoming_fader_warning(&self, params: &ParamStore) -> Option<Text> {
        let target = self.active_transition.as_ref()?.runtime.target_deck;
        let db = params.get(ParamId::DECK_FADERS[target]);
        let deck = if target == 0 { "A" } else { "B" };
        if db <= GAIN_MIN_DB {
            Some(say::AutodjFaderSilent { deck }.say())
        } else {
            (db <= -0.05).then(|| {
                say::AutodjFaderLow {
                    deck,
                    db: format!("{db:.0}"),
                }
                .say()
            })
        }
    }

    /// The deck whose channel fader AutoDJ is fading out, until it puts the fader back.
    pub fn fading_deck(&self) -> Option<usize> {
        let transition = self.active_transition.as_ref().map(|t| &t.runtime.saved);
        let saved = transition.or(self.cleanup.as_ref().map(|c| &c.restore.saved))?;
        saved.source_fader.map(|(deck, _)| deck)
    }

    pub fn is_cleanup_pending(&self) -> bool {
        self.cleanup.is_some()
    }

    pub fn is_busy(&self) -> bool {
        self.is_transitioning() || self.is_cleanup_pending()
    }

    /// Drops derived UI/queue caches after a config change (`automix_type`, `trim_silence`,
    /// `style`, `length`, `bpm_window`).
    pub fn invalidate_caches(&mut self) {
        self.invalidate_label_cache();
        self.last_visual = None;
        self.cue_bounds_cache.borrow_mut().fill(None);
        self.peek_cache.borrow_mut().take();
    }

    /// Returns and clears the target deck that went live after post-mute cleanup finished.
    pub fn take_completed_target_deck(&mut self) -> Option<DeckId> {
        self.last_completed_target.take()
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
    pub fn block_reason(&self, state: &State) -> Option<TextKey> {
        if !self.config.auto_enabled
            || self.active_transition.is_some()
            || self.armed_next.is_some()
            || self.pending_swap.is_some()
            || self.preload.is_some()
            || self.cleanup.is_some()
        {
            return None;
        }
        let source_deck = self.active_auto_deck(state);
        let target_deck = 1 - source_deck;
        if state.deck_source_live(source_deck) || state.deck_source_live(target_deck) {
            return Some(TextKey::AutodjLiveInput);
        }
        if state.params.get_bool(ParamId::DECK_LOOPS[source_deck])
            || state.params.get_bool(ParamId::DECK_LOOP_ABS[source_deck])
        {
            return Some(TextKey::AutodjLoopActive);
        }
        if !state.engine.is_playing_deck(source_deck) {
            return Some(TextKey::AutodjDeckPaused);
        }
        if self.peek_next_candidate(state).is_none() {
            return Some(TextKey::AutodjNoNext);
        }
        None
    }

    /// Concise footer badge text when AUTO is blocked or preloading.
    pub fn footer_status(&self, state: &State) -> Option<(Text, bool)> {
        if self.takeover_notice_secs > 0.0 && !(self.config.auto_enabled && !self.auto_enabled_last)
        {
            return Some((TextKey::AutodjTakeover.into(), true));
        }
        if let Some(reason) = self.block_reason(state) {
            return Some((reason.into(), true));
        }
        if let Some(preload) = self.preload.as_ref() {
            let title = normalize_title(&preload.candidate.title, &preload.candidate.path);
            let text = if preload.trigger_immediately {
                say::AutodjPreloadingNext { title }.say()
            } else {
                say::AutodjPreloading { title }.say()
            };
            return Some((text, false));
        }
        None
    }

    fn active_deck_keys(&self, state: &State) -> HashSet<String> {
        state.deck_track_paths[self.active_auto_deck(state)]
            .iter()
            .map(|path| path_cache_key(path))
            .collect()
    }

    fn peek_cache_key(&self, state: &State) -> PeekCacheKey {
        let mut prepare_hash = FNV1A_SEED;
        for path in &state.library.prepare {
            prepare_hash = fnv1a_path(prepare_hash, path);
            prepare_hash = fnv1a_bytes(prepare_hash, &[0xff]);
        }
        let mut failed_hash = 0_u64;
        for key in &self.failed_preloads {
            failed_hash ^= fnv1a_bytes(FNV1A_SEED, key.as_bytes());
        }
        let source_deck = self.active_auto_deck(state);
        let mut deck_paths_hash = FNV1A_SEED;
        for deck in 0..2 {
            deck_paths_hash =
                fnv1a_bytes(deck_paths_hash, &[u8::from(state.deck_source_live(deck))]);
            if let Some(path) = state.deck_track_paths[deck].as_deref() {
                deck_paths_hash = fnv1a_path(deck_paths_hash, path);
                deck_paths_hash = fnv1a_bytes(deck_paths_hash, &[0xfe]);
            }
            deck_paths_hash = fnv1a_bytes(deck_paths_hash, &[0xff]);
        }
        deck_paths_hash = fnv1a_bytes(deck_paths_hash, &[source_deck as u8]);
        deck_paths_hash = fnv1a_bytes(
            deck_paths_hash,
            &[u8::from(
                state.settings.layout == crate::LayoutMode::SingleDeck,
            )],
        );
        deck_paths_hash = fnv1a_bytes(
            deck_paths_hash,
            &(state.library_view_cache.rows.len() as u64).to_le_bytes(),
        );
        deck_paths_hash = fnv1a_bytes(
            deck_paths_hash,
            &state.library_view_cache.version.to_le_bytes(),
        );
        deck_paths_hash = fnv1a_bytes(
            deck_paths_hash,
            &(state.library.entries.len() as u64).to_le_bytes(),
        );
        deck_paths_hash = fnv1a_bytes(
            deck_paths_hash,
            &(state.library.virtual_crates.len() as u64).to_le_bytes(),
        );
        let mut selection_hasher = std::collections::hash_map::DefaultHasher::new();
        state.library_selection.hash(&mut selection_hasher);
        deck_paths_hash = fnv1a_bytes(deck_paths_hash, &selection_hasher.finish().to_le_bytes());
        PeekCacheKey {
            library_view_version: state
                .library_view_revision
                .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                ^ state.library_view_cache.version,
            played_len: state.library.played_tracks.len(),
            prepare_len: state.library.prepare.len(),
            failed_len: self.failed_preloads.len(),
            prepare_hash,
            failed_hash,
            deck_paths_hash,
        }
    }

    fn compute_peek_next_candidate(&self, state: &State) -> Option<CandidateInfo> {
        if state.library.prepare.is_empty()
            && state.library_view_cache.rows.is_empty()
            && state.library.entries.is_empty()
        {
            return None;
        }
        let active_keys = self.active_deck_keys(state);
        let (candidate, _) = select_candidate_ref(
            &state.library.prepare,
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
            let empty: &[PathBuf] = &[];
            return select_candidate_ref(
                empty,
                |path| prepare_meta(state, path),
                fallback_library_rows(state, &active_keys),
                &active_keys,
                &self.failed_preloads,
            )
            .0;
        }
        None
    }

    fn peek_next_candidate(&self, state: &State) -> Option<CandidateInfo> {
        let key = self.peek_cache_key(state);
        let cached = {
            let cache = self.peek_cache.borrow();
            cache
                .as_ref()
                .filter(|cache| cache.key == key)
                .map(|cache| cache.candidate.clone())
        };
        if let Some(candidate) = cached {
            return candidate;
        }
        let candidate = self.compute_peek_next_candidate(state);
        *self.peek_cache.borrow_mut() = Some(PeekCache {
            key,
            candidate: candidate.clone(),
        });
        candidate
    }

    fn cue_bounds_entry(&self, state: &State, deck: usize) -> Option<CachedCueBounds> {
        let duration = state.engine.duration_deck_seconds(deck);
        if !duration.is_finite() || duration <= 0.0 || state.deck_source_live(deck) {
            return None;
        }
        let track_gen = state.engine.deck_load_generation(deck);
        let duration_bits = duration.to_bits();
        let hot_cues: &[HotCue] = state
            .deck_analysis(deck)
            .map(|analysis| analysis.hot_cues.as_slice())
            .unwrap_or(&[]);
        let hot_cue_hash = hot_cues_hash(hot_cues);
        let trim_silence = self.config.trim_silence;
        let automix_type = self.config.automix_type;
        {
            let cache = self.cue_bounds_cache.borrow();
            if let Some(entry) = cache[deck].as_ref()
                && entry.matches(
                    track_gen,
                    duration_bits,
                    hot_cue_hash,
                    trim_silence,
                    automix_type,
                )
            {
                return Some(*entry);
            }
        }
        let peaks = state.deck_zoom_peaks(deck);
        let entry = compute_cached_cue_bounds(
            peaks.as_deref(),
            duration,
            hot_cues,
            &self.config,
            track_gen,
            duration_bits,
            hot_cue_hash,
        );
        if peaks.is_some() {
            self.cue_bounds_cache.borrow_mut()[deck] = Some(entry);
        }
        Some(entry)
    }

    /// Effective track end used for AUTO scheduling and the overview mix-out marker.
    fn source_effective_end_seconds(&self, state: &State, source_deck: usize) -> f64 {
        let duration = state.engine.duration_deck_seconds(source_deck);
        if !duration.is_finite() || duration <= 0.0 {
            return 0.0;
        }
        if self.config.automix_type != AutomixType::TrimIntroOutro && !self.config.trim_silence {
            return duration;
        }
        self.cue_bounds_entry(state, source_deck)
            .map_or(duration, |entry| entry.raw_bounds.1)
    }

    /// Virtual cue-in for the incoming target deck.
    fn target_cue_in_seconds(&self, state: &State, target_deck: usize) -> f64 {
        if !self.config.trim_silence && self.config.automix_type != AutomixType::TrimIntroOutro {
            return 0.0;
        }
        self.cue_bounds_entry(state, target_deck)
            .map_or(0.0, |entry| entry.raw_bounds.0)
    }

    /// The next eligible track and how many leading Prepare entries choosing it uses up. The
    /// queue is untouched: callers pass the count to [`Self::consume_prepare`] once the track
    /// has really been accepted.
    fn next_candidate(&self, state: &State) -> (Option<CandidateInfo>, usize) {
        let active_keys = self.active_deck_keys(state);
        let (candidate, consumed) = select_candidate_ref(
            &state.library.prepare,
            |path| prepare_meta(state, path),
            queue_rows(state, self.active_auto_deck(state)),
            &active_keys,
            &self.failed_preloads,
        );
        if candidate.is_none()
            && (state.library_selection == crate::track_meta::LibrarySidebarSelection::Prepare
                || state.library_view_cache.rows.is_empty())
        {
            let (fallback, _) = select_candidate_ref(
                &[],
                |path| prepare_meta(state, path),
                fallback_library_rows(state, &active_keys),
                &active_keys,
                &self.failed_preloads,
            );
            return (fallback, consumed);
        }
        (candidate, consumed)
    }

    fn consume_prepare(&mut self, state: &mut State, count: usize) {
        if count > 0 {
            state.library.prepare.drain(..count);
            state.library.invalidate_indexes();
            self.invalidate_label_cache();
            state.save_crate();
        }
    }

    /// Chooses and consumes the next track. For callers that keep the candidate themselves.
    fn take_next_candidate(&mut self, state: &mut State) -> Option<CandidateInfo> {
        let (candidate, consumed) = self.next_candidate(state);
        self.consume_prepare(state, consumed);
        candidate
    }

    /// Chooses the outgoing deck for AUTO. A single playing deck wins; when both play the
    /// crossfader side decides outside the center tie band, and the MASTER deck breaks center
    /// ties; with neither playing, the only loaded deck or parked side wins.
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
            (true, true) => {
                if crossfader < -0.05 {
                    0
                } else if crossfader > 0.05 {
                    1
                } else {
                    let master_b = state.clock_frame().active_master == 1
                        || (state.params.get_bool(ParamId::DECK_MASTERS[1])
                            && !state.params.get_bool(ParamId::DECK_MASTERS[0]));
                    usize::from(master_b)
                }
            }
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
        let (mode, total_sec, swap_fraction) = {
            let source_pitch = state.params.get(ParamId::DECK_PITCHES[source_deck]);
            let source_position = state.engine.position_deck_seconds(source_deck);
            let mode = resolved_mode_for_decks(state, &self.config, source_deck, target_deck);
            let analysis = state.deck_analysis(source_deck);
            let total = resolved_total_seconds(mode, self.config.length, analysis, source_pitch);
            let swap = if mode == EffectiveMode::Style(TransitionStyle::BassSwap) {
                bass_swap_swap_fraction(analysis, source_position, source_pitch, total)
            } else {
                0.5
            };
            (mode, total, swap)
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

        // A Single-Deck layout transition uses the hidden second deck as a shadow standby.
        // Lift the single-deck hard mute and start the crossfader on the outgoing side before
        // the macro captures its origin, so the sweep starts from the audible deck.
        let was_single_deck = state.params.get_bool(ParamId::SINGLE_DECK_MODE);
        if was_single_deck && state.settings.layout == crate::LayoutMode::SingleDeck {
            write_param_if_changed(
                &state.params,
                ParamId::CROSSFADER,
                crossfader_side(source_deck),
            );
        }
        write_param_if_changed(&state.params, ParamId::SINGLE_DECK_MODE, 0.0);

        let mut runtime = MacroRuntime::start_mode(
            &state.params,
            mode,
            source_deck,
            target_deck,
            total_sec,
            swap_fraction,
        );
        let wash = runtime.apply(&state.params, 0.0);
        if let Some(hz) = wash {
            state.engine.set_transition_highpass(source_deck, hz);
        }

        // Skip leading silence / low-energy intro on the incoming deck when it is cued at the start.
        let target_cue_in = self.target_cue_in_seconds(state, target_deck);
        if target_cue_in > 0.0
            && state.engine.position_deck_seconds(target_deck) <= CUE_IN_NEAR_ZERO_SECONDS
        {
            state.engine.seek_deck_seconds(target_deck, target_cue_in);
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
        self.preload = None;
        self.active_transition = Some(ActiveTransition {
            runtime,
            elapsed_sec: 0.0,
            candidate,
        });
        self.invalidate_label_cache();
        // Set last, so nothing on this start path overwrites it.
        if let Some(warning) = self.incoming_fader_warning(&state.params) {
            state.status = warning;
        }
    }

    /// MIX armed A/B trigger. Only valid while MIX is armed and for target Deck A (0) or B (1).
    pub fn trigger(&mut self, state: &mut State, target: usize) -> Result<(), TextKey> {
        if !self.config.mix_armed {
            return Err(TextKey::AutodjMixNotArmed);
        }
        if target > 1 {
            return Err(TextKey::AutodjMixBadDeck);
        }
        if self.is_busy() {
            return Err(TextKey::AutodjMixBusy);
        }
        let target_deck = target;
        let source_deck = 1 - target_deck;
        if state.deck_loading(source_deck) || state.deck_loading(target_deck) {
            return Err(TextKey::AutodjMixLoading);
        }
        if state.deck_source_live(source_deck) || state.deck_source_live(target_deck) {
            return Err(TextKey::AutodjMixLive);
        }
        if state.engine.duration_deck_seconds(target_deck) <= 0.0 {
            return Err(TextKey::AutodjMixTargetEmpty);
        }
        if state.engine.duration_deck_seconds(source_deck) <= 0.0 {
            return Err(TextKey::AutodjMixSourceEmpty);
        }
        let candidate = self
            .preload
            .take()
            .filter(|preload| preload.target_deck == target_deck)
            .map(|preload| preload.candidate);
        self.begin_transition(state, source_deck, target_deck, candidate);
        Ok(())
    }

    fn advance_transition(&mut self, state: &mut State, elapsed: f32) -> bool {
        let Some(active) = self.active_transition.as_mut() else {
            return false;
        };
        let source_deck = active.runtime.source_deck;
        let target_deck = active.runtime.target_deck;
        let total_sec = active.runtime.total_sec;
        let elapsed = if elapsed.is_finite() && elapsed > 0.0 {
            elapsed
        } else {
            0.0
        };
        active.elapsed_sec = (active.elapsed_sec + elapsed).min(total_sec);
        let progress = if total_sec > 0.0 {
            (active.elapsed_sec / total_sec).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let wash = active.runtime.apply(&state.params, progress);
        if let Some(hz) = wash {
            state.engine.set_transition_highpass(source_deck, hz);
        }
        if progress >= 1.0 {
            let active = self.active_transition.take().expect("active transition");
            let wash_deck = active.runtime.wash_deck();
            let saved = active.runtime.saved;
            self.cleanup = Some(CleanupPending {
                source_deck,
                target_deck,
                restore: CleanupRestore { saved, wash_deck },
            });
            self.invalidate_label_cache();
            return true;
        }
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
        self.last_completed_target = Some(cleanup.target_deck);
        self.invalidate_label_cache();
        true
    }

    /// Immediate NEXT trigger: transitions right now to the next track in PREPARE (FIFO) or the
    /// active library view using the selected MIX style, length and BPM window. If the track is
    /// already preloaded on the opposite deck it fires immediately; otherwise it starts an async
    /// preload onto the opposite deck and fires the instant decode completes.
    pub fn trigger_next_now(&mut self, state: &mut State) -> bool {
        if self.is_busy() {
            state.status = TextKey::MessageNextTransitionAlreadyInProgress.into();
            return false;
        }
        self.armed_next = None;
        self.manual_takeover_released = false;
        self.takeover_notice_secs = 0.0;
        let source_deck = self.active_auto_deck(state);
        let target_deck = 1 - source_deck;
        if state.deck_source_live(source_deck) || state.deck_source_live(target_deck) {
            state.status = TextKey::MessageNextLiveInput.into();
            return false;
        }
        if state.engine.is_playing_deck(target_deck) {
            state.status = TextKey::MessageNextBothDecksPlaying.into();
            return false;
        }
        if state.engine.duration_deck_seconds(source_deck) <= 0.0 {
            state.status = TextKey::MessageNextNoSourceTrack.into();
            return false;
        }

        if let Some(mut preload) = self.preload.take()
            && preload.target_deck == target_deck
        {
            match preload_progress_status(state, &preload) {
                PreloadStatus::Ready => {
                    self.begin_transition(state, source_deck, target_deck, Some(preload.candidate));
                    return true;
                }
                PreloadStatus::Loading => {
                    preload.source_deck = source_deck;
                    preload.trigger_immediately = true;
                    self.preload = Some(preload);
                    self.invalidate_label_cache();
                    return true;
                }
                PreloadStatus::Failed => {
                    self.failed_preloads
                        .insert(path_cache_key(&preload.candidate.path));
                }
            }
        }

        let (candidate, consumed) = self.next_candidate(state);
        let Some(candidate) = candidate else {
            self.consume_prepare(state, consumed);
            state.status = TextKey::MessageNextNoNextTrack.into();
            self.invalidate_label_cache();
            return false;
        };

        let already_loaded = !state.deck_loading(target_deck)
            && state.engine.duration_deck_seconds(target_deck) > 0.0
            && state.deck_track_paths[target_deck].as_deref() == Some(candidate.path.as_path());
        if already_loaded {
            self.consume_prepare(state, consumed);
            self.begin_transition(state, source_deck, target_deck, Some(candidate));
            return true;
        }

        // A refused load leaves the queue and whatever the deck is loading alone.
        if !self.start_preload(state, source_deck, target_deck, candidate, true) {
            self.invalidate_label_cache();
            return false;
        }
        self.consume_prepare(state, consumed);
        self.invalidate_label_cache();
        true
    }

    fn advance_preload(&mut self, state: &mut State) -> Option<bool> {
        let mut preload = self.preload.take()?;
        let status = preload_progress_status(state, &preload);
        match status {
            PreloadStatus::Loading => {
                self.preload = Some(preload);
                Some(false)
            }
            PreloadStatus::Failed => {
                self.failed_preloads
                    .insert(path_cache_key(&preload.candidate.path));
                self.invalidate_label_cache();
                Some(true)
            }
            PreloadStatus::Ready => {
                let ready_changed = !preload.ready_notified;
                preload.ready_notified = true;
                let source_deck = preload.source_deck;
                let target_deck = preload.target_deck;
                let source_pitch = state.params.get(ParamId::DECK_PITCHES[source_deck]);
                let mode = resolved_mode_for_decks(state, &self.config, source_deck, target_deck);
                let total_sec = resolved_total_seconds(
                    mode,
                    self.config.length,
                    state.deck_analysis(source_deck),
                    source_pitch,
                );
                let buffer = transition_outro_buffer_seconds(mode);
                let duration = state.engine.duration_deck_seconds(source_deck);
                let effective_end = self.source_effective_end_seconds(state, source_deck);
                let position = state.engine.position_deck_seconds(source_deck);
                let rate = (1.0 + f64::from(source_pitch) / 100.0).max(0.25);
                let remaining = (effective_end - position).max(0.0) / rate;
                let trigger_now = preload.trigger_immediately
                    || (duration > 0.0 && remaining <= f64::from(total_sec) + f64::from(buffer));
                if trigger_now {
                    let candidate = preload.candidate;
                    self.begin_transition(state, source_deck, target_deck, Some(candidate));
                    return Some(true);
                }
                self.preload = Some(preload);
                Some(ready_changed)
            }
        }
    }

    fn run_auto(&mut self, state: &mut State, ended: [bool; 2]) -> bool {
        if self.cleanup.is_some() {
            return false;
        }
        if let Some(changed) = self.advance_preload(state) {
            return changed;
        }

        let source_deck = self.active_auto_deck(state);
        let target_deck = 1 - source_deck;
        if state.deck_loading(target_deck) {
            return false;
        }
        if state.deck_source_live(source_deck) || state.deck_source_live(target_deck) {
            return false;
        }
        let duration = state.engine.duration_deck_seconds(source_deck);
        let position = state.engine.position_deck_seconds(source_deck);
        let pitch = state.params.get(ParamId::DECK_PITCHES[source_deck]);
        let rate = (1.0 + f64::from(pitch) / 100.0).max(0.25);
        let effective_end = self.source_effective_end_seconds(state, source_deck);
        let remaining = (effective_end - position).max(0.0) / rate;
        let mode = resolved_mode_for_decks(state, &self.config, source_deck, target_deck);
        let total = resolved_total_seconds(
            mode,
            self.config.length,
            state.deck_analysis(source_deck),
            pitch,
        );
        let buffer = transition_outro_buffer_seconds(mode);
        let source_ended = ended[source_deck];
        if (!state.engine.is_playing_deck(source_deck) && !source_ended)
            || state.deck_loading(source_deck)
            || duration <= 0.0
            || state.params.get_bool(ParamId::DECK_LOOPS[source_deck])
            || state.params.get_bool(ParamId::DECK_LOOP_ABS[source_deck])
            || (!source_ended && remaining > f64::from(total + buffer) + PRELOAD_LEAD_SECONDS)
        {
            return false;
        }
        let (candidate, consumed) = self.next_candidate(state);
        let Some(candidate) = candidate else {
            self.consume_prepare(state, consumed);
            state.status = TextKey::MessageAutoNoNextTrack.into();
            self.invalidate_label_cache();
            return true;
        };
        let already_loaded = !state.deck_loading(target_deck)
            && state.engine.duration_deck_seconds(target_deck) > 0.0
            && state.deck_track_paths[target_deck].as_deref() == Some(candidate.path.as_path());
        if already_loaded {
            self.consume_prepare(state, consumed);
            if source_ended || remaining <= f64::from(total + buffer) {
                self.begin_transition(state, source_deck, target_deck, Some(candidate));
                return true;
            }
            self.preload = Some(PreloadState {
                candidate,
                source_deck,
                target_deck,
                request_id: state.deck_loaded_request[target_deck],
                ready_notified: true,
                trigger_immediately: false,
            });
            self.invalidate_label_cache();
            return true;
        }
        if !self.start_preload(state, source_deck, target_deck, candidate, source_ended) {
            return true;
        }
        self.consume_prepare(state, consumed);
        self.invalidate_label_cache();
        true
    }

    /// Advances the unified AUTO/MIX executor. `elapsed` is rendered audio seconds from the
    /// State poll; invalid or negative values are treated as no time passing. Returns true only
    /// for structural changes (phase, NEXT label, queue or auto/preload state) plus Single-Deck
    /// shadow-mix progress, never for transition motion alone in 2-Deck layout.
    #[cfg(test)]
    pub fn tick(&mut self, state: &mut State, elapsed: f32) -> bool {
        self.tick_with_ended(state, elapsed, [false, false])
    }

    pub fn tick_with_ended(&mut self, state: &mut State, elapsed: f32, ended: [bool; 2]) -> bool {
        let previous_label = self
            .cached_next_label()
            .unwrap_or_else(|| self.next_label(state));
        let phase_before = self.phase();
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
        let cancel_armed = self
            .armed_next
            .as_ref()
            .is_some_and(|armed| armed.continuous && !self.config.auto_enabled);
        if cancel_armed && self.armed_next.is_some() {
            changed |= self.cancel_armed_next();
        }
        if self.active_transition.is_some() {
            changed |= self.advance_transition(state, elapsed);
        } else if self.armed_next.is_some() {
            changed |= self.advance_armed_next(state, elapsed);
        } else if self.config.auto_enabled {
            changed |= self.run_auto(state, ended);
        } else if self
            .preload
            .as_ref()
            .is_some_and(|preload| preload.trigger_immediately)
            && let Some(preload_changed) = self.advance_preload(state)
        {
            changed |= preload_changed;
        }
        changed |= !same_phase_structure(phase_before, self.phase());
        changed |= auto_before != self.config.auto_enabled;
        changed |= prepare_before != state.library.prepare.len();
        let current_label = self.next_label(state);
        changed |= current_label != previous_label;
        let visual_after = self.visual_state(state);
        if let Some(previous_visual) = self.last_visual.as_ref() {
            // Single-Deck layout renders shadow-mix progress directly, so its updates are
            // structural there. In 2-Deck layout transition motion alone must not report change.
            changed |= if state.settings.layout == crate::LayoutMode::SingleDeck {
                previous_visual != &visual_after
            } else {
                visual_structure_changed(previous_visual, &visual_after)
            };
        }
        self.last_visual = Some(visual_after);
        changed
    }

    pub fn next_label(&self, state: &crate::State) -> Text {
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

    fn compute_next_label(&self, state: &crate::State, block_reason: Option<TextKey>) -> Text {
        if let Some(reason) = block_reason {
            return reason.into();
        }
        if !self.config.auto_enabled {
            return TextKey::AutodjIdle.into();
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
            return TextKey::AutodjIdle.into();
        };
        let mut label = format_next_label(&candidate);
        if candidate.origin == CandidateOrigin::Prepare {
            return label;
        }
        use crate::track_meta::LibrarySidebarSelection::*;
        let scope: Text = match &state.library_selection {
            AllTracks | Prepare => TextKey::AutodjAllTracks.into(),
            CustomCrate(name) => name.into(),
            SmartCrate(id) => state
                .library
                .smart_crate(id)
                .map_or_else(|| id.clone(), |smart_crate| smart_crate.name.clone())
                .into(),
            Folder(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
                .into(),
            ImportedCrate { crate_id, .. } => state
                .library_imported_items()
                .into_iter()
                .find(|item| item.selection == state.library_selection)
                .map_or_else(|| crate_id.clone(), |item| item.label)
                .into(),
        };
        label.push(" (");
        label.push(scope);
        label.push(")");
        label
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
        self.invalidate_label_cache();
        true
    }

    fn process_pending_swap(&mut self, state: &mut State) -> bool {
        let Some(pending) = self.pending_swap.as_ref() else {
            return false;
        };
        let deck = pending.deck;
        if state.deck_loading(deck) {
            return false;
        }
        let pending = self.pending_swap.take().expect("pending swap");
        if !self.start_preload(
            state,
            pending.source_deck,
            deck,
            pending.candidate.clone(),
            false,
        ) {
            self.pending_swap = Some(pending);
            return true;
        }
        self.invalidate_label_cache();
        true
    }

    /// Requests a paused load. Returns false, changing nothing, when the deck refuses it.
    fn start_preload(
        &mut self,
        state: &mut State,
        source_deck: usize,
        target_deck: usize,
        candidate: CandidateInfo,
        trigger_immediately: bool,
    ) -> bool {
        let Some(request_id) = state.load_track_internal(target_deck, candidate.path.clone())
        else {
            return false;
        };
        self.preload = Some(PreloadState {
            candidate,
            source_deck,
            target_deck,
            request_id,
            ready_notified: false,
            trigger_immediately,
        });
        true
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
        let loading_target = state.deck_loading(target_deck);
        let ready_loaded = !failed_preload
            && !loading_target
            && state.engine.duration_deck_seconds(target_deck) > 0.0;
        if !has_target_preload && !loading_target && !ready_loaded {
            let (candidate, consumed) = self.next_candidate(state);
            let Some(candidate) = candidate else {
                self.consume_prepare(state, consumed);
                state.status = TextKey::MessageNextNoNextTrack.into();
                self.invalidate_label_cache();
                return false;
            };
            if !self.start_preload(state, source_deck, target_deck, candidate, true) {
                self.invalidate_label_cache();
                return false;
            }
            self.consume_prepare(state, consumed);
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
        }) || state.deck_loading(target_deck);
        self.armed_next = Some(ArmedDeckNext {
            source_deck,
            target_deck,
            button_deck,
            continuous: self.config.auto_enabled,
            last_bar_phase,
            downbeat_passed: false,
            waited_sec: 0.0,
            max_wait_sec,
        });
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
        if state.deck_source_live(source_deck)
            || state.deck_source_live(target_deck)
            || self.active_transition.is_some()
            || self.cleanup.is_some()
        {
            if let Some(preload) = self.preload.as_mut()
                && preload.target_deck == target_deck
            {
                preload.trigger_immediately = false;
            }
            self.invalidate_label_cache();
            return true;
        }

        let mut changed = false;
        if elapsed.is_finite() && elapsed > 0.0 {
            armed.waited_sec = (armed.waited_sec + elapsed).min(1.0e9);
        }

        let mut target_ready = false;
        let mut failed_preload = false;
        if let Some(preload) = self.preload.as_ref()
            && preload.target_deck == target_deck
        {
            match preload_progress_status(state, preload) {
                PreloadStatus::Loading => {}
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
            && !preload.ready_notified
        {
            preload.ready_notified = true;
            changed = true;
        }
        let has_target_preload = self
            .preload
            .as_ref()
            .is_some_and(|preload| preload.target_deck == target_deck);
        if !target_ready && !has_target_preload {
            if state.deck_loading(target_deck) {
                // Someone else's load; the armed NEXT takes it once it is ready.
            } else if !failed_preload && state.engine.duration_deck_seconds(target_deck) > 0.0 {
                target_ready = true;
            } else {
                let (candidate, consumed) = self.next_candidate(state);
                let Some(candidate) = candidate else {
                    self.consume_prepare(state, consumed);
                    state.status = TextKey::MessageNextNoNextTrack.into();
                    self.invalidate_label_cache();
                    return true;
                };
                if !self.start_preload(state, source_deck, target_deck, candidate, true) {
                    self.invalidate_label_cache();
                    return true;
                }
                self.consume_prepare(state, consumed);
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
            }) || state.deck_loading(armed.target_deck)
        });

        if let Some((_, target_deck)) = transition {
            let (elapsed_sec, total_sec) = self
                .active_transition
                .as_ref()
                .map_or((0.0, 0.0), |active| {
                    (active.elapsed_sec, active.runtime.total_sec)
                });
            let progress = if total_sec > 0.0 {
                let ratio = elapsed_sec / total_sec;
                if ratio.is_nan() {
                    0.0
                } else {
                    ratio.clamp(0.0, 1.0)
                }
            } else {
                1.0
            };
            let incoming_title = self
                .active_transition
                .as_ref()
                .and_then(|active| active.candidate.as_ref())
                .map(|candidate| normalize_title(&candidate.title, &candidate.path))
                .or_else(|| {
                    state.deck_track_paths[target_deck]
                        .as_deref()
                        .map(|path| normalize_title(&state.library.title_for_path(path), path))
                })
                .or_else(|| {
                    let name = state.deck_names[target_deck].as_str();
                    (!name.is_empty() && name != "No track loaded").then(|| name.to_owned())
                });
            visual.single_deck_mix = Some(SingleDeckMixState {
                incoming_title,
                progress,
            });
        }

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

        let mut armed_countdown_beat = None;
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
            armed_countdown_beat = Some(beat);
        }

        let any_live = state.deck_source_live(0) || state.deck_source_live(1);
        let duration = state.engine.duration_deck_seconds(live_source);
        let marker_allowed = self.config.auto_enabled
            && transition.is_none()
            && duration > 0.0
            && !state.deck_source_live(live_source);
        let mut auto_final_beat = None;
        if marker_allowed {
            let pitch = state.params.get(ParamId::DECK_PITCHES[live_source]);
            let target_deck = 1 - live_source;
            let mode = resolved_mode_for_decks(state, &self.config, live_source, target_deck);
            let total_sec = resolved_total_seconds(
                mode,
                self.config.length,
                state.deck_analysis(live_source),
                pitch,
            );
            let buffer = transition_outro_buffer_seconds(mode);
            let effective_end = self.source_effective_end_seconds(state, live_source);
            let rate = (1.0 + f64::from(pitch) / 100.0).max(0.25);
            let mix_out_track_sec =
                (effective_end - f64::from(total_sec + buffer) * rate).clamp(0.0, duration);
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
                    auto_final_beat = Some(beats_left);
                }
            }
        }

        let reenabled_auto = self.config.auto_enabled && !self.auto_enabled_last;
        let manual_released = self.manual_takeover_released && !reenabled_auto;
        let auto_owns =
            self.active_transition.is_some() || (self.config.auto_enabled && !manual_released);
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

        let active_source_deck = self.active_auto_deck(state);
        let standby_deck = transition
            .map(|(_, target)| target)
            .unwrap_or(1 - active_source_deck);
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
                && !state.deck_loading(standby_deck)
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

        let transition_active = self.is_busy();
        let busy_source = transition
            .map(|(source, _)| source)
            .or_else(|| self.cleanup.as_ref().map(|pending| pending.source_deck));
        let effective_source = busy_source
            .or_else(|| self.armed_next.as_ref().map(|armed| armed.source_deck))
            .unwrap_or(active_source_deck);
        let handoff_base = !transition_active && !any_live;
        let opposite_loaded = |side: usize| {
            let opposite = 1 - side;
            state.engine.duration_deck_seconds(opposite) > 0.0
                || state.deck_loading(opposite)
                || state.deck_track_paths[opposite].is_some()
        };
        let opp_loaded = [opposite_loaded(0), opposite_loaded(1)];
        let needs_candidate = handoff_base && !opp_loaded[effective_source];
        let has_next_candidate = needs_candidate && self.peek_next_candidate(state).is_some();
        let deck_playing = [
            state.engine.is_playing_deck(0) || state.deck_playing[0],
            state.engine.is_playing_deck(1) || state.deck_playing[1],
        ];
        // A paused standby can be swapped whenever no transition/LIVE input is active and the
        // decks are not both playing live audio. This keeps the Swap control available on the
        // visible deck in 1-Deck mode and on either deck in 2-Deck mode.
        let can_swap_standby = handoff_base && !(deck_playing[0] && deck_playing[1]);
        for (deck, opp) in opp_loaded.into_iter().enumerate() {
            let direction = if deck == 0 {
                HandoffDirection::ToRight
            } else {
                HandoffDirection::ToLeft
            };
            let is_source = deck == effective_source;
            let is_standby = !is_source;
            let enabled = is_source
                && handoff_base
                && (self.armed_next.is_some() || opp || has_next_candidate);
            let (arm_state, countdown_beat) = if !is_source {
                (NextArmState::Idle, None)
            } else if transition_active {
                (NextArmState::Mixing, None)
            } else if self.armed_next.is_some() {
                let arm_state = if armed_decoding {
                    NextArmState::Decoding
                } else {
                    NextArmState::ArmedWaitingDownbeat
                };
                (arm_state, armed_countdown_beat)
            } else {
                (
                    NextArmState::Idle,
                    if deck == live_source {
                        auto_final_beat
                    } else {
                        None
                    },
                )
            };
            let armed_now = is_source && !transition_active && self.armed_next.is_some();
            let deck_loaded = state.engine.duration_deck_seconds(deck) > 0.0
                && !state.deck_loading(deck)
                && !state.deck_source_live(deck);
            let source_ready = is_source && (deck_playing[deck] || deck_loaded);
            let active =
                (is_source && transition_active) || (enabled && (armed_now || source_ready));
            let pulsing = is_source
                && matches!(
                    arm_state,
                    NextArmState::Mixing
                        | NextArmState::ArmedWaitingDownbeat
                        | NextArmState::Decoding
                );
            visual.handoff[deck] = DeckHandoffState {
                direction,
                arm_state,
                enabled,
                active,
                pulsing,
                is_standby,
                countdown_beat,
                can_swap_standby,
            };
        }

        // Virtual trim/skip bounds stay hidden while AUTO is off so manual waveforms stay clean.
        if self.config.auto_enabled {
            for deck in 0..2 {
                if let Some(entry) = self.cue_bounds_entry(state, deck) {
                    visual.cue_bounds[deck] = entry.bounds;
                }
            }
        }
        visual
    }

    /// Last visual snapshot cached by [`Self::refresh_visual_state`] or `tick_with_ended`.
    pub fn cached_visual_state(&self) -> Option<&AutoDjVisualState> {
        self.last_visual.as_ref()
    }

    /// Recomputes visual telemetry and stores it in the cached snapshot.
    pub fn refresh_visual_state(&mut self, state: &crate::State) -> &AutoDjVisualState {
        let visual = self.visual_state(state);
        self.last_visual = Some(visual);
        self.last_visual
            .as_ref()
            .expect("visual state was just stored")
    }

    /// Immediate AUTO pickup hook: call after AUTO has been enabled. Clears any stale manual
    /// takeover notice, invalidates derived caches, runs one zero-elapsed scheduler tick (so
    /// preload/transition scheduling is picked up immediately even when both decks are already
    /// playing), and refreshes the cached visual snapshot (`AutoCueBounds`, `OUT` markers,
    /// handoff state and sweep direction).
    pub fn on_auto_enabled(&mut self, state: &mut State) {
        self.config.auto_enabled = true;
        self.manual_takeover_released = false;
        self.takeover_notice_secs = 0.0;
        self.invalidate_caches();
        self.tick_with_ended(state, 0.0, [false, false]);
        self.refresh_visual_state(state);
    }

    fn transition_decks(&self) -> Option<(usize, usize)> {
        self.active_transition
            .as_ref()
            .map(|active| (active.runtime.source_deck, active.runtime.target_deck))
    }

    /// Quantized handoff from the active deck to the opposite deck. Works with AUTO ON
    /// (continuous scheduling) and AUTO OFF (one-shot handoff that returns to manual control).
    /// Arms a 1-bar quantized transition, or cancels if already armed.
    pub fn trigger_handoff(&mut self, state: &mut State, deck: DeckId) -> bool {
        if deck > 1 {
            return false;
        }
        if self.is_busy() {
            return false;
        }
        let source_deck = self.active_auto_deck(state);
        let target_deck = 1 - source_deck;
        if state.deck_source_live(source_deck) || state.deck_source_live(target_deck) {
            return false;
        }
        if self.armed_next.is_some() {
            let cancelled = self.cancel_armed_next();
            if cancelled {
                let _ = self.refresh_visual_state(state);
            }
            return cancelled;
        }
        self.manual_takeover_released = false;
        self.takeover_notice_secs = 0.0;
        let armed = self.arm_deck_next(state, source_deck, target_deck, deck);
        if armed {
            let _ = self.refresh_visual_state(state);
        }
        armed
    }

    /// Dedicated Swap / right-click on standby deck `NEXT`: swaps/skips the preloaded track on
    /// that deck for the next eligible track in the queue without firing a transition. When one
    /// deck is playing live, its paused standby is the only deck that may be swapped; when both
    /// decks are paused, either deck can be swapped without interrupting live audio.
    pub fn swap_standby_preload(&mut self, state: &mut crate::State, deck: DeckId) -> bool {
        if deck > 1 {
            return false;
        }
        if self.is_busy() {
            return false;
        }
        if state.engine.is_playing_deck(deck) || state.deck_playing[deck] {
            return false;
        }
        if state.deck_source_live(0) || state.deck_source_live(1) {
            return false;
        }
        let source_deck = self.active_auto_deck(state);
        let standby_deck = 1 - source_deck;
        let any_playing = state.engine.is_playing_deck(0)
            || state.deck_playing[0]
            || state.engine.is_playing_deck(1)
            || state.deck_playing[1];
        if deck != standby_deck && any_playing {
            return false;
        }
        // With both decks paused a swap may target the parked source deck itself; keep the
        // preload's AUTO handoff source on the opposite deck so it can never self-transition.
        let preload_source = if source_deck == deck {
            standby_deck
        } else {
            source_deck
        };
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
        for path in state.deck_track_paths[deck]
            .iter()
            .chain(&state.engine.incoming_deck_paths(deck))
        {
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
            state.status = TextKey::MessageNextNoNextTrack.into();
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
        let loading = state.deck_loading(deck);
        if loading {
            self.pending_swap = Some(PendingSwap {
                deck,
                source_deck: preload_source,
                candidate,
            });
            self.invalidate_label_cache();
            let _ = self.refresh_visual_state(state);
            return true;
        }
        if !self.start_preload(state, preload_source, deck, candidate, false) {
            self.invalidate_label_cache();
            return false;
        }
        self.invalidate_label_cache();
        let _ = self.refresh_visual_state(state);
        true
    }

    fn manual_touch_owns_auto(&self) -> bool {
        self.config.auto_enabled || self.is_busy() || self.armed_next.is_some()
    }

    /// Instant touch-to-override when the user drags the crossfader or moves MIDI CC.
    /// Touch-to-override with mixer access, finalizing active transitions and pending cleanup.
    pub fn handle_manual_crossfader_touch_with(
        &mut self,
        params: &ParamStore,
        engine: &Engine,
        deck_playing: &mut [bool; 2],
    ) -> bool {
        if !self.manual_touch_owns_auto() {
            return false;
        }
        self.disengage_manual_override_with(params, engine, deck_playing);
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
    fn transition_timing_and_bpm_match_math() {
        // Transition duration uses bpm grid seconds fallbacks and quick cut.
        {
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

        // Bpm match is octave aware windowed and leaves untouched when off or outside.
        {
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
    }

    #[test]
    fn crossfade_glides_without_jumps() {
        // Blend and quick cut glide smoothly and restore the user curve.
        {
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

        // Mix does not jump from a partial fade to the source edge.
        {
            let params = ParamStore::new();
            params.set(ParamId::CROSSFADER, 0.32);
            let mut runtime = MacroRuntime::start(&params, TransitionStyle::Blend, 1, 0, 4.0, 0.5);
            runtime.apply(&params, 0.0);
            assert_eq!(params.get(ParamId::CROSSFADER), 0.32);
        }
    }

    #[test]
    fn bass_swap_moves_and_restores_the_bands() {
        // Bass swap dips incoming glides to centre swaps lows and restores.
        {
            let params = ParamStore::new();
            params.set(ParamId::CROSSFADER, -1.0);
            params.set(ParamId::CROSSFADER_CURVE, 1.0);
            params.set(ParamId::BAND_GAINS[0][0], -1.0);
            params.set(ParamId::BAND_GAINS[0][1], 2.0);
            params.set(ParamId::BAND_GAINS[0][2], 3.5);
            params.set(ParamId::BAND_GAINS[1][0], 4.0);
            params.set(ParamId::BAND_GAINS[1][1], -2.0);
            params.set(ParamId::BAND_GAINS[1][2], 1.5);

            let mut runtime =
                MacroRuntime::start(&params, TransitionStyle::BassSwap, 0, 1, 4.0, 0.5);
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

        // Bass swap centre targets nearest downbeat and falls back to midpoint.
        {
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

        // Club bass swap keeps lo mid and mid mix mode change restores every dipped band.
        {
            let params = ParamStore::new();
            params.apply_isolator_mode(IsolatorMode::Club);
            params.set(ParamId::CROSSFADER, -1.0);
            params.set(ParamId::BAND_GAINS[0][0], -1.0);
            params.set(ParamId::BAND_GAINS[0][1], 2.5);
            params.set(ParamId::BAND_GAINS[1][0], 3.0);
            params.set(ParamId::BAND_GAINS[1][1], -4.0);
            let mut runtime =
                MacroRuntime::start(&params, TransitionStyle::BassSwap, 0, 1, 4.0, 0.5);
            runtime.apply(&params, 0.0);
            assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), BASS_DIP_DB);
            assert_eq!(
                params.get(ParamId::BAND_GAINS[1][1]),
                -4.0,
                "Club keeps LO-MID untouched"
            );
            assert_eq!(params.get(ParamId::BAND_GAINS[0][1]), 2.5);
            runtime.apply(&params, 0.5);
            assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), BASS_DIP_DB);
            assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), 3.0);
            assert_eq!(params.get(ParamId::BAND_GAINS[0][1]), 2.5);
            assert_eq!(params.get(ParamId::BAND_GAINS[1][1]), -4.0);
            let saved = runtime.saved.clone();
            saved.restore(&params);
            assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), -1.0);
            assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), 3.0);
            assert_eq!(params.get(ParamId::BAND_GAINS[0][1]), 2.5);
            assert_eq!(params.get(ParamId::BAND_GAINS[1][1]), -4.0);

            // Switching the mode mid-mix must not leave the other band cut: the bands were fixed
            // when the transition started, so the restore still covers band 1.
            let params = ParamStore::new();
            params.apply_isolator_mode(IsolatorMode::Standard);
            params.set(ParamId::CROSSFADER, -1.0);
            params.set(ParamId::BAND_GAINS[0][0], -1.0);
            params.set(ParamId::BAND_GAINS[0][1], 2.0);
            params.set(ParamId::BAND_GAINS[1][0], 4.0);
            params.set(ParamId::BAND_GAINS[1][1], -2.0);
            let mut runtime =
                MacroRuntime::start(&params, TransitionStyle::BassSwap, 0, 1, 4.0, 0.5);
            runtime.apply(&params, 0.0);
            assert_eq!(params.get(ParamId::BAND_GAINS[1][1]), BASS_DIP_DB);
            params.apply_isolator_mode(IsolatorMode::Club);
            runtime.apply(&params, 0.5);
            runtime.apply(&params, 1.0);
            let saved = runtime.saved.clone();
            saved.restore(&params);
            assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), -1.0);
            assert_eq!(params.get(ParamId::BAND_GAINS[0][1]), 2.0);
            assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), 4.0);
            assert_eq!(params.get(ParamId::BAND_GAINS[1][1]), -2.0);
        }
    }

    #[test]
    fn fx_styles_write_only_changes_and_restore() {
        // Echo out ramps outgoing send before fader and restores after mute.
        {
            let params = ParamStore::new();
            params.set(ParamId::CROSSFADER, -1.0);
            params.set(ParamId::CROSSFADER_CURVE, 1.0);
            params.set(ParamId::DECK_ECHO_SENDS[0], 0.25);
            let target_send_before = params.get(ParamId::DECK_ECHO_SENDS[1]);
            let mut runtime =
                MacroRuntime::start(&params, TransitionStyle::EchoOut, 0, 1, 4.0, 0.5);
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

        // Filter wash sweeps outgoing highpass then restores curve.
        {
            let params = ParamStore::new();
            params.set(ParamId::CROSSFADER, -1.0);
            params.set(ParamId::CROSSFADER_CURVE, 1.0);
            let mut runtime =
                MacroRuntime::start(&params, TransitionStyle::FilterWash, 0, 1, 4.0, 0.5);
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

        // Unchanged macro writes are suppressed and wash only reports changes.
        {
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
            let mut wash =
                MacroRuntime::start(&params, TransitionStyle::FilterWash, 0, 1, 4.0, 0.5);
            assert!(wash.apply(&params, 0.25).is_some());
            assert!(wash.apply(&params, 0.25).is_none());
            assert!(wash.apply(&params, 0.5).is_some());
        }
    }

    #[test]
    fn manual_override_and_cleanup_never_fight_the_user() {
        // Cleanup restore waits for mixer mute and is dropped by override.
        {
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
                target_deck: 1,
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

        // Manual override freezes partial macro and disables auto.
        {
            let params = ParamStore::new();
            params.set(ParamId::CROSSFADER, -1.0);
            params.set(ParamId::CROSSFADER_CURVE, 1.0);
            params.set(ParamId::BAND_GAINS[0][0], -1.0);
            params.set(ParamId::BAND_GAINS[1][0], 4.0);
            let mut runtime =
                MacroRuntime::start(&params, TransitionStyle::BassSwap, 0, 1, 4.0, 0.5);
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
                active_transition: Some(ActiveTransition {
                    runtime,
                    elapsed_sec: 1.0,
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
                    request_id: 1,
                    ready_notified: false,
                    trigger_immediately: false,
                }),
                cleanup: None,
                last_completed_target: None,
                failed_preloads: HashSet::from([path_cache_key(Path::new("queue/failed.wav"))]),
                label_generation: 0,
                next_label_cache: RefCell::new(None),
                cue_bounds_cache: RefCell::new([None, None]),
                peek_cache: RefCell::new(None),
                armed_next: None,
                pending_swap: None,
                manual_takeover_released: false,
                takeover_notice_secs: 0.0,
                auto_enabled_last: false,
                last_visual: None,
            };
            engine.disengage_manual_override();

            assert!(!engine.config.auto_enabled, "manual override disables AUTO");
            assert_eq!(engine.phase(), AutoDjPhase::Armed, "MIX stays armed");
            assert!(engine.active_transition.is_none());
            assert!(engine.preload.is_none());
            assert!(engine.failed_preloads.is_empty());
            // Frozen values: no old fader/curve/EQ value was written back.
            assert_eq!(params.get(ParamId::CROSSFADER), frozen_fader);
            assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 0.0);
            assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), frozen_source_low);
            assert_eq!(params.get(ParamId::BAND_GAINS[1][0]), frozen_target_low);
        }

        // Manual takeover restores fade out fader curve wash and cleanup target.
        {
            let mut state = State::new();
            state.settings.layout = crate::LayoutMode::DualDeck;
            state.sync_single_deck_audio();
            state.params.set(ParamId::CROSSFADER, -1.0);
            state.params.set(ParamId::CROSSFADER_CURVE, 2.0);
            state.params.set(ParamId::DECK_FADERS[0], -2.5);
            state.params.set(ParamId::DECK_FADERS[1], -1.5);

            // Active FadeOutCutIn transition: the source fader is near -60 dB and the curve is forced.
            let mut runtime = MacroRuntime::start_mode(
                &state.params,
                EffectiveMode::FadeOutCutIn,
                0,
                1,
                4.0,
                0.5,
            );
            runtime.apply(&state.params, 0.95);
            assert!(state.params.get(ParamId::DECK_FADERS[0]) < -40.0);
            assert_eq!(state.params.get(ParamId::CROSSFADER_CURVE), 1.0);
            state.autodj.config.auto_enabled = true;
            state.autodj.active_transition = Some(ActiveTransition {
                runtime,
                elapsed_sec: 3.8,
                candidate: None,
            });
            state.engine.play_deck(0);
            state.engine.play_deck(1);
            state.engine.set_transition_highpass(0, 4000.0);
            state.deck_playing = [true, true];

            state.handle_manual_crossfader_touch();

            assert_eq!(state.status.en(), "AUTO: MANUAL TAKEOVER");
            assert_close(
                state.params.get(ParamId::DECK_FADERS[0]),
                -2.5,
                "active takeover fader restore",
            );
            assert_close(
                state.params.get(ParamId::DECK_FADERS[1]),
                -1.5,
                "incoming fader untouched",
            );
            assert_eq!(state.params.get(ParamId::CROSSFADER_CURVE), 2.0);
            assert_eq!(state.engine.transition_highpass_hz(0), 0.0);
            assert!(!state.engine.is_playing_deck(0));
            assert!(!state.deck_playing[0]);
            assert!(!state.autodj.is_busy());
            assert_eq!(state.autodj.phase(), AutoDjPhase::Idle);
            assert!(!state.autodj.config.auto_enabled);

            // Pending post-mute cleanup in 1 DECK: takeover finalizes the cleanup, restores the
            // FadeOutCutIn fader/curve and hands 1 DECK visibility and audio lock to Deck B.
            state.settings.layout = crate::LayoutMode::SingleDeck;
            state.visible_single_deck = 0;
            state.crate_deck = 0;
            state.engine.set_single_deck_side(0);
            state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
            state.params.set(ParamId::CROSSFADER, -1.0);
            state.params.set(ParamId::CROSSFADER_CURVE, 2.0);
            state.params.set(ParamId::DECK_FADERS[0], -2.5);
            state.params.set(ParamId::DECK_FADERS[1], -1.5);
            let mut runtime = MacroRuntime::start_mode(
                &state.params,
                EffectiveMode::FadeOutCutIn,
                0,
                1,
                4.0,
                0.5,
            );
            runtime.apply(&state.params, 1.0);
            assert_close(
                state.params.get(ParamId::DECK_FADERS[0]),
                GAIN_MIN_DB,
                "faded source fader",
            );
            assert_eq!(state.params.get(ParamId::CROSSFADER_CURVE), 1.0);
            let saved = runtime.saved.clone();
            let wash_deck = runtime.wash_deck();
            state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
            state.autodj.config.auto_enabled = false;
            state.autodj.active_transition = None;
            state.autodj.cleanup = Some(CleanupPending {
                source_deck: 0,
                target_deck: 1,
                restore: CleanupRestore { saved, wash_deck },
            });
            state.engine.set_transition_highpass(0, 4000.0);
            state.engine.play_deck(0);
            state.engine.play_deck(1);
            state.deck_playing = [true, true];
            assert!(state.autodj.is_busy());
            assert!(state.autodj.is_cleanup_pending());

            assert!(state.autodj.handle_manual_crossfader_touch_with(
                &state.params,
                &state.engine,
                &mut state.deck_playing,
            ));
            assert_eq!(
                state.autodj.last_completed_target,
                Some(1),
                "finalizing pending cleanup records the incoming target deck"
            );

            assert_close(
                state.params.get(ParamId::DECK_FADERS[0]),
                -2.5,
                "cleanup takeover fader restore",
            );
            assert_close(
                state.params.get(ParamId::DECK_FADERS[1]),
                -1.5,
                "incoming fader untouched",
            );
            assert_eq!(state.params.get(ParamId::CROSSFADER_CURVE), 2.0);
            assert_eq!(state.engine.transition_highpass_hz(0), 0.0);
            assert!(!state.engine.is_playing_deck(0));
            assert!(!state.deck_playing[0]);
            assert!(!state.autodj.is_busy());

            state.apply_completed_autodj_target();
            assert_eq!(state.autodj.take_completed_target_deck(), None);
            assert_eq!(state.visible_single_deck, 1);
            assert_eq!(state.crate_deck, 1);
            assert!(state.params.get_bool(ParamId::SINGLE_DECK_MODE));
            assert_eq!(state.engine.single_deck_side(), 1);
            assert_close(
                state.params.get(ParamId::CROSSFADER),
                1.0,
                "Deck B side parked",
            );
            assert!(
                state.engine.is_playing_deck(1),
                "incoming Deck B stays audible"
            );

            // Subsequent polls keep the visible deck and single-deck lock on Deck B.
            state.step_autodj(0.1, [false, false]);
            assert_eq!(state.visible_single_deck, 1);
            assert!(state.params.get_bool(ParamId::SINGLE_DECK_MODE));
            assert_eq!(state.engine.single_deck_side(), 1);
            assert_close(
                state.params.get(ParamId::CROSSFADER),
                1.0,
                "Deck B side stays parked",
            );
        }
    }

    #[test]
    fn preload_queue_and_phase_lifecycle() {
        // Phase follows the jobs from preload to cleanup.
        {
            let mut state = State::new();
            state.settings.layout = crate::LayoutMode::DualDeck;
            let mut dj = AutoDjEngine::default();
            assert_eq!(dj.phase(), AutoDjPhase::Idle);
            dj.config.mix_armed = true;
            assert_eq!(dj.phase(), AutoDjPhase::Armed);
            dj.config.auto_enabled = true;
            assert_eq!(dj.phase(), AutoDjPhase::Idle, "AUTO waits by itself");

            let candidate = CandidateInfo {
                path: PathBuf::from("next.wav"),
                title: "Next".into(),
                origin: CandidateOrigin::Library,
            };
            dj.preload = Some(PreloadState {
                candidate: candidate.clone(),
                source_deck: 0,
                target_deck: 1,
                request_id: 1,
                ready_notified: false,
                trigger_immediately: false,
            });
            assert_eq!(dj.phase(), AutoDjPhase::Preloading);
            dj.config.auto_enabled = false;
            assert_eq!(dj.phase(), AutoDjPhase::Armed, "a standby track only waits");

            dj.armed_next = Some(ArmedDeckNext {
                source_deck: 0,
                target_deck: 1,
                button_deck: 0,
                continuous: false,
                last_bar_phase: None,
                downbeat_passed: false,
                waited_sec: 0.0,
                max_wait_sec: 2.0,
            });
            assert_eq!(dj.phase(), AutoDjPhase::Preloading, "still decoding");
            dj.preload.as_mut().unwrap().ready_notified = true;
            assert_eq!(dj.phase(), AutoDjPhase::Armed, "waiting for the downbeat");

            dj.config.mix_armed = false;
            dj.config.style = TransitionStyle::Blend;
            dj.config.automix_type = AutomixType::Smart;
            dj.config.length = TransitionLength::Seconds(4.0);
            dj.begin_transition(&mut state, 0, 1, Some(candidate));
            dj.advance_transition(&mut state, 1.0);
            let AutoDjPhase::Transitioning {
                elapsed_sec,
                total_sec,
                source_deck: 0,
                target_deck: 1,
            } = dj.phase()
            else {
                panic!("mixing: {:?}", dj.phase());
            };
            assert!((elapsed_sec - 1.0).abs() < 1.0e-6);

            assert!(dj.advance_transition(&mut state, total_sec));
            let cleaning = AutoDjPhase::CleaningUp {
                source_deck: 0,
                target_deck: 1,
            };
            assert_eq!(dj.phase(), cleaning);
            assert!(dj.is_busy() && !dj.is_transitioning());
            // Neither switch hides it, as the stored phase once did.
            dj.config.mix_armed = true;
            assert_eq!(dj.phase(), cleaning);
            dj.config.auto_enabled = true;
            assert_eq!(dj.phase(), cleaning);

            dj.disengage_manual_override_with(
                &state.params,
                &state.engine,
                &mut state.deck_playing,
            );
            assert_eq!(dj.phase(), AutoDjPhase::Armed);
            dj.config.mix_armed = false;
            assert_eq!(dj.phase(), AutoDjPhase::Idle);
        }

        // Queue drains prepare fifo skips invalid and falls back to active rows.
        {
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
            assert_eq!(format_next_label(&peek).en(), "NEXT: First Up (PREPARE)");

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
            assert_eq!(
                format_next_label(&second).en(),
                "NEXT: Fallback Title (PREPARE)"
            );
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
            assert_eq!(format_next_label(&first_row).en(), "NEXT: Row One");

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
            assert_eq!(format_next_label(&second_row).en(), "NEXT: Row Two");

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
                format_next_label(&fallback).en(),
                "NEXT: Fallback Song (PREPARE)"
            );
        }

        // Autodj skips a missing folder track.
        {
            let mut state = State::new();
            state.settings.layout = crate::LayoutMode::DualDeck;
            let gone = PathBuf::from("Music/a-gone.wav");
            let present = PathBuf::from("Music/b-present.wav");
            let entry = |path: &PathBuf, title: &str| crate::crate_list::CrateEntry {
                path: path.clone(),
                title: title.into(),
                artist: None,
                format: "WAV".into(),
                duration: None,
                media_kind: crate::crate_list::MediaKind::Audio,
                thumb_hash: None,
            };
            state.library.entries = vec![entry(&gone, "A Gone"), entry(&present, "B Present")];
            state.library.invalidate_indexes();
            state.library.set_missing_files(std::slice::from_ref(&gone));
            state.rebuild_library_cache();

            assert!(prepare_meta(&state, &gone).missing);
            let rows: Vec<_> = queue_rows(&state, 0).collect();
            assert!(rows.iter().any(|row| row.path == gone && row.missing));
            assert!(rows.iter().any(|row| row.path == present && !row.missing));
            let active = HashSet::new();
            let failed = HashSet::new();
            let (chosen, _) = select_candidate_ref(
                std::slice::from_ref(&gone),
                |path| prepare_meta(&state, path),
                queue_rows(&state, 0),
                &active,
                &failed,
            );
            assert_eq!(
                chosen.unwrap().path,
                present,
                "missing prepare entry skipped"
            );
            let (fallback, _) = select_candidate_ref(
                &[],
                |path| prepare_meta(&state, path),
                fallback_library_rows(&state, &active),
                &active,
                &failed,
            );
            assert_eq!(
                fallback.unwrap().path,
                present,
                "missing library row skipped"
            );
        }

        // A preload is ready only while its own load is the one on the deck.
        {
            assert_eq!(
                preload_status(5, Some(5), 4, false),
                PreloadStatus::Loading,
                "still decoding, the old track is on the deck"
            );
            assert_eq!(
                preload_status(5, None, 5, true),
                PreloadStatus::Ready,
                "landed paused"
            );
            assert_eq!(
                preload_status(5, None, 4, true),
                PreloadStatus::Failed,
                "the load failed and the old track stayed"
            );
            assert_eq!(
                preload_status(5, None, 5, false),
                PreloadStatus::Failed,
                "another file is on the deck"
            );
            assert_eq!(
                preload_status(5, Some(6), 5, true),
                PreloadStatus::Failed,
                "a newer load is replacing it"
            );
        }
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
    fn structure_and_silence_detection_drive_trims() {
        // Tick structure detection ignores transition motion and caches by revision.
        {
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
                !cached.matches(7, 2, true, 3, 1, Some(TextKey::AutodjLoopActive)),
                "block reason"
            );

            let mut engine = AutoDjEngine::default();
            *engine.next_label_cache.borrow_mut() = Some(cached);
            let generation = engine.label_generation;
            engine.disengage_manual_override();
            assert_ne!(engine.label_generation, generation);
            assert!(engine.next_label_cache.borrow().is_none());
        }

        // Trim silence and automix type modes.
        {
            // Ten seconds of peaks tell the two engine rates apart.
            for rate in ENGINE_RATES {
                let buckets = (10.0 * f64::from(rate) / ZOOM_PEAK_STRIDE_FRAMES as f64).ceil();
                assert_eq!(
                    zoom_peak_bucket_seconds(buckets as usize, 10.0),
                    ZOOM_PEAK_STRIDE_FRAMES as f64 / f64::from(rate)
                );
            }
            // Trim Silence skips leading/trailing peaks below -48 dBFS at zoom-bucket resolution.
            let bucket = ZOOM_PEAK_STRIDE_FRAMES as f64 / f64::from(ENGINE_RATE);
            let duration = 64.0 * bucket;
            let mut peaks = vec![0.001_f32; 64];
            peaks[5..=42].fill(0.5);
            assert_bounds_close(
                compute_trim_silence_bounds(&peaks, duration, TRIM_SILENCE_THRESHOLD_DB),
                (5.0 * bucket, 43.0 * bucket),
                "trim silence bounds",
            );
            assert_eq!(
                compute_trim_silence_bounds(&[], 2.0, TRIM_SILENCE_THRESHOLD_DB),
                (0.0, 2.0),
                "empty peaks fall back to full duration"
            );
            let silent = vec![0.001_f32; 16];
            assert_eq!(
                compute_trim_silence_bounds(&silent, 2.0, TRIM_SILENCE_THRESHOLD_DB),
                (0.0, 2.0),
                "all-silent peaks fall back to full duration"
            );
            assert_eq!(
                compute_trim_silence_bounds(&peaks, 0.0, TRIM_SILENCE_THRESHOLD_DB),
                (0.0, 0.0),
                "zero duration falls back empty"
            );
            assert_eq!(
                compute_trim_silence_bounds(&peaks, f64::NAN, TRIM_SILENCE_THRESHOLD_DB),
                (0.0, 0.0),
                "NaN duration falls back empty"
            );

            // Smart automix uses the configured style only when both BPMs are valid and match.
            let style = TransitionStyle::EchoOut;
            assert_eq!(
                resolve_effective_mode(
                    AutomixType::Smart,
                    style,
                    BpmMatchWindow::Percent8,
                    Some(140.0),
                    Some(142.0),
                    0.0
                ),
                EffectiveMode::Style(style),
                "in-range BPMs keep the configured style"
            );
            assert_eq!(
                resolve_effective_mode(
                    AutomixType::Smart,
                    style,
                    BpmMatchWindow::Percent8,
                    Some(140.0),
                    Some(175.0),
                    0.0
                ),
                EffectiveMode::Style(TransitionStyle::Blend),
                "out-of-range BPMs fall back to Blend"
            );
            assert_eq!(
                resolve_effective_mode(
                    AutomixType::Smart,
                    style,
                    BpmMatchWindow::Percent8,
                    None,
                    Some(140.0),
                    0.0
                ),
                EffectiveMode::Style(TransitionStyle::Blend),
                "unanalyzed BPMs fall back to Blend"
            );
            assert_eq!(
                resolve_effective_mode(
                    AutomixType::Smart,
                    style,
                    BpmMatchWindow::Off,
                    Some(140.0),
                    Some(140.0),
                    0.0
                ),
                EffectiveMode::Style(TransitionStyle::Blend),
                "disabled BPM window falls back to Blend"
            );
            assert_eq!(
                resolve_effective_mode(
                    AutomixType::TrimIntroOutro,
                    style,
                    BpmMatchWindow::Off,
                    None,
                    None,
                    0.0
                ),
                EffectiveMode::Style(style),
                "Trim Intro/Outro uses configured style"
            );
            assert_eq!(
                resolve_effective_mode(
                    AutomixType::FadeOutCutIn,
                    style,
                    BpmMatchWindow::Percent8,
                    Some(140.0),
                    Some(140.0),
                    0.0
                ),
                EffectiveMode::FadeOutCutIn
            );
            assert_eq!(
                resolve_effective_mode(
                    AutomixType::BackToBack,
                    style,
                    BpmMatchWindow::Percent8,
                    Some(140.0),
                    Some(140.0),
                    0.0
                ),
                EffectiveMode::BackToBack
            );

            // Intro/Outro: valid hot cues take priority; invalid cues are ignored.
            let cues = [
                HotCue {
                    position_seconds: -1.0,
                    ..HotCue::default()
                },
                HotCue {
                    position_seconds: 10.0,
                    ..HotCue::default()
                },
                HotCue {
                    position_seconds: 80.0,
                    ..HotCue::default()
                },
                HotCue {
                    position_seconds: 150.0,
                    ..HotCue::default()
                },
            ];
            assert_eq!(
                compute_intro_outro_bounds(&[], 100.0, &cues, false),
                (10.0, 80.0),
                "valid hot cues define the intro/outro"
            );
            let early_cues = [
                HotCue {
                    position_seconds: 10.0,
                    ..HotCue::default()
                },
                HotCue {
                    position_seconds: 20.0,
                    ..HotCue::default()
                },
            ];
            assert_eq!(
                compute_intro_outro_bounds(&[], 100.0, &early_cues, false),
                (10.0, 100.0),
                "a latest cue before the midpoint leaves the outro at track end"
            );

            // Without hot cues, windowed RMS finds quiet intro/outro sections above trim threshold.
            // 256 buckets = 16 windows of 16; 2 quiet windows on each side against loud middle.
            let rms_duration = 256.0 * bucket;
            let mut rms_peaks = vec![0.5_f32; 256];
            rms_peaks[..32].fill(0.02);
            rms_peaks[224..].fill(0.02);
            assert_bounds_close(
                compute_intro_outro_bounds(&rms_peaks, rms_duration, &[], true),
                (32.0 * bucket, 224.0 * bucket),
                "RMS intro/outro bounds",
            );

            // Fade Out / Cut In: Cut curve at centre, outgoing channel fader ramps to silence while
            // the incoming fader is never touched, and cleanup restores the outgoing fader and curve.
            let params = ParamStore::new();
            params.set(ParamId::CROSSFADER, -1.0);
            params.set(ParamId::CROSSFADER_CURVE, 2.0);
            params.set(ParamId::DECK_FADERS[0], -6.0);
            params.set(ParamId::DECK_FADERS[1], -1.5);
            let mut fade =
                MacroRuntime::start_mode(&params, EffectiveMode::FadeOutCutIn, 0, 1, 4.0, 0.5);
            assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 1.0);
            fade.apply(&params, 0.0);
            assert_close(
                params.get(ParamId::DECK_FADERS[0]),
                -6.0,
                "fade start level",
            );
            assert_close(params.get(ParamId::CROSSFADER), 0.0, "fade start fader");
            fade.apply(&params, 0.5);
            assert_close(
                params.get(ParamId::DECK_FADERS[0]),
                lerp(-6.0, GAIN_MIN_DB, smoothstep(0.5)),
                "fade mid level",
            );
            assert_close(params.get(ParamId::CROSSFADER), 0.0, "fade mid fader");
            assert_eq!(
                params.get(ParamId::DECK_FADERS[1]),
                -1.5,
                "incoming fader is never ramped"
            );
            let saved_fade = fade.saved.clone();
            fade.apply(&params, 1.0);
            assert_close(
                params.get(ParamId::DECK_FADERS[0]),
                GAIN_MIN_DB,
                "fade end level",
            );
            assert_close(params.get(ParamId::CROSSFADER), 1.0, "fade end fader");
            assert_eq!(params.get(ParamId::DECK_FADERS[1]), -1.5);
            saved_fade.restore(&params);
            assert_close(
                params.get(ParamId::DECK_FADERS[0]),
                -6.0,
                "restored outgoing fader",
            );
            assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 2.0, "restored curve");
            assert_close(params.get(ParamId::CROSSFADER), 1.0, "parked fader stays");

            // Back-to-back: immediate cut to the target side with zero overlap at every progress.
            let params = ParamStore::new();
            params.set(ParamId::CROSSFADER, -1.0);
            params.set(ParamId::CROSSFADER_CURVE, 2.0);
            params.set(ParamId::DECK_FADERS[0], -3.0);
            let mut cut =
                MacroRuntime::start_mode(&params, EffectiveMode::BackToBack, 0, 1, 4.0, 0.5);
            for progress in [0.0, 0.25, 1.0] {
                cut.apply(&params, progress);
                assert_close(
                    params.get(ParamId::CROSSFADER),
                    crossfader_side(1),
                    "back-to-back immediate target side",
                );
                assert_eq!(
                    params.get(ParamId::DECK_FADERS[0]),
                    -3.0,
                    "back-to-back leaves faders untouched"
                );
            }
            let saved_cut = cut.saved.clone();
            saved_cut.restore(&params);
            assert_eq!(params.get(ParamId::CROSSFADER_CURVE), 2.0);
            assert_close(
                params.get(ParamId::CROSSFADER),
                crossfader_side(1),
                "cut stays parked",
            );
        }

        // Auto cue bounds reports silence and intro outro trims.
        {
            let bucket = ZOOM_PEAK_STRIDE_FRAMES as f64 / f64::from(ENGINE_RATE);
            let duration = 64.0 * bucket;
            let mut peaks = vec![0.001_f32; 64];
            peaks[20..=43].fill(0.5);
            let silence_cfg = AutoDjConfig {
                automix_type: AutomixType::Smart,
                trim_silence: true,
                ..AutoDjConfig::default()
            };
            let silence_bounds = compute_auto_cue_bounds(&peaks, duration, &[], &silence_cfg)
                .expect("leading/trailing silence below -48 dB is trimmed");
            assert_eq!(silence_bounds.reason, TrimReason::Silence);
            assert_bounds_close(
                (
                    silence_bounds.cue_in_sec.expect("leading silence cue-in"),
                    silence_bounds
                        .mix_out_sec
                        .expect("trailing silence mix-out"),
                ),
                (20.0 * bucket, 44.0 * bucket),
                "Smart trim_silence bounds",
            );
            assert_eq!(
                compute_auto_cue_bounds(
                    &peaks,
                    duration,
                    &[],
                    &AutoDjConfig {
                        trim_silence: false,
                        ..silence_cfg
                    },
                ),
                None,
                "trim_silence off reports no bounds"
            );

            // Trim Intro/Outro: hot cues take priority and report the IntroOutro reason.
            let cues = [
                HotCue {
                    position_seconds: 10.0,
                    ..HotCue::default()
                },
                HotCue {
                    position_seconds: 80.0,
                    ..HotCue::default()
                },
            ];
            let intro_outro_cfg = AutoDjConfig {
                automix_type: AutomixType::TrimIntroOutro,
                trim_silence: false,
                ..AutoDjConfig::default()
            };
            assert_eq!(
                compute_auto_cue_bounds(&[0.5; 16], 100.0, &cues, &intro_outro_cfg),
                Some(AutoCueBounds {
                    cue_in_sec: Some(10.0),
                    mix_out_sec: Some(80.0),
                    reason: TrimReason::IntroOutro,
                }),
                "hot cues trim intro/outro"
            );

            // Without hot cues, quiet RMS intro/outro windows define the bounds.
            let rms_duration = 256.0 * bucket;
            let mut rms_peaks = vec![0.5_f32; 256];
            rms_peaks[..32].fill(0.02);
            rms_peaks[224..].fill(0.02);
            let rms_bounds = compute_auto_cue_bounds(
                &rms_peaks,
                rms_duration,
                &[],
                &AutoDjConfig {
                    trim_silence: true,
                    ..intro_outro_cfg
                },
            )
            .expect("low-energy intro/outro windows are trimmed");
            assert_eq!(rms_bounds.reason, TrimReason::IntroOutro);
            assert_bounds_close(
                (
                    rms_bounds.cue_in_sec.expect("RMS cue-in"),
                    rms_bounds.mix_out_sec.expect("RMS mix-out"),
                ),
                (32.0 * bucket, 224.0 * bucket),
                "Intro/Outro RMS bounds",
            );
        }
    }

    fn assert_bounds_close(actual: (f64, f64), expected: (f64, f64), label: &str) {
        assert!(
            (actual.0 - expected.0).abs() < 1.0e-9 && (actual.1 - expected.1).abs() < 1.0e-9,
            "{label}: expected {expected:?}, got {actual:?}"
        );
    }

    fn write_test_wav(path: &Path, seconds: f64, silent_edge_seconds: f64) {
        let sample_rate = 48_000_u32;
        let frames = (f64::from(sample_rate) * seconds).round() as usize;
        let edge_frames = (f64::from(sample_rate) * silent_edge_seconds).round() as usize;
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).expect("create test wav");
        for frame in 0..frames {
            let level = if frame < edge_frames || frame >= frames.saturating_sub(edge_frames) {
                3_i16
            } else {
                16_000_i16
            };
            writer.write_sample(level).unwrap();
            writer.write_sample(level).unwrap();
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn both_playing_pickup_and_handoff() {
        // Both playing active auto deck uses crossfader and master tiebreak.
        {
            let mut state = State::new();
            state.settings.layout = crate::LayoutMode::DualDeck;
            state.sync_single_deck_audio();
            state.engine.play_deck(0);
            state.engine.play_deck(1);
            state.deck_playing = [true, true];

            state.params.set(ParamId::CROSSFADER, -0.06);
            assert_eq!(state.autodj.active_auto_deck(&state), 0);
            state.params.set(ParamId::CROSSFADER, 0.06);
            assert_eq!(state.autodj.active_auto_deck(&state), 1);

            // Center tie band (-0.05..=0.05) defers to the MASTER deck, else Deck A.
            state.params.set(ParamId::CROSSFADER, 0.0);
            state.params.set_bool(ParamId::DECK_MASTERS[0], false);
            state.params.set_bool(ParamId::DECK_MASTERS[1], false);
            assert_eq!(state.autodj.active_auto_deck(&state), 0);
            state.params.set_bool(ParamId::DECK_MASTERS[1], true);
            assert_eq!(state.autodj.active_auto_deck(&state), 1);
            for fader in [-0.05_f32, 0.05_f32] {
                state.params.set(ParamId::CROSSFADER, fader);
                assert_eq!(state.autodj.active_auto_deck(&state), 1);
            }
            state.params.set(ParamId::CROSSFADER, -0.06);
            assert_eq!(state.autodj.active_auto_deck(&state), 0);

            // Single playing deck still wins over fader/master; both paused keeps parked side.
            state.engine.pause_deck(1);
            state.params.set(ParamId::CROSSFADER, 0.9);
            assert_eq!(state.autodj.active_auto_deck(&state), 0);
            state.engine.pause_deck(0);
            state.engine.play_deck(1);
            state.params.set(ParamId::CROSSFADER, -0.9);
            assert_eq!(state.autodj.active_auto_deck(&state), 1);
        }

        // Both playing auto pickup schedules and refreshes visuals.
        {
            let dir = std::env::temp_dir()
                .join(format!("slktr-autodj-both-playing-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let track_a = dir.join("deck-a.wav");
            let track_b = dir.join("deck-b.wav");
            write_test_wav(&track_a, 2.0, 0.25);
            write_test_wav(&track_b, 2.0, 0.25);

            let mut state = State::new();
            state.settings.layout = crate::LayoutMode::DualDeck;
            state.sync_single_deck_audio();
            state.params.set(ParamId::CROSSFADER, -0.4);
            state.autodj.config.length = TransitionLength::Seconds(2.0);
            state.autodj.config.style = TransitionStyle::Blend;
            state.autodj.config.trim_silence = true;
            state
                .engine
                .load_track_deck(0, &track_a)
                .expect("load deck A");
            state
                .engine
                .load_track_deck(1, &track_b)
                .expect("load deck B");
            state.deck_track_paths[0] = Some(track_a);
            state.deck_track_paths[1] = Some(track_b.clone());
            state.library.prepare = vec![track_b];
            state.engine.play_deck(0);
            state.engine.play_deck(1);
            state.deck_playing = [true, true];

            // Both playing no longer blocks AUTO, and visual telemetry resolves for the active deck.
            state.autodj.config.auto_enabled = true;
            assert_eq!(state.autodj.block_reason(&state), None);
            let visual = state.autodj.visual_state(&state);
            assert_eq!(visual.mix_out.map(|marker| marker.deck), Some(0));
            assert!(visual.cue_bounds[0].is_some());
            assert!(visual.cue_bounds[1].is_some());
            assert_eq!(visual.sweep_direction, Some(CrossfadeDirection::AToB));
            assert!(visual.handoff[0].enabled);
            assert!(visual.handoff[0].active);
            assert!(visual.handoff[1].is_standby);

            // on_auto_enabled clears stale takeover state, fires the transition immediately for a
            // track already in the outro window, and refreshes cached visuals without another event.
            state.autodj.manual_takeover_released = true;
            state.autodj.takeover_notice_secs = MANUAL_TAKEOVER_NOTICE_SECONDS;
            let mut dj = std::mem::take(&mut state.autodj);
            dj.on_auto_enabled(&mut state);
            state.autodj = dj;
            assert!(!state.autodj.manual_takeover_released);
            assert_eq!(state.autodj.takeover_notice_secs, 0.0);
            assert!(state.autodj.is_transitioning());
            assert_eq!(state.autodj.transition_decks(), Some((0, 1)));
            let cached = state
                .autodj
                .cached_visual_state()
                .expect("visual refreshed");
            assert!(cached.cue_bounds[0].is_some());
            assert_eq!(cached.handoff[0].arm_state, NextArmState::Mixing);
            assert!(cached.handoff[0].pulsing);
            assert_eq!(cached.sweep_direction, Some(CrossfadeDirection::AToB));
            assert!(cached.single_deck_mix.is_some());

            let _ = std::fs::remove_dir_all(&dir);
        }

        // Handoff button disables standby and pulses source while busy.
        {
            let mut state = State::new();
            state.settings.layout = crate::LayoutMode::DualDeck;
            state.sync_single_deck_audio();
            state.params.set(ParamId::CROSSFADER, -1.0);
            state.deck_track_paths[0] = Some(PathBuf::from("deck_a.wav"));
            state.deck_track_paths[1] = Some(PathBuf::from("deck_b.wav"));

            // Idle / playing with Deck A as active source: only Deck A is enabled and lit; Deck B is
            // disabled standby with a standby tooltip.
            state.engine.play_deck(0);
            state.engine.pause_deck(1);
            state.deck_playing = [true, false];
            let idle = state.autodj.visual_state(&state);
            assert!(idle.handoff[0].enabled);
            assert!(idle.handoff[0].active);
            assert!(!idle.handoff[0].pulsing);
            assert!(!idle.handoff[0].is_standby);
            assert_eq!(idle.handoff[0].arm_state, NextArmState::Idle);
            assert_eq!(idle.handoff[0].tooltip(0).en(), "Handoff to Deck B");

            assert!(!idle.handoff[1].enabled);
            assert!(!idle.handoff[1].active);
            assert!(!idle.handoff[1].pulsing);
            assert!(idle.handoff[1].is_standby);
            assert_eq!(idle.handoff[1].arm_state, NextArmState::Idle);
            assert_eq!(idle.handoff[1].tooltip(1).en(), "Deck B is on standby");

            // Active transition from Deck A -> Deck B: outgoing Deck A stays lit and pulses while
            // clicks are ignored; incoming Deck B stays dimmed/disabled.
            let runtime =
                MacroRuntime::start(&state.params, TransitionStyle::Blend, 0, 1, 4.0, 0.5);
            let saved = runtime.saved.clone();
            let wash_deck = runtime.wash_deck();
            state.autodj.active_transition = Some(ActiveTransition {
                runtime,
                elapsed_sec: 1.0,
                candidate: None,
            });
            state.engine.play_deck(1);
            state.deck_playing = [true, true];

            let mixing = state.autodj.visual_state(&state);
            assert!(!mixing.handoff[0].enabled);
            assert!(mixing.handoff[0].active);
            assert!(mixing.handoff[0].pulsing);
            assert!(!mixing.handoff[0].is_standby);
            assert_eq!(mixing.handoff[0].arm_state, NextArmState::Mixing);
            assert_eq!(mixing.handoff[0].tooltip(0).en(), "Handing off to Deck B");

            assert!(!mixing.handoff[1].enabled);
            assert!(!mixing.handoff[1].active);
            assert!(!mixing.handoff[1].pulsing);
            assert!(mixing.handoff[1].is_standby);
            assert_eq!(mixing.handoff[1].arm_state, NextArmState::Idle);
            assert_eq!(mixing.handoff[1].tooltip(1).en(), "Deck B is on standby");

            // Triggering handoff on either deck while busy is ignored.
            let mut dj = std::mem::take(&mut state.autodj);
            assert!(!dj.trigger_handoff(&mut state, 0));
            assert!(!dj.trigger_handoff(&mut state, 1));
            state.autodj = dj;

            // Post-mute cleanup pending: even after the crossfader parks on Deck B, outgoing Deck A
            // stays lit and pulsing while Deck B remains dimmed until cleanup completes.
            state.params.set(ParamId::CROSSFADER, 1.0);
            state.autodj.active_transition = None;
            state.autodj.cleanup = Some(CleanupPending {
                source_deck: 0,
                target_deck: 1,
                restore: CleanupRestore { saved, wash_deck },
            });
            let cleanup = state.autodj.visual_state(&state);
            assert!(!cleanup.handoff[0].enabled);
            assert!(cleanup.handoff[0].active);
            assert!(cleanup.handoff[0].pulsing);
            assert_eq!(cleanup.handoff[0].arm_state, NextArmState::Mixing);
            assert!(!cleanup.handoff[1].enabled);
            assert!(!cleanup.handoff[1].active);
            assert!(!cleanup.handoff[1].pulsing);
            assert!(cleanup.handoff[1].is_standby);

            // Once cleanup finishes and Deck B is the sole playing deck, Deck B becomes enabled/lit
            // and Deck A becomes disabled standby.
            state.autodj.cleanup = None;
            state.engine.pause_deck(0);
            state.deck_playing = [false, true];
            let after = state.autodj.visual_state(&state);
            assert!(!after.handoff[0].enabled);
            assert!(!after.handoff[0].active);
            assert!(!after.handoff[0].pulsing);
            assert!(after.handoff[0].is_standby);
            assert_eq!(after.handoff[0].tooltip(0).en(), "Deck A is on standby");

            assert!(after.handoff[1].enabled);
            assert!(after.handoff[1].active);
            assert!(!after.handoff[1].pulsing);
            assert!(!after.handoff[1].is_standby);
            assert_eq!(after.handoff[1].arm_state, NextArmState::Idle);
            assert_eq!(after.handoff[1].tooltip(1).en(), "Handoff to Deck A");
        }
    }
}
