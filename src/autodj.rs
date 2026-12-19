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
}

#[derive(Clone, Debug)]
struct NextLabelCache {
    view_revision: u64,
    label_generation: u64,
    auto_enabled: bool,
    prepare_len: usize,
    played_len: usize,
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
    ) -> bool {
        self.view_revision == view_revision
            && self.label_generation == label_generation
            && self.auto_enabled == auto_enabled
            && self.prepare_len == prepare_len
            && self.played_len == played_len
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
    cleanup: Option<CleanupPending>,
    failed_preloads: HashSet<String>,
    label_generation: u64,
    next_label_cache: RefCell<Option<NextLabelCache>>,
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
        self.failed_preloads.clear();
        self.cleanup = None;
        self.invalidate_label_cache();
    }

    fn active_deck_keys(&self, state: &State) -> HashSet<String> {
        state.deck_track_paths[self.active_auto_deck(state)]
            .iter()
            .map(|path| path_cache_key(path))
            .collect()
    }

    fn peek_next_candidate(&self, state: &State) -> Option<CandidateInfo> {
        if state.library.prepare.is_empty() && state.library_view_cache.rows.is_empty() {
            return None;
        }
        let active_keys = self.active_deck_keys(state);
        let mut prepare = state.library.prepare.clone();
        select_candidate(
            &mut prepare,
            false,
            |path| prepare_meta(state, path),
            queue_rows(state, self.active_auto_deck(state)),
            &active_keys,
            &self.failed_preloads,
        )
    }

    fn take_next_candidate(&mut self, state: &mut State) -> Option<CandidateInfo> {
        let active_keys = self.active_deck_keys(state);
        let mut prepare = std::mem::take(&mut state.library.prepare);
        let before = prepare.len();
        let candidate = select_candidate(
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

    fn run_auto(&mut self, state: &mut State) -> bool {
        if self.cleanup.is_some() {
            self.phase = self.resting_phase();
            return false;
        }
        if let Some(mut preload) = self.preload.take() {
            let path_matches = state.deck_load_request_id[preload.target_deck]
                == preload.request_id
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
                    return false;
                }
                PreloadStatus::Failed => {
                    self.failed_preloads
                        .insert(path_cache_key(&preload.candidate.path));
                    self.phase = self.resting_phase();
                    self.invalidate_label_cache();
                    return true;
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
                    let remaining =
                        (duration - position).max(0.0) / (1.0 + f64::from(source_pitch) / 100.0);
                    let trigger_now = duration > 0.0
                        && remaining <= f64::from(total_sec) + f64::from(AUTO_OUTRO_BUFFER_SECONDS);
                    if trigger_now {
                        let source_deck = preload.source_deck;
                        let target_deck = preload.target_deck;
                        let candidate = preload.candidate;
                        self.begin_transition(state, source_deck, target_deck, Some(candidate));
                        return true;
                    }
                    self.preload = Some(preload);
                    self.phase = AutoDjPhase::Preloading;
                    return ready_changed;
                }
            }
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
        // Leave a cued deck alone until the playing source approaches its outro.
        let pitch = state.params.get(ParamId::DECK_PITCHES[source_deck]);
        let remaining = (state.deck_durations[source_deck] - state.deck_positions[source_deck])
            / (1.0 + f64::from(pitch) / 100.0);
        let total = transition_total_seconds(
            self.config.style,
            self.config.length,
            state.deck_analysis(source_deck),
            pitch,
        );
        if !state.engine.is_playing_deck(source_deck)
            || state.engine.is_playing_deck(target_deck)
            || state.deck_loading[source_deck]
            || state.params.get_bool(ParamId::DECK_LOOPS[source_deck])
            || state.params.get_bool(ParamId::DECK_LOOP_ABS[source_deck])
            || remaining > f64::from(total + AUTO_OUTRO_BUFFER_SECONDS) + PRELOAD_LEAD_SECONDS
        {
            self.phase = self.resting_phase();
            return false;
        }
        let Some(candidate) = self.take_next_candidate(state) else {
            self.config.auto_enabled = false;
            state.status = "AutoDJ stopped. No eligible tracks remain.".into();
            self.phase = self.resting_phase();
            self.invalidate_label_cache();
            return true;
        };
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
        });
        self.phase = AutoDjPhase::Preloading;
        self.invalidate_label_cache();
        true
    }

    /// Advances the unified AUTO/MIX executor. `elapsed` is rendered audio seconds from the
    /// State poll; invalid or negative values are treated as no time passing. Returns true only
    /// for structural changes (phase, NEXT label, queue or auto/preload state), never for
    /// transition motion alone.
    pub fn tick(&mut self, state: &mut State, elapsed: f32) -> bool {
        let previous_label = self
            .cached_next_label()
            .unwrap_or_else(|| self.next_label(state));
        let phase_before = self.phase;
        let auto_before = self.config.auto_enabled;
        let prepare_before = state.library.prepare.len();
        let mut changed = self.process_cleanup(state);
        if self.active_transition.is_some() {
            changed |= self.advance_transition(state, elapsed);
        } else if self.config.auto_enabled && !state.params.get_bool(ParamId::SINGLE_DECK_MODE) {
            changed |= self.run_auto(state);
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
        changed
    }

    pub fn next_label(&self, state: &crate::State) -> String {
        let view_revision = state.library_view_revision;
        let auto_enabled = self.config.auto_enabled;
        let prepare_len = state.library.prepare.len();
        let played_len = state.library.played_tracks.len();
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
                )
            })
            .map(|cache| cache.label.clone());
        if let Some(label) = cached {
            return label;
        }
        let label = self.compute_next_label(state);
        *self.next_label_cache.borrow_mut() = Some(NextLabelCache {
            view_revision,
            label_generation: self.label_generation,
            auto_enabled,
            prepare_len,
            played_len,
            label: label.clone(),
        });
        label
    }

    fn compute_next_label(&self, state: &crate::State) -> String {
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
            AllTracks => "ALL TRACKS".to_owned(),
            Prepare => "PREPARE".to_owned(),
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
}
