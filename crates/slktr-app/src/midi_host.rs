//! App-side MIDI runtime: 14-bit CC assembly, soft-takeover pickup, bidirectional LED feedback,
//! MIDI Learn timeout/upgrade handling, preset management, and `midi.*` IPC handlers.

use crate::{ParamId, RecordingUi, State, Tx, action_label};
use slktr_core::i18n::Text;
use slktr_core::i18n::control_name;
use slktr_core::i18n::reason;
use slktr_core::i18n::{TextKey, say};
use slktr_core::midi::feedback::{FeedbackEngine, FeedbackSnapshot};
use slktr_core::midi::mapping::{
    BindingKey, BindingKind, BindingMode, BindingResolution, BindingSource, Dispatch, LearnTarget,
    MappingTable, MidiAction, RelativeEncoding, ResolvedDispatch, SoftTakeoverTracker,
};
use slktr_core::midi::output::{MidiOutHub, MidiOutMessage};
use slktr_core::midi::presets::{builtin_presets, find_builtin_preset, validate_preset_name};
use slktr_core::midi::{AssembledEvent, Cc14Assembler, MidiEvent, MidiHub};
use slktr_core::params::{IsolatorMode, ParamKind};
use slktr_core::preset::{self, MidiSettings};
use slktr_core::tooltips::Locale;
use slktr_ipc::protocol::{
    INVALID_PARAMS, MidiLearnBindParams, MidiLearnStartParams, MidiLearnStatusResult,
    MidiMonitorEvent, MidiMonitorParams, MidiMonitorResult, MidiPortsResult, MidiPresetInfo,
    MidiPresetListResult, MidiPresetLoadParams, MidiPresetSaveParams, MidiPresetSaveResult,
    MidiRelativeEncoding, MidiSetParams, MidiStatusResult, MidiTarget, MidiTargetsResult, RpcError,
};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MIN_LEARN_TIMEOUT_MS: u64 = 1;
const MAX_LEARN_TIMEOUT_MS: u64 = 600_000;
const MIN_SENSITIVITY: f32 = 0.01;
const MAX_SENSITIVITY: f32 = 10.0;

/// Fixed-size ring of handled MIDI messages. It records only for ten seconds after a request.
struct MidiMonitor {
    events: VecDeque<MidiMonitorEvent>,
    next_number: u64,
    latest: u64,
    recording_until: Option<Instant>,
}

impl MidiMonitor {
    const CAPACITY: usize = 256;
    const WINDOW: Duration = Duration::from_secs(10);

    fn new() -> Self {
        Self {
            events: VecDeque::with_capacity(Self::CAPACITY),
            next_number: 1,
            latest: 0,
            recording_until: None,
        }
    }

    fn is_recording(&self) -> bool {
        self.is_recording_at(Instant::now())
    }

    fn is_recording_at(&self, now: Instant) -> bool {
        self.recording_until.is_some_and(|until| now < until)
    }

    fn record(&mut self, mut event: MidiMonitorEvent) {
        if !self.is_recording() {
            return;
        }
        event.number = self.next_number;
        self.next_number += 1;
        self.latest = event.number;
        if self.events.len() == Self::CAPACITY {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    fn request(&mut self, after: Option<u64>) -> MidiMonitorResult {
        self.request_at(Instant::now(), after)
    }

    fn request_at(&mut self, now: Instant, after: Option<u64>) -> MidiMonitorResult {
        let active = self.is_recording_at(now);
        self.recording_until = now.checked_add(Self::WINDOW);
        let empty = MidiMonitorResult {
            latest: self.latest,
            missed: 0,
            events: Vec::new(),
        };
        let Some(after) = after else {
            return empty;
        };
        if !active || after >= self.latest {
            return empty;
        }
        let first = self
            .events
            .front()
            .map_or(self.latest + 1, |event| event.number);
        let missed = first.saturating_sub(after + 1);
        let events = self
            .events
            .iter()
            .filter(|event| event.number > after)
            .cloned()
            .collect();
        MidiMonitorResult {
            latest: self.latest,
            missed,
            events,
        }
    }
}

/// The latest MIDI message received, for the Controller Check card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MidiActivity {
    /// 1..=16.
    pub channel: u8,
    pub kind: BindingKind,
    /// CC or note number; the MSB controller for 14-bit CC. Zero for pitch bend.
    pub number: u8,
    /// 0..=127, or 0..=16383 for pitch bend and 14-bit CC.
    pub value: u16,
    pub fourteen_bit: bool,
    /// What the control is mapped to.
    pub target: Option<LearnTarget>,
}

#[allow(dead_code)] // Read by the MIDI settings tab.
impl MidiActivity {
    fn from_event(event: MidiEvent, target: Option<LearnTarget>) -> Self {
        let (kind, number, value) = match event {
            MidiEvent::Control {
                controller, value, ..
            } => (BindingKind::Cc, controller, u16::from(value)),
            MidiEvent::Note { note, velocity, .. } => {
                (BindingKind::Note, note, u16::from(velocity))
            }
            MidiEvent::PitchBend { value, .. } => (BindingKind::PitchBend, 0, value),
        };
        Self {
            channel: event.channel(),
            kind,
            number,
            value,
            fourteen_bit: false,
            target,
        }
    }

    pub(crate) fn control_label(&self, locale: Locale) -> String {
        match self.kind {
            BindingKind::Cc => format!("CC {}", self.number),
            BindingKind::Note => say::MidiHostNoteNumber {
                number: self.number,
            }
            .with(locale),
            BindingKind::PitchBend => TextKey::MidiHostPitchBend.text(locale).to_owned(),
        }
    }

    pub(crate) fn target_label(&self) -> Option<Text> {
        self.target.map(|target| match target {
            LearnTarget::Param(id) => control_name(id),
            LearnTarget::Action(action) => action_label(action).into(),
        })
    }

    /// The value over its own range, 0..=1.
    pub(crate) fn normalized(&self) -> f32 {
        let max = if self.fourteen_bit || self.kind == BindingKind::PitchBend {
            16_383.0
        } else {
            127.0
        };
        (f32::from(self.value) / max).clamp(0.0, 1.0)
    }
}

/// Choices the next learned mapping takes. Pickup follows the global setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LearnOptions {
    /// A fine message that follows the learned CC raises the mapping to 14-bit.
    pub fourteen_bit: bool,
    /// The control is an endless encoder that sends this step format.
    pub relative: Option<RelativeEncoding>,
}

impl Default for LearnOptions {
    fn default() -> Self {
        Self {
            fourteen_bit: true,
            relative: None,
        }
    }
}

/// Binds `event` to `target`, as an endless encoder where the options and the target allow it.
fn learn_mapping(
    mapping: &mut MappingTable,
    target: LearnTarget,
    event: MidiEvent,
    options: LearnOptions,
) {
    match target {
        LearnTarget::Param(id) => mapping.learn_binding(id, event),
        LearnTarget::Action(action) => mapping.learn_action_binding(action, event),
    }
    let steps = match target {
        LearnTarget::Param(id) => id.spec().kind == ParamKind::Continuous,
        LearnTarget::Action(action) => {
            matches!(action, MidiAction::CrateNext | MidiAction::CratePrev)
        }
    };
    if let Some(encoding) = options.relative
        && steps
        && matches!(event, MidiEvent::Control { .. })
    {
        // A refusal leaves the plain binding made above.
        let _ =
            mapping.learn_binding_ex(target, event, BindingResolution::SevenBit, Some(encoding));
    }
}

pub(crate) struct MidiHost {
    pub out: MidiOutHub,
    pub feedback: FeedbackEngine,
    pub cc14: Cc14Assembler,
    pub soft_takeover: SoftTakeoverTracker,
    pub active_preset: String,
    pub last_dropped_in: u64,
    pub learn_options: LearnOptions,
    last_message: Option<MidiActivity>,
    /// Set by a new message so the next housekeeping tick redraws.
    activity_changed: bool,
    monitor: MidiMonitor,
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
            learn_options: LearnOptions::default(),
            last_message: None,
            activity_changed: false,
            monitor: MidiMonitor::new(),
            last_learn_timeout_secs: None,
            out_batch: Vec::with_capacity(64),
        }
    }

    #[allow(dead_code)] // Read by the MIDI settings tab.
    pub(crate) fn last_message(&self) -> Option<MidiActivity> {
        self.last_message
    }

    fn note_activity(&mut self, activity: MidiActivity) {
        self.last_message = Some(activity);
        self.activity_changed = true;
    }

    pub(crate) fn all_off(&mut self) {
        self.out_batch.clear();
        self.feedback.all_off(&mut self.out_batch);
        if !self.out_batch.is_empty() {
            let _ = self.out.enqueue_batch(&self.out_batch);
        }
    }

    /// Changes the output port. The old controller gets "all LEDs off" first, and the new one is
    /// lit again on the next sync.
    fn switch_output(&mut self, wanted: Option<&str>) {
        self.all_off();
        // Closing the old port sends everything still queued for it.
        self.out.select_port(wanted);
        self.feedback.invalidate();
    }

    /// Turns every controller light off and closes the output once that has been sent. For exit.
    pub(crate) fn shutdown_outputs(&mut self) {
        self.all_off();
        self.out.close();
    }
}

enum MidiMonitorInput {
    Raw(MidiEvent),
    Control14 {
        channel: u8,
        controller: u8,
        value: u16,
    },
}

impl MidiMonitorInput {
    fn parts(self) -> (String, u16) {
        match self {
            Self::Raw(event) => {
                let value = match event {
                    MidiEvent::Control { value, .. } => u16::from(value),
                    MidiEvent::Note { velocity, .. } => u16::from(velocity),
                    MidiEvent::PitchBend { value, .. } => value,
                };
                (format_midi_source(event), value)
            }
            Self::Control14 {
                channel,
                controller,
                value,
            } => (
                format_midi_control(Some(channel), BindingKind::Cc, controller),
                value,
            ),
        }
    }
}

fn format_midi_control(channel: Option<u8>, kind: BindingKind, number: u8) -> String {
    let prefix = match channel {
        Some(channel) => format!("ch{channel}"),
        None => "any".to_owned(),
    };
    match kind {
        BindingKind::Cc => format!("{prefix}:cc{number}"),
        BindingKind::Note => format!("{prefix}:note{number}"),
        BindingKind::PitchBend => format!("{prefix}:pitch_bend"),
    }
}

fn format_midi_source(event: MidiEvent) -> String {
    match event {
        MidiEvent::Control {
            channel,
            controller,
            ..
        } => format_midi_control(Some(channel), BindingKind::Cc, controller),
        MidiEvent::Note { channel, note, .. } => {
            format_midi_control(Some(channel), BindingKind::Note, note)
        }
        MidiEvent::PitchBend { channel, .. } => {
            format_midi_control(Some(channel), BindingKind::PitchBend, 0)
        }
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
        // While the old rules are still loaded, or lights only they drive would stay lit.
        self.midi_host.all_off();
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

    /// Refreshes stateful MIDI processors after a binding is learned, rebound or upgraded.
    /// Pickup states for unchanged bindings stay; the new or changed binding starts fresh.
    fn on_mapping_binding_changed(&mut self, forget: Option<BindingKey>) {
        self.midi_host
            .feedback
            .set_rules(self.mapping.leds().to_vec());
        self.midi_host.cc14.reset();
        self.midi_host.soft_takeover.retain_in_table(&self.mapping);
        if let Some(key) = forget {
            self.midi_host.soft_takeover.forget(key);
        }
    }

    /// Releases MIDI holds and forgets all pickup state after an input reconnect or port change.
    fn reset_midi_input_state(&mut self) {
        self.release_midi_holds();
        self.midi_host.cc14.reset();
        self.midi_host.soft_takeover.reset();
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

    /// Records that the chosen MIDI input is not open.
    pub(crate) fn log_missing_midi_input(&self) {
        if self.midi.wanted_port().is_some() && self.midi.port().is_none() {
            self.diagnostics_log
                .warn(crate::diagnostics::LogCategory::Midi, self.midi.status());
        }
    }

    /// Periodic MIDI housekeeping: port hot-plug checks, drop recovery, learn expiry, and LED sync.
    pub(crate) fn poll_midi_host(&mut self) -> bool {
        let mut changed = std::mem::take(&mut self.midi_host.activity_changed);
        let input_changed = self.midi.poll_health();
        changed |= input_changed;
        if input_changed {
            self.log_missing_midi_input();
        }
        // A replugged controller has dark LEDs, even if the output never looked disconnected.
        if input_changed && self.midi.active_port().is_some() {
            self.midi_host.feedback.invalidate();
        }
        if self.midi_host.out.poll_health() {
            if self.midi_host.out.wanted_port().is_some() && self.midi_host.out.port().is_none() {
                self.diagnostics_log.warn(
                    crate::diagnostics::LogCategory::Midi,
                    self.midi_host.out.status(),
                );
            }
            self.midi_host.feedback.invalidate();
            changed = true;
        }
        if self.midi.take_connection_lost() {
            self.diagnostics_log.warn(
                crate::diagnostics::LogCategory::Midi,
                "MIDI input connection lost.",
            );
            self.reset_midi_input_state();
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
            self.status = TextKey::MessageMidiLearnTimedOut.into();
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

    fn learn_options(&self) -> LearnOptions {
        self.midi_host.learn_options
    }

    /// Processes one incoming MIDI event through held releases, MIDI Learn (with 14-bit upgrade),
    /// explicit 14-bit CC assembly, soft-takeover pickup, and parameter/action dispatch.
    pub(crate) fn handle_midi_event(&mut self, event: MidiEvent, tx: &mut Tx) -> bool {
        let target = self.mapping.target_for_event(event);
        self.midi_host
            .note_activity(MidiActivity::from_event(event, target));

        // Before MIDI Learn, which would swallow or bind the release.
        let held_release = if self.midi_host.monitor.is_recording() {
            let target = self.mapping.target_for_event(event);
            Some((
                target,
                target.and_then(|target| self.midi_monitor_param_value(target)),
            ))
        } else {
            None
        };
        if self.release_held_midi(event) {
            if let Some((target, before)) = held_release {
                let after = target.and_then(|target| self.midi_monitor_param_value(target));
                self.record_midi_monitor(
                    MidiMonitorInput::Raw(event),
                    target.map(|target| target.canonical_key()),
                    before,
                    after,
                    false,
                );
            }
            return true;
        }

        // If a 14-bit LSB arrives right after learning an MSB CC, promote the binding to 14-bit.
        let pending_msb = self.learn.pending_msb();
        if self.learn_options().fourteen_bit
            && self.learn.try_upgrade_14bit(event, &mut self.mapping)
        {
            let saved = persist_default_mapping(&self.mapping);
            let upgraded = pending_msb.map(|msb| BindingKey {
                kind: BindingKind::Cc,
                number: msb.controller,
                channel: Some(msb.channel),
            });
            self.on_mapping_binding_changed(upgraded);
            self.status = match saved {
                Ok(()) => TextKey::MessageMidiBound14BitHighResolution.into(),
                Err(error) => say::MessageMidiBound14BitCouldNot {
                    error: reason(&error),
                }
                .say(),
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
            let options = self.learn_options();
            learn_mapping(&mut self.mapping, target, event, options);
            let name: Text = match target {
                LearnTarget::Param(id) => control_name(id),
                LearnTarget::Action(action) => action_label(action).into(),
            };
            let saved = persist_default_mapping(&self.mapping);
            self.learn.confirm(event, saved.is_ok());
            let new_key = self.mapping.binding_key_for_target(target);
            self.on_mapping_binding_changed(new_key);
            self.status = match saved {
                Ok(()) => say::MessageMidiBoundTo { name: &name }.say(),
                Err(error) => say::MessageMidiBoundToCouldNotSave {
                    name: &name,
                    error: reason(&error),
                }
                .say(),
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
                let input = MidiMonitorInput::Control14 {
                    channel,
                    controller,
                    value,
                };
                let probe = MidiEvent::Control {
                    channel,
                    controller,
                    value: (value >> 7) as u8,
                };
                let target = self.mapping.target_for_event(probe);
                self.midi_host.note_activity(MidiActivity {
                    value,
                    fourteen_bit: true,
                    ..MidiActivity::from_event(probe, target)
                });
                let Some(resolved) = self.mapping.resolve_14bit(
                    channel,
                    controller,
                    value,
                    &self.params,
                    Some(&mut self.midi_host.soft_takeover),
                    soft_takeover,
                ) else {
                    self.finish_midi_monitor(input, None, None);
                    return learned;
                };
                let before = self.midi_monitor_before(&resolved);
                if resolved.accepted()
                    && let Some(mapped) = resolved.mapped_param()
                {
                    self.apply_midi_override_for_param(mapped);
                }
                let dispatch = self.mapping.apply(&resolved, &self.params);
                self.finish_midi_monitor(input, Some(&resolved), before);
                match dispatch {
                    Dispatch::Handled => {
                        if resolved.mapped_param() == Some(ParamId::MIC_ENABLED) {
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
                if learned {
                    let target = self.mapping.target_for_event(raw);
                    self.midi_host
                        .note_activity(MidiActivity::from_event(raw, target));
                }
                let input = MidiMonitorInput::Raw(raw);
                let resolved = self.mapping.resolve(
                    raw,
                    &self.params,
                    Some(&mut self.midi_host.soft_takeover),
                    soft_takeover,
                );
                let before = resolved
                    .as_ref()
                    .and_then(|resolved| self.midi_monitor_before(resolved));
                if let Some(resolved) = &resolved
                    && resolved.accepted()
                    && let Some(mapped) = resolved.mapped_param()
                {
                    self.apply_midi_override_for_param(mapped);
                }
                if self.hold_with_midi(raw) {
                    self.finish_midi_monitor(input, resolved.as_ref(), before);
                    return true;
                }
                let Some(resolved) = resolved else {
                    self.finish_midi_monitor(input, None, None);
                    return learned;
                };
                let dispatch = self.mapping.apply(&resolved, &self.params);
                self.finish_midi_monitor(input, Some(&resolved), before);
                match dispatch {
                    Dispatch::Handled => {
                        if resolved.mapped_param() == Some(ParamId::MIC_ENABLED) {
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

    // ── MIDI monitor ─────────────────────────────────────────────────────────────────────

    fn midi_monitor_before(&self, resolved: &ResolvedDispatch) -> Option<f32> {
        if !self.midi_host.monitor.is_recording() {
            return None;
        }
        let target = self.mapping.resolved_target(resolved)?;
        self.midi_monitor_param_value(target)
    }

    /// The value a mapped parameter shows. A band gain is the gain that plays.
    fn midi_monitor_param_value(&self, target: LearnTarget) -> Option<f32> {
        let LearnTarget::Param(id) = target else {
            return None;
        };
        let value = match id.band_gain_slot() {
            Some((deck, band)) => self.params.effective_band_db(deck, band),
            None => self.params.get(id),
        };
        Some(if value.is_finite() { value } else { 0.0 })
    }

    fn midi_monitor_waiting(&self, resolved: &ResolvedDispatch) -> bool {
        if resolved.accepted() {
            return false;
        }
        match resolved.mapped_param() {
            Some(id) => {
                let hidden = matches!(id.band_gain_slot(), Some((_, 0)))
                    && self.params.isolator_mode() == IsolatorMode::Standard;
                !hidden
            }
            None => false,
        }
    }

    fn finish_midi_monitor(
        &mut self,
        input: MidiMonitorInput,
        resolved: Option<&ResolvedDispatch>,
        before: Option<f32>,
    ) {
        if !self.midi_host.monitor.is_recording() {
            return;
        }
        let target = resolved.and_then(|resolved| self.mapping.resolved_target(resolved));
        let after = target.and_then(|target| self.midi_monitor_param_value(target));
        let waiting = resolved.is_some_and(|resolved| self.midi_monitor_waiting(resolved));
        self.record_midi_monitor(
            input,
            target.map(|target| target.canonical_key()),
            before,
            after,
            waiting,
        );
    }

    fn record_midi_monitor(
        &mut self,
        input: MidiMonitorInput,
        target: Option<String>,
        before: Option<f32>,
        after: Option<f32>,
        waiting: bool,
    ) {
        let (source, value) = input.parts();
        self.midi_host.monitor.record(MidiMonitorEvent {
            number: 0,
            source,
            value,
            target,
            before,
            after,
            waiting,
        });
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

    pub(crate) fn ipc_midi_monitor(&mut self, params: MidiMonitorParams) -> MidiMonitorResult {
        self.midi_host.monitor.request(params.after)
    }

    pub(crate) fn ipc_midi_targets(&self) -> MidiTargetsResult {
        MidiTargetsResult {
            targets: self
                .mapping
                .bindings()
                .iter()
                .map(|binding| MidiTarget {
                    source: format_midi_control(binding.channel, binding.kind, binding.number),
                    target: binding.target().canonical_key(),
                    relative: binding.mode == BindingMode::Relative,
                })
                .collect(),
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
            self.reset_midi_input_state();
        }
        if let Some(ref output_raw) = params.output_port {
            let wanted = normalize_port_request(output_raw);
            self.settings.midi.output_port = wanted.map(str::to_owned);
            self.midi_host.switch_output(wanted);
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
        self.status = say::MessageMidiLearnArmedFor {
            control: target.canonical_key(),
        }
        .say();
        *changed = true;
        Ok(self.ipc_midi_learn_status())
    }

    pub(crate) fn ipc_midi_learn_cancel(&mut self, changed: &mut bool) -> MidiLearnStatusResult {
        self.learn.exit();
        self.status = TextKey::MessageMidiLearnCancelled.into();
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
        let new_key = self.mapping.binding_key_for_target(target);
        self.on_mapping_binding_changed(new_key);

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
        self.status = say::MessageMidiBoundTo {
            name: target.canonical_key(),
        }
        .say();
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
        self.status = say::MessageLoadedMidiPreset { name: &name }.say();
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
    use crate::{ParamId, State, Tx};
    use slktr_core::audio::dvs::DvsMode;
    use slktr_core::midi::output::MidiOutHub;
    use slktr_core::params::{IsolatorMode, band_fader_to_db};
    use slktr_ipc::protocol::{
        MidiLearnBindParams, MidiLearnStartParams, MidiMonitorParams, MidiPresetLoadParams,
        MidiRelativeEncoding, MidiSetParams,
    };

    #[test]
    fn midi_learn_presets_and_light_feedback_round_trip() {
        // Ipc midi set learn and preset load round trip.
        {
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

        // Learn options shape the new binding and survive a save.
        {
            let id = ParamId::ECHO_FEEDBACK;
            let learn = |state: &mut State| {
                assert!(state.learn.arm_with_timeout(id.into(), None));
                send(state, cc(1, 10, 64));
                let mut tx = Tx::default();
                state.handle_midi_event(cc(1, 42, 1), &mut tx);
            };

            let mut state = State::new();
            state.midi_host.learn_options.fourteen_bit = false;
            learn(&mut state);
            assert!(!state.mapping.is_14bit_cc(1, 10));

            state.midi_host.learn_options.relative = Some(RelativeEncoding::BinaryOffset);
            learn(&mut state);
            let saved = state.mapping.to_profile("saved");
            let loaded = MappingTable::from_profile(&saved).unwrap();
            let binding = loaded
                .bindings()
                .iter()
                .find(|binding| binding.target() == id.into())
                .unwrap();
            assert_eq!(binding.encoding, Some(RelativeEncoding::BinaryOffset));
            assert_eq!(binding.mode, BindingMode::Relative);
        }

        // A preset switch turns the old lights off first.
        {
            let mut state = State::new();
            state.midi_host.out = MidiOutHub::new_mock();
            let mut old = FeedbackEngine::new(state.mapping.leds().to_vec());
            let mut off = Vec::new();
            old.all_off(&mut off);
            assert!(!off.is_empty());
            state.sync_midi_feedback();
            state.midi_host.out.take_mock_sent();

            let profile = find_builtin_preset("Reloop RP-8000 MK2").unwrap();
            state.mapping = MappingTable::from_profile(&profile).unwrap();
            state.on_mapping_changed(None);
            assert_eq!(state.midi_host.out.take_mock_sent(), off);
            state.sync_midi_feedback();
            assert!(!state.midi_host.out.take_mock_sent().is_empty());

            // Changing the output port and quitting turn the lights off too.
            off.clear();
            state.midi_host.feedback.all_off(&mut off);
            let params = MidiSetParams {
                output_port: Some("Other".into()),
                feedback_enabled: Some(false),
                ..MidiSetParams::default()
            };
            state
                .ipc_midi_set(params, &mut false)
                .expect("switch output");
            assert!(state.midi_host.out.take_mock_sent().starts_with(&off));
            state.midi_host.out.set_enabled(true);
            state.midi_host.shutdown_outputs();
            assert_eq!(state.midi_host.out.take_mock_sent(), off);
        }

        // Dvs mode feedback drives mock midi out on state change.
        {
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

    fn cc(channel: u8, controller: u8, value: u8) -> MidiEvent {
        MidiEvent::Control {
            channel,
            controller,
            value,
        }
    }

    fn send(state: &mut State, event: MidiEvent) {
        let mut tx = Tx::default();
        assert!(state.handle_midi_event(event, &mut tx));
    }

    fn set_mid(state: &mut State, id: ParamId) {
        state.params.set(id, id.spec().denormalize(0.5));
    }

    #[test]
    fn pickup_never_jumps_a_control() {
        // Pickup gates autodj stop for faders crossfader and 14bit.
        {
            // 7-bit fader with PICKUP on: away from its value changes nothing and keeps AutoDJ.
            let mut state = State::new();
            state.settings.midi.soft_takeover = true;
            let fader = ParamId::DECK_A_ECHO_SEND; // built-in CC 16
            set_mid(&mut state, fader);
            state.autodj.config.auto_enabled = true;
            let before = state.params.get(fader);
            send(&mut state, cc(1, 16, 0));
            assert!(state.autodj.config.auto_enabled);
            assert_eq!(state.params.get(fader), before);
            send(&mut state, cc(1, 16, 100));
            assert!(!state.autodj.config.auto_enabled);
            let expected = fader.spec().denormalize(100.0 / 127.0);
            assert!((state.params.get(fader) - expected).abs() < 1.0e-4);

            // With PICKUP off the same movement stops AutoDJ at once.
            let mut state = State::new();
            state.settings.midi.soft_takeover = false;
            set_mid(&mut state, fader);
            state.autodj.config.auto_enabled = true;
            send(&mut state, cc(1, 16, 0));
            assert!(!state.autodj.config.auto_enabled);
            assert_eq!(state.params.get(fader), fader.spec().denormalize(0.0));

            // Crossfader with PICKUP on: only the accepted crossing takes over.
            let mut state = State::new();
            state.settings.midi.soft_takeover = true;
            state.params.set(ParamId::CROSSFADER, 0.0);
            state.autodj.config.auto_enabled = true;
            send(&mut state, cc(1, 1, 127));
            assert!(state.autodj.config.auto_enabled);
            assert_ne!(state.status.en(), "AUTO: MANUAL TAKEOVER");
            send(&mut state, cc(1, 1, 0));
            assert!(!state.autodj.config.auto_enabled);
            assert_eq!(state.status.en(), "AUTO: MANUAL TAKEOVER");
            assert_eq!(state.params.get(ParamId::CROSSFADER), -1.0);

            // Crossfader with PICKUP off.
            let mut state = State::new();
            state.settings.midi.soft_takeover = false;
            state.params.set(ParamId::CROSSFADER, 0.0);
            state.autodj.config.auto_enabled = true;
            send(&mut state, cc(1, 1, 127));
            assert!(!state.autodj.config.auto_enabled);
            assert_eq!(state.status.en(), "AUTO: MANUAL TAKEOVER");
            assert_eq!(state.params.get(ParamId::CROSSFADER), 1.0);

            // 14-bit control needs its own pickup before it stops AutoDJ.
            let mut state = State::new();
            state.settings.midi.soft_takeover = true;
            let id = ParamId::DECK_A_ECHO_SEND;
            state
                .mapping
                .learn_binding_ex(
                    id.into(),
                    cc(1, 10, 0),
                    BindingResolution::FourteenBit,
                    None,
                )
                .unwrap();
            set_mid(&mut state, id);
            state.autodj.config.auto_enabled = true;
            let before = state.params.get(id);
            send(&mut state, cc(1, 10, 0));
            assert!(state.autodj.config.auto_enabled);
            assert_eq!(state.params.get(id), before);
            send(&mut state, cc(1, 10, 127));
            assert!(!state.autodj.config.auto_enabled);
            let expected = id.spec().denormalize((127_u16 << 7) as f32 / 16_383.0);
            assert!((state.params.get(id) - expected).abs() < 1.0e-4);

            // 14-bit control with PICKUP off stops AutoDJ at once.
            let mut state = State::new();
            state.settings.midi.soft_takeover = false;
            state
                .mapping
                .learn_binding_ex(
                    id.into(),
                    cc(1, 10, 0),
                    BindingResolution::FourteenBit,
                    None,
                )
                .unwrap();
            set_mid(&mut state, id);
            state.autodj.config.auto_enabled = true;
            send(&mut state, cc(1, 10, 0));
            assert!(!state.autodj.config.auto_enabled);
            assert_eq!(state.params.get(id), id.spec().denormalize(0.0));

            // A hidden SUB gain in Standard mode is ignored and must not stop AutoDJ.
            let mut state = State::new();
            state.settings.midi.soft_takeover = false;
            state.set_isolator_mode(IsolatorMode::Standard);
            let sub = ParamId::BAND_GAIN[0];
            state.params.set(sub, 0.0);
            state.autodj.config.auto_enabled = true;
            send(&mut state, cc(1, 19, 100));
            assert!(state.autodj.config.auto_enabled);
            assert_eq!(state.params.get(sub), 0.0);
        }

        // Pickup resets for changed controls and keeps unrelated pickups.
        {
            // Isolator mode change forgets every band gain but keeps unrelated pickup.
            let mut state = State::new();
            state.settings.midi.soft_takeover = true;
            let band = ParamId::BAND_GAIN[1]; // built-in CC 23
            state.params.set(
                band,
                band_fader_to_db(0.5, IsolatorMode::SoundSystem.cap_db()),
            );
            let other = ParamId::DECK_A_ECHO_SEND; // built-in CC 16
            set_mid(&mut state, other);
            send(&mut state, cc(1, 23, 64));
            send(&mut state, cc(1, 16, 64));
            state.set_isolator_mode(IsolatorMode::Club);
            let band_before = state.params.get(band);
            send(&mut state, cc(1, 23, 0));
            assert_eq!(state.params.get(band), band_before);
            send(&mut state, cc(1, 23, 127));
            assert!((state.params.get(band) - 6.0).abs() < 1.0e-4);
            send(&mut state, cc(1, 16, 0));
            assert_eq!(state.params.get(other), other.spec().denormalize(0.0));

            // Preset load forgets all pickups.
            let mut state = State::new();
            state.settings.midi.soft_takeover = true;
            set_mid(&mut state, other);
            send(&mut state, cc(1, 16, 64));
            let before = state.params.get(other);
            let mut changed = false;
            state
                .ipc_midi_preset_load(
                    MidiPresetLoadParams {
                        name: "8-Fader Console".into(),
                    },
                    &mut changed,
                )
                .expect("load built-in profile");
            send(&mut state, cc(1, 16, 0));
            assert_eq!(state.params.get(other), before);
            send(&mut state, cc(1, 16, 100));
            assert!(
                (state.params.get(other) - other.spec().denormalize(100.0 / 127.0)).abs() < 1.0e-4
            );

            // Learning the same control again clears its pickup but keeps an unrelated pickup.
            let learned = ParamId::ECHO_FEEDBACK; // built-in CC 21
            set_mid(&mut state, learned);
            send(&mut state, cc(1, 16, 64)); // unrelated picked up again
            send(&mut state, cc(1, 21, 64)); // learned target picked up
            assert!(state.learn.arm_with_timeout(learned.into(), None));
            send(&mut state, cc(1, 21, 0)); // re-learn same address, far value
            let learned_before = state.params.get(learned);
            assert!(
                (learned_before - learned.spec().denormalize(64.0 / 127.0)).abs() < 1.0e-4,
                "re-learned binding must start without pickup"
            );
            send(&mut state, cc(1, 16, 0));
            assert_eq!(state.params.get(other), other.spec().denormalize(0.0));

            // A new IPC bind replaces the target's binding with a fresh pickup.
            let mut state = State::new();
            state.settings.midi.soft_takeover = true;
            let bound = ParamId::DECK_B_ECHO_SEND; // built-in CC 24
            set_mid(&mut state, bound);
            send(&mut state, cc(1, 24, 64));
            let bound_before = state.params.get(bound);
            state
                .ipc_midi_learn_bind(
                    MidiLearnBindParams {
                        target: "param:deck_b_echo_send".into(),
                        channel: Some(1),
                        cc: Some(70),
                        note: None,
                        pitch_bend: None,
                        fourteen_bit: None,
                        relative: None,
                        sensitivity: None,
                        invert: None,
                    },
                    &mut changed,
                )
                .expect("rebind should succeed");
            send(&mut state, cc(1, 70, 0));
            assert_eq!(state.params.get(bound), bound_before);

            // Reconnect and port changes forget all pickups; crossing works again.
            let mut state = State::new();
            state.settings.midi.soft_takeover = true;
            set_mid(&mut state, other);
            send(&mut state, cc(1, 16, 64));
            let before = state.params.get(other);
            state.reset_midi_input_state();
            send(&mut state, cc(1, 16, 0));
            assert_eq!(state.params.get(other), before);
            send(&mut state, cc(1, 16, 100));
            assert!(
                (state.params.get(other) - other.spec().denormalize(100.0 / 127.0)).abs() < 1.0e-4
            );

            // A 14-bit upgrade of the just-learned control clears its pickup.
            let mut state = State::new();
            state.settings.midi.soft_takeover = true;
            let learned = ParamId::ECHO_FEEDBACK;
            set_mid(&mut state, learned);
            assert!(state.learn.arm_with_timeout(learned.into(), None));
            send(&mut state, cc(1, 10, 64)); // learn CC 10; target picks up near 0.5
            let picked = state.params.get(learned);
            send(&mut state, cc(1, 42, 1)); // LSB within the pair window upgrades to 14-bit
            assert!(state.mapping.is_14bit_cc(1, 10));
            send(&mut state, cc(1, 10, 0)); // far from picked value: must wait for pickup
            assert_eq!(state.params.get(learned), picked);
            send(&mut state, cc(1, 10, 127)); // crosses picked value: applies
            assert_ne!(state.params.get(learned), picked);
        }
    }

    #[test]
    fn midi_monitor_reports_without_changing_behaviour() {
        // Midi monitor is off until asked and keeps numbers rising.
        {
            let mut state = State::new();
            send(&mut state, cc(1, 16, 100));
            let first = state.ipc_midi_monitor(MidiMonitorParams { after: None });
            assert_eq!(first.latest, 0);
            assert_eq!(first.missed, 0);
            assert!(first.events.is_empty());

            send(&mut state, cc(1, 16, 100));
            let events = state.ipc_midi_monitor(MidiMonitorParams { after: Some(0) });
            assert_eq!(events.latest, 1);
            assert_eq!(events.events.len(), 1);
            assert_eq!(events.events[0].number, 1);

            // The window ran out: the next call starts again with no events.
            state.midi_host.monitor.recording_until = None;
            send(&mut state, cc(1, 16, 80));
            let resumed = state.ipc_midi_monitor(MidiMonitorParams { after: Some(0) });
            assert_eq!(resumed.latest, 1);
            assert!(resumed.events.is_empty());
            send(&mut state, cc(1, 16, 60));
            let next = state.ipc_midi_monitor(MidiMonitorParams { after: Some(1) });
            assert_eq!(next.latest, 2);
            assert_eq!(next.events.len(), 1);
            assert_eq!(next.events[0].number, 2);

            // A number from another app run is ahead of this one.
            let ahead = state.ipc_midi_monitor(MidiMonitorParams { after: Some(99) });
            assert_eq!(ahead.latest, 2);
            assert!(ahead.events.is_empty());
        }

        // Midi monitor reports fader before after and target.
        {
            let mut state = State::new();
            state.params.set(ParamId::DECK_B_FADER, -60.0);
            let _ = state.ipc_midi_monitor(MidiMonitorParams { after: None });
            send(&mut state, cc(1, 2, 127));
            let result = state.ipc_midi_monitor(MidiMonitorParams { after: Some(0) });
            assert_eq!(result.latest, 1);
            let event = &result.events[0];
            assert_eq!(event.source, "ch1:cc2");
            assert_eq!(event.value, 127);
            assert_eq!(event.target.as_deref(), Some("param:deck_b_fader"));
            assert_eq!(event.before, Some(-60.0));
            assert_eq!(event.after, Some(state.params.get(ParamId::DECK_B_FADER)));
            assert!(event.after.unwrap() > -60.0);
            assert!(!event.waiting);
        }

        // Midi monitor reports playing band gain and ignores hidden bands.
        {
            let mut state = State::new();
            state.set_isolator_mode(IsolatorMode::Standard);
            state.params.set(ParamId::BAND_GAINS[0][1], 10.0);
            let _ = state.ipc_midi_monitor(MidiMonitorParams { after: None });
            send(&mut state, cc(1, 23, 64));
            let result = state.ipc_midi_monitor(MidiMonitorParams { after: Some(0) });
            let event = &result.events[0];
            assert_eq!(event.before, Some(6.0));
            assert_eq!(event.after, Some(state.params.effective_band_db(0, 1)));
            assert!(!event.waiting);

            // A hidden SUB gain in Standard mode is ignored, not waiting for pickup.
            state.params.set(ParamId::BAND_GAIN[0], 0.0);
            let low = state.params.effective_band_db(0, 0);
            send(&mut state, cc(1, 19, 100));
            let result = state.ipc_midi_monitor(MidiMonitorParams { after: Some(1) });
            let event = &result.events[0];
            assert_eq!(event.target.as_deref(), Some("param:sub_gain"));
            assert_eq!(event.before, Some(low));
            assert_eq!(event.after, Some(low));
            assert!(!event.waiting);
            assert_eq!(state.params.get(ParamId::BAND_GAIN[0]), 0.0);
        }

        // Midi monitor reports pickup waiting without changing the value.
        {
            let mut state = State::new();
            state.settings.midi.soft_takeover = true;
            let fader = ParamId::DECK_A_ECHO_SEND; // built-in CC 16
            set_mid(&mut state, fader);
            let before = state.params.get(fader);
            let _ = state.ipc_midi_monitor(MidiMonitorParams { after: None });
            send(&mut state, cc(1, 16, 0));
            let waiting = state.ipc_midi_monitor(MidiMonitorParams { after: Some(0) });
            let event = &waiting.events[0];
            assert!(event.waiting);
            assert_eq!(event.before, Some(before));
            assert_eq!(event.after, Some(before));
            assert_eq!(event.target.as_deref(), Some("param:deck_a_echo_send"));
            assert_eq!(state.params.get(fader), before);

            send(&mut state, cc(1, 16, 100));
            let applied = state.ipc_midi_monitor(MidiMonitorParams { after: Some(1) });
            let event = &applied.events[0];
            assert!(!event.waiting);
            assert_eq!(event.before, Some(before));
            assert_eq!(event.after, Some(state.params.get(fader)));
            assert_ne!(event.after, Some(before));
        }

        // Midi monitor does not change what messages do.
        {
            #[allow(clippy::type_complexity)]
            fn run(record: bool) -> (Vec<(ParamId, f32)>, Vec<bool>, bool, Option<BindingKey>) {
                let mut state = State::new();
                state.settings.midi.soft_takeover = true;
                state.set_isolator_mode(IsolatorMode::Standard);
                state.params.set(ParamId::DECK_B_FADER, -40.0);
                let mut tx = Tx::default();
                let events = [
                    cc(1, 2, 100),
                    cc(1, 16, 0),
                    cc(1, 16, 64),
                    cc(1, 23, 127),
                    MidiEvent::Note {
                        channel: 1,
                        note: 37,
                        velocity: 127,
                    },
                    MidiEvent::Note {
                        channel: 1,
                        note: 29,
                        velocity: 127,
                    },
                    MidiEvent::Note {
                        channel: 1,
                        note: 29,
                        velocity: 0,
                    },
                    cc(1, 1, 12),
                ];
                if record {
                    let _ = state.ipc_midi_monitor(MidiMonitorParams { after: None });
                }
                let mut results = Vec::new();
                for event in events {
                    results.push(state.handle_midi_event(event, &mut tx));
                    if record {
                        let _ = state.ipc_midi_monitor(MidiMonitorParams { after: Some(0) });
                    }
                }
                let armed = state
                    .learn
                    .arm_with_timeout(ParamId::DECK_A_ECHO_SEND.into(), None);
                results.push(state.handle_midi_event(cc(1, 40, 50), &mut tx));
                let bound = state
                    .mapping
                    .binding_key_for_target(ParamId::DECK_A_ECHO_SEND.into());
                (state.params.snapshot(), results, armed, bound)
            }
            assert_eq!(run(true), run(false));
        }

        // Midi monitor ring overflow counts missed entries.
        {
            let mut state = State::new();
            let start = state.ipc_midi_monitor(MidiMonitorParams { after: None });
            assert_eq!(start.latest, 0);
            let mut tx = Tx::default();
            for i in 0..300u32 {
                let value = (i % 128) as u8;
                assert!(state.handle_midi_event(cc(1, 2, value), &mut tx));
            }
            let result = state.ipc_midi_monitor(MidiMonitorParams { after: Some(0) });
            assert_eq!(result.latest, 300);
            assert_eq!(result.events.len(), 256);
            assert_eq!(result.missed, 44);
            assert_eq!(result.events.first().unwrap().number, 45);
            assert_eq!(result.events.last().unwrap().number, 300);
            assert!(serde_json::to_vec(&result).unwrap().len() < slktr_ipc::MAX_FRAME_BYTES / 2);

            let rest = state.ipc_midi_monitor(MidiMonitorParams { after: Some(300) });
            assert_eq!(rest.latest, 300);
            assert_eq!(rest.missed, 0);
            assert!(rest.events.is_empty());
        }
    }
}
