//! App-side DVS control, persistence, status projection, and lock-free telemetry formatting.

use crate::State;
use crate::audio::Engine;
use crate::audio::dvs_bus::{DvsCalibrateCmd, DvsReadHandles};
use crate::audio::engine::input_mode_for;
use crate::audio::input::CAPTURE_MIC;
use slktr_core::audio::dvs::{
    DvsCalibrationState as CoreCalibrationState, DvsDeckSettings, DvsMode as CoreDvsMode,
    LockState as CoreLockState, PhonoEq, SignalLossPolicy as CoreSignalLossPolicy, TimecodeId,
};
use slktr_core::preset::AppSettings;
use slktr_ipc::protocol::{
    DeckId, DvsCalibrateAction, DvsCalibrateResult, DvsCalibrationState as IpcCalibrationState,
    DvsDeckStatus, DvsDeckSummary, DvsLockState, DvsMode as IpcDvsMode, DvsSignalLossPolicy,
    DvsStatusResult, DvsTelemetryResult, DvsTimecodeFormat, MAX_DVS_SCOPE_POINTS,
};

/// Nominal 33 1/3 RPM platter speed corresponding to `rate = 1.0`.
const NOMINAL_RPM: f64 = 100.0 / 3.0;

#[inline]
fn finite_f32(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

#[inline]
fn finite_f64(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}

pub(crate) fn mode_to_ipc(mode: CoreDvsMode) -> IpcDvsMode {
    match mode {
        CoreDvsMode::Int => IpcDvsMode::Int,
        CoreDvsMode::Abs => IpcDvsMode::Abs,
        CoreDvsMode::Rel => IpcDvsMode::Rel,
        CoreDvsMode::Thru => IpcDvsMode::Thru,
    }
}

pub(crate) fn mode_from_ipc(mode: IpcDvsMode) -> CoreDvsMode {
    match mode {
        IpcDvsMode::Int => CoreDvsMode::Int,
        IpcDvsMode::Abs => CoreDvsMode::Abs,
        IpcDvsMode::Rel => CoreDvsMode::Rel,
        IpcDvsMode::Thru => CoreDvsMode::Thru,
    }
}

pub(crate) fn format_to_ipc(id: TimecodeId) -> DvsTimecodeFormat {
    match id {
        TimecodeId::SeratoVinylA => DvsTimecodeFormat::SeratoVinylA,
        TimecodeId::SeratoVinylB => DvsTimecodeFormat::SeratoVinylB,
        TimecodeId::SeratoCd => DvsTimecodeFormat::SeratoCd,
        TimecodeId::TraktorVinylA => DvsTimecodeFormat::TraktorVinylA,
        TimecodeId::TraktorVinylB => DvsTimecodeFormat::TraktorVinylB,
        TimecodeId::TraktorMk2 => DvsTimecodeFormat::TraktorMk2,
        TimecodeId::MixvibesVinyl => DvsTimecodeFormat::MixvibesVinyl,
    }
}

pub(crate) fn format_from_ipc(format: DvsTimecodeFormat) -> TimecodeId {
    match format {
        DvsTimecodeFormat::SeratoVinylA => TimecodeId::SeratoVinylA,
        DvsTimecodeFormat::SeratoVinylB => TimecodeId::SeratoVinylB,
        DvsTimecodeFormat::SeratoCd => TimecodeId::SeratoCd,
        DvsTimecodeFormat::TraktorVinylA => TimecodeId::TraktorVinylA,
        DvsTimecodeFormat::TraktorVinylB => TimecodeId::TraktorVinylB,
        DvsTimecodeFormat::TraktorMk2 => TimecodeId::TraktorMk2,
        DvsTimecodeFormat::MixvibesVinyl => TimecodeId::MixvibesVinyl,
    }
}

pub(crate) fn loss_policy_to_ipc(policy: CoreSignalLossPolicy) -> DvsSignalLossPolicy {
    match policy {
        CoreSignalLossPolicy::FallbackInt => DvsSignalLossPolicy::FallbackInt,
        CoreSignalLossPolicy::Hold => DvsSignalLossPolicy::Hold,
        CoreSignalLossPolicy::Stop => DvsSignalLossPolicy::Stop,
    }
}

pub(crate) fn loss_policy_from_ipc(policy: DvsSignalLossPolicy) -> CoreSignalLossPolicy {
    match policy {
        DvsSignalLossPolicy::FallbackInt => CoreSignalLossPolicy::FallbackInt,
        DvsSignalLossPolicy::Hold => CoreSignalLossPolicy::Hold,
        DvsSignalLossPolicy::Stop => CoreSignalLossPolicy::Stop,
    }
}

pub(crate) fn lock_to_ipc(lock: CoreLockState) -> DvsLockState {
    match lock {
        CoreLockState::Unlocked => DvsLockState::Unlocked,
        CoreLockState::Acquiring => DvsLockState::Acquiring,
        CoreLockState::Locked => DvsLockState::Locked,
    }
}

pub(crate) fn calibration_state_to_ipc(state: CoreCalibrationState) -> IpcCalibrationState {
    match state {
        CoreCalibrationState::Idle => IpcCalibrationState::Idle,
        CoreCalibrationState::Measuring { .. } => IpcCalibrationState::Measuring,
        CoreCalibrationState::Complete { .. } => IpcCalibrationState::Complete,
        CoreCalibrationState::Failed => IpcCalibrationState::Failed,
    }
}

pub(crate) fn calibration_result_to_ipc(
    deck: DeckId,
    state: CoreCalibrationState,
) -> DvsCalibrateResult {
    match state {
        CoreCalibrationState::Complete {
            recommended_gain_db,
            recommended_threshold_db,
            phase_error_deg,
            signal_quality,
        } => DvsCalibrateResult {
            deck,
            state: IpcCalibrationState::Complete,
            recommended_gain_db: recommended_gain_db
                .is_finite()
                .then_some(recommended_gain_db),
            recommended_threshold_db: recommended_threshold_db
                .is_finite()
                .then_some(recommended_threshold_db),
            phase_error_deg: phase_error_deg.is_finite().then_some(phase_error_deg),
            signal_quality: signal_quality.is_finite().then_some(signal_quality),
        },
        other => DvsCalibrateResult {
            deck,
            state: calibration_state_to_ipc(other),
            recommended_gain_db: None,
            recommended_threshold_db: None,
            phase_error_deg: None,
            signal_quality: None,
        },
    }
}

/// Builds a `dvs.telemetry` reply directly on the IPC connection thread from lock-free handles,
/// bypassing the 30 Hz UI loop.
pub(crate) fn build_dvs_telemetry_result(
    deck: DeckId,
    handles: &DvsReadHandles,
    scope_points: u16,
) -> DvsTelemetryResult {
    let idx = deck.index();
    let snap = handles.telemetry[idx].snapshot();
    let effective_mode = mode_to_ipc(handles.status[idx].effective_mode());
    let rate = finite_f64(snap.velocity, 0.0);
    let rpm = finite_f64(rate * NOMINAL_RPM, 0.0);
    let pitch_percent = finite_f64((rate - 1.0) * 100.0, 0.0);
    let requested = usize::from(scope_points.min(MAX_DVS_SCOPE_POINTS));
    let scope = if requested == 0 {
        Vec::new()
    } else {
        handles.scope[idx]
            .read_points(requested)
            .into_iter()
            .map(|[x, y]| [finite_f32(x, 0.0), finite_f32(y, 0.0)])
            .collect()
    };

    DvsTelemetryResult {
        deck,
        sequence: snap.sequence,
        effective_mode,
        lock: lock_to_ipc(snap.lock),
        signal_quality: finite_f32(snap.signal_quality, 0.0).clamp(0.0, 1.0),
        level_left_db: finite_f32(snap.level_db[0], -96.0),
        level_right_db: finite_f32(snap.level_db[1], -96.0),
        rpm,
        rate,
        pitch_percent,
        timecode_seconds: snap.position_seconds.filter(|sec| sec.is_finite()),
        phase_radians: finite_f32(snap.phase_radians, 0.0),
        phase_error: finite_f32(snap.phase_error, 0.0),
        dropped_frames: snap.dropped_frames,
        relocks: snap.relocks,
        scope,
    }
}

/// Puts both decks back in INT when DVS is turned off. Returns whether anything changed.
pub(crate) fn enforce_dvs_gate(settings: &mut AppSettings) -> bool {
    let mut changed = false;
    if !settings.dvs_enabled {
        for deck in &mut settings.dvs {
            changed |= deck.mode != CoreDvsMode::Int;
            deck.mode = CoreDvsMode::Int;
        }
    }
    changed
}

/// Gives the engine the saved input devices, channels and DVS modes at launch. A deck saved in
/// ABS, REL or THRU starts listening to its turntable straight away.
pub(crate) fn restore_inputs(engine: &Engine, settings: &mut AppSettings) {
    for deck in 0..2 {
        let dvs = settings.dvs[deck].sanitized();
        let assignment = &mut settings.audio_routing.decks[deck];
        assignment.mode = input_mode_for(dvs.mode);
        let _ = engine.set_input_assignment(deck, assignment.clone());
        engine.configure_dvs_deck(deck, dvs);
    }
    let _ = engine.set_input_assignment(CAPTURE_MIC, settings.audio_routing.mic.clone());
}

impl State {
    pub(crate) fn dvs_settings(&self, deck: usize) -> DvsDeckSettings {
        self.settings.dvs[deck.min(1)].sanitized()
    }

    pub(crate) fn dvs_effective_mode(&self, deck: usize) -> CoreDvsMode {
        self.engine.dvs_effective_mode(deck.min(1))
    }

    /// Turns DVS on or off for the whole app. Turning it off returns both decks to INT, stops a
    /// running calibration and closes the scope.
    pub(crate) fn set_dvs_enabled(&mut self, enabled: bool) {
        if self.settings.dvs_enabled == enabled {
            return;
        }
        self.settings.dvs_enabled = enabled;
        if !enabled {
            for (deck, id) in [(0, DeckId::A), (1, DeckId::B)] {
                self.dvs_calibrate(id, DvsCalibrateAction::Cancel);
                let mut next = self.dvs_settings(deck);
                if next.mode != CoreDvsMode::Int {
                    next.mode = CoreDvsMode::Int;
                    self.apply_dvs_settings(deck, next);
                }
            }
            if self.dvs_calibration_editor().is_some() {
                self.close_editor();
            }
        }
        self.status = if enabled {
            "DVS is on. Choose INT, ABS, REL or THRU on each deck.".to_owned()
        } else {
            "DVS is off. Both decks are in INT.".to_owned()
        };
        #[cfg(not(test))]
        {
            let _ = crate::preset::save_settings(&self.settings);
        }
    }

    /// A mode button on a MIDI controller. The controller keeps its buttons while DVS is off, so
    /// a press must not start a mode the screen does not show.
    pub(crate) fn midi_dvs_mode(&mut self, deck: usize, mode: CoreDvsMode) {
        if !self.settings.dvs_enabled {
            self.status = "DVS is off. Turn on ENABLE DVS in the menu first.".to_owned();
            return;
        }
        let mut next = self.dvs_settings(deck);
        next.mode = mode;
        self.apply_dvs_settings(deck, next);
    }

    /// Applies updated DVS settings for one deck, updates capture mode if needed, and persists
    /// settings when persistence is active.
    pub(crate) fn apply_dvs_settings(&mut self, deck: usize, settings: DvsDeckSettings) {
        let deck = deck.min(1);
        let sanitized = settings.sanitized();
        self.settings.dvs[deck] = sanitized;

        // The engine opens the capture stream itself; the saved routing must name the same mode.
        self.settings.audio_routing.decks[deck].mode = input_mode_for(sanitized.mode);
        self.engine.configure_dvs_deck(deck, sanitized);
        let input = self.engine.deck_input_state(deck);
        if sanitized.mode != CoreDvsMode::Int && input.is_failure() {
            self.status = format!("{} DVS: {input}", crate::deck_label(deck));
        }
        #[cfg(not(test))]
        {
            let _ = crate::preset::save_settings(&self.settings);
        }
    }

    pub(crate) fn dvs_deck_status(&self, id: DeckId) -> DvsDeckStatus {
        let deck = id.index();
        let settings = self.dvs_settings(deck);
        let snap = self.engine.dvs_telemetry_snapshot(deck);
        let effective = self.engine.dvs_effective_mode(deck);
        let calibration = self.engine.dvs_calibration_state(deck);
        DvsDeckStatus {
            deck: id,
            mode: mode_to_ipc(settings.mode),
            effective_mode: mode_to_ipc(effective),
            format: format_to_ipc(settings.format),
            riaa: settings.riaa == PhonoEq::Riaa,
            input_gain_db: finite_f32(settings.input_gain_db(), 0.0),
            threshold_db: finite_f32(settings.threshold_db(), -42.0),
            lead_in_seconds: finite_f32(settings.lead_in_seconds(), 0.0),
            swap_channels: settings.swap_channels,
            on_signal_loss: loss_policy_to_ipc(settings.on_signal_loss),
            hold_ms: settings.hold_ms,
            auto_relock: settings.auto_relock,
            lock: lock_to_ipc(snap.lock),
            signal_quality: finite_f32(snap.signal_quality, 0.0).clamp(0.0, 1.0),
            calibration: calibration_state_to_ipc(calibration),
        }
    }

    pub(crate) fn dvs_status(&self) -> DvsStatusResult {
        DvsStatusResult {
            dvs_enabled: self.settings.dvs_enabled,
            deck_a: self.dvs_deck_status(DeckId::A),
            deck_b: self.dvs_deck_status(DeckId::B),
        }
    }

    pub(crate) fn dvs_deck_summary(&self, deck: usize) -> DvsDeckSummary {
        let deck = deck.min(1);
        let settings = self.dvs_settings(deck);
        let snap = self.engine.dvs_telemetry_snapshot(deck);
        let effective = self.engine.dvs_effective_mode(deck);
        DvsDeckSummary {
            mode: mode_to_ipc(settings.mode),
            effective_mode: mode_to_ipc(effective),
            lock: lock_to_ipc(snap.lock),
            riaa: settings.riaa == PhonoEq::Riaa,
        }
    }

    pub(crate) fn dvs_calibrate(
        &mut self,
        id: DeckId,
        action: DvsCalibrateAction,
    ) -> DvsCalibrateResult {
        let deck = id.index();
        let current_gain_db = self.dvs_settings(deck).input_gain_db();
        let cmd = match action {
            DvsCalibrateAction::Start => DvsCalibrateCmd::Start { current_gain_db },
            DvsCalibrateAction::Cancel => DvsCalibrateCmd::Cancel,
            DvsCalibrateAction::Reset => DvsCalibrateCmd::Reset,
        };
        self.engine.calibrate_dvs_deck(deck, cmd);
        let state = match action {
            DvsCalibrateAction::Start => CoreCalibrationState::Measuring {
                elapsed_frames: 0,
                target_frames: 0,
                peak_l: -96.0,
                peak_r: -96.0,
                phase_err_sum: 0.0,
                samples: 0,
            },
            DvsCalibrateAction::Cancel | DvsCalibrateAction::Reset => CoreCalibrationState::Idle,
        };
        let current = self.engine.dvs_calibration_state(deck);
        let reported = match (action, current) {
            (DvsCalibrateAction::Start, CoreCalibrationState::Complete { .. }) => current,
            _ => state,
        };
        calibration_result_to_ipc(id, reported)
    }

    /// Drains retired DVS resources off the audio thread, attaches any newly opened capture rings,
    /// and reports whether the UI needs a redraw for DVS pills or the live calibration scope.
    pub(crate) fn poll_dvs(&mut self) -> bool {
        self.engine.poll_dvs_bus(&self.settings.dvs);
        let handles = self.engine.dvs_read_handles();
        let mut changed = self.dvs_calibration_editor().is_some();
        for deck in 0..2 {
            let next = (
                handles.status[deck].effective_mode(),
                handles.status[deck].machine_state(),
                handles.telemetry[deck].snapshot().lock,
            );
            if next != self.dvs_ui_state[deck] {
                self.dvs_ui_state[deck] = next;
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::mapping::MidiAction;

    #[test]
    fn dvs_controls_follow_the_switch_and_turning_it_off_returns_to_int() {
        const KEYS: [&str; 4] = [
            "dj-deck-0-dvs-modes",
            "dj-deck-1-dvs-modes",
            "dj-deck-0-dvs-scope",
            "dj-deck-1-dvs-scope",
        ];
        let mut rt = crate::app().headless_runtime(crate::MIN_WINDOW_SIZE, rune::Env::default());
        let shown = |rt: &mut rune::Runtime<State>| {
            rt.frame(1.0 / 60.0);
            let elements = rt.elements();
            KEYS.map(|key| elements.iter().any(|el| el.key.as_deref() == Some(key)))
        };
        assert_eq!(shown(&mut rt), [false; 4]);
        rt.update(|state, tx| {
            state.open_dvs_calibration_modal(0);
            assert!(state.dvs_calibration_editor().is_none());
            let rel = MidiAction::DeckDvsMode {
                deck: 0,
                mode: CoreDvsMode::Rel,
            };
            state.perform_midi_action(rel, tx);
            assert_eq!(state.dvs_settings(0).mode, CoreDvsMode::Int);
            state.set_dvs_enabled(true);
            state.perform_midi_action(rel, tx);
            assert_eq!(state.dvs_settings(0).mode, CoreDvsMode::Rel);
            state.midi_dvs_mode(1, CoreDvsMode::Thru);
        });
        assert_eq!(shown(&mut rt), [true; 4]);

        rt.update(|state, _| {
            state.open_dvs_calibration_modal(0);
            state.set_dvs_enabled(false);
            assert!(state.modal.is_none(), "the scope closes");
            for deck in 0..2 {
                assert_eq!(state.dvs_settings(deck).mode, CoreDvsMode::Int);
                assert_eq!(
                    state.settings.audio_routing.decks[deck].mode,
                    input_mode_for(CoreDvsMode::Int)
                );
            }
        });
        assert_eq!(shown(&mut rt), [false; 4]);

        // A file saved with DVS off must not start a turntable at launch.
        let mut saved = AppSettings::default();
        saved.dvs[1].mode = CoreDvsMode::Abs;
        assert!(enforce_dvs_gate(&mut saved));
        assert_eq!(saved.dvs[1].mode, CoreDvsMode::Int);
        saved.dvs_enabled = true;
        saved.dvs[1].mode = CoreDvsMode::Abs;
        assert!(!enforce_dvs_gate(&mut saved));
    }
}
