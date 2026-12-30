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
pub(crate) use slktr_ui::deck::{
    DVS_OVERRIDE_OPACITY, SIGNAL_METER_BAR_COUNT, play_pulse_opacity_for,
};
use slktr_ui::deck::{
    PlatterRingLook, PlatterRingVisual, PlayButtonVisual, PlayLook,
    resolve_platter_ring_visual as resolve_ring_look, resolve_play_visual as resolve_play_look,
};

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

impl PlayControlState {
    /// Shared PLAY look for this control state.
    fn look(self) -> PlayLook {
        match self {
            Self::PlayingSolid | Self::FallbackIntPlaying => PlayLook::Solid,
            Self::PausedPulse | Self::FallbackIntPaused => PlayLook::Waiting,
            Self::Empty | Self::LiveOrThru | Self::HardwareOwned => PlayLook::Disabled,
        }
    }

    /// Accent for the shared PLAY face: deck accent, or amber in FALLBACK INT.
    fn accent(self, p: &Palette, accent: Color) -> Color {
        match self {
            Self::FallbackIntPlaying | Self::FallbackIntPaused => p.amber,
            _ => accent,
        }
    }
}

/// Resolves the PLAY button's colors and pulse state for the current deck state.
pub(crate) fn resolve_play_visual(
    p: &Palette,
    accent: Color,
    state: PlayControlState,
) -> PlayButtonVisual {
    resolve_play_look(p, state.accent(p, accent), state.look())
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

impl PlatterRingState {
    /// Shared platter ring look for this state.
    fn look(self) -> PlatterRingLook {
        match self {
            Self::SolidDeck => PlatterRingLook::Solid,
            Self::DimmedDeck => PlatterRingLook::Dimmed,
            Self::PulsingRed => PlatterRingLook::PulsingRed,
            Self::StaticAmber => PlatterRingLook::StaticAmber,
        }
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

/// Resolves the solid ring's colour, base opacity and pulse flag.
pub(crate) fn resolve_platter_ring_visual(
    p: &Palette,
    accent: Color,
    state: PlatterRingState,
) -> PlatterRingVisual {
    resolve_ring_look(p, accent, state.look())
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
}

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
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn hardware_modes_own_transport_until_fallback_to_int() {
        // Classify covers empty live and standard file states.
        {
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

        // Classify marks abs and rel hardware owned except fallback int.
        {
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

        // Override helpers follow hardware modes but release on fallback int.
        {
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
    }
}
