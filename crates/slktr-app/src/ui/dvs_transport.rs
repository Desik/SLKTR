//! Pure deck transport helpers for the hardware-faithful DVS controls.
//!
//! These helpers hold no [`crate::State`] and never touch audio resources. They map the deck's
//! source, DVS mode and decoder state to the non-redundant five-element DVS state model — the
//! platter ring, compact mode dropdown, meter-only signal slot, static waveform alert pill and
//! `PLAY` button — so `ui/deck.rs` and `ui/dj_deck.rs` render the same behaviour in compact and
//! wide layouts. Each element has one job and at most one element pulses in any state.

use super::theme::Palette;
use rune::Color;
use slktr_core::audio::dvs::{DvsMachineState, DvsMode};
use slktr_core::tooltips::TooltipId;

/// Dim level for deck controls that timecode hardware overrides in ABS, REL or THRU.
pub(crate) const DVS_OVERRIDE_OPACITY: f32 = 0.45;

/// Slowest and brightest points of the calm ~1 Hz PLAY pulse.
pub(crate) const PLAY_PULSE_MIN_OPACITY: f32 = 0.42;
pub(crate) const PLAY_PULSE_MAX_OPACITY: f32 = 1.0;
/// Pulse frequency in cycles per second.
pub(crate) const PLAY_PULSE_HZ: f32 = 1.0;
/// Clean, static opacity used for pulsing controls in headless runs.
pub(crate) const PLAY_PULSE_STATIC_OPACITY: f32 = 0.85;
/// Opacity of the static platter ring when stopped, idle, or in LIVE/THRU.
pub(crate) const PLATTER_RING_DIMMED_OPACITY: f32 = 0.38;

/// What the PLAY button means for the deck right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlayControlState {
    /// No track is loaded; the button is dimmed and does nothing.
    Empty,
    /// The deck is playing LIVE input or passing audio through in THRU; PLAY is dimmed.
    LiveOrThru,
    /// ABS or REL owns the deck (spinning or stopped at 0 RPM, not in FALLBACK INT).
    HardwareOwned,
    /// Signal was lost and FALLBACK INT is drive-by-pitch; the deck is playing.
    FallbackIntPlaying,
    /// Signal was lost and FALLBACK INT is drive-by-pitch; the deck is paused.
    FallbackIntPaused,
    /// Standard FILE/INT playback; PLAY is solid lit.
    PlayingSolid,
    /// Standard FILE/INT with a loaded track, paused or cued; PLAY pulses calmly.
    PausedPulse,
}

#[cfg(test)]
impl PlayControlState {
    /// True only for the two calm paused PLAY pulses (deck accent in FILE/INT, amber in
    /// `FALLBACK INT`). Playing and dimmed states never pulse.
    pub(crate) const fn should_pulse(self) -> bool {
        matches!(self, Self::PausedPulse | Self::FallbackIntPaused)
    }

    /// True when PLAY is dimmed and does nothing: empty, LIVE/THRU, or timecode-owned.
    pub(crate) const fn is_disabled(self) -> bool {
        matches!(self, Self::Empty | Self::LiveOrThru | Self::HardwareOwned)
    }
}

/// Classifies the PLAY control from deck inputs.
///
/// `dvs_enabled == false` always behaves like INT, even if a caller passes a leftover DVS mode.
/// LIVE and THRU take precedence over track state because they never play a file. An empty
/// deck is next, so a missing track never pulses or shows a fallback alert. Timecode hardware
/// owns ABS/REL unless the decoder is in `FALLBACK INT`, where SLKTR's own transport (and pitch
/// fader) is back in charge.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn classify_play_state(
    has_track: bool,
    is_live: bool,
    is_playing: bool,
    dvs_enabled: bool,
    dvs_mode: DvsMode,
    effective_mode: DvsMode,
    machine: DvsMachineState,
) -> PlayControlState {
    classify_play(DvsDeckInputs {
        has_track,
        is_live,
        is_playing,
        dvs_enabled,
        dvs_mode,
        effective_mode,
        machine,
        signal_present: true,
        rpm_zero: false,
    })
}

/// PLAY classifier over the shared five-element DVS inputs.
fn classify_play(input: DvsDeckInputs) -> PlayControlState {
    if input.is_live || input.thru() {
        return PlayControlState::LiveOrThru;
    }
    if !input.has_track {
        return PlayControlState::Empty;
    }
    if input.timecode() {
        if input.machine == DvsMachineState::FallbackInt {
            return if input.is_playing {
                PlayControlState::FallbackIntPlaying
            } else {
                PlayControlState::FallbackIntPaused
            };
        }
        return PlayControlState::HardwareOwned;
    }
    if input.is_playing {
        PlayControlState::PlayingSolid
    } else {
        PlayControlState::PausedPulse
    }
}

/// Calm ~1 Hz sine pulse opacity, smoothly moving between
/// [`PLAY_PULSE_MIN_OPACITY`] and [`PLAY_PULSE_MAX_OPACITY`].
///
/// Non-finite times fall back to [`PLAY_PULSE_STATIC_OPACITY`]. The result is always finite and
/// clamped to the documented range.
pub(crate) fn play_pulse_opacity(elapsed_secs: f32) -> f32 {
    if !elapsed_secs.is_finite() {
        return PLAY_PULSE_STATIC_OPACITY;
    }
    let period = 1.0 / PLAY_PULSE_HZ;
    let phase = elapsed_secs.rem_euclid(period) * std::f32::consts::TAU * PLAY_PULSE_HZ;
    let mid = 0.5 * (PLAY_PULSE_MIN_OPACITY + PLAY_PULSE_MAX_OPACITY);
    let amp = 0.5 * (PLAY_PULSE_MAX_OPACITY - PLAY_PULSE_MIN_OPACITY);
    (mid + amp * phase.cos()).clamp(PLAY_PULSE_MIN_OPACITY, PLAY_PULSE_MAX_OPACITY)
}

/// [`play_pulse_opacity`] pinned to [`PLAY_PULSE_STATIC_OPACITY`] in headless runs so snapshots
/// do not depend on wall-clock phase.
pub(crate) fn play_pulse_opacity_for(elapsed_secs: f32, headless: bool) -> f32 {
    if headless {
        PLAY_PULSE_STATIC_OPACITY
    } else {
        play_pulse_opacity(elapsed_secs)
    }
}

/// Opacity for the pulsing solid red platter ring during `SIGNAL LOST`.
///
/// Shares the calm ~1 Hz envelope and headless static pin with the paused `PLAY` pulse. Those
/// two pulses never occur in the same state, so at most one element pulses at a time.
#[cfg(test)]
pub(crate) fn platter_pulse_opacity_for(elapsed_secs: f32, headless: bool) -> f32 {
    play_pulse_opacity_for(elapsed_secs, headless)
}

/// The mode that is actually driving the deck for control-override purposes.
///
/// The decoder keeps its ABS/REL setting through `FALLBACK INT` so it can relock, but SLKTR's
/// internal transport and pitch fader are in charge during fallback. Pass the result to
/// [`is_sync_overridden`] and [`is_pitch_overridden`] so those controls stop being dimmed.
pub(crate) fn effective_control_mode(effective_mode: DvsMode, machine: DvsMachineState) -> DvsMode {
    if machine == DvsMachineState::FallbackInt {
        DvsMode::Int
    } else {
        effective_mode
    }
}

/// Whether timecode hardware owns the deck in ABS, REL or THRU.
///
/// `effective_mode` must reflect the mode actually controlling the deck (see
/// [`effective_control_mode`]); `DvsMode::Int` means internal control (for example after
/// falling back from a lost signal), so hardware does not override the controls.
fn hardware_owns(dvs_enabled: bool, dvs_mode: DvsMode, effective_mode: DvsMode) -> bool {
    let requested_hardware = matches!(dvs_mode, DvsMode::Abs | DvsMode::Rel | DvsMode::Thru);
    let effective_hardware = matches!(effective_mode, DvsMode::Abs | DvsMode::Rel | DvsMode::Thru);
    dvs_enabled && requested_hardware && effective_hardware
}

/// True when timecode hardware overrides SYNC: the deck is in ABS, REL or THRU, is not the
/// master clock, is playing FILE rather than LIVE input, and has not fallen back to INT.
pub(crate) fn is_sync_overridden(
    dvs_enabled: bool,
    dvs_mode: DvsMode,
    effective_mode: DvsMode,
    is_master: bool,
    is_live: bool,
) -> bool {
    !is_master && !is_live && hardware_owns(dvs_enabled, dvs_mode, effective_mode)
}

/// True when timecode hardware owns pitch: the deck is in ABS, REL or THRU on FILE, not LIVE
/// input, and has not fallen back to INT. Pitch fader, `0%` reset, range and nudge controls
/// dim to [`DVS_OVERRIDE_OPACITY`] while this is true.
pub(crate) fn is_pitch_overridden(
    dvs_enabled: bool,
    dvs_mode: DvsMode,
    effective_mode: DvsMode,
    is_live: bool,
) -> bool {
    !is_live && hardware_owns(dvs_enabled, dvs_mode, effective_mode)
}

/// Resolved colors and behaviour for one PLAY button face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlayButtonVisual {
    pub fill: Color,
    pub border: Color,
    pub hover_fill: Color,
    pub hover_border: Color,
    pub ink: Color,
    /// Static opacity for the button. Pulsing states multiply this by the pulse opacity.
    pub opacity: f32,
    pub should_pulse: bool,
    pub disabled: bool,
    /// Color to pulse when `should_pulse` is true.
    pub pulse_color: Option<Color>,
}

impl PlayButtonVisual {
    /// Final button opacity at `elapsed_secs`, pinned in headless runs.
    #[cfg(test)]
    pub(crate) fn opacity_at(&self, elapsed_secs: f32, headless: bool) -> f32 {
        if self.should_pulse {
            self.opacity * play_pulse_opacity_for(elapsed_secs, headless)
        } else {
            self.opacity
        }
    }
}

/// Resolves the PLAY button's colors and pulse state for the current deck state.
pub(crate) fn resolve_play_visual(
    p: &Palette,
    accent: Color,
    state: PlayControlState,
) -> PlayButtonVisual {
    match state {
        PlayControlState::PlayingSolid => PlayButtonVisual {
            fill: accent,
            border: accent,
            hover_fill: accent,
            hover_border: accent,
            ink: p.bg,
            opacity: 1.0,
            should_pulse: false,
            disabled: false,
            pulse_color: None,
        },
        PlayControlState::PausedPulse => PlayButtonVisual {
            fill: accent.alpha(0.16),
            border: accent.alpha(0.80),
            hover_fill: accent.alpha(0.26),
            hover_border: accent,
            ink: accent,
            opacity: 1.0,
            should_pulse: true,
            disabled: false,
            pulse_color: Some(accent),
        },
        PlayControlState::FallbackIntPlaying => PlayButtonVisual {
            fill: p.amber,
            border: p.amber,
            hover_fill: p.amber,
            hover_border: p.amber,
            ink: p.bg,
            opacity: 1.0,
            should_pulse: false,
            disabled: false,
            pulse_color: None,
        },
        PlayControlState::FallbackIntPaused => PlayButtonVisual {
            fill: p.amber.alpha(0.16),
            border: p.amber.alpha(0.80),
            hover_fill: p.amber.alpha(0.26),
            hover_border: p.amber,
            ink: p.amber,
            opacity: 1.0,
            should_pulse: true,
            disabled: false,
            pulse_color: Some(p.amber),
        },
        PlayControlState::Empty
        | PlayControlState::LiveOrThru
        | PlayControlState::HardwareOwned => PlayButtonVisual {
            fill: p.panel_hi,
            border: p.line,
            hover_fill: p.panel_hi,
            hover_border: p.line,
            ink: p.dim,
            opacity: DVS_OVERRIDE_OPACITY,
            should_pulse: false,
            disabled: true,
            pulse_color: None,
        },
    }
}

// ── Non-redundant five-element DVS state model ──────────────────────────────────────────────
//
// One job per element, one pulse max:
//   1. platter ring        lock / stop / fault / rescue, pulsing solid red only on fault
//   2. mode dropdown       calm current-mode pill with mode color, never pulses, never alarm-tinted
//   3. signal slot         meter-only: 5-bar quality meter (calm `0 RPM`, no `NO SIG`)
//   4. waveform alert pill static action pill: `SIGNAL LOST | CAL` or `FALLBACK INT | RE-LOCK | INT`
//   5. PLAY button         hardware-faithful transport: calm pulse only when loaded and paused

/// Shared pure inputs for the five-element deck DVS state model.
///
/// `dvs_enabled == false` always behaves like INT, even if a caller passes a leftover DVS mode.
/// LIVE, THRU, `FALLBACK INT` and stopped (`0 RPM`) states take precedence in the documented
/// order for each element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DvsDeckInputs {
    pub has_track: bool,
    pub is_live: bool,
    pub is_playing: bool,
    pub dvs_enabled: bool,
    pub dvs_mode: DvsMode,
    pub effective_mode: DvsMode,
    pub machine: DvsMachineState,
    /// False while the decoder has no usable timecode signal (acquiring, coasting or lost).
    pub signal_present: bool,
    /// True while the platter is stopped at `0 RPM`.
    pub rpm_zero: bool,
}

impl DvsDeckInputs {
    /// True while DVS is on and the deck passes vinyl straight through (THRU).
    pub(crate) fn thru(self) -> bool {
        self.dvs_enabled
            && (matches!(self.dvs_mode, DvsMode::Thru)
                || matches!(self.effective_mode, DvsMode::Thru))
    }

    /// True when DVS is on and the requested or effective mode reads timecode (ABS or REL).
    pub(crate) fn timecode(self) -> bool {
        self.dvs_enabled
            && (matches!(self.dvs_mode, DvsMode::Abs | DvsMode::Rel)
                || matches!(self.effective_mode, DvsMode::Abs | DvsMode::Rel))
    }

    /// True while the timecode deck runs in `FALLBACK INT` (rescue active).
    pub(crate) fn fallback_int(self) -> bool {
        self.timecode() && self.machine == DvsMachineState::FallbackInt
    }

    /// True when the platter is stopped at `0 RPM` or the decoder holds it stopped.
    pub(crate) fn stopped(self) -> bool {
        self.rpm_zero || self.machine == DvsMachineState::Stopped
    }
}

/// Visual state of the solid hardware ring around one deck's vinyl platter.
///
/// The ring is always a solid closed stroke, never dashed. Only `PulsingRed` pulses; every
/// other state is static.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlatterRingState {
    /// Locked and spinning, or a loaded FILE/INT deck playing: solid deck colour.
    SolidDeck,
    /// Stopped at `0 RPM`, idle, or LIVE/THRU: dimmed static deck colour.
    DimmedDeck,
    /// `SIGNAL LOST` fault: pulsing solid red. The only pulsing element in a fault.
    PulsingRed,
    /// `FALLBACK INT` rescue active: static solid amber. Never pulses.
    StaticAmber,
}

#[cfg(test)]
impl PlatterRingState {
    /// Only the lost-signal fault pulses.
    pub(crate) const fn pulses(self) -> bool {
        matches!(self, Self::PulsingRed)
    }
}

/// Classifies one deck's solid platter ring.
///
/// LIVE and THRU always show the dimmed deck ring. A timecode deck shows static amber while
/// `FALLBACK INT` is active, dimmed when stopped/idle, pulsing red while the signal is lost or
/// acquiring, and solid deck colour once locked and spinning. A FILE/INT deck is solid deck
/// colour while a loaded track plays and dimmed otherwise.
pub(crate) fn classify_platter_ring(input: DvsDeckInputs) -> PlatterRingState {
    if input.is_live || input.thru() {
        return PlatterRingState::DimmedDeck;
    }
    if input.timecode() {
        if input.fallback_int() {
            return PlatterRingState::StaticAmber;
        }
        if input.stopped() || input.machine == DvsMachineState::Idle {
            return PlatterRingState::DimmedDeck;
        }
        if !input.signal_present
            || matches!(
                input.machine,
                DvsMachineState::Armed | DvsMachineState::Coasting
            )
        {
            return PlatterRingState::PulsingRed;
        }
        return PlatterRingState::SolidDeck;
    }
    if input.has_track && input.is_playing {
        PlatterRingState::SolidDeck
    } else {
        PlatterRingState::DimmedDeck
    }
}

/// Resolved colours and base opacity for one platter ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlatterRingVisual {
    pub color: Color,
    /// Base opacity. Pulsing states multiply this by [`platter_pulse_opacity_for`].
    pub opacity: f32,
    pub should_pulse: bool,
}

/// Face style drawn inside one deck's platter marker.
///
/// DVS off and DVS on split the platter into two distinct looks, while LIVE input and vinyl
/// THRU replace the rotating platter with a static-ring sonar passthrough indicator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlatterVisualMode {
    /// DVS off (and not LIVE): solid deck-accent disc with a black spindle dot and a rotating
    /// black radial cue.
    ClassicAccent,
    /// DVS on in INT, ABS, REL, SIGNAL LOST or FALLBACK INT: flat matte-black disc with the
    /// solid outer state ring, a rotating deck-accent radial cue and a deck-accent spindle dot.
    MatteBlack,
    /// LIVE input: matte-black disc with a static deck-accent outer ring, accent center dot
    /// and compact sonar ripples.
    SonarLive,
    /// DVS THRU passthrough: matte-black disc with a static amber outer ring, amber center dot
    /// and compact sonar ripples.
    SonarThru,
}

/// Classifies one deck's platter face style.
///
/// LIVE input always shows the accent sonar marker (even if a leftover DVS mode is stored).
/// Vinyl THRU with DVS on shows the amber sonar marker. Every other DVS-on state (INT, ABS,
/// REL, `SIGNAL LOST` and `FALLBACK INT`) uses the matte-black DVS platter, and DVS off uses
/// the classic solid-accent platter.
pub(crate) fn classify_platter_visual(input: DvsDeckInputs) -> PlatterVisualMode {
    if input.is_live {
        PlatterVisualMode::SonarLive
    } else if input.thru() {
        PlatterVisualMode::SonarThru
    } else if input.dvs_enabled {
        PlatterVisualMode::MatteBlack
    } else {
        PlatterVisualMode::ClassicAccent
    }
}

/// Radius (as a fraction of the platter's inner disc radius) where a sonar ripple appears.
pub(crate) const SONAR_RIPPLE_MIN_FRACTION: f32 = 0.22;
/// Widest radius (as a fraction of the platter's inner disc radius) a sonar ripple can reach.
/// Stays strictly inside the inner disc so ripples never touch the outer ring.
pub(crate) const SONAR_RIPPLE_MAX_FRACTION: f32 = 0.60;
/// Number of staggered sonar ripple waves.
pub(crate) const SONAR_RIPPLE_WAVES: usize = 2;
/// Phase offset between consecutive sonar waves (half a cycle).
#[cfg(test)]
pub(crate) const SONAR_RIPPLE_STAGGER: f32 = 0.5;
/// Peak opacity of a freshly emitted sonar ripple.
pub(crate) const SONAR_RIPPLE_MAX_ALPHA: f32 = 0.85;
/// Fade exponent: opacity falls from [`SONAR_RIPPLE_MAX_ALPHA`] to zero as phase reaches `1.0`.
pub(crate) const SONAR_RIPPLE_FALLOFF: f32 = 1.3;
/// Deterministic phases of the two ripples in the static headless snapshot.
pub(crate) const SONAR_HEADLESS_PHASES: [f32; SONAR_RIPPLE_WAVES] = [0.32, 0.72];
/// Base radius fraction (at full `live_pulse` scale) and opacity of the two live sonar rings.
/// `live_pulse` scales both rings between `0.42x` and `1.0x`, so their drawn radii always stay
/// within [`SONAR_RIPPLE_MAX_FRACTION`] of the inner disc radius.
pub(crate) const SONAR_LIVE_RINGS: [(f32, f32); SONAR_RIPPLE_WAVES] = [(0.36, 0.55), (0.58, 0.28)];

/// One sonar ripple wave at a point in its cycle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SonarRipple {
    /// Normalised cycle position in `0.0..1.0`.
    pub phase: f32,
    /// Ripple radius as a fraction of the platter's inner disc radius.
    pub radius_fraction: f32,
    /// Stroke opacity in `0.0..=1.0`; fades to zero at the widest radius.
    pub alpha: f32,
}

fn normalize_sonar_phase(phase: f32) -> f32 {
    if !phase.is_finite() {
        return 0.0;
    }
    phase.rem_euclid(1.0)
}

/// Evaluates one sonar ripple wave at `phase`. Non-finite phases read as `0.0`.
pub(crate) fn sonar_ripple_at(phase: f32) -> SonarRipple {
    let phase = normalize_sonar_phase(phase);
    let radius_fraction =
        SONAR_RIPPLE_MIN_FRACTION + (SONAR_RIPPLE_MAX_FRACTION - SONAR_RIPPLE_MIN_FRACTION) * phase;
    let alpha = SONAR_RIPPLE_MAX_ALPHA * (1.0 - phase).powf(SONAR_RIPPLE_FALLOFF);
    SonarRipple {
        phase,
        radius_fraction,
        alpha,
    }
}

/// Evaluates the two staggered sonar waves for a continuous `phase` in cycles.
#[cfg(test)]
pub(crate) fn sonar_ripples(phase: f32) -> [SonarRipple; SONAR_RIPPLE_WAVES] {
    let phase = normalize_sonar_phase(phase);
    std::array::from_fn(|index| sonar_ripple_at(phase + index as f32 * SONAR_RIPPLE_STAGGER))
}

/// Deterministic static two-ripple snapshot for headless renders.
pub(crate) fn sonar_headless_ripples() -> [SonarRipple; SONAR_RIPPLE_WAVES] {
    SONAR_HEADLESS_PHASES.map(sonar_ripple_at)
}

/// Resolves the solid ring's colour, base opacity and pulse flag.
///
/// `SolidDeck` and `PulsingRed` sit at full opacity; `DimmedDeck` uses
/// [`PLATTER_RING_DIMMED_OPACITY`]; `StaticAmber` is always solid amber and never pulses.
pub(crate) fn resolve_platter_ring_visual(
    p: &Palette,
    accent: Color,
    state: PlatterRingState,
) -> PlatterRingVisual {
    match state {
        PlatterRingState::SolidDeck => PlatterRingVisual {
            color: accent,
            opacity: 1.0,
            should_pulse: false,
        },
        PlatterRingState::DimmedDeck => PlatterRingVisual {
            color: accent,
            opacity: PLATTER_RING_DIMMED_OPACITY,
            should_pulse: false,
        },
        PlatterRingState::PulsingRed => PlatterRingVisual {
            color: p.red,
            opacity: 1.0,
            should_pulse: true,
        },
        PlatterRingState::StaticAmber => PlatterRingVisual {
            color: p.amber,
            opacity: 1.0,
            should_pulse: false,
        },
    }
}

/// Visual state of the clickable Row 2 DVS signal slot.
///
/// The slot is meter-only: it never pulses and never carries a text badge (`0 RPM` lives at the
/// bottom-center of the waveform). Clicking it always opens that deck's DVS Scope & Calibration
/// modal. Visible in `INT`, `ABS` and `REL` when DVS is enabled; hidden in `THRU`, `LIVE`, or
/// when DVS is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SignalSlotState {
    /// Hidden: DVS is off, or the deck is in `THRU` or `LIVE`.
    Hidden,
    /// Locked and spinning: show the live five-bar signal quality meter.
    QualityBar,
    /// Idle (`INT`), stopped (`0 RPM`), `SIGNAL LOST`, or `FALLBACK INT`: all five bars unlit.
    UnlitBar,
}

impl SignalSlotState {
    /// Whether the slot is shown in Row 2.
    pub(crate) const fn is_visible(self) -> bool {
        !matches!(self, Self::Hidden)
    }

    /// The slot is a readout; it never pulses.
    #[cfg(test)]
    pub(crate) const fn pulses(self) -> bool {
        false
    }

    /// Text inside the slot. Always `None`: the slot is meter-only.
    #[cfg(test)]
    pub(crate) const fn caption(self) -> Option<&'static str> {
        None
    }

    /// Meter fill fraction: measured quality for `QualityBar`, zero for the unlit bar, and
    /// `None` when hidden. Non-finite quality reads as `0.0`.
    #[cfg(test)]
    pub(crate) fn bar_fraction(self, quality_0_to_1: f32) -> Option<f32> {
        match self {
            Self::QualityBar => Some(if quality_0_to_1.is_finite() {
                quality_0_to_1.clamp(0.0, 1.0)
            } else {
                0.0
            }),
            Self::UnlitBar => Some(0.0),
            Self::Hidden => None,
        }
    }
}

/// Number of ascending bars in the Row 2 DVS signal quality meter.
pub(crate) const SIGNAL_METER_BAR_COUNT: usize = 5;

/// Maps the Row 2 signal slot state and live timecode quality to the number of lit bars
/// (`0..=SIGNAL_METER_BAR_COUNT`) in the five-bar DVS signal meter.
///
/// `QualityBar` lights bars left to right (shortest to tallest) as quality rises: finite values
/// are clamped to `0.0..=1.0`, any positive quality lights at least the shortest bar, and full
/// quality lights all five. Non-finite values (NaN, ±inf), non-positive values, `UnlitBar`
/// (`INT`, `0 RPM`, `SIGNAL LOST`, `FALLBACK INT`) and `Hidden` (`THRU`, `LIVE`, DVS off) light
/// zero bars.
pub(crate) fn signal_meter_lit_bars(state: SignalSlotState, quality_0_to_1: f32) -> u8 {
    match state {
        SignalSlotState::QualityBar => {
            if !quality_0_to_1.is_finite() || quality_0_to_1 <= 0.0 {
                return 0;
            }
            let clamped = quality_0_to_1.min(1.0);
            let mut lit = 0u8;
            for index in 0..SIGNAL_METER_BAR_COUNT {
                let threshold = index as f32 / SIGNAL_METER_BAR_COUNT as f32;
                if clamped > threshold {
                    lit += 1;
                }
            }
            lit
        }
        SignalSlotState::UnlitBar | SignalSlotState::Hidden => 0,
    }
}

/// Classifies the Row 2 clickable signal slot.
///
/// Visible in `INT`, `ABS` and `REL` whenever DVS is on, and hidden for `THRU`, `LIVE`, or
/// when DVS is off. Locked and spinning shows the live five-bar quality meter; `INT` (idle),
/// stopped (`0 RPM`), signal loss and `FALLBACK INT` show all bars unlit so the DJ can check
/// lock or open the DVS Scope modal at any time.
pub(crate) fn classify_signal_slot(input: DvsDeckInputs) -> SignalSlotState {
    if !input.dvs_enabled || input.is_live || input.thru() {
        return SignalSlotState::Hidden;
    }
    if input.fallback_int() || input.stopped() {
        return SignalSlotState::UnlitBar;
    }
    if input.timecode() && input.signal_present && input.machine == DvsMachineState::Locked {
        return SignalSlotState::QualityBar;
    }
    SignalSlotState::UnlitBar
}

/// Visual state of the static waveform alert strip.
///
/// The strip is action-only (open calibration, re-lock, or switch to INT), docked at the
/// bottom-center of the waveform between the timestamps, and never pulses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaveformAlertState {
    /// No alert: normal tracking, `0 RPM`, INT, THRU, LIVE, or DVS off.
    None,
    /// Static `SIGNAL LOST | CAL` strip on a timecode fault.
    SignalLost,
    /// Static `FALLBACK INT | RE-LOCK | INT` strip while rescue is active.
    FallbackInt,
}

impl WaveformAlertState {
    /// Whether the strip is shown over the waveform.
    pub(crate) const fn is_visible(self) -> bool {
        !matches!(self, Self::None)
    }

    /// The alert strip is always static.
    #[cfg(test)]
    pub(crate) const fn pulses(self) -> bool {
        false
    }
}

/// Classifies the waveform alert strip.
///
/// `None` during normal tracking, at `0 RPM`, and whenever DVS is off, in INT (not fallback),
/// THRU or LIVE. A timecode fault shows the static `SIGNAL LOST | CAL` strip; rescue shows the
/// static `FALLBACK INT | RE-LOCK | INT` strip.
pub(crate) fn classify_waveform_alert(input: DvsDeckInputs) -> WaveformAlertState {
    if input.is_live || input.thru() || !input.timecode() {
        return WaveformAlertState::None;
    }
    if input.fallback_int() {
        return WaveformAlertState::FallbackInt;
    }
    if input.stopped() || input.machine == DvsMachineState::Idle {
        return WaveformAlertState::None;
    }
    if input.signal_present && input.machine == DvsMachineState::Locked {
        return WaveformAlertState::None;
    }
    WaveformAlertState::SignalLost
}

/// True when the main waveform's bottom-center slot should show the subtle muted `0 RPM`
/// readout: `ABS` or `REL`, healthy/stopped at `0 RPM`, and not superseded by `SIGNAL LOST` or
/// `FALLBACK INT`. Mutually exclusive with [`WaveformAlertState::is_visible`].
pub(crate) fn classify_waveform_zero_rpm(input: DvsDeckInputs) -> bool {
    !input.is_live && !input.thru() && input.timecode() && !input.fallback_int() && input.stopped()
}

/// What occupies the bottom-center slot of the main waveform between the elapsed and remaining
/// timestamps. Never pulses, and `ZeroRpm` never overlaps with either alert strip.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaveformBottomState {
    Blank,
    ZeroRpm,
    SignalLost,
    FallbackInt,
}

#[cfg(test)]
pub(crate) fn classify_waveform_bottom(input: DvsDeckInputs) -> WaveformBottomState {
    match classify_waveform_alert(input) {
        WaveformAlertState::SignalLost => WaveformBottomState::SignalLost,
        WaveformAlertState::FallbackInt => WaveformBottomState::FallbackInt,
        WaveformAlertState::None => {
            if classify_waveform_zero_rpm(input) {
                WaveformBottomState::ZeroRpm
            } else {
                WaveformBottomState::Blank
            }
        }
    }
}

/// Faceplate caption for the compact Row 2 DVS mode dropdown trigger.
pub(crate) fn dvs_mode_caption(mode: DvsMode) -> &'static str {
    match mode {
        DvsMode::Int => "INT",
        DvsMode::Abs => "ABS",
        DvsMode::Rel => "REL",
        DvsMode::Thru => "THRU",
    }
}

/// Resolved colors for the compact Row 2 DVS mode dropdown trigger.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DvsModeTriggerVisual {
    pub fill: Color,
    pub border: Color,
    pub ink: Color,
    pub hover_fill: Color,
    pub hover_border: Color,
    /// Always `false`: the mode pill is a static status label and never pulses.
    pub should_pulse: bool,
}

/// Resolves the compact DVS mode dropdown trigger's colors for the active mode.
///
/// `ABS` and `REL` use the deck accent (green on Deck A, blue on Deck B), `THRU` uses amber
/// like the passthrough panel, and `INT` stays a clean lit neutral. The helper takes no fault
/// state: the trigger never pulses and never takes an alarm tint on `SIGNAL LOST` or
/// `FALLBACK INT`.
pub(crate) fn resolve_dvs_mode_trigger_visual(
    p: &Palette,
    accent: Color,
    wanted: DvsMode,
    open: bool,
) -> DvsModeTriggerVisual {
    match wanted {
        DvsMode::Abs | DvsMode::Rel => DvsModeTriggerVisual {
            fill: accent.alpha(0.14),
            border: if open { accent } else { accent.alpha(0.65) },
            ink: accent,
            hover_fill: accent.alpha(0.22),
            hover_border: accent,
            should_pulse: false,
        },
        DvsMode::Thru => DvsModeTriggerVisual {
            fill: p.amber.alpha(0.14),
            border: if open { p.amber } else { p.amber.alpha(0.65) },
            ink: p.amber,
            hover_fill: p.amber.alpha(0.22),
            hover_border: p.amber,
            should_pulse: false,
        },
        DvsMode::Int => DvsModeTriggerVisual {
            fill: p.well,
            border: if open { accent } else { p.line },
            ink: p.ink,
            hover_fill: p.control_hover,
            hover_border: if open { accent } else { p.control_hover_line },
            should_pulse: false,
        },
    }
}

/// The compact DVS mode dropdown never pulses and never takes a fault tint.
///
/// It is a calm current-mode pill (`INT ▾`, `ABS ▾`, `REL ▾`, `THRU ▾`) wearing the mode's
/// color; faults and rescue are shown by the platter ring, signal slot and waveform alert
/// instead.
#[cfg(test)]
pub(crate) const fn mode_dropdown_pulses() -> bool {
    false
}

/// Tooltip attached to the compact Row 2 DVS mode dropdown trigger.
pub(crate) const fn mode_dropdown_tooltip() -> TooltipId {
    TooltipId::DeckDvsMode
}

/// Complete non-redundant five-element DVS state for one deck.
///
/// At most one element pulses in any state:
/// - `SIGNAL LOST`: only the platter ring pulses (solid red);
/// - `FALLBACK INT` playing: nothing pulses; paused: only `PLAY` pulses (amber);
/// - FILE/INT loaded and paused: only `PLAY` pulses (deck accent);
/// - every other state: nothing pulses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeckDvsPresentation {
    pub platter_visual: PlatterVisualMode,
    pub platter_ring: PlatterRingState,
    pub signal_slot: SignalSlotState,
    pub waveform_alert: WaveformAlertState,
    pub waveform_zero_rpm: bool,
    pub play: PlayControlState,
}

impl DeckDvsPresentation {
    /// Classifies all five DVS elements from the same input snapshot.
    pub(crate) fn classify(input: DvsDeckInputs) -> Self {
        Self {
            platter_visual: classify_platter_visual(input),
            platter_ring: classify_platter_ring(input),
            signal_slot: classify_signal_slot(input),
            waveform_alert: classify_waveform_alert(input),
            waveform_zero_rpm: classify_waveform_zero_rpm(input),
            play: classify_play(input),
        }
    }

    /// Whether the platter ring pulses (only in `SIGNAL LOST`).
    #[cfg(test)]
    pub(crate) const fn platter_pulses(self) -> bool {
        self.platter_ring.pulses()
    }

    /// Whether the mode dropdown pulses (always false).
    #[cfg(test)]
    pub(crate) const fn mode_dropdown_pulses(self) -> bool {
        mode_dropdown_pulses()
    }

    /// Whether the signal slot pulses (always false).
    #[cfg(test)]
    pub(crate) const fn signal_slot_pulses(self) -> bool {
        self.signal_slot.pulses()
    }

    /// Whether the waveform alert pill pulses (always false).
    #[cfg(test)]
    pub(crate) const fn waveform_alert_pulses(self) -> bool {
        self.waveform_alert.pulses()
    }

    /// Whether the PLAY button pulses (only when loaded and paused, or paused in fallback).
    #[cfg(test)]
    pub(crate) const fn play_pulses(self) -> bool {
        self.play.should_pulse()
    }

    /// Number of pulsing elements. Always `0` or `1`.
    #[cfg(test)]
    pub(crate) const fn pulsing_count(self) -> usize {
        self.platter_pulses() as usize
            + self.mode_dropdown_pulses() as usize
            + self.signal_slot_pulses() as usize
            + self.waveform_alert_pulses() as usize
            + self.play_pulses() as usize
    }
}

/// Counts how many of the five DVS elements pulse for `input`. At most one pulses.
#[cfg(test)]
pub(crate) fn count_pulsing_elements(input: DvsDeckInputs) -> usize {
    DeckDvsPresentation::classify(input).pulsing_count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_core::preset::Theme;

    fn accent() -> Color {
        palette(Theme::Matte).deck_a
    }

    fn palette(theme: Theme) -> &'static Palette {
        super::super::theme::palette(theme)
    }

    fn classify(
        has_track: bool,
        is_live: bool,
        is_playing: bool,
        dvs_enabled: bool,
        dvs_mode: DvsMode,
        effective_mode: DvsMode,
        machine: DvsMachineState,
    ) -> PlayControlState {
        classify_play_state(
            has_track,
            is_live,
            is_playing,
            dvs_enabled,
            dvs_mode,
            effective_mode,
            machine,
        )
    }

    #[test]
    fn classify_covers_empty_live_and_standard_file_states() {
        use DvsMachineState::Idle;
        use DvsMode::Int;

        // LIVE and THRU never show a file transport, even when a file remains loaded.
        for has_track in [false, true] {
            for is_playing in [false, true] {
                assert_eq!(
                    classify(has_track, true, is_playing, false, Int, Int, Idle),
                    PlayControlState::LiveOrThru
                );
                assert_eq!(
                    classify(has_track, true, is_playing, true, Int, Int, Idle),
                    PlayControlState::LiveOrThru
                );
                assert_eq!(
                    classify(
                        has_track,
                        false,
                        is_playing,
                        true,
                        DvsMode::Thru,
                        DvsMode::Thru,
                        DvsMachineState::Thru
                    ),
                    PlayControlState::LiveOrThru
                );
            }
        }

        // Turning DVS off ignores any leftover THRU setting.
        assert_eq!(
            classify(
                true,
                false,
                true,
                false,
                DvsMode::Thru,
                DvsMode::Thru,
                DvsMachineState::Thru
            ),
            PlayControlState::PlayingSolid
        );

        // An empty deck is dimmed/off in both DVS gate positions.
        for dvs_enabled in [false, true] {
            assert_eq!(
                classify(false, false, false, dvs_enabled, Int, Int, Idle),
                PlayControlState::Empty
            );
            assert_eq!(
                classify(false, false, true, dvs_enabled, Int, Int, Idle),
                PlayControlState::Empty
            );
        }

        // Standard FILE/INT works identically with DVS off and DVS on.
        for dvs_enabled in [false, true] {
            assert_eq!(
                classify(true, false, true, dvs_enabled, Int, Int, Idle),
                PlayControlState::PlayingSolid
            );
            assert_eq!(
                classify(true, false, false, dvs_enabled, Int, Int, Idle),
                PlayControlState::PausedPulse
            );
        }
    }

    #[test]
    fn classify_marks_abs_and_rel_hardware_owned_except_fallback_int() {
        use DvsMachineState::{Armed, Coasting, FallbackInt, Idle, Locked, Stopped, Thru};
        use DvsMode::{Abs, Int, Rel};

        // Spinning, stopped at 0 RPM, acquiring or coasting: the record/player owns transport.
        for mode in [Abs, Rel] {
            for machine in [Locked, Stopped, Armed, Coasting, Idle, Thru] {
                assert_eq!(
                    classify(true, false, true, true, mode, mode, machine),
                    PlayControlState::HardwareOwned,
                    "{mode:?} {machine:?}"
                );
                assert_eq!(
                    classify(true, false, false, true, mode, mode, machine),
                    PlayControlState::HardwareOwned,
                    "{mode:?} {machine:?}"
                );
            }
        }
        // ABS can auto-switch to REL after a jump; both are timecode modes.
        assert_eq!(
            classify(true, false, true, true, Abs, Rel, Locked),
            PlayControlState::HardwareOwned
        );
        // The requested timecode mode still owns the deck while the machine is not in fallback,
        // even if the decoder has not switched its effective mode yet.
        assert_eq!(
            classify(true, false, true, true, Abs, Int, Locked),
            PlayControlState::HardwareOwned
        );
        assert_eq!(
            classify(true, false, false, true, Rel, Int, Locked),
            PlayControlState::HardwareOwned
        );

        // FALLBACK INT returns to internal transport for both timecode modes.
        for mode in [Abs, Rel] {
            for effective in [mode, Int] {
                assert_eq!(
                    classify(true, false, true, true, mode, effective, FallbackInt),
                    PlayControlState::FallbackIntPlaying,
                    "{mode:?} {effective:?}"
                );
                assert_eq!(
                    classify(true, false, false, true, mode, effective, FallbackInt),
                    PlayControlState::FallbackIntPaused,
                    "{mode:?} {effective:?}"
                );
            }
        }
        // No track: empty wins over the fallback amber cue.
        assert_eq!(
            classify(false, false, true, true, Abs, Abs, FallbackInt),
            PlayControlState::Empty
        );

        // DVS disabled treats leftover ABS/REL and fallback state as ordinary INT.
        for (is_playing, expected) in [
            (true, PlayControlState::PlayingSolid),
            (false, PlayControlState::PausedPulse),
        ] {
            assert_eq!(
                classify(true, false, is_playing, false, Abs, Abs, Locked),
                expected
            );
            assert_eq!(
                classify(true, false, is_playing, false, Rel, Rel, FallbackInt),
                expected
            );
        }
    }

    #[test]
    fn play_pulse_opacity_is_smooth_finite_and_clamped() {
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        let mut previous = play_pulse_opacity(-2.0);
        let mut t = -2.0_f32;
        while t <= 2.0 {
            let value = play_pulse_opacity(t);
            assert!(value.is_finite(), "t={t}");
            assert!(
                (PLAY_PULSE_MIN_OPACITY..=PLAY_PULSE_MAX_OPACITY).contains(&value),
                "t={t} value={value}"
            );
            assert!(
                (value - previous).abs() < 0.05,
                "pulse jumped at t={t}: {previous} -> {value}"
            );
            min = min.min(value);
            max = max.max(value);
            previous = value;
            t += 0.01;
        }
        assert!((min - PLAY_PULSE_MIN_OPACITY).abs() < 0.01, "min={min}");
        assert!((max - PLAY_PULSE_MAX_OPACITY).abs() < 0.01, "max={max}");

        // One full cycle per second.
        for t in [0.0, 0.17, 0.5, 0.93] {
            assert!(
                (play_pulse_opacity(t) - play_pulse_opacity(t + 1.0)).abs() < 1e-5,
                "t={t}"
            );
        }

        // Non-finite input is safe and static.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let value = play_pulse_opacity(bad);
            assert_eq!(value, PLAY_PULSE_STATIC_OPACITY);
            assert!(value.is_finite());
        }

        // Headless runs pin a clean static opacity; normal runs keep the pulse.
        for t in [0.0, 0.25, 0.5, 1.3] {
            assert_eq!(play_pulse_opacity_for(t, true), PLAY_PULSE_STATIC_OPACITY);
            assert_eq!(play_pulse_opacity_for(t, false), play_pulse_opacity(t));
        }
    }

    #[test]
    fn resolve_play_visual_maps_every_state() {
        let p = palette(Theme::Matte);
        let accent = accent();

        let playing = resolve_play_visual(p, accent, PlayControlState::PlayingSolid);
        assert_eq!(playing.fill, accent);
        assert_eq!(playing.border, accent);
        assert_eq!(playing.ink, p.bg);
        assert_eq!(playing.opacity, 1.0);
        assert!(!playing.should_pulse);
        assert!(!playing.disabled);
        assert_eq!(playing.pulse_color, None);

        let paused = resolve_play_visual(p, accent, PlayControlState::PausedPulse);
        assert_eq!(paused.fill, accent.alpha(0.16));
        assert_eq!(paused.border, accent.alpha(0.80));
        assert_eq!(paused.ink, accent);
        assert_eq!(paused.opacity, 1.0);
        assert!(paused.should_pulse);
        assert!(!paused.disabled);
        assert_eq!(paused.pulse_color, Some(accent));

        let fallback_playing = resolve_play_visual(p, accent, PlayControlState::FallbackIntPlaying);
        assert_eq!(fallback_playing.fill, p.amber);
        assert_eq!(fallback_playing.border, p.amber);
        assert_eq!(fallback_playing.ink, p.bg);
        assert!(!fallback_playing.should_pulse);
        assert!(!fallback_playing.disabled);
        assert_eq!(fallback_playing.pulse_color, None);

        let fallback_paused = resolve_play_visual(p, accent, PlayControlState::FallbackIntPaused);
        assert_eq!(fallback_paused.fill, p.amber.alpha(0.16));
        assert_eq!(fallback_paused.border, p.amber.alpha(0.80));
        assert_eq!(fallback_paused.ink, p.amber);
        assert!(fallback_paused.should_pulse);
        assert!(!fallback_paused.disabled);
        assert_eq!(fallback_paused.pulse_color, Some(p.amber));

        for state in [
            PlayControlState::Empty,
            PlayControlState::LiveOrThru,
            PlayControlState::HardwareOwned,
        ] {
            let visual = resolve_play_visual(p, accent, state);
            assert_eq!(visual.fill, p.panel_hi, "{state:?}");
            assert_eq!(visual.border, p.line, "{state:?}");
            assert_eq!(visual.hover_fill, p.panel_hi, "{state:?}");
            assert_eq!(visual.hover_border, p.line, "{state:?}");
            assert_eq!(visual.ink, p.dim, "{state:?}");
            assert_eq!(visual.opacity, DVS_OVERRIDE_OPACITY, "{state:?}");
            assert!(!visual.should_pulse, "{state:?}");
            assert!(visual.disabled, "{state:?}");
            assert_eq!(visual.pulse_color, None, "{state:?}");
            assert_eq!(visual.opacity_at(0.25, false), DVS_OVERRIDE_OPACITY);
        }

        // Pulsing visuals modulate the base opacity and stay static in headless runs.
        assert_eq!(paused.opacity_at(0.5, true), PLAY_PULSE_STATIC_OPACITY);
        assert!((paused.opacity_at(0.0, false) - 1.0).abs() < 1e-5);
        assert!((paused.opacity_at(0.5, false) - PLAY_PULSE_MIN_OPACITY).abs() < 1e-4);
        assert_eq!(
            fallback_paused.opacity_at(0.3, true),
            PLAY_PULSE_STATIC_OPACITY
        );
        assert_eq!(playing.opacity_at(0.5, false), 1.0);
    }

    #[test]
    fn dvs_mode_trigger_visual_uses_deck_accent_amber_and_lit_neutral() {
        use DvsMode::{Abs, Int, Rel, Thru};

        let p = palette(Theme::Matte);
        let deck_a = p.deck_a;
        let deck_b = p.deck_b;
        assert_eq!(deck_a, super::super::theme::DECK_A);
        assert_eq!(deck_b, super::super::theme::DECK_B);

        // ABS and REL wear the deck accent: green on Deck A, blue on Deck B.
        for mode in [Abs, Rel] {
            for accent in [deck_a, deck_b] {
                let closed = resolve_dvs_mode_trigger_visual(p, accent, mode, false);
                assert_eq!(closed.fill, accent.alpha(0.14), "{mode:?}");
                assert_eq!(closed.border, accent.alpha(0.65), "{mode:?}");
                assert_eq!(closed.ink, accent, "{mode:?}");
                assert_eq!(closed.hover_fill, accent.alpha(0.22), "{mode:?}");
                assert_eq!(closed.hover_border, accent, "{mode:?}");
                assert!(!closed.should_pulse, "{mode:?}");

                let open = resolve_dvs_mode_trigger_visual(p, accent, mode, true);
                assert_eq!(open.fill, accent.alpha(0.14), "{mode:?}");
                assert_eq!(open.border, accent, "{mode:?}");
                assert_eq!(open.ink, accent, "{mode:?}");
                assert_eq!(open.hover_fill, accent.alpha(0.22), "{mode:?}");
                assert_eq!(open.hover_border, accent, "{mode:?}");
                assert!(!open.should_pulse, "{mode:?}");
            }
        }

        for open in [false, true] {
            // THRU matches the amber passthrough panel.
            let thru = resolve_dvs_mode_trigger_visual(p, deck_a, Thru, open);
            assert_eq!(thru.fill, p.amber.alpha(0.14), "open={open}");
            assert_eq!(
                thru.border,
                if open { p.amber } else { p.amber.alpha(0.65) },
                "open={open}"
            );
            assert_eq!(thru.ink, p.amber, "open={open}");
            assert_eq!(thru.hover_fill, p.amber.alpha(0.22), "open={open}");
            assert_eq!(thru.hover_border, p.amber, "open={open}");
            assert!(!thru.should_pulse, "open={open}");

            // INT is a clean lit neutral with `p.ink` text, never dimmed `p.muted`.
            let int = resolve_dvs_mode_trigger_visual(p, deck_a, Int, open);
            assert_eq!(int.fill, p.well, "open={open}");
            assert_eq!(
                int.border,
                if open { deck_a } else { p.line },
                "open={open}"
            );
            assert_eq!(int.ink, p.ink, "open={open}");
            assert_ne!(int.ink, p.muted, "open={open}");
            assert_eq!(int.hover_fill, p.control_hover, "open={open}");
            assert_eq!(
                int.hover_border,
                if open { deck_a } else { p.control_hover_line },
                "open={open}"
            );
            assert!(!int.should_pulse, "open={open}");
        }
    }

    #[test]
    fn dvs_mode_trigger_stays_static_and_unred_on_signal_loss() {
        use DvsMachineState::FallbackInt;
        use DvsMode::{Abs, Int, Rel, Thru};

        // The pill never pulses and never turns alarm red in any theme or state.
        for theme in Theme::ALL {
            let p = palette(theme);
            for accent in [p.deck_a, p.deck_b] {
                for mode in [Int, Abs, Rel, Thru] {
                    for open in [false, true] {
                        let visual = resolve_dvs_mode_trigger_visual(p, accent, mode, open);
                        assert!(!visual.should_pulse, "{theme:?} {mode:?} open={open}");
                        for color in [
                            visual.fill,
                            visual.border,
                            visual.ink,
                            visual.hover_fill,
                            visual.hover_border,
                        ] {
                            assert_ne!(color, p.red, "{theme:?} {mode:?} open={open}");
                        }
                    }
                }
            }
        }

        // SIGNAL LOST leaves the platter ring as the only pulsing element, and the active
        // ABS/REL pill keeps its deck accent instead of turning amber or red.
        let p = palette(Theme::Matte);
        for wanted in [Abs, Rel] {
            let lost = dvs_inputs(
                true,
                false,
                false,
                true,
                wanted,
                wanted,
                DvsMachineState::Coasting,
                false,
                false,
            );
            let presentation = DeckDvsPresentation::classify(lost);
            assert_eq!(presentation.platter_ring, PlatterRingState::PulsingRed);
            assert_eq!(presentation.pulsing_count(), 1);
            assert!(!presentation.mode_dropdown_pulses());

            let visual = resolve_dvs_mode_trigger_visual(p, p.deck_a, wanted, false);
            assert_eq!(visual.ink, p.deck_a);
            assert_ne!(visual.ink, p.amber);
            assert_ne!(visual.ink, p.red);
            assert!(!visual.should_pulse);

            // FALLBACK INT never overrides the ABS/REL pill to amber; only the ring and alert
            // pill show the rescue cue.
            let fallback = dvs_inputs(
                true,
                false,
                true,
                true,
                wanted,
                wanted,
                FallbackInt,
                true,
                false,
            );
            let fallback_presentation = DeckDvsPresentation::classify(fallback);
            assert_eq!(
                fallback_presentation.platter_ring,
                PlatterRingState::StaticAmber
            );
            assert_eq!(fallback_presentation.pulsing_count(), 0);
            assert!(!fallback_presentation.mode_dropdown_pulses());
            let visual = resolve_dvs_mode_trigger_visual(p, p.deck_a, wanted, false);
            assert_eq!(visual.ink, p.deck_a);
            assert_ne!(visual.ink, p.amber);
        }
    }

    #[test]
    fn override_helpers_follow_hardware_modes_but_release_on_fallback_int() {
        use DvsMachineState::{FallbackInt, Locked};
        use DvsMode::{Abs, Int, Rel, Thru};

        // DVS off or INT never overrides.
        for mode in [Int, Abs, Rel, Thru] {
            assert!(!is_sync_overridden(false, mode, mode, false, false));
            assert!(!is_pitch_overridden(false, mode, mode, false));
            assert!(!is_sync_overridden(true, Int, Int, false, false));
            assert!(!is_pitch_overridden(true, Int, Int, false));
        }

        // ABS, REL and THRU own SYNC (unless master) and pitch.
        for mode in [Abs, Rel, Thru] {
            assert!(is_pitch_overridden(true, mode, mode, false), "{mode:?}");
            assert!(
                is_sync_overridden(true, mode, mode, false, false),
                "{mode:?}"
            );
            // Master decks keep SYNC lit.
            assert!(
                !is_sync_overridden(true, mode, mode, true, false),
                "{mode:?}"
            );
            // Pitch is still owned by hardware on the master deck.
            assert!(is_pitch_overridden(true, mode, mode, false), "{mode:?}");
            // LIVE input is not a DVS deck.
            assert!(!is_pitch_overridden(true, mode, mode, true), "{mode:?}");
            assert!(
                !is_sync_overridden(true, mode, mode, false, true),
                "{mode:?}"
            );
        }

        // ABS automatically switching to REL still counts as hardware control.
        assert!(is_pitch_overridden(true, Abs, Rel, false));
        assert!(is_sync_overridden(true, Abs, Rel, false, false));
        // A leftover ABS request with internal effective control (for example FALLBACK INT)
        // releases both pitch and SYNC.
        assert!(!is_pitch_overridden(true, Abs, Int, false));
        assert!(!is_sync_overridden(true, Abs, Int, false, false));
        assert!(!is_pitch_overridden(true, Thru, Int, false));
        assert!(!is_sync_overridden(true, Thru, Int, false, false));

        // The control-mode helper maps FALLBACK INT to internal control.
        assert_eq!(effective_control_mode(Abs, Locked), Abs);
        assert_eq!(effective_control_mode(Rel, Locked), Rel);
        assert_eq!(effective_control_mode(Thru, DvsMachineState::Thru), Thru);
        assert_eq!(effective_control_mode(Abs, FallbackInt), Int);
        assert_eq!(effective_control_mode(Rel, FallbackInt), Int);
        let fallback_effective = effective_control_mode(Abs, FallbackInt);
        assert!(!is_pitch_overridden(true, Abs, fallback_effective, false));
        assert!(!is_sync_overridden(
            true,
            Abs,
            fallback_effective,
            false,
            false
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn dvs_inputs(
        has_track: bool,
        is_live: bool,
        is_playing: bool,
        dvs_enabled: bool,
        dvs_mode: DvsMode,
        effective_mode: DvsMode,
        machine: DvsMachineState,
        signal_present: bool,
        rpm_zero: bool,
    ) -> DvsDeckInputs {
        DvsDeckInputs {
            has_track,
            is_live,
            is_playing,
            dvs_enabled,
            dvs_mode,
            effective_mode,
            machine,
            signal_present,
            rpm_zero,
        }
    }

    #[test]
    fn five_element_model_never_pulses_more_than_once() {
        use DvsMachineState::{Armed, Coasting, FallbackInt, Idle, Locked, Stopped, Thru};
        use DvsMode::{Abs, Int, Rel};

        let modes = [Int, Abs, Rel, DvsMode::Thru];
        let machines = [Idle, Armed, Locked, Coasting, FallbackInt, Stopped, Thru];
        let mut fault_cases = 0usize;
        let mut fallback_cases = 0usize;
        let mut stopped_cases = 0usize;
        let mut locked_cases = 0usize;

        for has_track in [false, true] {
            for is_live in [false, true] {
                for is_playing in [false, true] {
                    for dvs_enabled in [false, true] {
                        for dvs_mode in modes {
                            for effective_mode in modes {
                                for machine in machines {
                                    for signal_present in [false, true] {
                                        for rpm_zero in [false, true] {
                                            let input = dvs_inputs(
                                                has_track,
                                                is_live,
                                                is_playing,
                                                dvs_enabled,
                                                dvs_mode,
                                                effective_mode,
                                                machine,
                                                signal_present,
                                                rpm_zero,
                                            );
                                            let p = DeckDvsPresentation::classify(input);
                                            let label = format!("{input:?}");

                                            // Plate face style follows the same inputs; sonar
                                            // passthrough markers never pulse.
                                            assert_eq!(
                                                p.platter_visual,
                                                classify_platter_visual(input),
                                                "{label}"
                                            );
                                            if matches!(
                                                p.platter_visual,
                                                PlatterVisualMode::SonarLive
                                                    | PlatterVisualMode::SonarThru
                                            ) {
                                                assert_eq!(
                                                    p.platter_ring,
                                                    PlatterRingState::DimmedDeck,
                                                    "{label}"
                                                );
                                                assert!(!p.platter_pulses(), "{label}");
                                            }

                                            // Presentation mirrors the individual classifiers.
                                            assert_eq!(
                                                p.platter_ring,
                                                classify_platter_ring(input),
                                                "{label}"
                                            );
                                            assert_eq!(
                                                p.signal_slot,
                                                classify_signal_slot(input),
                                                "{label}"
                                            );
                                            assert_eq!(
                                                p.waveform_alert,
                                                classify_waveform_alert(input),
                                                "{label}"
                                            );
                                            assert_eq!(
                                                p.waveform_zero_rpm,
                                                classify_waveform_zero_rpm(input),
                                                "{label}"
                                            );
                                            // Bottom-center 0 RPM and the waveform alert strip are
                                            // strictly mutually exclusive.
                                            assert!(
                                                !(p.waveform_zero_rpm
                                                    && p.waveform_alert.is_visible()),
                                                "{label}"
                                            );
                                            let expected_bottom = match p.waveform_alert {
                                                WaveformAlertState::SignalLost => {
                                                    WaveformBottomState::SignalLost
                                                }
                                                WaveformAlertState::FallbackInt => {
                                                    WaveformBottomState::FallbackInt
                                                }
                                                WaveformAlertState::None => {
                                                    if p.waveform_zero_rpm {
                                                        WaveformBottomState::ZeroRpm
                                                    } else {
                                                        WaveformBottomState::Blank
                                                    }
                                                }
                                            };
                                            assert_eq!(
                                                classify_waveform_bottom(input),
                                                expected_bottom,
                                                "{label}"
                                            );
                                            assert_eq!(
                                                p.play,
                                                classify_play_state(
                                                    has_track,
                                                    is_live,
                                                    is_playing,
                                                    dvs_enabled,
                                                    dvs_mode,
                                                    effective_mode,
                                                    machine,
                                                ),
                                                "{label}"
                                            );
                                            assert_eq!(
                                                count_pulsing_elements(input),
                                                p.pulsing_count(),
                                                "{label}"
                                            );

                                            // One pulse max: only the ring or PLAY can pulse; the
                                            // dropdown, signal slot and alert pill are static.
                                            assert!(p.pulsing_count() <= 1, "{label}");
                                            assert_eq!(
                                                p.mode_dropdown_pulses(),
                                                mode_dropdown_pulses(),
                                                "{label}"
                                            );
                                            assert!(!p.mode_dropdown_pulses(), "{label}");
                                            assert!(!p.signal_slot_pulses(), "{label}");
                                            assert!(!p.waveform_alert_pulses(), "{label}");
                                            assert_eq!(
                                                p.play_pulses(),
                                                p.play.should_pulse(),
                                                "{label}"
                                            );
                                            assert!(
                                                !(p.platter_pulses() && p.play_pulses()),
                                                "{label}"
                                            );

                                            // SIGNAL LOST: only the solid platter ring pulses.
                                            if p.platter_ring == PlatterRingState::PulsingRed {
                                                fault_cases += 1;
                                                assert_eq!(p.pulsing_count(), 1, "{label}");
                                                assert!(p.platter_pulses(), "{label}");
                                                assert!(!p.play_pulses(), "{label}");
                                                assert!(!p.waveform_alert_pulses(), "{label}");
                                                assert!(!p.mode_dropdown_pulses(), "{label}");
                                                assert!(!p.signal_slot_pulses(), "{label}");
                                                assert_eq!(
                                                    p.waveform_alert,
                                                    WaveformAlertState::SignalLost,
                                                    "{label}"
                                                );
                                                assert_eq!(
                                                    p.signal_slot,
                                                    SignalSlotState::UnlitBar,
                                                    "{label}"
                                                );
                                                assert_eq!(p.signal_slot.caption(), None);
                                                assert_eq!(
                                                    p.signal_slot.bar_fraction(0.8),
                                                    Some(0.0),
                                                    "{label}"
                                                );
                                            }

                                            // FALLBACK INT: static amber ring, unlit signal bar,
                                            // static rescue pill. Playing pulses nothing; paused
                                            // pulses only PLAY.
                                            if input.fallback_int() && !is_live && !input.thru() {
                                                fallback_cases += 1;
                                                assert_eq!(
                                                    p.platter_ring,
                                                    PlatterRingState::StaticAmber,
                                                    "{label}"
                                                );
                                                assert!(!p.platter_pulses(), "{label}");
                                                assert_eq!(
                                                    p.signal_slot,
                                                    SignalSlotState::UnlitBar,
                                                    "{label}"
                                                );
                                                assert_eq!(p.signal_slot.caption(), None);
                                                assert_eq!(
                                                    p.waveform_alert,
                                                    WaveformAlertState::FallbackInt,
                                                    "{label}"
                                                );
                                                if is_playing {
                                                    assert_eq!(p.pulsing_count(), 0, "{label}");
                                                    assert!(!p.play_pulses(), "{label}");
                                                } else if has_track {
                                                    assert_eq!(p.pulsing_count(), 1, "{label}");
                                                    assert!(p.play_pulses(), "{label}");
                                                    assert_eq!(
                                                        p.play,
                                                        PlayControlState::FallbackIntPaused,
                                                        "{label}"
                                                    );
                                                } else {
                                                    assert_eq!(p.pulsing_count(), 0, "{label}");
                                                    assert_eq!(
                                                        p.play,
                                                        PlayControlState::Empty,
                                                        "{label}"
                                                    );
                                                }
                                            }

                                            // LIVE and THRU dim the ring and hide the DVS-only
                                            // slot and alert pill.
                                            if is_live || input.thru() {
                                                assert_eq!(
                                                    p.platter_ring,
                                                    PlatterRingState::DimmedDeck,
                                                    "{label}"
                                                );
                                                assert_eq!(
                                                    p.signal_slot,
                                                    SignalSlotState::Hidden,
                                                    "{label}"
                                                );
                                                assert_eq!(
                                                    p.waveform_alert,
                                                    WaveformAlertState::None,
                                                    "{label}"
                                                );
                                                assert_eq!(
                                                    p.play,
                                                    PlayControlState::LiveOrThru,
                                                    "{label}"
                                                );
                                            }

                                            // INT (not fallback) hides the alert pill and 0 RPM;
                                            // its Row 2 signal meter stays visible when DVS is on
                                            // (and not LIVE/THRU) so the DJ can check lock or open
                                            // the Scope before engaging vinyl control.
                                            if !input.timecode() {
                                                if !dvs_enabled || is_live || input.thru() {
                                                    assert_eq!(
                                                        p.signal_slot,
                                                        SignalSlotState::Hidden,
                                                        "{label}"
                                                    );
                                                } else {
                                                    assert!(p.signal_slot.is_visible(), "{label}");
                                                }
                                                assert_eq!(
                                                    p.waveform_alert,
                                                    WaveformAlertState::None,
                                                    "{label}"
                                                );
                                                assert!(!p.waveform_zero_rpm, "{label}");
                                                assert!(!p.platter_pulses(), "{label}");
                                            }

                                            // Stopped at 0 RPM (or held stopped) is calm
                                            // whenever fallback is not active: unlit Row 2 meter
                                            // and bottom-center waveform `0 RPM` label.
                                            if !is_live
                                                && !input.thru()
                                                && input.timecode()
                                                && !input.fallback_int()
                                                && input.stopped()
                                            {
                                                stopped_cases += 1;
                                                assert_eq!(
                                                    p.platter_ring,
                                                    PlatterRingState::DimmedDeck,
                                                    "{label}"
                                                );
                                                assert_eq!(
                                                    p.signal_slot,
                                                    SignalSlotState::UnlitBar,
                                                    "{label}"
                                                );
                                                assert_eq!(
                                                    p.waveform_alert,
                                                    WaveformAlertState::None,
                                                    "{label}"
                                                );
                                                assert!(p.waveform_zero_rpm, "{label}");
                                                assert_eq!(
                                                    classify_waveform_bottom(input),
                                                    WaveformBottomState::ZeroRpm,
                                                    "{label}"
                                                );
                                                assert_eq!(p.pulsing_count(), 0, "{label}");
                                            }

                                            // Locked and spinning with a signal is the calm
                                            // tracking state: waveform bottom-center stays blank.
                                            if !is_live
                                                && !input.thru()
                                                && input.timecode()
                                                && machine == Locked
                                                && signal_present
                                                && !rpm_zero
                                            {
                                                locked_cases += 1;
                                                assert_eq!(
                                                    p.platter_ring,
                                                    PlatterRingState::SolidDeck,
                                                    "{label}"
                                                );
                                                assert_eq!(
                                                    p.signal_slot,
                                                    SignalSlotState::QualityBar,
                                                    "{label}"
                                                );
                                                assert_eq!(
                                                    p.waveform_alert,
                                                    WaveformAlertState::None,
                                                    "{label}"
                                                );
                                                assert!(!p.waveform_zero_rpm, "{label}");
                                                assert_eq!(
                                                    classify_waveform_bottom(input),
                                                    WaveformBottomState::Blank,
                                                    "{label}"
                                                );
                                                assert_eq!(p.pulsing_count(), 0, "{label}");
                                                assert_eq!(
                                                    p.play,
                                                    if has_track {
                                                        PlayControlState::HardwareOwned
                                                    } else {
                                                        PlayControlState::Empty
                                                    },
                                                    "{label}"
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        assert!(fault_cases > 0, "expected pulsing-red fault cases");
        assert!(fallback_cases > 0, "expected FALLBACK INT cases");
        assert!(stopped_cases > 0, "expected stopped cases");
        assert!(locked_cases > 0, "expected locked cases");
    }

    #[test]
    fn canonical_dvs_states_are_non_redundant() {
        use DvsMachineState::{Armed, Coasting, FallbackInt, Idle, Locked, Stopped, Thru};
        use DvsMode::{Abs, Int, Rel};

        // FILE/INT playing: solid ring, hidden slot/alert, solid PLAY.
        let file_playing = DeckDvsPresentation::classify(dvs_inputs(
            true, false, true, false, Int, Int, Idle, false, false,
        ));
        assert_eq!(file_playing.platter_ring, PlatterRingState::SolidDeck);
        assert_eq!(file_playing.signal_slot, SignalSlotState::Hidden);
        assert_eq!(file_playing.waveform_alert, WaveformAlertState::None);
        assert_eq!(file_playing.play, PlayControlState::PlayingSolid);
        assert_eq!(file_playing.pulsing_count(), 0);

        // FILE/INT loaded paused: only PLAY pulses.
        let file_paused = DeckDvsPresentation::classify(dvs_inputs(
            true, false, false, false, Int, Int, Idle, false, false,
        ));
        assert_eq!(file_paused.platter_ring, PlatterRingState::DimmedDeck);
        assert_eq!(file_paused.signal_slot, SignalSlotState::Hidden);
        assert_eq!(file_paused.waveform_alert, WaveformAlertState::None);
        assert_eq!(file_paused.play, PlayControlState::PausedPulse);
        assert_eq!(file_paused.pulsing_count(), 1);
        assert!(file_paused.play_pulses());

        // Empty deck: calm, nothing pulses.
        let file_empty = DeckDvsPresentation::classify(dvs_inputs(
            false, false, false, false, Int, Int, Idle, false, true,
        ));
        assert_eq!(file_empty.play, PlayControlState::Empty);
        assert_eq!(file_empty.pulsing_count(), 0);

        // DVS on while still in INT keeps the Row 2 signal meter visible (unlit) so the DJ can
        // check lock or open the Scope before engaging vinyl control.
        let dvs_on_int = DeckDvsPresentation::classify(dvs_inputs(
            true, false, true, true, Int, Int, Idle, false, false,
        ));
        assert_eq!(dvs_on_int.platter_ring, PlatterRingState::SolidDeck);
        assert_eq!(dvs_on_int.signal_slot, SignalSlotState::UnlitBar);
        assert_eq!(dvs_on_int.waveform_alert, WaveformAlertState::None);
        assert!(!dvs_on_int.waveform_zero_rpm);
        assert_eq!(dvs_on_int.play, PlayControlState::PlayingSolid);
        assert_eq!(dvs_on_int.pulsing_count(), 0);

        // Disabling DVS treats leftover ABS/REL/fallback state as ordinary INT.
        let dvs_off_leftover = DeckDvsPresentation::classify(dvs_inputs(
            true,
            false,
            false,
            false,
            Abs,
            Abs,
            FallbackInt,
            false,
            false,
        ));
        assert_eq!(dvs_off_leftover.platter_ring, PlatterRingState::DimmedDeck);
        assert_eq!(dvs_off_leftover.signal_slot, SignalSlotState::Hidden);
        assert_eq!(dvs_off_leftover.waveform_alert, WaveformAlertState::None);
        assert_eq!(dvs_off_leftover.play, PlayControlState::PausedPulse);
        assert_eq!(dvs_off_leftover.pulsing_count(), 1);

        // LIVE and THRU: dimmed ring, no DVS elements, inactive PLAY.
        let live = DeckDvsPresentation::classify(dvs_inputs(
            true, true, true, true, Abs, Abs, Locked, true, false,
        ));
        assert_eq!(live.platter_ring, PlatterRingState::DimmedDeck);
        assert_eq!(live.signal_slot, SignalSlotState::Hidden);
        assert_eq!(live.waveform_alert, WaveformAlertState::None);
        assert_eq!(live.play, PlayControlState::LiveOrThru);
        assert_eq!(live.pulsing_count(), 0);

        let thru = DeckDvsPresentation::classify(dvs_inputs(
            true,
            false,
            true,
            true,
            DvsMode::Thru,
            DvsMode::Thru,
            Thru,
            true,
            false,
        ));
        assert_eq!(thru.platter_ring, PlatterRingState::DimmedDeck);
        assert_eq!(thru.signal_slot, SignalSlotState::Hidden);
        assert_eq!(thru.waveform_alert, WaveformAlertState::None);
        assert_eq!(thru.play, PlayControlState::LiveOrThru);
        assert_eq!(thru.pulsing_count(), 0);

        // REL locked and spinning: solid ring, quality bar, no alert, PLAY off.
        let locked = DeckDvsPresentation::classify(dvs_inputs(
            true, false, true, true, Rel, Rel, Locked, true, false,
        ));
        assert_eq!(locked.platter_ring, PlatterRingState::SolidDeck);
        assert_eq!(locked.signal_slot, SignalSlotState::QualityBar);
        assert_eq!(locked.signal_slot.caption(), None);
        assert_eq!(locked.signal_slot.bar_fraction(0.72), Some(0.72));
        assert_eq!(locked.waveform_alert, WaveformAlertState::None);
        assert_eq!(locked.play, PlayControlState::HardwareOwned);
        assert_eq!(locked.pulsing_count(), 0);

        // Stopped at 0 RPM: dimmed ring, unlit Row 2 meter, bottom-center waveform 0 RPM,
        // no alert, PLAY off.
        let stopped = DeckDvsPresentation::classify(dvs_inputs(
            true, false, true, true, Abs, Abs, Stopped, false, true,
        ));
        assert_eq!(stopped.platter_ring, PlatterRingState::DimmedDeck);
        assert_eq!(stopped.signal_slot, SignalSlotState::UnlitBar);
        assert_eq!(stopped.signal_slot.caption(), None);
        assert_eq!(stopped.waveform_alert, WaveformAlertState::None);
        assert!(stopped.waveform_zero_rpm);
        assert_eq!(stopped.play, PlayControlState::HardwareOwned);
        assert_eq!(stopped.pulsing_count(), 0);

        // SIGNAL LOST (locked with no signal, coasting, acquiring): only the ring pulses.
        for lost in [
            dvs_inputs(true, false, true, true, Abs, Abs, Locked, false, false),
            dvs_inputs(true, false, true, true, Abs, Abs, Coasting, false, false),
            dvs_inputs(true, false, true, true, Abs, Abs, Armed, true, false),
        ] {
            let p = DeckDvsPresentation::classify(lost);
            assert_eq!(p.platter_ring, PlatterRingState::PulsingRed);
            assert_eq!(p.signal_slot, SignalSlotState::UnlitBar);
            assert_eq!(p.signal_slot.caption(), None);
            assert_eq!(p.waveform_alert, WaveformAlertState::SignalLost);
            assert_eq!(p.play, PlayControlState::HardwareOwned);
            assert_eq!(p.pulsing_count(), 1);
            assert!(p.platter_pulses());
            assert!(!p.play_pulses());
            assert!(!p.waveform_alert_pulses());
            assert!(!p.mode_dropdown_pulses());
            assert!(!p.signal_slot_pulses());
        }

        // FALLBACK INT playing: static amber ring, rescue pill, unlit bar, nothing pulses.
        let fb_playing = DeckDvsPresentation::classify(dvs_inputs(
            true,
            false,
            true,
            true,
            Abs,
            Abs,
            FallbackInt,
            false,
            false,
        ));
        assert_eq!(fb_playing.platter_ring, PlatterRingState::StaticAmber);
        assert!(!fb_playing.platter_pulses());
        assert_eq!(fb_playing.signal_slot, SignalSlotState::UnlitBar);
        assert_eq!(fb_playing.waveform_alert, WaveformAlertState::FallbackInt);
        assert_eq!(fb_playing.play, PlayControlState::FallbackIntPlaying);
        assert_eq!(fb_playing.pulsing_count(), 0);

        // FALLBACK INT paused: only PLAY pulses amber; the platter ring stays static.
        let fb_paused = DeckDvsPresentation::classify(dvs_inputs(
            true,
            false,
            false,
            true,
            Abs,
            Abs,
            FallbackInt,
            false,
            false,
        ));
        assert_eq!(fb_paused.platter_ring, PlatterRingState::StaticAmber);
        assert_eq!(fb_paused.signal_slot, SignalSlotState::UnlitBar);
        assert_eq!(fb_paused.waveform_alert, WaveformAlertState::FallbackInt);
        assert_eq!(fb_paused.play, PlayControlState::FallbackIntPaused);
        assert_eq!(fb_paused.pulsing_count(), 1);
        assert!(fb_paused.play_pulses());
        assert!(!fb_paused.platter_pulses());
    }

    #[test]
    fn signal_slot_is_meter_only_and_never_shows_no_sig() {
        use DvsMachineState::{Armed, Coasting, FallbackInt, Idle, Locked, Stopped};
        use DvsMode::{Abs, Int, Rel};

        // Hidden for LIVE, THRU, and when DVS is off.
        let hidden = [
            dvs_inputs(true, false, true, false, Abs, Abs, Locked, true, false),
            dvs_inputs(true, false, true, false, Int, Int, Idle, false, false),
            dvs_inputs(true, true, true, true, Abs, Abs, Locked, true, false),
            dvs_inputs(
                true,
                false,
                true,
                true,
                DvsMode::Thru,
                DvsMode::Thru,
                DvsMachineState::Thru,
                true,
                false,
            ),
        ];
        for input in hidden {
            let state = classify_signal_slot(input);
            assert_eq!(state, SignalSlotState::Hidden, "{input:?}");
            assert!(!state.is_visible());
            assert!(!state.pulses());
            assert_eq!(state.caption(), None);
            assert_eq!(state.bar_fraction(0.5), None);
        }

        // Visible in INT when DVS is on so the DJ can check lock or open the Scope modal.
        let int_idle = classify_signal_slot(dvs_inputs(
            true, false, true, true, Int, Int, Idle, false, false,
        ));
        assert_eq!(int_idle, SignalSlotState::UnlitBar);
        assert!(int_idle.is_visible());
        assert_eq!(int_idle.caption(), None);
        assert_eq!(int_idle.bar_fraction(0.5), Some(0.0));

        // Locked and spinning: quality bar only.
        let locked = classify_signal_slot(dvs_inputs(
            true, false, true, true, Rel, Rel, Locked, true, false,
        ));
        assert_eq!(locked, SignalSlotState::QualityBar);
        assert!(locked.is_visible());
        assert!(!locked.pulses());
        assert_eq!(locked.caption(), None);
        assert_eq!(locked.bar_fraction(0.63), Some(0.63));
        assert_eq!(locked.bar_fraction(1.8), Some(1.0));
        assert_eq!(locked.bar_fraction(-0.2), Some(0.0));
        assert_eq!(locked.bar_fraction(f32::NAN), Some(0.0));
        assert_eq!(locked.bar_fraction(f32::INFINITY), Some(0.0));

        // Stopped at 0 RPM: Row 2 stays a meter-only unlit bar (0 RPM lives on the waveform).
        for stopped in [
            dvs_inputs(true, false, true, true, Abs, Abs, Stopped, false, true),
            dvs_inputs(true, false, true, true, Abs, Abs, Locked, true, true),
        ] {
            let state = classify_signal_slot(stopped);
            assert_eq!(state, SignalSlotState::UnlitBar, "{stopped:?}");
            assert!(state.is_visible());
            assert!(!state.pulses());
            assert_eq!(state.caption(), None);
            assert_eq!(state.bar_fraction(0.5), Some(0.0));
            assert!(classify_waveform_zero_rpm(stopped));
        }

        // Fault and fallback: unlit bar, never `NO SIG`.
        for unlit in [
            dvs_inputs(true, false, true, true, Abs, Abs, Locked, false, false),
            dvs_inputs(true, false, true, true, Abs, Abs, Coasting, false, false),
            dvs_inputs(true, false, true, true, Abs, Abs, Armed, false, false),
            dvs_inputs(true, false, true, true, Abs, Abs, FallbackInt, false, false),
            dvs_inputs(true, false, true, true, Abs, Int, FallbackInt, false, false),
        ] {
            let state = classify_signal_slot(unlit);
            assert_eq!(state, SignalSlotState::UnlitBar, "{unlit:?}");
            assert!(state.is_visible());
            assert!(!state.pulses());
            assert_eq!(state.caption(), None);
            assert_eq!(state.bar_fraction(0.9), Some(0.0));
            assert!(
                !state
                    .caption()
                    .is_some_and(|caption| caption.contains("SIG"))
            );
        }
    }

    #[test]
    fn signal_meter_lit_bars_clamps_quality_and_keeps_unlit_states_dark() {
        use DvsMachineState::{Coasting, FallbackInt, Idle, Locked, Stopped, Thru};
        use DvsMode::{Abs, Int, Rel};

        // QualityBar: monotonic 0..=5 across clamped quality.
        let mut previous = 0u8;
        for step in 0..=200 {
            let quality = step as f32 / 200.0;
            let bars = signal_meter_lit_bars(SignalSlotState::QualityBar, quality);
            assert!(bars <= SIGNAL_METER_BAR_COUNT as u8, "quality={quality}");
            assert!(bars >= previous, "quality={quality} bars={bars}");
            if step > 0 {
                assert!(bars >= 1, "positive quality lights a bar: {quality}");
            }
            previous = bars;
        }
        assert_eq!(previous, SIGNAL_METER_BAR_COUNT as u8);
        assert_eq!(signal_meter_lit_bars(SignalSlotState::QualityBar, 0.0), 0);
        assert_eq!(signal_meter_lit_bars(SignalSlotState::QualityBar, 0.2), 1);
        assert_eq!(signal_meter_lit_bars(SignalSlotState::QualityBar, 0.4), 2);
        assert_eq!(signal_meter_lit_bars(SignalSlotState::QualityBar, 0.5), 3);
        assert_eq!(signal_meter_lit_bars(SignalSlotState::QualityBar, 0.6), 3);
        assert_eq!(signal_meter_lit_bars(SignalSlotState::QualityBar, 0.8), 4);
        assert_eq!(signal_meter_lit_bars(SignalSlotState::QualityBar, 1.0), 5);

        // Out-of-range and non-finite quality stays in 0..=5.
        assert_eq!(signal_meter_lit_bars(SignalSlotState::QualityBar, -0.5), 0);
        assert_eq!(signal_meter_lit_bars(SignalSlotState::QualityBar, 1.75), 5);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(signal_meter_lit_bars(SignalSlotState::QualityBar, bad), 0);
        }

        // Unlit and hidden slot states never light a bar, even at full quality.
        for state in [SignalSlotState::UnlitBar, SignalSlotState::Hidden] {
            for quality in [0.0, 0.5, 1.0] {
                assert_eq!(signal_meter_lit_bars(state, quality), 0, "{state:?}");
            }
        }

        // Real classifier states: INT, 0 RPM, SIGNAL LOST, FALLBACK INT and Hidden all unlit.
        let unlit_inputs = [
            dvs_inputs(true, false, true, true, Int, Int, Idle, false, false),
            dvs_inputs(true, false, true, true, Int, Int, Locked, true, false),
            dvs_inputs(true, false, true, true, Abs, Abs, Stopped, false, true),
            dvs_inputs(true, false, true, true, Abs, Abs, Locked, true, true),
            dvs_inputs(true, false, true, true, Abs, Abs, Locked, false, false),
            dvs_inputs(true, false, true, true, Abs, Abs, Coasting, false, false),
            dvs_inputs(true, false, true, true, Abs, Abs, FallbackInt, false, false),
        ];
        for input in unlit_inputs {
            let state = classify_signal_slot(input);
            assert_eq!(state, SignalSlotState::UnlitBar, "{input:?}");
            assert_eq!(signal_meter_lit_bars(state, 1.0), 0, "{input:?}");
        }
        let hidden_inputs = [
            dvs_inputs(true, false, true, false, Abs, Abs, Locked, true, false),
            dvs_inputs(true, true, true, true, Abs, Abs, Locked, true, false),
            dvs_inputs(
                true,
                false,
                true,
                true,
                DvsMode::Thru,
                DvsMode::Thru,
                Thru,
                true,
                false,
            ),
        ];
        for input in hidden_inputs {
            let state = classify_signal_slot(input);
            assert_eq!(state, SignalSlotState::Hidden, "{input:?}");
            assert_eq!(signal_meter_lit_bars(state, 1.0), 0, "{input:?}");
        }

        // A locked, spinning timecode deck lights the meter according to live quality.
        let locked = classify_signal_slot(dvs_inputs(
            true, false, true, true, Rel, Rel, Locked, true, false,
        ));
        assert_eq!(locked, SignalSlotState::QualityBar);
        for (quality, bars) in [(0.0, 0), (0.25, 2), (0.61, 4), (1.0, 5)] {
            assert_eq!(
                signal_meter_lit_bars(locked, quality),
                bars,
                "quality={quality}"
            );
        }
    }

    #[test]
    fn waveform_alert_is_static_and_only_visible_in_timecode_modes() {
        use DvsMachineState::{Armed, Coasting, FallbackInt, Idle, Locked, Stopped, Thru};
        use DvsMode::{Abs, Int, Rel};

        // Normal tracking and 0 RPM show no pill.
        for none in [
            dvs_inputs(true, false, true, true, Abs, Abs, Locked, true, false),
            dvs_inputs(true, false, false, true, Rel, Rel, Locked, true, false),
            dvs_inputs(true, false, true, true, Abs, Abs, Stopped, false, true),
            dvs_inputs(true, false, true, true, Abs, Abs, Locked, true, true),
            dvs_inputs(true, false, true, true, Int, Int, Idle, false, false),
            dvs_inputs(true, false, true, false, Abs, Abs, Coasting, false, false),
            dvs_inputs(true, true, true, true, Abs, Abs, FallbackInt, false, false),
            dvs_inputs(
                true,
                false,
                true,
                true,
                DvsMode::Thru,
                DvsMode::Thru,
                Thru,
                false,
                false,
            ),
        ] {
            let state = classify_waveform_alert(none);
            assert_eq!(state, WaveformAlertState::None, "{none:?}");
            assert!(!state.is_visible());
            assert!(!state.pulses());
        }

        // Timecode faults show the static SIGNAL LOST | CAL pill.
        for fault in [
            dvs_inputs(true, false, true, true, Abs, Abs, Locked, false, false),
            dvs_inputs(true, false, true, true, Abs, Abs, Coasting, false, false),
            dvs_inputs(true, false, true, true, Abs, Int, Armed, true, false),
        ] {
            let state = classify_waveform_alert(fault);
            assert_eq!(state, WaveformAlertState::SignalLost, "{fault:?}");
            assert!(state.is_visible());
            assert!(!state.pulses());
        }

        // Rescue shows the static FALLBACK INT | RE-LOCK | INT pill.
        for rescue in [
            dvs_inputs(true, false, true, true, Abs, Abs, FallbackInt, false, false),
            dvs_inputs(true, false, false, true, Rel, Rel, FallbackInt, false, true),
            dvs_inputs(true, false, true, true, Rel, Int, FallbackInt, false, false),
        ] {
            let state = classify_waveform_alert(rescue);
            assert_eq!(state, WaveformAlertState::FallbackInt, "{rescue:?}");
            assert!(state.is_visible());
            assert!(!state.pulses());
        }
    }

    #[test]
    fn mode_dropdown_is_a_calm_label_only() {
        use DvsMode::{Abs, Int, Rel, Thru};

        for (mode, caption) in [(Int, "INT"), (Abs, "ABS"), (Rel, "REL"), (Thru, "THRU")] {
            assert_eq!(dvs_mode_caption(mode), caption);
        }
        assert!(!mode_dropdown_pulses());
        assert_eq!(mode_dropdown_tooltip(), TooltipId::DeckDvsMode);
    }

    #[test]
    fn platter_ring_visuals_and_pulse_opacity_are_calm_and_clamped() {
        use DvsMachineState::{FallbackInt, Locked};
        use DvsMode::{Abs, Int};

        let p = palette(Theme::Matte);
        let accent = accent();

        let solid = resolve_platter_ring_visual(p, accent, PlatterRingState::SolidDeck);
        assert_eq!(solid.color, accent);
        assert_eq!(solid.opacity, 1.0);
        assert!(!solid.should_pulse);
        assert!(!PlatterRingState::SolidDeck.pulses());

        let dimmed = resolve_platter_ring_visual(p, accent, PlatterRingState::DimmedDeck);
        assert_eq!(dimmed.color, accent);
        assert_eq!(dimmed.opacity, PLATTER_RING_DIMMED_OPACITY);
        assert!(!dimmed.should_pulse);
        assert!(!PlatterRingState::DimmedDeck.pulses());

        let red = resolve_platter_ring_visual(p, accent, PlatterRingState::PulsingRed);
        assert_eq!(red.color, p.red);
        assert_eq!(red.opacity, 1.0);
        assert!(red.should_pulse);
        assert!(PlatterRingState::PulsingRed.pulses());

        let amber = resolve_platter_ring_visual(p, accent, PlatterRingState::StaticAmber);
        assert_eq!(amber.color, p.amber);
        assert_eq!(amber.opacity, 1.0);
        assert!(!amber.should_pulse);
        assert!(!PlatterRingState::StaticAmber.pulses());

        // Only the lost-signal ring maps to the pulsing red visual.
        for input in [
            dvs_inputs(true, false, true, true, Abs, Abs, Locked, true, false),
            dvs_inputs(true, false, true, true, Abs, Abs, Locked, false, false),
            dvs_inputs(true, false, true, true, Abs, Int, FallbackInt, false, false),
            dvs_inputs(
                true,
                false,
                false,
                false,
                Int,
                Int,
                DvsMachineState::Idle,
                false,
                false,
            ),
        ] {
            let state = classify_platter_ring(input);
            let visual = resolve_platter_ring_visual(p, accent, state);
            assert_eq!(visual.should_pulse, state.pulses(), "{input:?}");
        }

        // Ring pulse shares the calm ~1 Hz envelope, clamped and finite.
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        let mut previous = platter_pulse_opacity_for(-2.0, false);
        let mut t = -2.0_f32;
        while t <= 2.0 {
            let value = platter_pulse_opacity_for(t, false);
            assert!(value.is_finite(), "t={t}");
            assert!(
                (PLAY_PULSE_MIN_OPACITY..=PLAY_PULSE_MAX_OPACITY).contains(&value),
                "t={t} value={value}"
            );
            assert!(
                (value - previous).abs() < 0.05,
                "ring pulse jumped at t={t}: {previous} -> {value}"
            );
            min = min.min(value);
            max = max.max(value);
            previous = value;
            t += 0.01;
        }
        assert!((min - PLAY_PULSE_MIN_OPACITY).abs() < 0.01, "min={min}");
        assert!((max - PLAY_PULSE_MAX_OPACITY).abs() < 0.01, "max={max}");
        for t in [0.0, 0.17, 0.5, 0.93] {
            assert!(
                (platter_pulse_opacity_for(t, false) - platter_pulse_opacity_for(t + 1.0, false))
                    .abs()
                    < 1e-5,
                "t={t}"
            );
            assert_eq!(
                platter_pulse_opacity_for(t, false),
                play_pulse_opacity_for(t, false)
            );
            assert_eq!(
                platter_pulse_opacity_for(t, true),
                PLAY_PULSE_STATIC_OPACITY
            );
        }
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let value = platter_pulse_opacity_for(bad, false);
            assert_eq!(value, PLAY_PULSE_STATIC_OPACITY);
            assert!(value.is_finite());
        }
    }

    #[test]
    fn play_control_state_helpers_match_resolved_visuals() {
        let p = palette(Theme::Matte);
        let accent = accent();

        for state in [
            PlayControlState::Empty,
            PlayControlState::LiveOrThru,
            PlayControlState::HardwareOwned,
            PlayControlState::FallbackIntPlaying,
            PlayControlState::FallbackIntPaused,
            PlayControlState::PlayingSolid,
            PlayControlState::PausedPulse,
        ] {
            let visual = resolve_play_visual(p, accent, state);
            assert_eq!(visual.should_pulse, state.should_pulse(), "{state:?}");
            assert_eq!(visual.disabled, state.is_disabled(), "{state:?}");
            assert_eq!(
                visual.pulse_color.is_some(),
                state.should_pulse(),
                "{state:?}"
            );
        }
    }

    #[test]
    fn platter_visual_splits_dvs_off_on_and_sonar_passthrough() {
        use DvsMachineState::{Armed, Coasting, FallbackInt, Idle, Locked, Stopped, Thru};
        use DvsMode::{Abs, Int, Rel};
        use PlatterVisualMode::{ClassicAccent, MatteBlack, SonarLive, SonarThru};

        // DVS off: classic solid-accent platter in every mode and machine state, including
        // leftover ABS/REL/THRU settings and fallback state.
        for is_playing in [false, true] {
            for mode in [Int, Abs, Rel, DvsMode::Thru] {
                for machine in [Idle, Armed, Locked, Coasting, FallbackInt, Stopped, Thru] {
                    for signal_present in [false, true] {
                        let input = dvs_inputs(
                            true,
                            false,
                            is_playing,
                            false,
                            mode,
                            mode,
                            machine,
                            signal_present,
                            false,
                        );
                        assert_eq!(classify_platter_visual(input), ClassicAccent, "{input:?}");
                        assert_eq!(
                            DeckDvsPresentation::classify(input).platter_visual,
                            ClassicAccent,
                            "{input:?}"
                        );
                    }
                }
            }
        }

        // DVS on: INT, ABS, REL, SIGNAL LOST and FALLBACK INT all use the matte-black platter.
        for mode in [Int, Abs, Rel] {
            for machine in [Idle, Armed, Locked, Coasting, FallbackInt, Stopped] {
                for signal_present in [false, true] {
                    for rpm_zero in [false, true] {
                        let input = dvs_inputs(
                            true,
                            false,
                            true,
                            true,
                            mode,
                            mode,
                            machine,
                            signal_present,
                            rpm_zero,
                        );
                        assert_eq!(classify_platter_visual(input), MatteBlack, "{input:?}");
                        assert_eq!(
                            DeckDvsPresentation::classify(input).platter_visual,
                            MatteBlack,
                            "{input:?}"
                        );
                    }
                }
            }
        }

        // LIVE input replaces the platter with the deck-accent sonar marker whether DVS is
        // off or on, even with a leftover timecode or THRU mode.
        for dvs_enabled in [false, true] {
            for mode in [Int, Abs, Rel, DvsMode::Thru] {
                let input = dvs_inputs(
                    true,
                    true,
                    true,
                    dvs_enabled,
                    mode,
                    mode,
                    Locked,
                    true,
                    false,
                );
                assert_eq!(classify_platter_visual(input), SonarLive, "{input:?}");
                let p = DeckDvsPresentation::classify(input);
                assert_eq!(p.platter_visual, SonarLive, "{input:?}");
                assert_eq!(p.platter_ring, PlatterRingState::DimmedDeck, "{input:?}");
                assert!(!p.platter_pulses(), "{input:?}");
                assert_eq!(p.pulsing_count(), 0, "{input:?}");
            }
        }

        // DVS on + THRU (requested or effective): amber sonar marker with a static ring.
        for (mode, effective) in [
            (DvsMode::Thru, DvsMode::Thru),
            (DvsMode::Thru, Int),
            (Int, DvsMode::Thru),
        ] {
            let input = dvs_inputs(true, false, true, true, mode, effective, Thru, true, false);
            assert_eq!(classify_platter_visual(input), SonarThru, "{input:?}");
            let p = DeckDvsPresentation::classify(input);
            assert_eq!(p.platter_visual, SonarThru, "{input:?}");
            assert_eq!(p.platter_ring, PlatterRingState::DimmedDeck, "{input:?}");
            assert!(!p.platter_pulses(), "{input:?}");
            assert_eq!(p.pulsing_count(), 0, "{input:?}");
        }

        // DVS off ignores a leftover THRU selection: classic platter, never sonar.
        let dvs_off_thru = dvs_inputs(
            true,
            false,
            true,
            false,
            DvsMode::Thru,
            DvsMode::Thru,
            Thru,
            true,
            false,
        );
        assert_eq!(classify_platter_visual(dvs_off_thru), ClassicAccent);
    }

    #[test]
    fn sonar_ripples_are_staggered_bounded_and_deterministic() {
        let bound = 0.65_f32;
        let floor = 0.55_f32;
        let min_fraction = SONAR_RIPPLE_MIN_FRACTION;
        let max_fraction = SONAR_RIPPLE_MAX_FRACTION;
        let stagger = SONAR_RIPPLE_STAGGER;
        assert!(max_fraction <= bound);
        assert!(max_fraction >= floor);
        assert!(min_fraction < max_fraction);
        assert_eq!(SONAR_RIPPLE_WAVES, 2);
        assert!(stagger > 0.0 && stagger < 1.0);

        // Every phase is finite, bounded strictly inside 65% of the inner disc radius, and
        // fades monotonically from peak opacity toward zero.
        let mut previous_alpha = SONAR_RIPPLE_MAX_ALPHA + 1.0;
        let mut previous_radius = 0.0_f32;
        let steps = 200;
        for step in 0..steps {
            let phase = step as f32 / steps as f32;
            let wave = sonar_ripple_at(phase);
            assert!(wave.phase.is_finite() && (0.0..1.0).contains(&wave.phase));
            assert!(wave.radius_fraction.is_finite());
            assert!(
                wave.radius_fraction >= SONAR_RIPPLE_MIN_FRACTION && wave.radius_fraction <= bound
            );
            assert!(wave.radius_fraction > previous_radius);
            assert!(wave.alpha.is_finite() && (0.0..=SONAR_RIPPLE_MAX_ALPHA).contains(&wave.alpha));
            assert!(
                wave.alpha < previous_alpha,
                "alpha must fade monotonically at phase {phase}"
            );
            previous_radius = wave.radius_fraction;
            previous_alpha = wave.alpha;
        }
        assert!(sonar_ripple_at(0.999).alpha < 0.005);
        assert!((sonar_ripple_at(0.0).radius_fraction - SONAR_RIPPLE_MIN_FRACTION).abs() < 1e-6);
        assert!((sonar_ripple_at(0.0).alpha - SONAR_RIPPLE_MAX_ALPHA).abs() < 1e-6);

        // Non-finite phases read as a fresh wave and stay finite.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let wave = sonar_ripple_at(bad);
            assert_eq!(wave.phase, 0.0);
            assert_eq!(wave.radius_fraction, SONAR_RIPPLE_MIN_FRACTION);
            assert_eq!(wave.alpha, SONAR_RIPPLE_MAX_ALPHA);
        }

        // Exactly two staggered waves half a cycle apart.
        for step in 0..50 {
            let phase = step as f32 / 50.0;
            let waves = sonar_ripples(phase);
            assert_eq!(waves.len(), 2);
            let delta = (waves[1].phase - waves[0].phase).rem_euclid(1.0);
            assert!(
                (delta - SONAR_RIPPLE_STAGGER).abs() < 1e-5,
                "phase {phase} stagger {delta}"
            );
            assert!((waves[0].phase - phase).abs() < 1e-5, "phase {phase}");
            assert_ne!(waves[0].radius_fraction, waves[1].radius_fraction);
            assert_ne!(waves[0].alpha, waves[1].alpha);
            for wave in waves {
                assert!(wave.radius_fraction <= bound);
                assert!(wave.alpha >= 0.0 && wave.alpha <= SONAR_RIPPLE_MAX_ALPHA);
            }
        }

        // Headless snapshot: deterministic phases 0.32 and 0.72, outer ripple wider and fainter.
        let snapshot = sonar_headless_ripples();
        assert_eq!(snapshot.map(|ripple| ripple.phase), SONAR_HEADLESS_PHASES);
        assert_eq!(SONAR_HEADLESS_PHASES, [0.32, 0.72]);
        let inner = snapshot[0];
        let outer = snapshot[1];
        assert!(inner.radius_fraction < outer.radius_fraction);
        assert!(inner.alpha > outer.alpha && outer.alpha > 0.0);
        assert!(outer.radius_fraction <= bound);
        for ripple in snapshot {
            assert_eq!(ripple, sonar_ripple_at(ripple.phase));
        }
        for _ in 0..4 {
            assert_eq!(sonar_headless_ripples(), snapshot);
        }

        // Live rings also stay inside the 65% bound at full pulse scale (scale <= 1.0).
        for (radius_fraction, alpha) in SONAR_LIVE_RINGS {
            assert!(radius_fraction > 0.0 && radius_fraction <= bound);
            assert!(alpha > 0.0 && alpha <= 1.0);
        }
        assert!(SONAR_LIVE_RINGS[0].0 < SONAR_LIVE_RINGS[1].0);
        assert!(SONAR_LIVE_RINGS[0].1 > SONAR_LIVE_RINGS[1].1);
    }
}
