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
use slktr_core::i18n::Text;
use slktr_core::i18n::{TextKey, say};
use slktr_core::preset::AppSettings;
use slktr_ipc::protocol::{
    DeckId, DvsCalibrateAction, DvsCalibrateResult, DvsCalibrationState as IpcCalibrationState,
    DvsDeckStatus, DvsDeckSummary, DvsLockState, DvsMode as IpcDvsMode, DvsSignalLossPolicy,
    DvsStatusResult, DvsTelemetryResult, DvsTimecodeFormat, MAX_DVS_SCOPE_POINTS,
};

/// Nominal 33 1/3 RPM platter speed corresponding to `rate = 1.0`.
const NOMINAL_RPM: f64 = 100.0 / 3.0;

/// Static opacity used for pulsing controls in headless runs.
pub(crate) const LIVE_PULSE_STATIC_OPACITY: f32 = 0.85;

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
    restore_inputs_except(engine, settings, [false; 2]);
}

/// [`restore_inputs`] that leaves the capture and decoder of the playing decks in `keep` alone.
pub(crate) fn restore_inputs_except(engine: &Engine, settings: &mut AppSettings, keep: [bool; 2]) {
    for deck in (0..2).filter(|&deck| !keep[deck]) {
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
        say::DvsLiveInputCh {
            channels: self.hardware_input_pair_label(deck),
        }
        .with(self.settings.locale)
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
            self.status = TextKey::MessageDvsIsOffTurnOnEnable.into();
            return;
        }
        self.dvs_preview[deck] = None;
        if self.deck_source_live(deck) {
            // THRU is the live surface with DVS on; INT/ABS/REL return the deck to FILE.
            self.set_deck_source(deck, false);
        }
        let mut next = self.dvs_settings(deck);
        next.select_mode(mode);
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

    /// Re-arms a timecode deck after a signal-loss fallback by picking the chosen ABS/REL mode
    /// again, so it waits for a fresh lock.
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
        let mut next = current;
        next.select_mode(current.mode);
        self.settings.dvs[deck] = next;
        self.engine.configure_dvs_deck(deck, next);
        let mode = if current.mode == CoreDvsMode::Rel {
            "REL"
        } else {
            "ABS"
        };
        self.status = say::MessageDvsTimecodeLockReArmed {
            deck: crate::deck_text(deck),
            mode: &mode,
        }
        .say();
    }

    /// Switches a deck cleanly back to internal control (`DvsMode::Int`).
    pub(crate) fn dvs_force_int(&mut self, deck: usize) {
        let deck = deck.min(1);
        self.dvs_preview[deck] = None;
        let mut next = self.dvs_settings(deck);
        next.mode = CoreDvsMode::Int;
        self.apply_dvs_settings(deck, next);
        self.status = say::MessageDvsIntControl {
            deck: crate::deck_text(deck),
        }
        .say();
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
            if matches!(self.dropdown_open(), Some(crate::DropdownId::DvsFormat(_))) {
                self.close_dropdown();
            }
        }
        self.status = if enabled {
            TextKey::MessageDvsIsOnChooseIntAbs.into()
        } else {
            TextKey::MessageDvsIsOffBothDecksAre.into()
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
            self.status = TextKey::MessageDvsIsOffTurnOnEnable.into();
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
            self.status = Text::join(
                &[crate::deck_text(deck), slktr_core::i18n::reason(&input)],
                " DVS: ",
            );
            self.diagnostics_log
                .warn(crate::diagnostics::LogCategory::Dvs, self.status.en());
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

    /// Publishes DVS signal quality, and reports whether the UI needs a redraw for DVS pills or
    /// the live calibration scope.
    pub(crate) fn poll_dvs(&mut self) -> bool {
        let handles = self.engine.dvs_read_handles();
        let mut changed = self.settings_showing(crate::ui::settings::SettingsTab::Dvs);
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
            state.set_dvs_enabled(false);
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
}
