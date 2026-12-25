//! App-side MIDI runtime: 14-bit CC assembly, soft-takeover pickup, bidirectional LED feedback,
//! MIDI Learn timeout/upgrade handling, preset management, and `midi.*` IPC handlers.

use crate::{ParamId, RecordingUi, State, Tx, action_label};
use slktr_core::midi::feedback::{FeedbackEngine, FeedbackSnapshot};
use slktr_core::midi::mapping::{
    BindingKind, BindingResolution, BindingSource, Dispatch, LearnTarget, MappingTable, MidiAction,
    RelativeEncoding, SoftTakeoverTracker,
};
use slktr_core::midi::output::{MidiOutHub, MidiOutMessage};
use slktr_core::midi::presets::{builtin_presets, find_builtin_preset, validate_preset_name};
use slktr_core::midi::{AssembledEvent, Cc14Assembler, MidiEvent, MidiHub};
use slktr_core::preset::{self, MidiSettings};
use slktr_ipc::protocol::{
    INVALID_PARAMS, MidiLearnBindParams, MidiLearnStartParams, MidiLearnStatusResult,
    MidiPortsResult, MidiPresetInfo, MidiPresetListResult, MidiPresetLoadParams,
    MidiPresetSaveParams, MidiPresetSaveResult, MidiRelativeEncoding, MidiSetParams,
    MidiStatusResult, RpcError,
};
use std::time::Duration;

const MIN_LEARN_TIMEOUT_MS: u64 = 1;
const MAX_LEARN_TIMEOUT_MS: u64 = 600_000;
const MIN_SENSITIVITY: f32 = 0.01;
const MAX_SENSITIVITY: f32 = 10.0;

pub(crate) struct MidiHost {
    pub out: MidiOutHub,
    pub feedback: FeedbackEngine,
    pub cc14: Cc14Assembler,
    pub soft_takeover: SoftTakeoverTracker,
    pub active_preset: String,
    pub last_dropped_in: u64,
    last_learn_timeout_secs: Option<u64>,
    out_batch: Vec<MidiOutMessage>,
}

impl MidiHost {
    pub(crate) fn new(settings: &MidiSettings, mapping: &MappingTable) -> Self {
        let mut out = if cfg!(test) {
            MidiOutHub::new_disconnected()
        } else {
            MidiOutHub::new()
        };
        out.set_enabled(settings.feedback_enabled);
        if let Some(wanted) = settings.output_port.as_deref()
            && !cfg!(test)
        {
            out.select_port(Some(wanted));
        }
        let active_preset = settings
            .active_preset
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "8-Fader Console".to_owned());
        Self {
            out,
            feedback: FeedbackEngine::new(mapping.leds().to_vec()),
            cc14: Cc14Assembler::new(),
            soft_takeover: SoftTakeoverTracker::new(),
            active_preset,
            last_dropped_in: 0,
            last_learn_timeout_secs: None,
            out_batch: Vec::with_capacity(64),
        }
    }

    pub(crate) fn all_off(&mut self) {
        self.out_batch.clear();
        self.feedback.all_off(&mut self.out_batch);
        if !self.out_batch.is_empty() {
            let _ = self.out.enqueue_batch(&self.out_batch);
        }
    }
}

fn format_midi_source(event: MidiEvent) -> String {
    match event {
        MidiEvent::Control {
            channel,
            controller,
            ..
        } => format!("ch{channel}:cc{controller}"),
        MidiEvent::Note { channel, note, .. } => format!("ch{channel}:note{note}"),
        MidiEvent::PitchBend { channel, .. } => format!("ch{channel}:pitch_bend"),
    }
}

fn relative_from_ipc(encoding: MidiRelativeEncoding) -> RelativeEncoding {
    match encoding {
        MidiRelativeEncoding::TwosComplement => RelativeEncoding::TwosComplement,
        MidiRelativeEncoding::BinaryOffset => RelativeEncoding::BinaryOffset,
        MidiRelativeEncoding::SignMagnitude => RelativeEncoding::SignMagnitude,
    }
}

fn persist_default_mapping(mapping: &MappingTable) -> Result<(), String> {
    #[cfg(not(test))]
    {
        preset::save_default_mapping(mapping)
    }
    #[cfg(test)]
    {
        let _ = mapping;
        Ok(())
    }
}

fn normalize_port_request(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        None
    } else {
        Some(trimmed)
    }
}

impl State {
    /// Resets stateful MIDI processors (14-bit assembler, soft-takeover pickup, LED feedback rules)
    /// whenever the active mapping table or preset changes.
    pub(crate) fn on_mapping_changed(&mut self, preset_name: Option<String>) {
        self.midi_host
            .feedback
            .set_rules(self.mapping.leds().to_vec());
        self.midi_host.cc14.reset();
        self.midi_host.soft_takeover.reset();
        if let Some(name) = preset_name {
            self.midi_host.active_preset = name.clone();
            self.settings.midi.active_preset = Some(name);
            #[cfg(not(test))]
            {
                let _ = preset::save_settings(&self.settings);
            }
        }
    }

    /// Captures the current console state for bidirectional controller LEDs.
    pub(crate) fn feedback_snapshot(&self) -> FeedbackSnapshot {
        let mut deck_hot_cues = [[false; 4]; 2];
        for (deck, slots) in deck_hot_cues.iter_mut().enumerate() {
            for (slot, lit) in slots.iter_mut().enumerate() {
                *lit = self.deck_hot_cue(deck, slot).is_some();
            }
        }
        FeedbackSnapshot {
            deck_playing: [
                self.engine.is_playing_deck(0),
                self.engine.is_playing_deck(1),
            ],
            deck_cue: [
                !self.engine.is_playing_deck(0) && self.deck_durations[0] > 0.0,
                !self.engine.is_playing_deck(1) && self.deck_durations[1] > 0.0,
            ],
            deck_loop: [
                self.params.get_bool(ParamId::DECK_A_LOOP)
                    || self.params.get_bool(ParamId::DECK_LOOP_ABS[0]),
                self.params.get_bool(ParamId::DECK_B_LOOP)
                    || self.params.get_bool(ParamId::DECK_LOOP_ABS[1]),
            ],
            deck_echo_send: [
                self.params.get(ParamId::DECK_ECHO_SENDS[0]) > 0.01,
                self.params.get(ParamId::DECK_ECHO_SENDS[1]) > 0.01,
            ],
            deck_reverb_send: [
                self.params.get(ParamId::DECK_A_REVERB_SEND) > 0.01,
                self.params.get(ParamId::DECK_B_REVERB_SEND) > 0.01,
            ],
            deck_dvs_mode: [
                match (self.dvs_settings(0).mode, self.dvs_effective_mode(0)) {
                    (
                        slktr_core::audio::dvs::DvsMode::Abs,
                        slktr_core::audio::dvs::DvsMode::Rel,
                    ) => slktr_core::audio::dvs::DvsMode::Rel,
                    (wanted, _) => wanted,
                },
                match (self.dvs_settings(1).mode, self.dvs_effective_mode(1)) {
                    (
                        slktr_core::audio::dvs::DvsMode::Abs,
                        slktr_core::audio::dvs::DvsMode::Rel,
                    ) => slktr_core::audio::dvs::DvsMode::Rel,
                    (wanted, _) => wanted,
                },
            ],
            deck_hot_cues,
            deck_key_lock: [
                self.params.get_bool(ParamId::DECK_A_KEY_LOCK),
                self.params.get_bool(ParamId::DECK_B_KEY_LOCK),
            ],
            deck_sync: [
                self.params.get_bool(ParamId::DECK_A_SYNC),
                self.params.get_bool(ParamId::DECK_B_SYNC),
            ],
            deck_headphone_cue: [
                self.params.get_bool(ParamId::DECK_A_CUE),
                self.params.get_bool(ParamId::DECK_B_CUE),
            ],
            filter_enabled: self.params.get_bool(ParamId::FILTER_ENABLED),
            recording: matches!(self.recording, RecordingUi::Capturing(_)),
            mic_enabled: self.params.get_bool(ParamId::MIC_ENABLED),
        }
    }

    /// Computes LED state diffs and pushes only changed LED messages to the lock-free output hub.
    pub(crate) fn sync_midi_feedback(&mut self) {
        if !self.midi_host.out.enabled() || self.midi_host.out.port().is_none() {
            return;
        }
        let snapshot = self.feedback_snapshot();
        self.midi_host.out_batch.clear();
        self.midi_host
            .feedback
            .diff(&snapshot, &mut self.midi_host.out_batch);
        if self.midi_host.out_batch.is_empty() {
            return;
        }
        let sent = self.midi_host.out.enqueue_batch(&self.midi_host.out_batch);
        if sent < self.midi_host.out_batch.len() {
            // Part of the batch was dropped; force a full resync on the next tick.
            self.midi_host.feedback.invalidate();
        }
    }

    /// Periodic MIDI housekeeping: port hot-plug checks, drop recovery, learn expiry, and LED sync.
    pub(crate) fn poll_midi_host(&mut self) -> bool {
        let mut changed = self.midi.poll_health();
        if self.midi_host.out.poll_health() {
            self.midi_host.feedback.invalidate();
            changed = true;
        }
        if self.midi.take_connection_lost() {
            self.release_midi_holds();
            self.midi_host.cc14.reset();
            self.midi_host.soft_takeover.reset();
            changed = true;
        }
        let dropped_in = self.midi.dropped_events();
        if dropped_in > self.midi_host.last_dropped_in {
            self.midi_host.last_dropped_in = dropped_in;
            // A lost note-off could otherwise leave a momentary control stuck on.
            self.release_midi_holds();
            self.midi_host.cc14.reset();
        }
        if self.learn.is_expired() {
            self.learn.clear_armed();
            self.status = "MIDI learn timed out.".into();
            changed = true;
        }
        let learn_timeout_secs = self
            .learn
            .timeout_remaining_ms()
            .map(|ms| ms.div_ceil(1_000));
        if learn_timeout_secs != self.midi_host.last_learn_timeout_secs {
            self.midi_host.last_learn_timeout_secs = learn_timeout_secs;
            changed = true;
        }
        self.sync_midi_feedback();
        changed
    }

    /// Processes one incoming MIDI event through held releases, MIDI Learn (with 14-bit upgrade),
    /// explicit 14-bit CC assembly, soft-takeover pickup, and parameter/action dispatch.
    pub(crate) fn handle_midi_event(&mut self, event: MidiEvent, tx: &mut Tx) -> bool {
        // Before MIDI Learn, which would swallow or bind the release.
        if self.release_held_midi(event) {
            return true;
        }

        // If a 14-bit LSB arrives right after learning an MSB CC, promote the binding to 14-bit.
        if self.learn.try_upgrade_14bit(event, &mut self.mapping) {
            let saved = persist_default_mapping(&self.mapping);
            self.on_mapping_changed(None);
            self.status = match saved {
                Ok(()) => "MIDI bound (14-bit high-resolution CC).".into(),
                Err(error) => {
                    format!("MIDI bound (14-bit); could not save mapping: {error}")
                }
            };
            return true;
        }

        let mut learned = false;
        if self.learn.active()
            && let Some(target) = self.learn.armed()
        {
            if matches!(event, MidiEvent::Note { velocity: 0, .. }) {
                return true;
            }
            let name = match target {
                LearnTarget::Param(id) => {
                    self.mapping.learn_binding(id, event);
                    id.name().to_owned()
                }
                LearnTarget::Action(action) => {
                    self.mapping.learn_action_binding(action, event);
                    action_label(action).to_owned()
                }
            };
            let saved = persist_default_mapping(&self.mapping);
            self.learn.confirm(event, saved.is_ok());
            self.on_mapping_changed(None);
            self.status = match saved {
                Ok(()) => format!("MIDI bound to {name}."),
                Err(error) => format!("MIDI bound to {name}; could not save mapping: {error}"),
            };
            learned = true;
        }

        let soft_takeover = self.settings.midi.soft_takeover;
        let assembled = self
            .midi_host
            .cc14
            .process(event, |ch, cc| self.mapping.is_14bit_cc(ch, cc));

        match assembled {
            AssembledEvent::Control14 {
                channel,
                controller,
                value,
            } => {
                let probe = MidiEvent::Control {
                    channel,
                    controller,
                    value: (value >> 7) as u8,
                };
                self.apply_midi_override_for_event(probe);
                match self.mapping.dispatch_14bit(
                    channel,
                    controller,
                    value,
                    &self.params,
                    Some(&mut self.midi_host.soft_takeover),
                    soft_takeover,
                ) {
                    Dispatch::Handled => {
                        if self.mapping.mapped_param(probe) == Some(ParamId::MIC_ENABLED) {
                            let _ = self.engine.sync_mic_source();
                            self.mic_input_status = self.engine.mic_input_state();
                        }
                        true
                    }
                    Dispatch::Action(action) => {
                        self.perform_midi_action(action, tx);
                        true
                    }
                    Dispatch::ActionHold(action, pressed) => {
                        if pressed {
                            match action {
                                MidiAction::DeckFxHold(deck) => self.hold_fx_with_midi(deck, probe),
                                MidiAction::MicPtt => self.hold_mic_ptt_with_midi(probe),
                                _ => {}
                            }
                        }
                        true
                    }
                    Dispatch::Unhandled => learned,
                }
            }
            AssembledEvent::Raw(raw) => {
                self.apply_midi_override_for_event(raw);
                if self.hold_with_midi(raw) {
                    return true;
                }
                match self.mapping.dispatch_with_takeover(
                    raw,
                    &self.params,
                    Some(&mut self.midi_host.soft_takeover),
                    soft_takeover,
                ) {
                    Dispatch::Handled => {
                        if self.mapping.mapped_param(raw) == Some(ParamId::MIC_ENABLED) {
                            let _ = self.engine.sync_mic_source();
                            self.mic_input_status = self.engine.mic_input_state();
                        }
                        true
                    }
                    Dispatch::Action(action) => {
                        self.perform_midi_action(action, tx);
                        true
                    }
                    Dispatch::ActionHold(action, pressed) => {
                        if pressed {
                            match action {
                                MidiAction::DeckFxHold(deck) => self.hold_fx_with_midi(deck, raw),
                                MidiAction::MicPtt => self.hold_mic_ptt_with_midi(raw),
                                _ => {}
                            }
                        }
                        true
                    }
                    Dispatch::Unhandled => learned,
                }
            }
        }
    }

    // ── IPC handlers (`midi.*`) ──────────────────────────────────────────────────────────

    pub(crate) fn ipc_midi_ports(&mut self, refresh: bool) -> MidiPortsResult {
        if refresh {
            self.midi.rescan();
            let wanted_out = self.midi_host.out.wanted_port().map(str::to_owned);
            self.midi_host.out.select_port(wanted_out.as_deref());
            self.midi_host.feedback.invalidate();
        }
        MidiPortsResult {
            inputs: MidiHub::list_input_ports(),
            outputs: MidiOutHub::list_output_ports(),
        }
    }

    pub(crate) fn ipc_midi_status(&self) -> MidiStatusResult {
        MidiStatusResult {
            input_port: self.midi.port().map(str::to_owned),
            wanted_input_port: self.midi.wanted_port().map(str::to_owned),
            input_status: self.midi.status().to_owned(),
            output_port: self.midi_host.out.port().map(str::to_owned),
            wanted_output_port: self.midi_host.out.wanted_port().map(str::to_owned),
            output_status: self.midi_host.out.status().to_owned(),
            feedback_enabled: self.midi_host.out.enabled(),
            soft_takeover: self.settings.midi.soft_takeover,
            active_preset: self.midi_host.active_preset.clone(),
            binding_count: self.mapping.bindings().len(),
            led_rule_count: self.mapping.leds().len(),
            dropped_in: self.midi.dropped_events(),
            dropped_out: self.midi_host.out.dropped(),
            learn_active: self.learn.active(),
        }
    }

    pub(crate) fn ipc_midi_set(
        &mut self,
        params: MidiSetParams,
        changed: &mut bool,
    ) -> Result<MidiStatusResult, RpcError> {
        if params.is_empty() {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "midi.set requires at least one field",
            ));
        }

        if let Some(ref input_raw) = params.input_port {
            let wanted = normalize_port_request(input_raw);
            self.settings.midi.input_port = wanted.map(str::to_owned);
            self.midi.select_port(wanted);
            self.release_midi_holds();
            self.midi_host.cc14.reset();
            self.midi_host.soft_takeover.reset();
        }
        if let Some(ref output_raw) = params.output_port {
            let wanted = normalize_port_request(output_raw);
            self.settings.midi.output_port = wanted.map(str::to_owned);
            self.midi_host.out.select_port(wanted);
            self.midi_host.feedback.invalidate();
        }
        if let Some(feedback) = params.feedback_enabled {
            self.settings.midi.feedback_enabled = feedback;
            if !feedback {
                self.midi_host.all_off();
            }
            self.midi_host.out.set_enabled(feedback);
            if feedback {
                self.midi_host.feedback.invalidate();
            }
        }
        if let Some(soft_takeover) = params.soft_takeover {
            self.settings.midi.soft_takeover = soft_takeover;
            self.midi_host.soft_takeover.reset();
        }

        #[cfg(not(test))]
        {
            let _ = preset::save_settings(&self.settings);
        }
        self.sync_midi_feedback();
        *changed = true;
        Ok(self.ipc_midi_status())
    }

    pub(crate) fn ipc_midi_learn_status(&mut self) -> MidiLearnStatusResult {
        if self.learn.is_expired() {
            self.learn.clear_armed();
        }
        let armed = self.learn.armed();
        let (last_mapped_target, last_mapped_source, saved) =
            if let Some((event, saved)) = self.learn.confirmation() {
                (
                    self.learn.selected().map(|t| t.canonical_key()),
                    Some(format_midi_source(event)),
                    Some(saved),
                )
            } else {
                (None, None, None)
            };
        MidiLearnStatusResult {
            active: self.learn.active(),
            armed_target: armed.map(|t| t.canonical_key()),
            last_mapped_target,
            last_mapped_source,
            saved,
            timeout_remaining_ms: self.learn.timeout_remaining_ms(),
        }
    }

    pub(crate) fn ipc_midi_learn_start(
        &mut self,
        params: MidiLearnStartParams,
        changed: &mut bool,
    ) -> Result<MidiLearnStatusResult, RpcError> {
        let target = LearnTarget::parse_canonical(&params.target)
            .map_err(|error| RpcError::new(INVALID_PARAMS, error))?;
        let timeout = match params.timeout_ms {
            Some(ms) if (MIN_LEARN_TIMEOUT_MS..=MAX_LEARN_TIMEOUT_MS).contains(&ms) => {
                Some(Duration::from_millis(ms))
            }
            Some(ms) => {
                return Err(RpcError::new(
                    INVALID_PARAMS,
                    format!(
                        "timeout_ms {ms} out of range ({MIN_LEARN_TIMEOUT_MS}..={MAX_LEARN_TIMEOUT_MS})"
                    ),
                ));
            }
            None => None,
        };
        if !self.learn.arm_with_timeout(target, timeout) {
            return Err(RpcError::new(
                INVALID_PARAMS,
                format!("{} cannot be MIDI learned", target.canonical_key()),
            ));
        }
        self.status = format!("MIDI learn armed for {}.", target.canonical_key());
        *changed = true;
        Ok(self.ipc_midi_learn_status())
    }

    pub(crate) fn ipc_midi_learn_cancel(&mut self, changed: &mut bool) -> MidiLearnStatusResult {
        self.learn.exit();
        self.status = "MIDI learn cancelled.".into();
        *changed = true;
        self.ipc_midi_learn_status()
    }

    pub(crate) fn ipc_midi_learn_bind(
        &mut self,
        params: MidiLearnBindParams,
        changed: &mut bool,
    ) -> Result<MidiLearnStatusResult, RpcError> {
        let target = LearnTarget::parse_canonical(&params.target)
            .map_err(|error| RpcError::new(INVALID_PARAMS, error))?;

        let pitch_bend = params.pitch_bend == Some(true);
        let control_count = usize::from(params.cc.is_some())
            + usize::from(params.note.is_some())
            + usize::from(pitch_bend);
        if control_count != 1 {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "midi.learn_bind requires exactly one of cc, note, or pitch_bend: true",
            ));
        }

        if let Some(ch) = params.channel
            && !(1..=16).contains(&ch)
        {
            return Err(RpcError::new(
                INVALID_PARAMS,
                format!("channel {ch} out of range (1..=16)"),
            ));
        }
        if let Some(sens) = params.sensitivity
            && (!sens.is_finite() || !(MIN_SENSITIVITY..=MAX_SENSITIVITY).contains(&sens))
        {
            return Err(RpcError::new(
                INVALID_PARAMS,
                format!("sensitivity {sens} out of range ({MIN_SENSITIVITY}..={MAX_SENSITIVITY})"),
            ));
        }

        let (kind, number) = if let Some(cc) = params.cc {
            if cc > 127 {
                return Err(RpcError::new(
                    INVALID_PARAMS,
                    format!("cc {cc} out of range (0..=127)"),
                ));
            }
            (BindingKind::Cc, cc)
        } else if let Some(note) = params.note {
            if note > 127 {
                return Err(RpcError::new(
                    INVALID_PARAMS,
                    format!("note {note} out of range (0..=127)"),
                ));
            }
            (BindingKind::Note, note)
        } else {
            (BindingKind::PitchBend, 0)
        };

        let resolution = if kind == BindingKind::PitchBend || params.fourteen_bit == Some(true) {
            BindingResolution::FourteenBit
        } else {
            BindingResolution::SevenBit
        };
        let encoding = params.relative.map(relative_from_ipc);
        let source = BindingSource {
            channel: params.channel,
            kind,
            number,
            resolution,
            encoding,
        };
        self.mapping
            .bind_explicit(target, source)
            .map_err(|error| RpcError::new(INVALID_PARAMS, error))?;
        self.mapping
            .set_target_options(target, params.sensitivity, params.invert);
        self.on_mapping_changed(None);

        let saved = persist_default_mapping(&self.mapping).is_ok();
        let source_event = match kind {
            BindingKind::Cc => MidiEvent::Control {
                channel: params.channel.unwrap_or(1),
                controller: number,
                value: 0,
            },
            BindingKind::Note => MidiEvent::Note {
                channel: params.channel.unwrap_or(1),
                note: number,
                velocity: 127,
            },
            BindingKind::PitchBend => MidiEvent::PitchBend {
                channel: params.channel.unwrap_or(1),
                value: 8192,
            },
        };
        self.learn.clear_armed();
        self.status = format!("MIDI bound to {}.", target.canonical_key());
        *changed = true;

        Ok(MidiLearnStatusResult {
            active: self.learn.active(),
            armed_target: None,
            last_mapped_target: Some(target.canonical_key()),
            last_mapped_source: Some(format_midi_source(source_event)),
            saved: Some(saved),
            timeout_remaining_ms: None,
        })
    }

    pub(crate) fn ipc_midi_preset_list(&self) -> MidiPresetListResult {
        let mut presets = Vec::new();
        for profile in builtin_presets() {
            presets.push(MidiPresetInfo {
                name: profile.name,
                builtin: true,
                description: profile.description,
                binding_count: profile.bindings.len(),
                led_rule_count: profile.leds.len(),
            });
        }
        if let Ok(user_names) = preset::list_user_midi_presets() {
            for name in user_names {
                if let Ok(profile) = preset::load_user_midi_preset(&name) {
                    presets.push(MidiPresetInfo {
                        name,
                        builtin: false,
                        description: profile.description,
                        binding_count: profile.bindings.len(),
                        led_rule_count: profile.leds.len(),
                    });
                }
            }
        }
        MidiPresetListResult {
            active: self.midi_host.active_preset.clone(),
            presets,
        }
    }

    pub(crate) fn ipc_midi_preset_load(
        &mut self,
        params: MidiPresetLoadParams,
        changed: &mut bool,
    ) -> Result<MidiStatusResult, RpcError> {
        validate_preset_name(&params.name).map_err(|error| RpcError::new(INVALID_PARAMS, error))?;
        let profile = match preset::load_user_midi_preset(&params.name) {
            Ok(profile) => profile,
            Err(_) => find_builtin_preset(&params.name).ok_or_else(|| {
                RpcError::rejected(format!("MIDI preset {:?} not found", params.name))
            })?,
        };
        let table = MappingTable::from_profile(&profile)
            .map_err(|error| RpcError::rejected(format!("invalid MIDI preset: {error}")))?;
        let name = profile.name.clone();
        self.learn.clear_armed();
        self.mapping = table;
        self.on_mapping_changed(Some(name.clone()));
        #[cfg(not(test))]
        {
            let _ = preset::save_default_mapping(&self.mapping);
        }
        self.sync_midi_feedback();
        self.status = format!("Loaded MIDI preset {name}.");
        *changed = true;
        Ok(self.ipc_midi_status())
    }

    pub(crate) fn ipc_midi_preset_save(
        &mut self,
        params: MidiPresetSaveParams,
    ) -> Result<MidiPresetSaveResult, RpcError> {
        validate_preset_name(&params.name).map_err(|error| RpcError::new(INVALID_PARAMS, error))?;
        let profile = self.mapping.to_profile(&params.name);
        preset::save_user_midi_preset(&params.name, &profile, params.overwrite)
            .map_err(RpcError::rejected)?;
        self.midi_host.active_preset = params.name.clone();
        self.settings.midi.active_preset = Some(params.name.clone());
        #[cfg(not(test))]
        {
            let _ = preset::save_settings(&self.settings);
        }
        Ok(MidiPresetSaveResult {
            name: params.name,
            binding_count: profile.bindings.len(),
            led_rule_count: profile.leds.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::State;
    use slktr_core::audio::dvs::DvsMode;
    use slktr_core::midi::output::MidiOutHub;
    use slktr_ipc::protocol::{
        MidiLearnBindParams, MidiLearnStartParams, MidiPresetLoadParams, MidiRelativeEncoding,
        MidiSetParams,
    };

    #[test]
    fn ipc_midi_set_learn_and_preset_load_round_trip() {
        let mut state = State::new();
        let mut changed = false;

        // Empty midi.set must be rejected with INVALID_PARAMS (-32602).
        let err = state
            .ipc_midi_set(MidiSetParams::default(), &mut changed)
            .expect_err("empty midi.set must fail");
        assert_eq!(err.code, INVALID_PARAMS);

        // Toggle soft-takeover and feedback.
        let status = state
            .ipc_midi_set(
                MidiSetParams {
                    input_port: None,
                    output_port: None,
                    feedback_enabled: Some(true),
                    soft_takeover: Some(true),
                },
                &mut changed,
            )
            .expect("midi.set should succeed");
        assert!(changed);
        assert!(status.soft_takeover);
        assert!(status.feedback_enabled);

        // List built-in presets and load Reloop RP-8000 MK2.
        let list = state.ipc_midi_preset_list();
        assert!(
            list.presets
                .iter()
                .any(|p| p.builtin && p.name == "Reloop RP-8000 MK2"),
            "starter preset list should include Reloop RP-8000 MK2"
        );
        assert!(
            list.presets
                .iter()
                .any(|p| p.builtin && p.name == "Generic 2-Deck Controller"),
            "starter preset list should include Generic 2-Deck Controller"
        );

        let loaded = state
            .ipc_midi_preset_load(
                MidiPresetLoadParams {
                    name: "Reloop RP-8000 MK2".into(),
                },
                &mut changed,
            )
            .expect("loading Reloop RP-8000 MK2 should succeed");
        assert_eq!(loaded.active_preset, "Reloop RP-8000 MK2");
        assert!(loaded.binding_count > 0);
        assert!(loaded.led_rule_count > 0);

        // MIDI Learn start/status/cancel lifecycle.
        let started = state
            .ipc_midi_learn_start(
                MidiLearnStartParams {
                    target: "action:dvs_mode:a:rel".into(),
                    timeout_ms: Some(5_000),
                },
                &mut changed,
            )
            .expect("learn_start should arm DVS mode action");
        assert!(started.active);
        assert_eq!(
            started.armed_target.as_deref(),
            Some("action:dvs_mode:a:rel")
        );
        assert!(started.timeout_remaining_ms.is_some());

        let cancelled = state.ipc_midi_learn_cancel(&mut changed);
        assert!(!cancelled.active);
        assert!(cancelled.armed_target.is_none());

        // Explicit bind with relative encoder & sensitivity validation.
        let bad_bind = state
            .ipc_midi_learn_bind(
                MidiLearnBindParams {
                    target: "param:deck_a_pitch".into(),
                    channel: Some(1),
                    cc: None,
                    note: None,
                    pitch_bend: None,
                    fourteen_bit: None,
                    relative: None,
                    sensitivity: None,
                    invert: None,
                },
                &mut changed,
            )
            .expect_err("bind without control must fail");
        assert_eq!(bad_bind.code, INVALID_PARAMS);

        let bound = state
            .ipc_midi_learn_bind(
                MidiLearnBindParams {
                    target: "param:deck_a_pitch".into(),
                    channel: Some(2),
                    cc: Some(10),
                    note: None,
                    pitch_bend: None,
                    fourteen_bit: None,
                    relative: Some(MidiRelativeEncoding::BinaryOffset),
                    sensitivity: Some(1.5),
                    invert: Some(false),
                },
                &mut changed,
            )
            .expect("explicit relative bind should succeed");
        assert_eq!(
            bound.last_mapped_target.as_deref(),
            Some("param:deck_a_pitch")
        );
        assert_eq!(bound.last_mapped_source.as_deref(), Some("ch2:cc10"));
    }

    #[test]
    fn dvs_mode_feedback_drives_mock_midi_out_on_state_change() {
        let mut state = State::new();
        let mut changed = false;
        state
            .ipc_midi_preset_load(
                MidiPresetLoadParams {
                    name: "Reloop RP-8000 MK2".into(),
                },
                &mut changed,
            )
            .expect("load Reloop preset");

        state.midi_host.out = MidiOutHub::new_mock();
        state.midi_host.out.set_enabled(true);
        state.midi_host.feedback.invalidate();

        // Initial sync should emit the current LED states.
        state.sync_midi_feedback();
        let initial = state.midi_host.out.take_mock_sent();
        assert!(!initial.is_empty(), "initial LED sync must emit messages");

        // Second sync with unchanged state must emit nothing (state diffing).
        state.sync_midi_feedback();
        assert!(
            state.midi_host.out.take_mock_sent().is_empty(),
            "unchanged state must not resend LED messages"
        );

        // Switching Deck A DVS mode to REL must emit LED updates.
        let mut dvs = state.dvs_settings(0);
        dvs.mode = DvsMode::Rel;
        state.apply_dvs_settings(0, dvs);
        state.sync_midi_feedback();
        let diff = state.midi_host.out.take_mock_sent();
        assert!(
            !diff.is_empty(),
            "changing DVS mode must emit updated DVS mode LED messages"
        );
    }
}
