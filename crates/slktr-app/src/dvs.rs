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

/// Slowest and brightest points of the calm ~1 Hz live status pulse.
#[cfg(test)]
pub(crate) const LIVE_PULSE_MIN_OPACITY: f32 = 0.42;
#[cfg(test)]
pub(crate) const LIVE_PULSE_MAX_OPACITY: f32 = 1.0;
/// Static opacity used for pulsing controls in headless runs.
pub(crate) const LIVE_PULSE_STATIC_OPACITY: f32 = 0.85;

/// Smooth ~1 Hz sine pulse opacity for live fault/status indicators. Non-finite times read as the
/// static opacity.
#[cfg(test)]
pub(crate) fn live_pulse_opacity(time_secs: f64) -> f32 {
    if !time_secs.is_finite() {
        return LIVE_PULSE_STATIC_OPACITY;
    }
    crate::ui::dvs_transport::play_pulse_opacity(time_secs as f32)
}

/// Headless staging override for one deck's timecode signal state. Always `None` unless the
/// debug-only preview environment hook is set.
#[cfg_attr(not(debug_assertions), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DvsPreviewSignal {
    Locked,
    Stopped,
    SignalLost,
    FallbackInt,
}

/// Parses `SLKTR_STAGE_DVS_PREVIEW` values such as `locked`, `a:locked,b:stopped` or
/// `a:fallback_int`. Bare values apply to both decks. Unrecognized entries are ignored.
#[cfg(debug_assertions)]
pub(crate) fn parse_dvs_preview_spec(spec: &str) -> [Option<DvsPreviewSignal>; 2] {
    let mut out = [None; 2];
    for entry in spec.split([',', ';']) {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (decks, name): (&str, &str) = match entry.split_once(':') {
            Some((deck, name)) => (deck.trim(), name.trim()),
            None => ("", entry),
        };
        let Some(signal) = parse_dvs_preview_signal(name) else {
            continue;
        };
        let deck = decks.to_ascii_lowercase();
        match deck.as_str() {
            "" => out = [Some(signal); 2],
            "a" | "0" | "deck_a" | "deck-a" | "deck a" => out[0] = Some(signal),
            "b" | "1" | "deck_b" | "deck-b" | "deck b" => out[1] = Some(signal),
            _ => {}
        }
    }
    out
}

#[cfg(debug_assertions)]
fn parse_dvs_preview_signal(name: &str) -> Option<DvsPreviewSignal> {
    match name.trim().to_ascii_lowercase().as_str() {
        "locked" | "lock" | "good" | "spin" | "spinning" => Some(DvsPreviewSignal::Locked),
        "stopped" | "stop" | "0rpm" | "0_rpm" => Some(DvsPreviewSignal::Stopped),
        "signal_lost" | "signal-lost" | "lost" | "nosig" | "no_sig" => {
            Some(DvsPreviewSignal::SignalLost)
        }
        "fallback_int" | "fallback-int" | "fallback" | "fbint" | "fb_int" => {
            Some(DvsPreviewSignal::FallbackInt)
        }
        _ => None,
    }
}

/// Debug-only headless staging hook: `SLKTR_STAGE_DVS_PREVIEW=locked`, `stopped`,
/// `signal_lost`, `fallback_int` or per-deck forms such as `a:locked,b:stopped`. Enables DVS,
/// puts each targeted deck in REL and publishes matching telemetry so snapshots render the real
/// ring, readout, platter and waveform banner states. Never runs in release builds or normal
/// windows.
#[cfg(debug_assertions)]
pub(crate) fn apply_dvs_preview_env(state: &mut State) {
    if !rune::is_headless() {
        return;
    }
    let Ok(raw) = std::env::var("SLKTR_STAGE_DVS_PREVIEW") else {
        return;
    };
    let previews = parse_dvs_preview_spec(&raw);
    apply_dvs_preview(state, previews);
}

/// Applies parsed preview overrides to a headless snapshot state. Exposed for the debug env hook
/// and unit tests; never called from normal runs or release builds.
#[cfg(debug_assertions)]
pub(crate) fn apply_dvs_preview(state: &mut State, previews: [Option<DvsPreviewSignal>; 2]) {
    if previews.iter().all(Option::is_none) {
        return;
    }
    state.settings.dvs_enabled = true;
    let handles = state.engine.dvs_read_handles();
    use slktr_core::audio::dvs::DvsBlock;
    for (deck, preview) in previews.into_iter().enumerate() {
        let Some(preview) = preview else {
            continue;
        };
        let mut settings = state.dvs_settings(deck);
        settings.mode = CoreDvsMode::Rel;
        let settings = settings.sanitized();
        state.settings.dvs[deck] = settings;
        state.settings.audio_routing.decks[deck].mode = input_mode_for(settings.mode);
        state.last_dvs_file_mode[deck] = CoreDvsMode::Rel;
        state.engine.configure_dvs_deck(deck, settings);
        state.dvs_preview[deck] = Some(preview);
        let block = match preview {
            DvsPreviewSignal::Locked => DvsBlock {
                velocity: 1.0,
                position_seconds: Some(42.0),
                raw_position_seconds: Some(42.0),
                lock: CoreLockState::Locked,
                confidence: 0.96,
                signal_quality: 0.92,
                phase_error: 0.04,
                level_db: [-6.0, -6.0],
                ..DvsBlock::default()
            },
            DvsPreviewSignal::Stopped => DvsBlock {
                lock: CoreLockState::Locked,
                confidence: 0.8,
                signal_quality: 0.72,
                level_db: [-8.0, -8.0],
                ..DvsBlock::default()
            },
            DvsPreviewSignal::SignalLost | DvsPreviewSignal::FallbackInt => DvsBlock {
                lock: CoreLockState::Unlocked,
                level_db: [-72.0, -72.0],
                ..DvsBlock::default()
            },
        };
        handles.telemetry[deck].publish(&block);
        let quality = if preview == DvsPreviewSignal::Locked {
            0.92
        } else {
            0.0
        };
        state.live_dvs_quality[deck].snap(quality);
        state.live_dvs_platter_angle[deck].snap(0.0);
        state.live_dvs_platter_rev[deck].bump();
    }
}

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
        raw_timecode_seconds: snap.raw_position_seconds.filter(|sec| sec.is_finite()),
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
    /// Whether DVS is enabled on `deck`. Currently backed by the app-wide `dvs_enabled` gate.
    pub(crate) fn dvs_deck_enabled(&self, _deck: usize) -> bool {
        self.settings.dvs_enabled
    }

    pub(crate) fn dvs_settings(&self, deck: usize) -> DvsDeckSettings {
        self.settings.dvs[deck.min(1)].sanitized()
    }

    pub(crate) fn dvs_effective_mode(&self, deck: usize) -> CoreDvsMode {
        let deck = deck.min(1);
        if self.dvs_preview[deck].is_some() && self.settings.dvs_enabled {
            return self.dvs_settings(deck).mode;
        }
        self.engine.dvs_effective_mode(deck)
    }

    /// Whether the deck's selected DVS mode is the vinyl THRU passthrough.
    pub(crate) fn dvs_thru_selected(&self, deck: usize) -> bool {
        self.settings.dvs_enabled && self.dvs_settings(deck).mode == CoreDvsMode::Thru
    }

    /// Whether the deck's UI surfaces its hardware input instead of a file transport: either the
    /// regular LIVE input source or the DVS THRU vinyl passthrough.
    pub(crate) fn deck_ui_live(&self, deck: usize) -> bool {
        let deck = deck.min(1);
        self.deck_source_live(deck) || self.dvs_thru_selected(deck)
    }

    /// Hardware capture channel pair label for one deck, e.g. `"1/2"`.
    pub(crate) fn hardware_input_pair_label(&self, deck: usize) -> String {
        self.settings.audio_routing.decks[deck.min(1)].pair.label()
    }

    /// Row 1 hardware input readout for regular LIVE input: `LIVE INPUT · Ch 1/2`.
    pub(crate) fn live_input_title(&self, deck: usize) -> String {
        format!("LIVE INPUT · Ch {}", self.hardware_input_pair_label(deck))
    }

    /// Row 1 hardware input readout for DVS THRU:
    /// `VINYL THRU · Ch 1/2 (RIAA)` with RIAA on, otherwise `VINYL THRU · Ch 1/2`.
    pub(crate) fn dvs_thru_title(&self, deck: usize) -> String {
        let pair = self.hardware_input_pair_label(deck);
        if self.dvs_settings(deck).riaa == PhonoEq::Riaa {
            format!("VINYL THRU · Ch {pair} (RIAA)")
        } else {
            format!("VINYL THRU · Ch {pair}")
        }
    }

    /// Secondary passthrough detail used by the THRU waveform indicator.
    pub(crate) fn dvs_thru_detail(&self, deck: usize) -> String {
        let pair = self.hardware_input_pair_label(deck);
        if self.dvs_settings(deck).riaa == PhonoEq::Riaa {
            format!("Ch {pair} · RIAA EQ")
        } else {
            format!("Ch {pair} · LINE")
        }
    }

    /// Selects INT, ABS, REL or THRU from a DVS pill. Selecting THRU turns off a regular LIVE
    /// input source so the deck has one live path; selecting a file mode from THRU returns the
    /// header to FILE automatically.
    pub(crate) fn select_dvs_mode(&mut self, deck: usize, mode: CoreDvsMode) {
        let deck = deck.min(1);
        if !self.settings.dvs_enabled {
            self.status = "DVS is off. Turn on ENABLE DVS in the menu first.".to_owned();
            return;
        }
        self.dvs_preview[deck] = None;
        if self.deck_source_live(deck) {
            // THRU is the live surface with DVS on; INT/ABS/REL return the deck to FILE.
            self.set_deck_source(deck, false);
        }
        let mut next = self.dvs_settings(deck);
        next.mode = mode;
        self.apply_dvs_settings(deck, next);
    }

    /// Row 1 FILE switch. From THRU it restores the deck's previous INT/ABS/REL mode and turns
    /// off any LIVE source; otherwise it behaves like the regular FILE source switch.
    pub(crate) fn deck_file_source_press(&mut self, deck: usize) {
        let deck = deck.min(1);
        if self.dvs_thru_selected(deck) {
            self.dvs_preview[deck] = None;
            let restore = match self.last_dvs_file_mode[deck] {
                CoreDvsMode::Abs | CoreDvsMode::Rel | CoreDvsMode::Int => {
                    self.last_dvs_file_mode[deck]
                }
                CoreDvsMode::Thru => CoreDvsMode::Int,
            };
            let mut next = self.dvs_settings(deck);
            next.mode = restore;
            self.apply_dvs_settings(deck, next);
            if self.deck_source_live(deck) {
                self.set_deck_source(deck, false);
            }
            return;
        }
        self.request_deck_source(deck, false);
    }

    /// Row 1 LIVE switch. With DVS on it selects THRU so the header state and audio path stay in
    /// sync; with DVS off it selects the regular LIVE input source.
    pub(crate) fn deck_live_source_press(&mut self, deck: usize) {
        let deck = deck.min(1);
        if !self.settings.dvs_enabled {
            self.request_deck_source(deck, true);
            return;
        }
        self.dvs_preview[deck] = None;
        if self.deck_source_live(deck) {
            self.set_deck_source(deck, false);
        }
        if !self.dvs_thru_selected(deck) {
            let mut next = self.dvs_settings(deck);
            next.mode = CoreDvsMode::Thru;
            self.apply_dvs_settings(deck, next);
        }
    }

    /// Re-arms a timecode deck after a signal-loss fallback by stepping the decoder machine
    /// through INT and straight back to the chosen ABS/REL mode, so it waits for a fresh lock.
    pub(crate) fn dvs_relock(&mut self, deck: usize) {
        let deck = deck.min(1);
        if !self.settings.dvs_enabled {
            return;
        }
        let current = self.dvs_settings(deck);
        if !current.mode.is_timecode() {
            return;
        }
        self.dvs_preview[deck] = None;
        let mut rearm = current;
        rearm.mode = CoreDvsMode::Int;
        self.engine.configure_dvs_deck(deck, rearm);
        self.engine.configure_dvs_deck(deck, current);
        let mode = if current.mode == CoreDvsMode::Rel {
            "REL"
        } else {
            "ABS"
        };
        self.status = format!(
            "{} DVS: {mode} timecode lock re-armed.",
            crate::deck_label(deck)
        );
    }

    /// Switches a deck cleanly back to internal control (`DvsMode::Int`).
    pub(crate) fn dvs_force_int(&mut self, deck: usize) {
        let deck = deck.min(1);
        self.dvs_preview[deck] = None;
        let mut next = self.dvs_settings(deck);
        next.mode = CoreDvsMode::Int;
        self.apply_dvs_settings(deck, next);
        self.status = format!("{} DVS: INT control.", crate::deck_label(deck));
    }

    /// Turns DVS on or off for the whole app. Turning it off returns both decks to INT, stops a
    /// running calibration and closes the scope.
    pub(crate) fn set_dvs_enabled(&mut self, enabled: bool) {
        if self.settings.dvs_enabled == enabled {
            return;
        }
        self.settings.dvs_enabled = enabled;
        if !enabled {
            if matches!(self.dropdown_open(), Some(crate::DropdownId::DvsMode(_))) {
                self.close_dropdown();
            }
            for (deck, id) in [(0, DeckId::A), (1, DeckId::B)] {
                self.dvs_preview[deck] = None;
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
        self.select_dvs_mode(deck, mode);
    }

    /// Applies updated DVS settings for one deck, updates capture mode if needed, and persists
    /// settings when persistence is active.
    pub(crate) fn apply_dvs_settings(&mut self, deck: usize, settings: DvsDeckSettings) {
        let deck = deck.min(1);
        let sanitized = settings.sanitized();
        self.settings.dvs[deck] = sanitized;
        if matches!(
            sanitized.mode,
            CoreDvsMode::Int | CoreDvsMode::Abs | CoreDvsMode::Rel
        ) {
            self.last_dvs_file_mode[deck] = sanitized.mode;
        }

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
            lead_in_offset_secs: finite_f32(settings.lead_in_offset_secs(), 0.0),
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
            let snap = handles.telemetry[deck].snapshot();
            let quality = if self.dvs_preview[deck] == Some(DvsPreviewSignal::Locked) {
                0.86
            } else if snap.signal_quality.is_finite() {
                snap.signal_quality.clamp(0.0, 1.0)
            } else {
                0.0
            };
            self.live_dvs_quality[deck].set(quality);
            let calibration = handles.status[deck].calibration();
            let next = (
                handles.status[deck].effective_mode(),
                handles.status[deck].machine_state(),
                snap.lock,
                quality < 0.5,
                matches!(calibration, CoreCalibrationState::Complete { .. }),
            );
            if next != self.dvs_ui_state[deck] {
                self.dvs_ui_state[deck] = next;
                changed = true;
            }
        }
        changed
    }

    /// Whether a deck shows the live DVS platter indicator: DVS is on and the deck reads timecode.
    pub(crate) fn dvs_platter_visible(&self, deck: usize) -> bool {
        self.settings.dvs_enabled
            && matches!(
                self.dvs_settings(deck).mode,
                CoreDvsMode::Abs | CoreDvsMode::Rel
            )
    }

    /// Advances each deck platter angle: live timecode velocity for visible DVS platters, or
    /// nominal 33 1/3 RPM play rotation for standard FILE decks. Bumps the live revision so the
    /// canvas repaints without rebuilding the view. Returns whether anything was repainted.
    pub(crate) fn poll_dvs_platter(&mut self, elapsed: f32) -> bool {
        if !elapsed.is_finite() || elapsed <= 0.0 {
            return false;
        }
        let handles = self.engine.dvs_read_handles();
        let mut repainted = false;
        for deck in 0..2 {
            let angle = self.live_dvs_platter_angle[deck].get();
            let next = if self.dvs_platter_visible(deck) {
                let velocity = match self.dvs_preview[deck] {
                    Some(DvsPreviewSignal::Locked) => 1.0,
                    Some(_) => 0.0,
                    None => handles.telemetry[deck].snapshot().velocity,
                };
                integrate_dvs_platter_angle(angle, velocity, elapsed)
            } else if !self.deck_ui_live(deck)
                && (self.deck_playing[deck] || self.deck_backspinning[deck])
            {
                let rate = if self.deck_backspinning[deck] {
                    -6.0
                } else {
                    1.0
                };
                integrate_dvs_platter_angle(angle, rate, elapsed)
            } else {
                angle
            };
            if next != angle {
                self.live_dvs_platter_angle[deck].set(next);
                self.live_dvs_platter_rev[deck].bump();
                repainted = true;
            }
        }
        repainted
    }
}

/// 33 1/3 RPM expressed as turns per second at playback rate `1.0`.
pub(crate) const PLATTER_TURNS_PER_SEC_AT_RATE_1: f32 = 100.0 / 3.0 / 60.0;
const PLATTER_RATE_LIMIT: f64 = 16.0;

/// Integrates one UI poll of platter rotation from a DVS velocity reading. The angle stays in
/// `0.0..TAU`; non-finite or non-positive inputs leave it unchanged.
pub(crate) fn integrate_dvs_platter_angle(angle: f32, velocity: f64, elapsed: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    if !velocity.is_finite() || !elapsed.is_finite() || elapsed <= 0.0 {
        return angle.rem_euclid(std::f32::consts::TAU);
    }
    let rate = velocity.clamp(-PLATTER_RATE_LIMIT, PLATTER_RATE_LIMIT) as f32;
    let next = angle + rate * PLATTER_TURNS_PER_SEC_AT_RATE_1 * std::f32::consts::TAU * elapsed;
    if next.is_finite() {
        next.rem_euclid(std::f32::consts::TAU)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::mapping::MidiAction;

    #[test]
    fn dvs_controls_follow_the_switch_and_turning_it_off_returns_to_int() {
        let mut rt = crate::app().headless_runtime(crate::MIN_WINDOW_SIZE, rune::Env::default());
        let snapshot = |rt: &mut rune::Runtime<State>| {
            rt.frame(1.0 / 60.0);
            let elements = rt.elements();
            let has = |key: &str| elements.iter().any(|el| el.key.as_deref() == Some(key));
            [
                has("dj-deck-0-dvs-modes"),
                has("dj-deck-1-dvs-modes"),
                has("dj-deck-0-dvs-signal"),
                has("dj-deck-1-dvs-signal"),
                has("dj-deck-0-dvs-scope"),
                has("dj-deck-1-dvs-scope"),
                has("dj-deck-0-wave-alert-cal"),
                has("dj-deck-1-wave-alert-cal"),
            ]
        };
        assert_eq!(snapshot(&mut rt), [false; 8]);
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
            assert_eq!(state.last_dvs_file_mode[0], CoreDvsMode::Rel);
            state.dvs_preview[0] = Some(DvsPreviewSignal::SignalLost);
            state.midi_dvs_mode(1, CoreDvsMode::Thru);
        });
        // No permanent Row 1 CAL button. Deck A (REL, lost signal) shows the readout and the
        // contextual lost-signal banner; Deck B (THRU) shows neither.
        assert_eq!(
            snapshot(&mut rt),
            [true, true, true, false, false, false, true, false]
        );

        // Row 1 FILE / LIVE stays linked with THRU and remembers the last file mode.
        rt.update(|state, _| {
            assert!(!state.deck_ui_live(0));
            state.deck_live_source_press(0);
            assert!(state.dvs_thru_selected(0));
            assert!(state.deck_ui_live(0));
            assert_eq!(state.dvs_settings(0).mode, CoreDvsMode::Thru);
            let thru_title = crate::ui::dj_deck::deck_header_title(state, 0);
            assert!(thru_title.starts_with("VINYL THRU · Ch "), "{thru_title:?}");
            assert_eq!(state.last_dvs_file_mode[0], CoreDvsMode::Rel);
            state.deck_file_source_press(0);
            assert_eq!(state.dvs_settings(0).mode, CoreDvsMode::Rel);
            assert!(!state.deck_ui_live(0));
            let file_title = crate::ui::dj_deck::deck_header_title(state, 0);
            assert!(!file_title.starts_with("VINYL THRU"), "{file_title:?}");
            // Choosing THRU replaces a regular LIVE source; INT/ABS/REL return to FILE.
            state
                .params
                .set_bool(crate::params::ParamId::DECK_A_SOURCE, true);
            state.select_dvs_mode(0, CoreDvsMode::Rel);
            assert!(!state.deck_source_live(0));
            assert!(!state.deck_ui_live(0));
            state
                .params
                .set_bool(crate::params::ParamId::DECK_A_SOURCE, true);
            state.select_dvs_mode(0, CoreDvsMode::Thru);
            assert!(!state.deck_source_live(0));
            state.select_dvs_mode(0, CoreDvsMode::Abs);
            assert_eq!(state.dvs_settings(0).mode, CoreDvsMode::Abs);
            assert_eq!(state.last_dvs_file_mode[0], CoreDvsMode::Abs);
            assert!(!state.deck_ui_live(0));
        });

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
        assert_eq!(snapshot(&mut rt), [false; 8]);

        // A file saved with DVS off must not start a turntable at launch.
        let mut saved = AppSettings::default();
        saved.dvs[1].mode = CoreDvsMode::Abs;
        assert!(enforce_dvs_gate(&mut saved));
        assert_eq!(saved.dvs[1].mode, CoreDvsMode::Int);
        saved.dvs_enabled = true;
        saved.dvs[1].mode = CoreDvsMode::Abs;
        assert!(!enforce_dvs_gate(&mut saved));
    }

    #[test]
    fn unified_platter_and_contextual_cal_fit_at_1360_and_wide() {
        use crate::params::ParamId;

        let mut rt = crate::app().headless_runtime(crate::MIN_WINDOW_SIZE, rune::Env::default());
        rt.update(|state, _| {
            state.set_dvs_enabled(true);
            let mut next = state.dvs_settings(0);
            next.mode = CoreDvsMode::Abs;
            state.apply_dvs_settings(0, next);
            state.dvs_preview[0] = Some(crate::dvs::DvsPreviewSignal::SignalLost);
            state.deck_names[0] =
                "A very long DVS record title that must stay clear of the controls".to_owned();
            state.params.set_bool(ParamId::DECK_SYNCS[0], true);
        });
        rt.frame(1.0 / 60.0);
        let elements = rt.elements();
        let element = |key: &str| {
            elements
                .iter()
                .find(|element| element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
        };
        let has = |key: &str| elements.iter().any(|el| el.key.as_deref() == Some(key));
        let rect = |key: &str| element(key).rect;
        assert!(!has("dj-deck-0-dvs-scope"), "no permanent row-1 CAL");
        assert!(!has("dj-deck-0-dvs-platter"));
        assert!(
            !has("dj-deck-0-wide-label"),
            "narrow windows stack A/B in the left rail instead of inline DECK A"
        );
        let platter = element("deck-0-record-marker");
        let rail = rect("dj-deck-0-identity-rail");
        let platter_box = rect("dj-deck-0-platter-box");
        let clip = rect("dj-deck-0-title-clip");
        let wave = rect("dj-deck-0-zoom-wave");
        let cal = rect("dj-deck-0-wave-alert-cal");
        assert_eq!([platter.rect[2], platter.rect[3]], [24.0, 24.0]);
        assert_eq!([platter_box[2], platter_box[3]], [26.0, 26.0]);
        assert_eq!([rail[2], rail[3]], [30.0, 54.0]);
        assert!(
            platter
                .label
                .as_deref()
                .is_some_and(|label| label.starts_with("ABS timecode platter")),
            "{:?}",
            platter.label
        );
        let letter = element("dj-deck-0-narrow-letter");
        assert_eq!(letter.text.as_deref(), Some("A"));
        assert!(
            letter.rect[1] + letter.rect[3] <= platter.rect[1] + 1.0,
            "narrow letter {:?} sits above platter {:?}",
            letter.rect,
            platter.rect
        );
        assert!(
            platter.rect[0] >= rail[0] - 0.01
                && platter.rect[0] + platter.rect[2] <= rail[0] + rail[2] + 0.01
                && platter.rect[1] >= rail[1] - 0.01
                && platter.rect[1] + platter.rect[3] <= rail[1] + rail[3] + 0.01,
            "{:?} in {rail:?}",
            platter.rect
        );
        assert!(
            platter.rect[0] + platter.rect[2] <= clip[0] + 0.01,
            "{:?} {clip:?}",
            platter.rect
        );
        // The title starts right after the unified identity rail and stays wide and readable.
        let gap = clip[0] - (rail[0] + rail[2]);
        assert!(
            (0.0..=6.0).contains(&gap),
            "title gap {gap} {rail:?} {clip:?}"
        );
        assert!(clip[2] > 120.0, "{clip:?}");
        // Contextual CAL lives inside the waveform alert banner, not on Row 1.
        assert!(
            cal[0] >= wave[0] && cal[0] + cal[2] <= wave[0] + wave[2] && cal[1] >= wave[1],
            "CAL {cal:?} outside waveform {wave:?}"
        );
        assert!(
            has("dj-deck-0-dvs-signal"),
            "signal readout beside DVS pills"
        );
        assert!(
            !has("dj-deck-0-source-file") && !has("dj-deck-0-source-live"),
            "Row 1 DVS mode dropdown replaces FILE | LIVE when DVS is enabled"
        );
        // At the 1360 floor the Row 1 DVS mode dropdown and Row 2 signal meter and
        // buttons all stay inside the deck panel without overlapping, and no phantom
        // beat-pulse box appears when beat phase is unavailable.
        assert!(
            !has("dj-deck-0-beat-pulse"),
            "no phantom beat-pulse box when beat phase is unavailable"
        );
        let panel = rect("dj-deck-0-panel");
        let pills = rect("dj-deck-0-dvs-modes");
        let signal = rect("dj-deck-0-dvs-signal");
        let master = rect("dj-deck-0-master");
        for (name, own) in [("pills", pills), ("signal", signal), ("master", master)] {
            assert!(
                own[2] > 0.0
                    && own[0] >= panel[0] - 1.0
                    && own[0] + own[2] <= panel[0] + panel[2] + 1.0,
                "{name} {own:?} outside panel {panel:?}"
            );
        }
        assert!(
            signal[0] + signal[2] <= master[0] + 0.01,
            "row 2 cluster order {signal:?} {master:?}"
        );
        // Hardware DVS drives the deck, so PLAY and a slaved SYNC are dimmed.
        let play = element("deck-0-play");
        let sync = element("dj-deck-0-sync");
        assert!(play.opacity < 0.6, "PLAY dimmed in ABS: {}", play.opacity);
        assert!(sync.opacity < 0.6, "slaved SYNC dimmed: {}", sync.opacity);

        // Clicking the contextual CAL opens the scope and calibration modal.
        rt.pointer_down(cal[0] + cal[2] * 0.5, cal[1] + cal[3] * 0.5);
        rt.pointer_up(cal[0] + cal[2] * 0.5, cal[1] + cal[3] * 0.5);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.dvs_calibration_editor().is_some(),
            "contextual CAL opens the DVS scope"
        );
        rt.update(|state, _| state.close_editor());
        rt.frame(1.0 / 60.0);
        let signal_rect = rt
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some("dj-deck-0-dvs-signal"))
            .expect("signal readout")
            .rect;
        rt.pointer_down(
            signal_rect[0] + signal_rect[2] * 0.5,
            signal_rect[1] + signal_rect[3] * 0.5,
        );
        rt.pointer_up(
            signal_rect[0] + signal_rect[2] * 0.5,
            signal_rect[1] + signal_rect[3] * 0.5,
        );
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state
                .dvs_calibration_editor()
                .is_some_and(|modal| modal.deck == 0),
            "signal readout opens the scope for its deck"
        );

        // Wide windows use the full 52 pt platter in the 54 x 54 rail plus inline DECK A.
        let mut wide = crate::app().headless_runtime((1600.0, 960.0), rune::Env::default());
        wide.update(|state, _| {
            state.set_dvs_enabled(true);
            let mut next = state.dvs_settings(0);
            next.mode = CoreDvsMode::Rel;
            state.apply_dvs_settings(0, next);
        });
        wide.frame(1.0 / 60.0);
        let wide_elements = wide.elements();
        let wide_platter = wide_elements
            .iter()
            .find(|element| element.key.as_deref() == Some("deck-0-record-marker"))
            .expect("wide deck platter");
        let wide_rail = wide_elements
            .iter()
            .find(|element| element.key.as_deref() == Some("dj-deck-0-identity-rail"))
            .expect("wide identity rail");
        let wide_label = wide_elements
            .iter()
            .find(|element| element.key.as_deref() == Some("dj-deck-0-wide-label"))
            .expect("wide inline DECK A label");
        assert_eq!(wide_label.text.as_deref(), Some("DECK A"));
        assert_eq!([wide_platter.rect[2], wide_platter.rect[3]], [52.0, 52.0]);
        assert_eq!([wide_rail.rect[2], wide_rail.rect[3]], [54.0, 54.0]);
        assert!(
            wide_elements
                .iter()
                .all(|element| element.key.as_deref() != Some("dj-deck-0-dvs-scope")),
            "no row-1 CAL in wide view either"
        );
        assert!(
            wide_platter
                .label
                .as_deref()
                .is_some_and(|label| label.starts_with("REL timecode platter")),
            "{:?}",
            wide_platter.label
        );
    }

    #[test]
    fn unified_platter_tracks_modes_rotation_and_ring_opacity() {
        use slktr_core::audio::dvs::DvsBlock;

        let tau = std::f32::consts::TAU;
        let expected = tau * PLATTER_TURNS_PER_SEC_AT_RATE_1;
        assert!((integrate_dvs_platter_angle(0.0, 1.0, 1.0) - expected).abs() < 1e-5);
        let wrapped = integrate_dvs_platter_angle(tau * 0.75, 1.0, 0.5);
        assert!((0.0..tau).contains(&wrapped));
        assert!((wrapped - (tau * 0.75 + expected * 0.5).rem_euclid(tau)).abs() < 1e-4);
        assert!(integrate_dvs_platter_angle(1.0, -1.0, 0.25) < 1.0);
        assert_eq!(integrate_dvs_platter_angle(0.5, 0.0, 1.0), 0.5);
        assert_eq!(integrate_dvs_platter_angle(0.5, f64::NAN, 1.0), 0.5);
        assert_eq!(integrate_dvs_platter_angle(f32::NAN, 1.0, 1.0), 0.0);

        let mut rt = crate::app().headless_runtime(crate::MIN_WINDOW_SIZE, rune::Env::default());
        let snapshot = |rt: &mut rune::Runtime<State>| {
            rt.frame(1.0 / 60.0);
            let elements = rt.elements();
            ["deck-0-record-marker", "deck-1-record-marker"].map(|key| {
                elements
                    .iter()
                    .find(|el| el.key.as_deref() == Some(key))
                    .cloned()
            })
        };
        let internal = snapshot(&mut rt);
        for (deck, plate) in internal.iter().enumerate() {
            let plate = plate.as_ref().expect("the platter is always on the deck");
            assert_eq!(plate.label.as_deref(), Some("Deck platter"), "deck {deck}");
            assert_eq!([plate.rect[2], plate.rect[3]], [24.0, 24.0]);
        }
        let elements = rt.elements();
        for deck in 0..2 {
            let letter = elements
                .iter()
                .find(|el| el.key.as_deref() == Some(&format!("dj-deck-{deck}-narrow-letter")))
                .expect("narrow deck letter stacked above the platter");
            assert_eq!(
                letter.text.as_deref(),
                Some(if deck == 0 { "A" } else { "B" })
            );
            assert!(
                elements
                    .iter()
                    .all(|el| el.key.as_deref() != Some(&format!("deck-{deck}-record-ring"))),
                "classic DVS-OFF platter uses solid accent disc with no separate DVS state ring"
            );
        }

        // FILE play rotation advances the same platter angle used by DVS.
        rt.update(|state, _| {
            state.deck_playing = [true, false];
            let before = state.live_dvs_platter_angle[0].get();
            assert!(state.poll_dvs_platter(0.2));
            assert_ne!(state.live_dvs_platter_angle[0].get(), before);
            state.deck_playing = [false, false];
        });

        rt.update(|state, _| {
            state.set_dvs_enabled(true);
            for (deck, mode) in [(0, CoreDvsMode::Abs), (1, CoreDvsMode::Rel)] {
                let mut next = state.dvs_settings(deck);
                next.mode = mode;
                state.apply_dvs_settings(deck, next);
            }
        });
        let plates = snapshot(&mut rt);
        assert!(
            plates[0]
                .as_ref()
                .and_then(|plate| plate.label.as_deref())
                .is_some_and(|label| label.starts_with("ABS timecode platter")),
            "{plates:?}"
        );
        assert!(
            plates[1]
                .as_ref()
                .and_then(|plate| plate.label.as_deref())
                .is_some_and(|label| label.starts_with("REL timecode platter")),
            "{plates:?}"
        );
        for plate in plates.iter().flatten() {
            assert_eq!([plate.rect[2], plate.rect[3]], [24.0, 24.0]);
            assert_eq!(
                plate.path.matches("record-marker").count(),
                1,
                "only the single platter carries the mode"
            );
        }
        let elements = rt.elements();
        assert!(
            elements.iter().all(|el| !el
                .key
                .as_deref()
                .unwrap_or_default()
                .ends_with("-dvs-platter")),
            "no row-1 DVS platter duplicate"
        );

        // A published velocity advances the live angle. Retry with yield in case the live audio
        // thread publishes an idle block in the microsecond between publish() and poll_dvs_platter().
        rt.update(|state, _| {
            let handles = state.engine.dvs_read_handles();
            let before = state.live_dvs_platter_angle[0].get();
            let repainted = (0..128).any(|_| {
                handles.telemetry[0].publish(&DvsBlock {
                    velocity: 1.0,
                    ..DvsBlock::default()
                });
                if state.poll_dvs_platter(0.5) {
                    true
                } else {
                    std::thread::yield_now();
                    false
                }
            });
            assert!(repainted);
            let after = state.live_dvs_platter_angle[0].get();
            assert!(after != before, "{before} -> {after}");
        });

        rt.update(|state, _| {
            let mut thru = state.dvs_settings(0);
            thru.mode = CoreDvsMode::Thru;
            state.apply_dvs_settings(0, thru);
            let mut int = state.dvs_settings(1);
            int.mode = CoreDvsMode::Int;
            state.apply_dvs_settings(1, int);
        });
        let restored = snapshot(&mut rt);
        assert_eq!(
            restored[0].as_ref().and_then(|p| p.label.as_deref()),
            Some("Deck platter, vinyl THRU")
        );
        assert_eq!(
            restored[1].as_ref().and_then(|p| p.label.as_deref()),
            Some("Deck platter")
        );
        let elements = rt.elements();
        assert!(
            elements
                .iter()
                .any(|el| el.key.as_deref() == Some("dj-deck-0-thru-indicator")),
            "THRU replaces the waveform with a vinyl passthrough indicator"
        );
        assert!(
            elements
                .iter()
                .all(|el| el.key.as_deref() != Some("dj-deck-0-file-column")),
            "the FILE column is replaced in THRU"
        );
        let play = elements
            .iter()
            .find(|el| el.key.as_deref() == Some("deck-0-play"))
            .expect("transport row stays in place");
        assert!(play.opacity < 0.6, "file transport is dimmed in THRU");

        rt.update(|state, _| {
            state.set_dvs_enabled(true);
            let mut next = state.dvs_settings(0);
            next.mode = CoreDvsMode::Abs;
            state.apply_dvs_settings(0, next);
            state.set_dvs_enabled(false);
        });
        let disabled = snapshot(&mut rt);
        for plate in disabled.iter().flatten() {
            assert_eq!(
                plate.label.as_deref(),
                Some("Deck platter"),
                "turning DVS off restores the internal platter"
            );
        }
    }

    #[test]
    fn dvs_preview_states_render_ring_readout_and_banners() {
        use crate::dvs::{DvsPreviewSignal::*, parse_dvs_preview_spec};

        assert_eq!(
            parse_dvs_preview_spec("locked"),
            [Some(Locked), Some(Locked)]
        );
        assert_eq!(
            parse_dvs_preview_spec("a:locked,b:stopped"),
            [Some(Locked), Some(Stopped)]
        );
        assert_eq!(
            parse_dvs_preview_spec(" a:signal_lost ; b:fallback_int "),
            [Some(SignalLost), Some(FallbackInt)]
        );
        assert_eq!(parse_dvs_preview_spec("nonsense"), [None, None]);

        let mut rt = crate::app().headless_runtime(crate::MIN_WINDOW_SIZE, rune::Env::default());
        rt.update(|state, _| {
            apply_dvs_preview(state, parse_dvs_preview_spec("a:locked,b:stopped"));
        });
        rt.frame(1.0 / 60.0);
        let elements = rt.elements();
        let element = |key: &str| {
            elements
                .iter()
                .find(|el| el.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
        };
        let has = |key: &str| elements.iter().any(|el| el.key.as_deref() == Some(key));
        assert_eq!(
            element("deck-0-record-marker").label.as_deref(),
            Some("REL timecode platter: timecode locked")
        );
        assert_eq!(
            element("deck-1-record-marker").label.as_deref(),
            Some("REL timecode platter: stopped or no signal")
        );
        assert!((element("deck-0-record-ring").opacity - 1.0).abs() < 0.02);
        assert!((element("deck-1-record-ring").opacity - 0.38).abs() < 0.02);
        assert!(
            element("dj-deck-0-dvs-signal")
                .label
                .as_deref()
                .is_some_and(|label| label.contains("locked"))
        );
        assert!(
            element("dj-deck-1-dvs-signal")
                .label
                .as_deref()
                .is_some_and(|label| label.contains("unlit") && !label.contains("0 RPM"))
        );
        assert!(
            !has("dj-deck-0-wave-zero-rpm"),
            "spinning locked deck leaves waveform bottom-center blank"
        );
        assert!(
            has("dj-deck-1-wave-zero-rpm"),
            "stopped deck shows 0 RPM at waveform bottom-center"
        );
        assert!(
            !has("dj-deck-0-wave-alert"),
            "calibrated locked deck is clean"
        );
        assert!(
            !has("dj-deck-1-wave-alert"),
            "stopped deck shows 0 RPM calmly without alert"
        );
        assert_eq!(
            element("deck-0-record-marker").rect[2],
            24.0,
            "narrow window uses the compact 24 pt platter"
        );
        // The staged locked record keeps its platter rotating.
        rt.update(|state, _| {
            let before = state.live_dvs_platter_angle[0].get();
            assert!(state.poll_dvs_platter(0.25));
            assert_ne!(state.live_dvs_platter_angle[0].get(), before);
        });

        rt.update(|state, _| {
            apply_dvs_preview(
                state,
                parse_dvs_preview_spec("a:signal_lost,b:fallback_int"),
            );
        });
        rt.frame(1.0 / 60.0);
        let elements = rt.elements();
        let element = |key: &str| {
            elements
                .iter()
                .find(|el| el.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
        };
        let has = |key: &str| elements.iter().any(|el| el.key.as_deref() == Some(key));
        assert_eq!(
            element("deck-0-record-marker").label.as_deref(),
            Some("REL timecode platter: signal lost, holding last speed")
        );
        assert_eq!(
            element("deck-1-record-marker").label.as_deref(),
            Some("REL timecode platter: signal lost, fallback to INT")
        );
        let pulse = rt.state.live_pulse.get();
        assert!(
            (LIVE_PULSE_MIN_OPACITY..=LIVE_PULSE_MAX_OPACITY).contains(&pulse),
            "pulse {pulse}"
        );
        assert!(
            (element("deck-0-record-ring").opacity - pulse).abs() < 0.02,
            "lost signal ring {} follows the live pulse {pulse}",
            element("deck-0-record-ring").opacity
        );
        assert!((element("deck-1-record-ring").opacity - 1.0).abs() < 0.02);
        assert!(
            element("dj-deck-0-dvs-signal")
                .label
                .as_deref()
                .is_some_and(|label| label.contains("unlit") && !label.contains("NO SIG"))
        );
        assert!(
            element("dj-deck-1-dvs-signal")
                .label
                .as_deref()
                .is_some_and(|label| label.contains("fallback"))
        );
        let lost = element("dj-deck-0-wave-alert");
        assert!(
            lost.label
                .as_deref()
                .is_some_and(|label| label.contains("SIGNAL LOST")),
            "{:?}",
            lost.label
        );
        assert!(has("dj-deck-0-wave-alert-cal"));
        assert!(!has("dj-deck-0-wave-zero-rpm"));
        let fallback = element("dj-deck-1-wave-alert");
        assert!(
            fallback
                .label
                .as_deref()
                .is_some_and(|label| label.contains("FALLBACK INT")),
            "{:?}",
            fallback.label
        );
        assert!(!has("dj-deck-1-wave-zero-rpm"));
        let relock = element("dj-deck-1-wave-alert-relock").rect;
        assert!(has("dj-deck-1-wave-alert-int"));
        assert!(!has("dj-deck-1-wave-alert-cal"));

        // RE-LOCK re-arms the deck's timecode mode and drops the preview override.
        rt.pointer_down(relock[0] + relock[2] * 0.5, relock[1] + relock[3] * 0.5);
        rt.pointer_up(relock[0] + relock[2] * 0.5, relock[1] + relock[3] * 0.5);
        rt.frame(1.0 / 60.0);
        let state = &rt.state;
        assert_eq!(state.dvs_settings(1).mode, CoreDvsMode::Rel);
        assert!(state.dvs_preview[1].is_none());
        assert!(state.status.contains("re-armed"), "{}", state.status);
    }

    #[test]
    fn deck_layout_dropdown_and_pitch_column_key_fit_at_1360x720() {
        let mut rt = crate::app().headless_runtime(crate::MIN_WINDOW_SIZE, rune::Env::default());
        rt.update(|state, _| {
            state.set_dvs_enabled(true);
            let mut next = state.dvs_settings(0);
            next.mode = CoreDvsMode::Abs;
            state.apply_dvs_settings(0, next);
            state.dvs_preview[0] = Some(crate::dvs::DvsPreviewSignal::SignalLost);
            state.deck_names[0] =
                "A very long DVS record title that must stay clear of the controls".to_owned();
            state
                .params
                .set_bool(crate::params::ParamId::DECK_SYNCS[0], true);
        });
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        let elements = rt.elements();
        let rect = |key: &str| {
            elements
                .iter()
                .find(|element| element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
                .rect
        };
        let has = |key: &str| elements.iter().any(|el| el.key.as_deref() == Some(key));
        let inside = |child: [f32; 4], parent: [f32; 4]| {
            child[0] >= parent[0] - 1.0
                && child[1] >= parent[1] - 1.0
                && child[0] + child[2] <= parent[0] + parent[2] + 1.0
                && child[1] + child[3] <= parent[1] + parent[3] + 1.0
        };

        // Narrow deck bay stacks A/B over the 24 pt platter in a 30 x 54 rail and gives the
        // waveform real height.
        assert_eq!(
            [
                rect("deck-0-record-marker")[2],
                rect("deck-0-record-marker")[3]
            ],
            [24.0, 24.0]
        );
        let rail = rect("dj-deck-0-identity-rail");
        assert_eq!([rail[2], rail[3]], [30.0, 54.0]);
        assert!(has("dj-deck-0-narrow-letter"));
        assert!(!has("dj-deck-0-wide-label"));
        let panel = rect("dj-deck-0-panel");
        let wave = rect("dj-deck-0-zoom-wave");
        assert!(wave[3] >= 110.0, "zoom waveform breathes: {wave:?}");
        assert!(inside(wave, panel));

        // Row 1 replaces FILE | LIVE with the DVS mode dropdown; Row 2 keeps its clusters
        // separated and clear of the right-hand pitch/GAIN column, with no phantom beat-pulse.
        assert!(!has("dj-deck-0-source-file") && !has("dj-deck-0-source-live"));
        assert!(!has("dj-deck-0-beat-pulse"));
        let trigger = rect("dj-deck-0-dvs-mode");
        let signal = rect("dj-deck-0-dvs-signal");
        let toggles = rect("dj-deck-0-toggles");
        let gain = rect("dj-deck-0-gain");
        let key = rect("dj-deck-0-key-lock");
        for (name, own) in [
            ("trigger", trigger),
            ("signal", signal),
            ("toggles", toggles),
        ] {
            assert!(inside(own, panel), "{name} {own:?} outside {panel:?}");
        }
        assert!(
            signal[0] + signal[2] < toggles[0],
            "row 2 order {signal:?} {toggles:?}"
        );
        assert!(
            toggles[0] + toggles[2] < gain[0] - 4.0,
            "toggle strip clears the GAIN column: {toggles:?} {gain:?}"
        );
        let quantize = rect("dj-deck-0-quantize");
        let sync = rect("dj-deck-0-sync");
        let master = rect("dj-deck-0-master");
        for own in [quantize, sync, master] {
            assert!(
                inside(own, toggles),
                "{own:?} outside toggle strip {toggles:?}"
            );
        }
        assert!(
            quantize[0] + quantize[2] <= sync[0] + 0.01 && sync[0] + sync[2] <= master[0] + 0.01
        );

        // The GAIN | VOL switch lines up with SYNC, below the knob it belongs to.
        for half in ["dj-deck-0-knob-mode-gain", "dj-deck-0-knob-mode-vol"] {
            let half = rect(half);
            assert!(
                (half[1] - sync[1]).abs() < 0.6 && (half[3] - sync[3]).abs() < 0.6,
                "switch {half:?} is out of line with SYNC {sync:?}"
            );
            assert!(gain[1] + gain[3] <= half[1] + 1.0, "{gain:?} {half:?}");
        }
        // KEY sits in the right pitch column, below range and above ZOOM, and the GAIN knob with
        // its switch stays larger than ZOOM.
        let range = rect("pitch-range-0");
        let zoom = rect("dj-deck-0-zoom");
        assert!(
            sync[1] + sync[3] - gain[1] > zoom[3],
            "GAIN stack ({gain:?}) stays taller than secondary ZOOM ({zoom:?})"
        );
        assert!(
            key[0] >= toggles[0] + toggles[2],
            "KEY left of toggle strip: {key:?}"
        );
        assert!(
            key[1] >= range[1] + range[3],
            "KEY below pitch range: {key:?} {range:?}"
        );
        assert!(
            key[1] + key[3] <= zoom[1] + 0.01,
            "KEY clears ZOOM: {key:?} {zoom:?}"
        );

        // Library keeps visible rows and the empty-state action inside the table.
        let table = rect("library-table");
        let add_folder = rect("library-empty-add-folder");
        assert!(table[3] >= 100.0, "library remains visible: {table:?}");
        assert!(
            inside(add_folder, table),
            "empty action clipped: {add_folder:?} {table:?}"
        );
        // FX rack stays clear of the footer.
        let footer = rect("status-footer");
        for key in [
            "echo-tap",
            "fx-return-kill",
            "siren-lfo-shape",
            "aux-echo-punch",
        ] {
            let own = rect(key);
            assert!(
                own[1] + own[3] <= footer[1],
                "{key} {own:?} overlaps footer {footer:?}"
            );
        }

        // The DVS mode dropdown opens from the compact pill, selects immediately, and closes.
        let rows = [
            "dj-deck-0-dvs-int",
            "dj-deck-0-dvs-abs",
            "dj-deck-0-dvs-rel",
            "dj-deck-0-dvs-thru",
        ];
        assert!(has("dj-deck-0-dvs-mode"));
        assert!(!has("dj-deck-0-dvs-rel"), "options live in the dropdown");
        rt.try_click("dj-deck-0-dvs-mode").unwrap();
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.dropdown_open(),
            Some(crate::DropdownId::DvsMode(0))
        );
        let elements = rt.elements();
        let option = |key: &str| {
            elements
                .iter()
                .find(|element| element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
                .rect
        };
        let mut previous_bottom = f32::NEG_INFINITY;
        for key in rows {
            let r = option(key);
            assert!(r[1] >= previous_bottom - 0.01, "{key} row order {r:?}");
            previous_bottom = r[1] + r[3];
        }
        // Click REL: the mode switches at once and the menu closes.
        let rel = option("dj-deck-0-dvs-rel");
        rt.pointer_down(rel[0] + rel[2] * 0.5, rel[1] + rel[3] * 0.5);
        rt.pointer_up(rel[0] + rel[2] * 0.5, rel[1] + rel[3] * 0.5);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.dvs_settings(0).mode, CoreDvsMode::Rel);
        assert_eq!(rt.state.last_dvs_file_mode[0], CoreDvsMode::Rel);
        assert_eq!(rt.state.dropdown_open(), None);
        // Let the popover's short presence exit finish before checking the view.
        rt.frame(0.25);
        assert!(
            rt.elements()
                .iter()
                .all(|el| { !rows.contains(&el.key.as_deref().unwrap_or_default()) })
        );
        // Re-open, pick THRU, then FILE restores REL via last_dvs_file_mode.
        rt.try_click("dj-deck-0-dvs-mode").unwrap();
        rt.frame(1.0 / 60.0);
        rt.try_click("dj-deck-0-dvs-thru").unwrap();
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.dvs_settings(0).mode, CoreDvsMode::Thru);
        assert!(rt.state.dvs_thru_selected(0));
        assert_eq!(rt.state.dropdown_open(), None);
        rt.update(|state, _| state.deck_file_source_press(0));
        assert_eq!(rt.state.dvs_settings(0).mode, CoreDvsMode::Rel);
        // Escape closes the open dropdown without changing the mode.
        rt.try_click("dj-deck-0-dvs-mode").unwrap();
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.dropdown_open(),
            Some(crate::DropdownId::DvsMode(0))
        );
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.dropdown_open(), None);
        // Clicking outside the menu closes it as well.
        rt.try_click("dj-deck-0-dvs-mode").unwrap();
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.dropdown_open(),
            Some(crate::DropdownId::DvsMode(0))
        );
        rt.pointer_down(680.0, 470.0);
        rt.pointer_up(680.0, 470.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.dropdown_open(), None);

        // KEY keeps its click handler in the pitch column.
        let key_lock = crate::params::ParamId::DECK_KEY_LOCKS[0];
        let before = rt.state.params.get_bool(key_lock);
        rt.try_click("dj-deck-0-key-lock").unwrap();
        rt.frame(1.0 / 60.0);
        assert_ne!(rt.state.params.get_bool(key_lock), before);
    }

    #[test]
    fn live_pulse_is_smooth_one_hz_and_clamped() {
        assert_eq!(live_pulse_opacity(f64::NAN), LIVE_PULSE_STATIC_OPACITY);
        let mut previous = live_pulse_opacity(0.0);
        for step in 0..200 {
            let t = step as f64 * 0.01;
            let value = live_pulse_opacity(t);
            assert!(value.is_finite());
            assert!((LIVE_PULSE_MIN_OPACITY..=LIVE_PULSE_MAX_OPACITY).contains(&value));
            assert!((value - previous).abs() < 0.05, "pulse jumped at {t}");
            assert!((value - live_pulse_opacity(t + 1.0)).abs() < 1e-5);
            previous = value;
        }
    }
}
