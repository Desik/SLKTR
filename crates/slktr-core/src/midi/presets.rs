//! Starter controller profiles, and the naming rule for profiles that users save.

use crate::audio::dvs::DvsMode;
use crate::midi::feedback::{LedRule, LedStateSource};
use crate::midi::mapping::{
    BindingKind, BindingMode, BindingResolution, BindingSpec, BindingUnity, MappingProfile,
    MidiAction, RelativeEncoding, action_spec, akai_profile, note_led, param_spec,
};
use crate::params::ParamId;

const PRESET_NAME_MAX: usize = 64;

const DVS_MODES: [DvsMode; 4] = [DvsMode::Int, DvsMode::Abs, DvsMode::Rel, DvsMode::Thru];

/// Checks a name that becomes a file name. The allowed characters rule out paths.
pub fn validate_preset_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > PRESET_NAME_MAX {
        return Err(format!(
            "MIDI preset name must have 1 to {PRESET_NAME_MAX} characters"
        ));
    }
    if name.starts_with(' ') || name.ends_with(' ') {
        return Err("MIDI preset name must not start or end with a space".to_owned());
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-'))
    {
        return Err(
            "MIDI preset name can only use letters A-Z, digits, spaces, _ and -".to_owned(),
        );
    }
    // Windows treats these as devices, even with a file extension.
    let lower = name.to_ascii_lowercase();
    let numbered_port = (lower.starts_with("com") || lower.starts_with("lpt"))
        && lower.len() == 4
        && lower.as_bytes()[3].is_ascii_digit();
    if numbered_port || matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") {
        return Err(format!("{name:?} is a reserved name on Windows"));
    }
    Ok(())
}

pub fn builtin_presets() -> Vec<MappingProfile> {
    vec![akai_profile(), rp8000_profile(), generic_profile()]
}

pub fn find_builtin_preset(name: &str) -> Option<MappingProfile> {
    builtin_presets()
        .into_iter()
        .find(|preset| preset.name.eq_ignore_ascii_case(name))
}

/// Collects one MIDI channel's bindings and lights.
struct Section<'a> {
    channel: u8,
    bindings: &'a mut Vec<BindingSpec>,
    leds: &'a mut Vec<LedRule>,
}

impl Section<'_> {
    fn bind(&mut self, spec: BindingSpec) {
        self.bindings.push(BindingSpec {
            channel: Some(self.channel),
            ..spec
        });
    }

    fn fader(&mut self, cc: u8, id: ParamId) {
        self.bind(param_spec(BindingKind::Cc, cc, BindingMode::Absolute, id));
    }

    /// A rotary band control on the 12 o'clock knob curve: 0.5 travel is 0 dB.
    fn band_knob(&mut self, cc: u8, id: ParamId) {
        self.bind(BindingSpec {
            unity: Some(BindingUnity::Centre),
            ..param_spec(BindingKind::Cc, cc, BindingMode::Absolute, id)
        });
    }

    /// A fader on CC `msb_cc` and `msb_cc + 32`.
    fn fader_14bit(&mut self, msb_cc: u8, id: ParamId) {
        self.bind(BindingSpec {
            resolution: BindingResolution::FourteenBit,
            ..param_spec(BindingKind::Cc, msb_cc, BindingMode::Absolute, id)
        });
    }

    /// An endless encoder that steps through the crate: up is next, down is previous.
    fn browse_encoder(&mut self, cc: u8) {
        self.bind(BindingSpec {
            encoding: Some(RelativeEncoding::TwosComplement),
            action: Some(MidiAction::CrateNext),
            ..BindingSpec::new(BindingKind::Cc, cc, BindingMode::Relative)
        });
    }

    fn button(&mut self, note: u8, action: MidiAction) {
        self.bind(action_spec(note, action));
    }

    fn toggle(&mut self, note: u8, id: ParamId) {
        self.bind(param_spec(BindingKind::Note, note, BindingMode::Toggle, id));
    }

    fn led(&mut self, note: u8, source: LedStateSource) {
        self.leds.push(note_led(self.channel, note, source));
    }

    /// Eight pads from `first_note`: hot cues 1–4, then DVS modes INT, ABS, REL and THRU.
    fn cue_and_dvs_pads(&mut self, first_note: u8, deck: usize) {
        for slot in 0..4 {
            let note = first_note + slot as u8;
            self.button(note, MidiAction::HotCue { deck, slot });
            self.led(note, LedStateSource::DeckHotCue { deck, slot });
        }
        for (note, mode) in (first_note + 4..).zip(DVS_MODES) {
            self.button(note, MidiAction::DeckDvsMode { deck, mode });
            self.led(note, LedStateSource::DeckDvsMode { deck, mode });
        }
    }

    fn play_cue_loop(&mut self, [play, cue, loop_]: [u8; 3], deck: usize) {
        self.button(play, MidiAction::DeckPlayPause(deck));
        self.led(play, LedStateSource::DeckPlay(deck));
        self.button(cue, MidiAction::DeckCue(deck));
        self.led(cue, LedStateSource::DeckCue(deck));
        self.toggle(loop_, ParamId::DECK_LOOPS[deck]);
        self.led(loop_, LedStateSource::DeckLoop(deck));
    }
}

/// A pair of turntables, deck A on MIDI channel 1 and deck B on channel 2.
///
/// The note and CC numbers were checked on the real controller.
fn rp8000_profile() -> MappingProfile {
    let (mut bindings, mut leds) = (Vec::new(), Vec::new());
    for deck in 0..2 {
        let mut section = Section {
            channel: deck as u8 + 1,
            bindings: &mut bindings,
            leds: &mut leds,
        };
        section.fader_14bit(0, ParamId::DECK_PITCHES[deck]);
        section.browse_encoder(64);
        section.button(65, MidiAction::CrateLoadSelected);
        section.cue_and_dvs_pads(0, deck);
        section.play_cue_loop([11, 12, 13], deck);
    }
    MappingProfile {
        name: "Reloop RP-8000 MK2".to_owned(),
        description: Some(
            "Two turntables: deck A on MIDI channel 1, deck B on channel 2. Pads 1-4 are hot \
             cues, pads 5-8 select INT, ABS, REL and THRU. Use MIDI Learn for any control that \
             does not respond."
                .to_owned(),
        ),
        bindings,
        leds,
        ..MappingProfile::default()
    }
}

/// Deck A on MIDI channel 1, deck B on channel 2 and the mixer on channel 7.
fn generic_profile() -> MappingProfile {
    let (mut bindings, mut leds) = (Vec::new(), Vec::new());
    for deck in 0..2 {
        let mut section = Section {
            channel: deck as u8 + 1,
            bindings: &mut bindings,
            leds: &mut leds,
        };
        section.fader_14bit(0, ParamId::DECK_PITCHES[deck]);
        // Knobs from top to bottom: tops, mids, bass, sub.
        for (cc, band) in [(7, 3), (11, 2), (15, 1), (23, 0)] {
            section.band_knob(cc, ParamId::BAND_GAINS[deck][band]);
        }
        section.fader(19, ParamId::DECK_FADERS[deck]);
        section.fader(24, ParamId::DECK_ECHO_SENDS[deck]);
        section.fader(25, ParamId::DECK_REVERB_SENDS[deck]);

        section.cue_and_dvs_pads(0, deck);
        section.play_cue_loop([11, 12, 13], deck);
        section.toggle(14, ParamId::DECK_SYNCS[deck]);
        section.led(14, LedStateSource::DeckSync(deck));
        section.toggle(15, ParamId::DECK_KEY_LOCKS[deck]);
        section.led(15, LedStateSource::DeckKeyLock(deck));
        section.toggle(16, ParamId::DECK_MONITOR_CUES[deck]);
        section.led(16, LedStateSource::DeckHeadphoneCue(deck));
        // No LED: feedback has no FX HOLD state, and the echo send level is not the paddle.
        section.button(17, MidiAction::DeckFxHold(deck));
    }

    let mut mixer = Section {
        channel: 7,
        bindings: &mut bindings,
        leds: &mut leds,
    };
    mixer.bind(BindingSpec {
        deadzone: 0.02,
        ..param_spec(
            BindingKind::Cc,
            31,
            BindingMode::Absolute,
            ParamId::CROSSFADER,
        )
    });
    mixer.fader(8, ParamId::MASTER_GAIN);
    mixer.fader(12, ParamId::CUE_MIX);
    mixer.fader(13, ParamId::PHONES_LEVEL);
    mixer.browse_encoder(64);
    mixer.button(65, MidiAction::CrateLoadSelected);
    mixer.button(66, MidiAction::CrateToggle);
    mixer.toggle(20, ParamId::FILTER_ENABLED);
    mixer.led(20, LedStateSource::FilterEnabled);
    mixer.button(21, MidiAction::ToggleRecord);
    mixer.led(21, LedStateSource::Recording);
    mixer.toggle(22, ParamId::MIC_ENABLED);
    mixer.led(22, LedStateSource::MicEnabled);
    mixer.button(23, MidiAction::GlobalStop);

    MappingProfile {
        name: "Generic 2-Deck Controller".to_owned(),
        description: Some(
            "Two-deck DJ controller: deck A on MIDI channel 1, deck B on channel 2, mixer on \
             channel 7. Use MIDI Learn for any control that does not respond."
                .to_owned(),
        ),
        bindings,
        leds,
        ..MappingProfile::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::MidiEvent;
    use crate::midi::mapping::{
        DeckGainRole, Dispatch, LearnTarget, MAPPING_SCHEMA_VERSION, MappingTable, ParamLaw,
    };
    use crate::params::ParamStore;

    #[test]
    fn starter_presets_load_round_trip_and_keep_their_layouts() {
        {
            // Starter presets load without losing bindings and round trip as v3.
            let presets = builtin_presets();
            assert_eq!(presets.len(), 3);
            for preset in presets {
                validate_preset_name(&preset.name).unwrap();
                assert_eq!(preset.schema_version, MAPPING_SCHEMA_VERSION);
                assert!(!preset.leds.is_empty());
                for led in &preset.leds {
                    assert!((1..=16).contains(&led.channel), "{}", preset.name);
                }

                // A shorter table means a bad key or mode, or two uses of one control.
                let table = MappingTable::from_profile(&preset).unwrap();
                assert_eq!(table.bindings().len(), preset.bindings.len());
                for binding in table.bindings() {
                    if binding.kind == BindingKind::Cc && binding.number >= 32 {
                        let channel = binding.channel.unwrap_or(1);
                        assert!(
                            !table.is_14bit_cc(channel, binding.number - 32),
                            "{}: CC {} is hidden by a 14-bit pair",
                            preset.name,
                            binding.number
                        );
                    }
                }

                let json = serde_json::to_value(&preset).unwrap();
                let parsed: MappingProfile = serde_json::from_value(json.clone()).unwrap();
                assert_eq!(serde_json::to_value(&parsed).unwrap(), json);
                assert_eq!(
                    find_builtin_preset(&preset.name.to_uppercase())
                        .unwrap()
                        .name,
                    preset.name
                );
            }
            assert!(find_builtin_preset("missing").is_none());
        }
        {
            // Deck presets keep the decks apart.
            for name in ["Reloop RP-8000 MK2", "Generic 2-Deck Controller"] {
                let table =
                    MappingTable::from_profile(&find_builtin_preset(name).unwrap()).unwrap();
                let params = ParamStore::new();
                for deck in 0..2 {
                    let channel = deck as u8 + 1;
                    table.dispatch_14bit(channel, 0, 16_383, &params, None, false);
                    assert_eq!(params.get(ParamId::DECK_PITCHES[deck]), 12.0);
                    table.dispatch_14bit(channel, 0, 8_192, &params, None, false);
                    assert_eq!(params.get(ParamId::DECK_PITCHES[deck]), 0.0);
                    let pad = MidiEvent::Note {
                        channel,
                        note: 6,
                        velocity: 127,
                    };
                    assert_eq!(
                        table.dispatch(pad, &params),
                        Dispatch::Action(MidiAction::DeckDvsMode {
                            deck,
                            mode: DvsMode::Rel
                        })
                    );
                }
            }
        }
        {
            // Generic preset uses channel faders knob bands and no trim.
            let profile = find_builtin_preset("Generic 2-Deck Controller").unwrap();
            assert_eq!(profile.deck_gain_role, Some(DeckGainRole::Trim));
            let table = MappingTable::from_profile(&profile).unwrap();
            let params = ParamStore::new();
            for deck in 0..2 {
                let channel = deck as u8 + 1;
                let control = |controller, value| MidiEvent::Control {
                    channel,
                    controller,
                    value,
                };
                assert_eq!(
                    table.mapped_param(control(19, 64)),
                    Some(ParamId::DECK_FADERS[deck])
                );
                table.dispatch(control(19, 127), &params);
                assert_eq!(params.get(ParamId::DECK_FADERS[deck]), 0.0);
                table.dispatch(control(19, 0), &params);
                assert_eq!(params.get(ParamId::DECK_FADERS[deck]), -60.0);

                for (cc, band) in [(7, 3), (11, 2), (15, 1), (23, 0)] {
                    let id = ParamId::BAND_GAINS[deck][band];
                    assert_eq!(table.mapped_param(control(cc, 64)), Some(id));
                    let spec = profile
                        .bindings
                        .iter()
                        .find(|spec| {
                            spec.channel == Some(channel)
                                && spec.kind == BindingKind::Cc
                                && spec.number == cc
                        })
                        .unwrap();
                    assert_eq!(spec.unity, Some(BindingUnity::Centre));
                    assert_eq!(spec.law, Some(ParamLaw::Fader));
                    table.dispatch(control(cc, 64), &params);
                    assert_eq!(params.get(id), 0.0, "deck {deck} CC {cc} centre");
                    table.dispatch(control(cc, 127), &params);
                    assert_eq!(params.get(id), 12.0);
                    table.dispatch(control(cc, 0), &params);
                    assert_eq!(params.get(id), -60.0);
                }
            }
            // No trim control was added to the starter preset.
            assert!(table.bindings().iter().all(|binding| {
            !matches!(binding.target(), LearnTarget::Param(id) if ParamId::DECK_GAINS.contains(&id))
        }));

            // A copy saved by 0.2.1 still migrates to the same mapping.
            let mut old = profile.clone();
            old.deck_gain_role = None;
            for binding in &mut old.bindings {
                binding.unity = None;
            }
            for deck in 0..2 {
                let fader_key = ParamId::DECK_FADERS[deck].key();
                let gain_key = ParamId::DECK_GAINS[deck].key();
                for binding in &mut old.bindings {
                    if binding.param.as_deref() == Some(fader_key.as_str()) {
                        binding.param = Some(gain_key.clone());
                        binding.law = Some(ParamLaw::Fader);
                    }
                }
            }
            let old_json = serde_json::to_string(&old).unwrap();
            assert!(!old_json.contains("deck_gain_role"));
            assert!(!old_json.contains("\"unity\""));
            let old_profile: MappingProfile = serde_json::from_str(&old_json).unwrap();
            assert!(old_profile.deck_gain_role.is_none());
            let migrated = MappingTable::from_profile(&old_profile).unwrap();
            let expected = MappingTable::from_profile(&profile).unwrap();
            assert_eq!(
                serde_json::to_value(migrated.to_profile("checked")).unwrap(),
                serde_json::to_value(expected.to_profile("checked")).unwrap()
            );
        }
        {
            // Eight fader console keeps the physical fader law.
            let profile = find_builtin_preset("8-Fader Console").unwrap();
            assert!(profile.bindings.iter().all(|spec| spec.unity.is_none()));
            let deck_fader = profile
                .bindings
                .iter()
                .find(|spec| spec.kind == BindingKind::Cc && spec.number == 2)
                .unwrap();
            assert_eq!(deck_fader.law, Some(ParamLaw::Fader));
            let table = MappingTable::from_profile(&profile).unwrap();
            let params = ParamStore::new();
            // Deck B channel fader (CC 2) uses the physical channel fader law (0 dB at top).
            let deck_top = MidiEvent::Control {
                channel: 1,
                controller: 2,
                value: 127,
            };
            assert_eq!(table.mapped_param(deck_top), Some(ParamId::DECK_B_FADER));
            table.dispatch(deck_top, &params);
            assert_eq!(params.get(ParamId::DECK_B_FADER), 0.0);
            // Band gain fader (CC 23) uses the physical vertical fader law (0 dB near 72% / CC 91).
            let band_unity = MidiEvent::Control {
                channel: 1,
                controller: 23,
                value: 91,
            };
            assert_eq!(table.mapped_param(band_unity), Some(ParamId::BAND_GAIN[1]));
            table.dispatch(band_unity, &params);
            assert!(
                params.get(ParamId::BAND_GAIN[1]).abs() < 0.5,
                "0 dB sits near CC 91"
            );
        }
        {
            // Generic preset centres its knobs and uses both deck faders.
            let profile = find_builtin_preset("Generic 2-Deck Controller").unwrap();
            for deck in 0..2 {
                let spec = |id: ParamId| {
                    profile
                        .bindings
                        .iter()
                        .find(|spec| spec.param.as_deref() == Some(id.key().as_str()))
                        .unwrap()
                };
                for id in ParamId::BAND_GAINS[deck] {
                    assert_eq!(spec(id).unity, Some(BindingUnity::Centre));
                }
                assert_eq!(spec(ParamId::DECK_FADERS[deck]).unity, None);
            }
        }
    }

    #[test]
    fn preset_names_cannot_leave_the_preset_folder() {
        for good in ["A", "My Rig_2 - club", &"x".repeat(64)] {
            validate_preset_name(good).unwrap();
        }
        for bad in [
            "",
            " a",
            "a ",
            "..",
            "a/b",
            "a\\b",
            "C:x",
            "a.json",
            "é",
            "a\n",
            "nul",
            "COM1",
            &"x".repeat(65),
        ] {
            assert!(validate_preset_name(bad).is_err(), "{bad:?}");
        }
    }
}
