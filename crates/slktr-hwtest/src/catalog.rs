//! The tests. This is their only source: the terminal, MCP and the documentation all read it.

use crate::model::{Action, Audience, Check, Group, Need, Step, StepKind, TestDef, YesNo};
use slktr_ipc::protocol::{DeckId, DvsMode, IsolatorMode};

pub static TESTS: &[TestDef] = &[
    TestDef {
        id: "A1",
        group: Group::Audio,
        audience: Audience::Windows,
        title: "Sound dropouts",
        summary: "Checks that ten minutes of playback has no new dropouts, then tries a small sound buffer to see the dropout count rise.",
        added_in: "0.2.2 Phase 1",
        minutes: 14,
        needs: &[Need::AsioOutput],
        steps: &[
            Step {
                text: "Choose your ASIO driver in the audio window (AUDIO I/O & CHANNEL MATRIX in the menu).",
                expected: "The ASIO driver is chosen.",
                kind: StepKind::Do,
                help: &[
                    "Open the menu and choose AUDIO I/O & CHANNEL MATRIX.",
                    "Choose your ASIO driver by its name.",
                    "Click APPLY.",
                ],
            },
            Step {
                text: "Play a track on Deck A.",
                expected: "Deck A is playing.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    "Load a track on Deck A and press PLAY.",
                    "Check that the track is not paused.",
                    "Stop waiting if the track does not play.",
                ],
            },
            Step {
                text: "Leave the track playing for ten minutes. Do not use the computer for anything heavy.",
                expected: "No new dropouts are counted in ten minutes.",
                kind: StepKind::Check(Check::NoNewDropouts { minutes: 10 }),
                help: &[
                    "Keep Deck A playing the whole time.",
                    "Start this step again if the deck stops.",
                    "Stop waiting if you need to change something.",
                ],
            },
            Step {
                text: "Pause Deck A. SLKTR cannot change the sound buffer while a deck plays.",
                expected: "Deck A is paused.",
                kind: StepKind::Do,
                help: &[
                    "Click PLAY on Deck A so it stops.",
                    "Set a LIVE deck to FILE.",
                ],
            },
            Step {
                text: "SLKTR will set the smallest sound buffer your interface supports. It puts your normal buffer back at the end of the test.",
                expected: "SLKTR sets a small sound buffer, with your agreement.",
                kind: StepKind::Change(Action::SmallBuffer),
                help: &[
                    "Say yes only when nobody else is listening.",
                    "Pause both decks first.",
                    "Check the sound buffer size in the audio window.",
                ],
            },
            Step {
                text: "Play Deck A again. Then keep the computer busy until you hear a dropout or a gap. For example, start a video export.",
                expected: "The dropout count rises when you hear a dropout.",
                kind: StepKind::Check(Check::NewDropouts),
                help: &[
                    "Keep Deck A playing.",
                    "Start a video export or another heavy program.",
                    "Stop waiting if the count does not rise.",
                ],
            },
            Step {
                text: "Think back to the last step.",
                expected: "You heard a dropout.",
                kind: StepKind::Ask {
                    question: "Did you hear a dropout?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Listen on speakers you can hear well.",
                    "Turn the speakers up a little before you start.",
                    "Try again if you are not sure.",
                ],
            },
            Step {
                text: "Pause Deck A again. SLKTR cannot change the sound buffer while a deck plays.",
                expected: "Deck A is paused.",
                kind: StepKind::Do,
                help: &[
                    "Click PLAY on Deck A so it stops.",
                    "Set a LIVE deck to FILE.",
                ],
            },
            Step {
                text: "SLKTR will put your normal sound buffer back.",
                expected: "Your normal sound buffer is back.",
                kind: StepKind::Change(Action::NormalBuffer),
                help: &[
                    "Say yes so your normal buffer returns.",
                    "Check the sound buffer size in the audio window.",
                    "If it says no, put your buffer back in the audio window.",
                ],
            },
        ],
    },
    TestDef {
        id: "A2",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: "Headphones with the volume down",
        summary: "Checks that headphones still play a deck whose volume fader is at the bottom, while the speakers stay silent.",
        added_in: "0.2.2 Phase 1",
        minutes: 3,
        needs: &[Need::Headphones],
        steps: &[
            Step {
                text: "Turn on Deck A's headphone button (the two headphone signs beside CUE MIX).",
                expected: "Deck A is in the headphones.",
                kind: StepKind::Check(Check::HeadphoneCueOn(DeckId::A)),
                help: &[
                    "Click the headphone sign on the left, beside CUE MIX.",
                    "Turn CUE MIX to the left to hear more of the deck.",
                    "Check that your headphone output is chosen in the audio window.",
                ],
            },
            Step {
                text: "Play a track on Deck A.",
                expected: "Deck A is playing.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    "Load a track on Deck A and press PLAY.",
                    "Check that Deck A is not paused.",
                    "Stop waiting if the track does not play.",
                ],
            },
            Step {
                text: "Pull A VOL all the way down. It is a tall volume fader. Press Tab to close the library if you do not see it.",
                expected: "A VOL is at the bottom, so Deck A is silent.",
                kind: StepKind::Check(Check::VolumeSilent(DeckId::A)),
                help: &[
                    "Press Tab to close the library and show the tall volume faders.",
                    "Pull the A VOL fader to the bottom.",
                    "Check that GAIN | VOL is not hiding the volume.",
                ],
            },
            Step {
                text: "Listen to the speakers while Deck A plays with A VOL at the bottom.",
                expected: "The speakers are silent.",
                kind: StepKind::Ask {
                    question: "Are the speakers silent, with no new echo or reverb from Deck A?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Turn the speakers up a little to check for any sound.",
                    "Wait for old echo or reverb to fade away.",
                    "Check that you pulled the right fader.",
                ],
            },
            Step {
                text: "Listen in the headphones while Deck A plays with A VOL at the bottom.",
                expected: "Deck A plays in the headphones.",
                kind: StepKind::Ask {
                    question: "Do the headphones still play Deck A?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Turn PHONES up a little.",
                    "Turn CUE MIX to the left.",
                    "Check that Deck A's headphone button is on.",
                ],
            },
            Step {
                text: "Turn the knob at the top right of Deck A. The GAIN | VOL switch under it must be on GAIN.",
                expected: "GAIN moves by at least 3 dB while A VOL stays at the bottom.",
                kind: StepKind::Check(Check::GainMoves(DeckId::A)),
                help: &[
                    "Click GAIN | VOL so it shows GAIN.",
                    "Turn the knob slowly to the left or right.",
                    "Keep A VOL at the bottom.",
                ],
            },
            Step {
                text: "Listen in the headphones while you move GAIN.",
                expected: "The headphones get louder or quieter when GAIN moves.",
                kind: StepKind::Ask {
                    question: "Does the headphone level change when you move GAIN?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Turn PHONES up a little.",
                    "Turn the GAIN knob by more than 3 dB.",
                    "Check that you turned the GAIN knob, not the volume.",
                ],
            },
            Step {
                text: "Turn on Deck B's headphone button (the same signs beside CUE MIX) and play a track on Deck B.",
                expected: "Deck B is playing in the headphones.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::B)),
                help: &[
                    "Load a track on Deck B and press PLAY.",
                    "Click the headphone sign on the right, beside CUE MIX.",
                    "Turn CUE MIX towards the middle to hear both decks.",
                ],
            },
            Step {
                text: "Pull B VOL all the way down.",
                expected: "B VOL is at the bottom, so Deck B is silent.",
                kind: StepKind::Check(Check::VolumeSilent(DeckId::B)),
                help: &[
                    "Press Tab to show the tall volume faders.",
                    "Pull the B VOL fader to the bottom.",
                    "Keep Deck B playing.",
                ],
            },
            Step {
                text: "Listen to the speakers and the headphones with B VOL at the bottom.",
                expected: "The speakers are silent and Deck B plays in the headphones.",
                kind: StepKind::Ask {
                    question: "Are the speakers silent, and do the headphones still play Deck B?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Check that B VOL is at the bottom.",
                    "Turn PHONES up a little.",
                    "Check that Deck B's headphone button is on.",
                ],
            },
            Step {
                text: "Double-click A VOL, B VOL and GAIN to put them back to 0 dB.",
                expected: "The volumes and GAIN are at 0 dB.",
                kind: StepKind::Do,
                help: &[
                    "Double-click each control once.",
                    "A yellow VOL on a deck means its volume is still down.",
                ],
            },
        ],
    },
    TestDef {
        id: "A3",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: "Changing the isolator mode",
        summary: "Changes the isolator mode while a track plays and asks whether you hear a click or a gap.",
        added_in: "0.2.2 Phase 1",
        minutes: 2,
        needs: &[],
        steps: &[
            Step {
                text: "Play a track with steady bass on Deck A. Keep the speakers low.",
                expected: "Deck A is playing.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    "Choose a track with steady bass.",
                    "Load it on Deck A and press PLAY.",
                    "Turn your speakers down before you start.",
                ],
            },
            Step {
                text: "SLKTR will change the isolator mode three times, two seconds apart. Listen for a click or a gap. Your own mode comes back afterwards.",
                expected: "The isolator switches between Club, Standard and Sound System, then returns to your mode.",
                kind: StepKind::Change(Action::IsolatorSweep),
                help: &[
                    "Say yes so SLKTR can change the mode.",
                    "Keep the track playing.",
                    "Your own isolator mode comes back at the end.",
                ],
            },
            Step {
                text: "Think of the changes you just heard. Choose again to hear them once more.",
                expected: "No click or gap is heard.",
                kind: StepKind::Ask {
                    question: "Did you hear a click or a gap when it changed?",
                    good: YesNo::No,
                },
                help: &[
                    "Turn the speakers up a little and try again.",
                    "Use a track with steady bass, not silence.",
                    "Check your cables for a loose connection.",
                ],
            },
        ],
    },
    TestDef {
        id: "A4",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: "Double-click on VOL",
        summary: "Checks that a double-click on VOL brings a silent deck back to 0 dB, and asks if the jump is acceptable.",
        added_in: "0.2.2 Phase 1",
        minutes: 2,
        needs: &[],
        steps: &[
            Step {
                text: "Play a track on Deck A.",
                expected: "Deck A is playing.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    "Load a track on Deck A and press PLAY.",
                    "Check that Deck A is not paused.",
                    "Stop waiting if the track does not play.",
                ],
            },
            Step {
                text: "Click GAIN | VOL (the switch under the knob at the top right of the deck) so it shows VOL.",
                expected: "The deck shows VOL, not GAIN.",
                kind: StepKind::Do,
                help: &[
                    "Click GAIN | VOL at the top right of Deck A.",
                    "Check that it shows VOL.",
                    "Press Tab to see the volume fader if you prefer.",
                ],
            },
            Step {
                text: "Turn the knob at the top right of the deck all the way left.",
                expected: "The deck volume is at the bottom and silent.",
                kind: StepKind::Check(Check::VolumeSilent(DeckId::A)),
                help: &[
                    "Turn the knob at the top right all the way left.",
                    "Check that GAIN | VOL shows VOL.",
                    "Press Tab to see the volume fader if you prefer.",
                ],
            },
            Step {
                text: "Double-click VOL on the deck.",
                expected: "The volume returns to 0 dB.",
                kind: StepKind::Check(Check::VolumeBackToNormal(DeckId::A)),
                help: &[
                    "Double-click the word VOL on the deck.",
                    "Check that GAIN | VOL shows VOL.",
                    "Try again if the volume does not return.",
                ],
            },
            Step {
                text: "Listen to the jump in level when the volume returns to 0 dB.",
                expected: "The jump in level is acceptable.",
                kind: StepKind::Ask {
                    question: "Is the jump in level acceptable on your speakers?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Keep the speakers low for this test.",
                    "Try it again to hear the jump once more.",
                    "Stop if the jump is too loud for your speakers.",
                ],
            },
        ],
    },
    TestDef {
        id: "A5",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: "Splitter cable",
        summary: "Checks that a stereo splitter cable puts the main mix in one ear and the cued deck in the other.",
        added_in: "0.2.0",
        minutes: 2,
        needs: &[Need::SplitterCable],
        steps: &[
            Step {
                text: "Connect a splitter cable to one stereo output.",
                expected: "The splitter cable is connected.",
                kind: StepKind::Do,
                help: &[
                    "Use a stereo splitter cable from one output to two mono plugs.",
                    "Check that both plugs sit fully in the sockets.",
                    "Choose that output for your headphones in the audio window.",
                ],
            },
            Step {
                text: "Turn on SPLIT (at the bottom of the mixer, under CUE MIX).",
                expected: "SPLIT is on.",
                kind: StepKind::Check(Check::SplitOn),
                help: &[
                    "Look at the bottom of the mixer, under CUE MIX.",
                    "Click SPLIT so it lights up.",
                    "Choose OFF / SPLIT for your headphone outputs in the audio window.",
                ],
            },
            Step {
                text: "Turn on Deck A's headphone button (the two headphone signs beside CUE MIX).",
                expected: "Deck A is in the headphones.",
                kind: StepKind::Check(Check::HeadphoneCueOn(DeckId::A)),
                help: &[
                    "Click the headphone sign on the left, beside CUE MIX.",
                    "Turn CUE MIX to the left.",
                    "Check that your headphone output is chosen.",
                ],
            },
            Step {
                text: "Play a track on Deck A.",
                expected: "Deck A is playing.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    "Load a track on Deck A and press PLAY.",
                    "Turn A VOL up on Deck A.",
                    "Check that the crossfader is not fully on Deck B.",
                ],
            },
            Step {
                text: "Play a track on Deck B.",
                expected: "Deck B is playing.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::B)),
                help: &[
                    "Load a track on Deck B and press PLAY.",
                    "Turn B VOL up on Deck B.",
                    "Check that the crossfader is not fully on Deck A.",
                ],
            },
            Step {
                text: "Listen in the left and right ears.",
                expected: "The main mix is on the left and the cue is on the right.",
                kind: StepKind::Ask {
                    question: "Is the main mix in the left ear and the cued deck in the right ear?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Check that SPLIT is on.",
                    "Check that only Deck A's headphone button is on.",
                    "Try the plugs the other way round if the sides are swapped.",
                ],
            },
            Step {
                text: "Turn SPLIT off again, unless you always use a splitter cable.",
                expected: "SPLIT is the way you normally use it.",
                kind: StepKind::Do,
                help: &["SPLIT is at the bottom of the mixer, under CUE MIX."],
            },
        ],
    },
    TestDef {
        id: "A6",
        group: Group::Audio,
        audience: Audience::Windows,
        title: "Dropouts on a chosen output",
        summary: "Plays a track through a chosen Windows output for ten minutes, then makes the computer busy until the dropout count rises.",
        added_in: "0.2.2 Phase 4",
        minutes: 14,
        needs: &[Need::ChosenOutput],
        steps: &[
            Step {
                text: "Choose your normal Windows output by its name in the audio window (AUDIO I/O & CHANNEL MATRIX in the menu), not System Default.",
                expected: "The chosen output is in use.",
                kind: StepKind::Do,
                help: &[
                    "Open the menu and choose AUDIO I/O & CHANNEL MATRIX.",
                    "Choose the output by its name, not System Default.",
                    "Click APPLY.",
                ],
            },
            Step {
                text: "Play a track on Deck A.",
                expected: "Deck A is playing through the chosen output.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    "Load a track on Deck A and press PLAY.",
                    "Check that the chosen output is in use.",
                    "Listen on speakers you can hear well.",
                ],
            },
            Step {
                text: "Leave the track playing for ten minutes. Listen on speakers you can hear well.",
                expected: "No new dropouts are counted in ten minutes.",
                kind: StepKind::Check(Check::NoNewDropouts { minutes: 10 }),
                help: &[
                    "Keep Deck A playing the whole time.",
                    "Start this step again if the deck stops.",
                    "Stop waiting if you need to change something.",
                ],
            },
            Step {
                text: "Make the computer busy until you hear a dropout. For example, start a video export or open many programs.",
                expected: "The dropout count rises when you hear a dropout.",
                kind: StepKind::Check(Check::NewDropouts),
                help: &[
                    "Keep Deck A playing.",
                    "Start a video export or another heavy program.",
                    "Stop waiting if the count does not rise.",
                ],
            },
            Step {
                text: "Think back to the last step.",
                expected: "You heard a dropout.",
                kind: StepKind::Ask {
                    question: "Did you hear a dropout?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Listen on speakers you can hear well.",
                    "Turn the speakers up a little before you start.",
                    "Try again if you are not sure.",
                ],
            },
        ],
    },
    TestDef {
        id: "A7",
        group: Group::Audio,
        audience: Audience::Windows,
        title: "Dropouts on System Default",
        summary: "Plays a track through System Default for ten minutes while you use the computer normally. The count is a minimum.",
        added_in: "0.2.2 Phase 4",
        minutes: 12,
        needs: &[Need::DefaultOutput],
        steps: &[
            Step {
                text: "Close builds and other heavy programs first.",
                expected: "Builds, exports and other heavy programs are closed.",
                kind: StepKind::Do,
                help: &[
                    "Close builds and other heavy programs first.",
                    "Close video exports and large downloads.",
                    "Leave only the programs you normally use.",
                ],
            },
            Step {
                text: "Choose System Default as the sound output (MAIN / MASTER OUT in the menu).",
                expected: "System Default is the sound output.",
                kind: StepKind::Do,
                help: &[
                    "Open the menu and choose AUDIO I/O & CHANNEL MATRIX.",
                    "Choose System Default.",
                    "Click APPLY.",
                ],
            },
            Step {
                text: "Play a track on Deck A.",
                expected: "Deck A is playing through System Default.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    "Load a track on Deck A and press PLAY.",
                    "Check that System Default is the sound output.",
                    "Listen on speakers you can hear well.",
                ],
            },
            Step {
                text: "Use the computer normally for ten minutes while the track plays. Listen closely for clicks or gaps.",
                expected: "No new dropouts are counted in ten minutes. The count here is a minimum.",
                kind: StepKind::Check(Check::NoNewDropouts { minutes: 10 }),
                help: &[
                    "Close builds and other heavy programs first. The count here is a minimum: one very short gap may not be counted.",
                    "Keep Deck A playing the whole time.",
                ],
            },
            Step {
                text: "Think back to the ten minutes.",
                expected: "No click or gap is heard.",
                kind: StepKind::Ask {
                    question: "Did you hear any click or gap in the ten minutes?",
                    good: YesNo::No,
                },
                help: &[
                    "Listen on speakers you can hear well.",
                    "Keep the speakers low and the room quiet.",
                    "Try again if you are not sure.",
                ],
            },
        ],
    },
    TestDef {
        id: "M1",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: "Volume faders",
        summary: "Checks that the controller's volume faders move A VOL and B VOL from silent to 0 dB while GAIN stays still.",
        added_in: "0.2.2 Phase 1",
        minutes: 3,
        needs: &[Need::Controller, Need::VolumeFaders],
        steps: &[
            Step {
                text: "Choose GAIN on both decks. The GAIN | VOL switch is under the knob at the top right of each deck.",
                expected: "GAIN is selected, not VOL.",
                kind: StepKind::Do,
                help: &[
                    "Click GAIN | VOL on Deck A and on Deck B.",
                    "Check that both show GAIN.",
                    "Use a track or silence; no music is needed.",
                ],
            },
            Step {
                text: "On your controller, move the volume fader of Deck A from the bottom to the top. A VOL on screen must follow it. Press Tab to close the library if you do not see A VOL.",
                expected: "A VOL moves from silent to 0 dB and GAIN does not move.",
                kind: StepKind::Check(Check::VolumeFaderRange(DeckId::A)),
                help: &[
                    "Turn PICKUP off if it is on.",
                    "Move the fader slowly from the bottom to the top.",
                    "Check in the MIDI row that the fader is mapped to A VOL.",
                ],
            },
            Step {
                text: "On your controller, move the volume fader of Deck B from the bottom to the top.",
                expected: "B VOL moves from silent to 0 dB and GAIN does not move.",
                kind: StepKind::Check(Check::VolumeFaderRange(DeckId::B)),
                help: &[
                    "Turn PICKUP off if it is on.",
                    "Move the fader slowly from the bottom to the top.",
                    "Check in the MIDI row that the fader is mapped to B VOL.",
                ],
            },
        ],
    },
    TestDef {
        id: "M2",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: "Middle of a band knob",
        summary: "Checks that a sound band knob is silent at the bottom, 0 dB at its middle click, and reaches the top of each isolator mode.",
        added_in: "0.2.2 Phase 1",
        minutes: 6,
        needs: &[Need::Controller, Need::BandKnob],
        steps: &[
            Step {
                text: "SLKTR will set the isolator mode to Club for this test. It puts your own mode back at the end.",
                expected: "The isolator mode is Club.",
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::Club)),
                help: &[
                    "Say yes so SLKTR can change the mode.",
                    "Your own isolator mode comes back at the end.",
                    "No music is needed for this test.",
                ],
            },
            Step {
                text: "On your controller, turn one sound band knob from fully left to fully right. Stop for a moment at the middle click. Do not use the lowest band (SUB). On screen, these knobs are in the mixer when FX / ISO is set to ISO.",
                expected: "Fully left is silent, the middle is 0 dB, and fully right is +6 dB.",
                kind: StepKind::Check(Check::BandKnobRange(IsolatorMode::Club)),
                help: &[
                    "Click FX / ISO in the top bar so it shows ISO.",
                    "Turn the knob slowly through the middle click.",
                    "Check in the MIDI row that a sound band knob is mapped.",
                ],
            },
            Step {
                text: "SLKTR will set the isolator mode to Standard.",
                expected: "The isolator mode is Standard.",
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::Standard)),
                help: &[
                    "Say yes so SLKTR can change the mode.",
                    "Keep your hands off the knob for a moment.",
                    "Your own isolator mode comes back at the end.",
                ],
            },
            Step {
                text: "Turn the same sound band knob from fully left to fully right, stopping at the middle click.",
                expected: "Fully left is silent, the middle is 0 dB, and fully right is +6 dB.",
                kind: StepKind::Check(Check::BandKnobRange(IsolatorMode::Standard)),
                help: &[
                    "Turn the knob slowly through the middle click.",
                    "Use the same knob as before.",
                    "Check in the MIDI row that a sound band knob is mapped.",
                ],
            },
            Step {
                text: "SLKTR will set the isolator mode to Sound System.",
                expected: "The isolator mode is Sound System.",
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::SoundSystem)),
                help: &[
                    "Say yes so SLKTR can change the mode.",
                    "Keep your hands off the knob for a moment.",
                    "Your own isolator mode comes back at the end.",
                ],
            },
            Step {
                text: "Turn the same sound band knob from fully left to fully right, stopping at the middle click.",
                expected: "Fully left is silent, the middle is 0 dB, and fully right is +12 dB.",
                kind: StepKind::Check(Check::BandKnobRange(IsolatorMode::SoundSystem)),
                help: &[
                    "Turn the knob slowly through the middle click.",
                    "Use the same knob as before.",
                    "Check in the MIDI row that a sound band knob is mapped.",
                ],
            },
        ],
    },
    TestDef {
        id: "M3",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: "Pickup after a mode change",
        summary: "Sets a sound band to about +3 dB, changes the isolator mode, and checks that the band waits for PICKUP and does not jump.",
        added_in: "0.2.2 Phase 1",
        minutes: 5,
        needs: &[Need::Controller, Need::BandKnob],
        steps: &[
            Step {
                text: "SLKTR will turn on PICKUP (press MIDI at the top right; it is in the bar at the bottom).",
                expected: "PICKUP is on.",
                kind: StepKind::Change(Action::PickupOn),
                help: &[
                    "Say yes so SLKTR can turn PICKUP on.",
                    "PICKUP is in the MIDI row at the bottom.",
                    "SLKTR puts your setting back at the end.",
                ],
            },
            Step {
                text: "SLKTR will set the isolator mode to Club.",
                expected: "The isolator mode is Club.",
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::Club)),
                help: &[
                    "Say yes so SLKTR can change the mode.",
                    "No music is needed for this test.",
                    "Your own isolator mode comes back at the end.",
                ],
            },
            Step {
                text: "On your controller, turn one sound band knob to about +3 dB. Do not use the lowest band (SUB). On screen, these knobs are in the mixer when FX / ISO is set to ISO.",
                expected: "The sound band is at about +3 dB.",
                kind: StepKind::Check(Check::BandAt3Db),
                help: &[
                    "Click FX / ISO in the top bar so it shows ISO.",
                    "Turn the knob slowly until it reads about +3 dB.",
                    "Check in the MIDI row that a sound band knob is mapped.",
                ],
            },
            Step {
                text: "SLKTR will set the isolator mode to Sound System. Do not touch the band knob.",
                expected: "The isolator mode is Sound System.",
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::SoundSystem)),
                help: &[
                    "Say yes so SLKTR can change the mode.",
                    "Leave the sound band knob where it is.",
                    "Your own isolator mode comes back at the end.",
                ],
            },
            Step {
                text: "Turn the same sound band knob slowly.",
                expected: "The band waits for PICKUP, then moves without a jump.",
                kind: StepKind::Check(Check::BandWaitsForPickup),
                help: &[
                    "Turn the knob slowly towards the value on screen.",
                    "Do not let go until PICKUP accepts the knob.",
                    "Make sure PICKUP is on in the MIDI row.",
                ],
            },
            Step {
                text: "SLKTR will turn PICKUP off.",
                expected: "PICKUP is off.",
                kind: StepKind::Change(Action::PickupOff),
                help: &[
                    "Say yes so SLKTR can put PICKUP back off.",
                    "If PICKUP was on before the test, SLKTR restores it.",
                    "Check PICKUP in the MIDI row.",
                ],
            },
        ],
    },
    TestDef {
        id: "M4",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: "Older mapping",
        summary: "Loads a mapping saved in 0.2.1 or earlier and checks that a control that set the deck level now moves A VOL.",
        added_in: "0.2.2 Phase 1",
        minutes: 5,
        needs: &[Need::Controller, Need::OldMapping],
        steps: &[
            Step {
                text: "First save your own mapping, then load your old one. Both buttons are in the MIDI row: press MIDI at the top right.",
                expected: "The old mapping is loaded.",
                kind: StepKind::Do,
                help: &[
                    "Open the MIDI row at the bottom of the window.",
                    "Load the mapping you saved with an older SLKTR.",
                    "Keep a copy of your current mapping first.",
                ],
            },
            Step {
                text: "On your controller, move the control that used to set the level of Deck A, from the bottom to the top. A VOL on screen must follow it. Press Tab to close the library if you do not see A VOL.",
                expected: "A VOL moves from silent to 0 dB and GAIN does not move.",
                kind: StepKind::Check(Check::VolumeFaderRange(DeckId::A)),
                help: &[
                    "Turn PICKUP off if it is on.",
                    "Move the control slowly from the bottom to the top.",
                    "Check that GAIN | VOL shows GAIN.",
                ],
            },
            Step {
                text: "Try the other controls on your controller the way you normally use them.",
                expected: "The other controls work as before and endless encoders move GAIN.",
                kind: StepKind::Ask {
                    question: "Do the other controls work as before, and do endless encoders still move GAIN?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Check a few buttons and knobs on each deck.",
                    "Turn an endless encoder and watch GAIN.",
                    "If one control does not work, map it again.",
                ],
            },
            Step {
                text: "Close SLKTR.",
                expected: "SLKTR is closed.",
                kind: StepKind::Do,
                help: &[
                    "Close SLKTR.",
                    "Keep the old mapping loaded.",
                    "Wait until the window is gone.",
                ],
            },
            Step {
                text: "Start SLKTR again.",
                expected: "SLKTR is open again.",
                kind: StepKind::Do,
                help: &[
                    "Open SLKTR again.",
                    "Wait until the decks appear.",
                    "Keep the old mapping loaded.",
                ],
            },
            Step {
                text: "Try the same controls again after the restart.",
                expected: "The controls work the same after the restart.",
                kind: StepKind::Ask {
                    question: "After the restart, do the controls work the same way?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Move the control that used to set the deck level.",
                    "Try an endless encoder and watch GAIN.",
                    "Check that the old mapping is still loaded.",
                ],
            },
            Step {
                text: "Load your own mapping again in the MIDI row.",
                expected: "Your own mapping is back.",
                kind: StepKind::Do,
                help: &[
                    "Choose the mapping you saved in the first step.",
                    "SLKTR also keeps a safety copy of it.",
                ],
            },
        ],
    },
    TestDef {
        id: "M5",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: "Load button",
        summary: "Checks that the controller's load button puts a track on the deck shown in the ENTER heading and does not start it.",
        added_in: "0.2.2 Phase 2",
        minutes: 3,
        needs: &[Need::Controller, Need::LoadButton],
        steps: &[
            Step {
                text: "Open the library with both decks on screen.",
                expected: "The library is open.",
                kind: StepKind::Do,
                help: &[
                    "Show the library and two decks.",
                    "Press Tab if the library is hidden.",
                    "Choose the two-deck layout if you see one deck.",
                ],
            },
            Step {
                text: "Click ENTER (the heading above the load buttons in the library; click it to change the deck) until it shows Deck B.",
                expected: "ENTER shows Deck B.",
                kind: StepKind::Do,
                help: &[
                    "Click the ENTER heading above the load buttons.",
                    "Check that it shows ENTER B.",
                    "Click it again to change back if needed.",
                ],
            },
            Step {
                text: "Select a track in the library.",
                expected: "The track is highlighted.",
                kind: StepKind::Do,
                help: &[
                    "Click a track in the library.",
                    "Check that it is highlighted.",
                    "Do not double-click it.",
                ],
            },
            Step {
                text: "Use the controller's load button.",
                expected: "The track loads on Deck B and does not start.",
                kind: StepKind::Check(Check::LoadButtonWaits),
                help: &[
                    "Press the controller's load button.",
                    "Check that ENTER still shows Deck B.",
                    "Check that both decks are paused.",
                ],
            },
        ],
    },
    TestDef {
        id: "M6",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: "Bumped fader and AutoDJ",
        summary: "Checks that a held-back fader does not stop AutoDJ with PICKUP on, and that the fader stops AutoDJ once it takes over.",
        added_in: "0.2.2 Phase 4",
        minutes: 6,
        needs: &[Need::Controller, Need::VolumeFaders],
        steps: &[
            Step {
                text: "SLKTR will turn on PICKUP (press MIDI at the top right; it is in the bar at the bottom).",
                expected: "PICKUP is on.",
                kind: StepKind::Change(Action::PickupOn),
                help: &[
                    "Say yes so SLKTR can turn PICKUP on.",
                    "PICKUP is in the MIDI row at the bottom.",
                    "No music is needed to start.",
                ],
            },
            Step {
                text: "On your controller, put the volume fader of Deck B in the middle. Then, with the mouse, set B VOL on screen to 0 dB, all the way up. Press Tab to close the library if you do not see B VOL.",
                expected: "The fader is in the middle on the controller and B VOL is 0 dB on screen.",
                kind: StepKind::Do,
                help: &[
                    "Press Tab to show the tall volume faders.",
                    "Move the controller fader to its middle.",
                    "Double-click B VOL to set it to 0 dB.",
                ],
            },
            Step {
                text: "Turn on AUTO (in the top bar) and let AutoDJ play.",
                expected: "AutoDJ is on.",
                kind: StepKind::Check(Check::AutoDjOn),
                help: &[
                    "Add at least two tracks to the library.",
                    "Click AUTO in the top bar.",
                    "Wait until a deck starts playing.",
                ],
            },
            Step {
                text: "On your controller, move the volume fader of Deck B a little, without reaching the top.",
                expected: "AutoDJ stays on and B VOL does not move.",
                kind: StepKind::Check(Check::BumpKeepsAutoDj),
                help: &[
                    "Keep PICKUP on.",
                    "Move the fader only a little.",
                    "Keep the fader in the middle or above.",
                ],
            },
            Step {
                text: "On your controller, move the volume fader of Deck B all the way to the top.",
                expected: "AutoDJ stops and B VOL follows the fader.",
                kind: StepKind::Check(Check::TakeoverStopsAutoDj),
                help: &[
                    "Move the fader to the top.",
                    "Keep PICKUP on.",
                    "Try again if the fader does not take over.",
                ],
            },
            Step {
                text: "On your controller, put the crossfader fully to the left. Then, with the mouse, set the crossfader on screen to the middle.",
                expected: "The crossfader is on the left on the controller and in the middle on screen.",
                kind: StepKind::Do,
                help: &[
                    "Push the controller crossfader fully to the left.",
                    "Click the middle of the crossfader on screen.",
                    "Keep PICKUP on.",
                ],
            },
            Step {
                text: "Turn on AUTO again and let AutoDJ play.",
                expected: "AutoDJ is on.",
                kind: StepKind::Check(Check::AutoDjOn),
                help: &[
                    "Click AUTO in the top bar.",
                    "Wait until a deck starts playing.",
                    "Check that your library has more tracks.",
                ],
            },
            Step {
                text: "On your controller, move the crossfader a little, without reaching the value on screen.",
                expected: "AutoDJ stays on and the crossfader does not move.",
                kind: StepKind::Check(Check::BumpKeepsAutoDj),
                help: &[
                    "Keep PICKUP on.",
                    "Move the crossfader only a little.",
                    "Watch the crossfader on screen.",
                ],
            },
            Step {
                text: "On your controller, move the crossfader until it reaches the value on screen.",
                expected: "AutoDJ stops and the crossfader follows the controller.",
                kind: StepKind::Check(Check::TakeoverStopsAutoDj),
                help: &[
                    "Move the crossfader until it takes over.",
                    "Keep PICKUP on.",
                    "Try again if the crossfader does not take over.",
                ],
            },
            Step {
                text: "SLKTR will turn PICKUP off.",
                expected: "PICKUP is off.",
                kind: StepKind::Change(Action::PickupOff),
                help: &[
                    "Say yes so SLKTR can put PICKUP back off.",
                    "If PICKUP was on before the test, SLKTR restores it.",
                    "Check PICKUP in the MIDI row.",
                ],
            },
        ],
    },
    TestDef {
        id: "M7",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: "Two controls on one setting",
        summary: "Checks that two controls that move the same setting take over one after the other without a jump.",
        added_in: "0.2.2 Phase 4",
        minutes: 4,
        needs: &[Need::Controller, Need::TwoControls],
        steps: &[
            Step {
                text: "In the MIDI row, load a mapping that moves one setting from two controls.",
                expected: "Two controls move the same setting.",
                kind: StepKind::Do,
                help: &[
                    "The 8-Fader Console preset moves MASTER from three controls.",
                    "Open the MIDI row at the bottom of the window.",
                    "Keep a copy of your own mapping first.",
                ],
            },
            Step {
                text: "SLKTR will turn on PICKUP (press MIDI at the top right; it is in the bar at the bottom).",
                expected: "PICKUP is on.",
                kind: StepKind::Change(Action::PickupOn),
                help: &[
                    "Say yes so SLKTR can turn PICKUP on.",
                    "PICKUP is in the MIDI row at the bottom.",
                    "SLKTR puts your setting back at the end.",
                ],
            },
            Step {
                text: "Move the first control that changes the setting, then move the second control.",
                expected: "The setting does not jump when the second control moves.",
                kind: StepKind::Check(Check::TwoControlsNoJump),
                help: &[
                    "Keep PICKUP on.",
                    "Move the first control, then the other one.",
                    "Move each control slowly to see the value on screen.",
                ],
            },
            Step {
                text: "SLKTR will turn PICKUP off.",
                expected: "PICKUP is off.",
                kind: StepKind::Change(Action::PickupOff),
                help: &[
                    "Say yes so SLKTR can put PICKUP back off.",
                    "If PICKUP was on before the test, SLKTR restores it.",
                    "Check PICKUP in the MIDI row.",
                ],
            },
            Step {
                text: "Load your own mapping again in the MIDI row.",
                expected: "Your own mapping is back.",
                kind: StepKind::Do,
                help: &[
                    "Choose the mapping you saved before the first step.",
                    "SLKTR also keeps a safety copy of it.",
                ],
            },
        ],
    },
    TestDef {
        id: "V1",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: "Real vinyl on LIVE with RIAA",
        summary: "Plays a normal record on a LIVE deck with RIAA on and off, and asks about the tone, clicks and level.",
        added_in: "0.2.2 Phase 3",
        minutes: 5,
        needs: &[Need::LineTurntable],
        steps: &[
            Step {
                text: "Set Deck A to LIVE (the FILE / LIVE button at the top of the deck) with your turntable input, with ENABLE DVS off.",
                expected: "Deck A is on LIVE with your turntable input.",
                kind: StepKind::Do,
                help: &[
                    "Connect the turntable to a line input.",
                    "Keep ENABLE DVS off for this test.",
                    "Choose the input for Deck A in the audio window.",
                ],
            },
            Step {
                text: "Play the record.",
                expected: "Deck A is playing on LIVE.",
                kind: StepKind::Check(Check::LiveRunning(DeckId::A)),
                help: &[
                    "Start the turntable.",
                    "Check that Deck A shows LIVE.",
                    "Check the input for Deck A in the audio window.",
                ],
            },
            Step {
                text: "Turn on RIAA (on a LIVE deck, between HPF and WIDTH).",
                expected: "Deck A is on LIVE with RIAA on.",
                kind: StepKind::Check(Check::LiveWithRiaa {
                    deck: DeckId::A,
                    riaa: true,
                }),
                help: &[
                    "Click RIAA so it lights up.",
                    "Check that Deck A shows LIVE.",
                    "Keep the record playing.",
                ],
            },
            Step {
                text: "Listen to the record while it plays on LIVE with RIAA on.",
                expected: "The record sounds natural.",
                kind: StepKind::Ask {
                    question: "Does the record sound natural, not thin or sharp?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Turn the speakers low and listen closely.",
                    "Check that the needle is clean.",
                    "Check that RIAA is on.",
                ],
            },
            Step {
                text: "Turn RIAA off while the record plays.",
                expected: "Deck A is on LIVE with RIAA off.",
                kind: StepKind::Check(Check::LiveWithRiaa {
                    deck: DeckId::A,
                    riaa: false,
                }),
                help: &[
                    "Click RIAA so it goes dark.",
                    "Keep the record playing.",
                    "Check that Deck A still shows LIVE.",
                ],
            },
            Step {
                text: "Turn RIAA on again while the record plays.",
                expected: "Deck A is on LIVE with RIAA on.",
                kind: StepKind::Check(Check::LiveWithRiaa {
                    deck: DeckId::A,
                    riaa: true,
                }),
                help: &[
                    "Click RIAA so it lights up.",
                    "Keep the record playing.",
                    "Check that Deck A still shows LIVE.",
                ],
            },
            Step {
                text: "Listen while RIAA changed off and on again.",
                expected: "No click is heard and the bass changes.",
                kind: StepKind::Ask {
                    question: "Did the bass change clearly, without a click?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Turn the speakers a little louder.",
                    "Use a record with steady bass.",
                    "Try the step again if you are not sure.",
                ],
            },
            Step {
                text: "Check the level while the record plays with RIAA on.",
                expected: "The level is loud enough with at most 12 dB of GAIN.",
                kind: StepKind::Ask {
                    question: "Is the level loud enough with the interface gain and at most 12 dB of GAIN?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Turn up the interface input gain first.",
                    "Then turn GAIN up, up to +12 dB.",
                    "If the sound is still too quiet, use a phono preamp.",
                ],
            },
        ],
    },
    TestDef {
        id: "V2",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: "Turntable unplugged and back",
        summary: "Unplugs the timecode interface in ABS and in REL, plugs it back into the same port, and checks that the deck follows the record again.",
        added_in: "0.2.2 Phase 3",
        minutes: 8,
        needs: &[Need::Turntable, Need::TimecodeRecord],
        steps: &[
            Step {
                text: "Load a track on Deck A. Set Deck A to ABS (in the mode list at the top of the deck; first turn on ENABLE DVS in the menu) and play the control record.",
                expected: "Deck A follows the record.",
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                }),
                help: &[
                    "Turn on ENABLE DVS in the menu.",
                    "Choose ABS in the mode list on Deck A.",
                    "Start the control record and check the needle.",
                ],
            },
            Step {
                text: "Unplug the USB cable of your interface.",
                expected: "The interface is gone and SLKTR is still running.",
                kind: StepKind::Check(Check::InterfaceGone(DeckId::A)),
                help: &[
                    "Pull the USB plug out of the computer.",
                    "Leave the record turning.",
                    "If the interface also plays the main sound, the sound stops.",
                ],
            },
            Step {
                text: "Plug the cable into the same USB port. Leave the record turning.",
                expected: "The interface is back.",
                kind: StepKind::Check(Check::InterfaceBack(DeckId::A)),
                help: &[
                    "Use the same USB port as before.",
                    "Check that the plug is fully in.",
                    "Wait a few seconds for SLKTR to find it.",
                ],
            },
            Step {
                text: "Wait while the record takes control again.",
                expected: "Deck A follows the record again within 45 seconds.",
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                }),
                help: &[
                    "Lift the needle and put it down again.",
                    "Check that Deck A is still on ABS.",
                    "Try the step again.",
                ],
            },
            Step {
                text: "Switch Deck A to REL and keep the record turning.",
                expected: "Deck A follows the record in REL.",
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Rel,
                }),
                help: &[
                    "Choose REL in the mode list on Deck A.",
                    "Keep the control record turning.",
                    "Check the needle and cables.",
                ],
            },
            Step {
                text: "Unplug the USB cable again.",
                expected: "The interface is gone and SLKTR is still running.",
                kind: StepKind::Check(Check::InterfaceGone(DeckId::A)),
                help: &[
                    "Pull the USB plug out of the computer.",
                    "Leave the record turning.",
                    "SLKTR may show a signal loss message.",
                ],
            },
            Step {
                text: "Plug the cable into the same USB port again. Leave the record turning.",
                expected: "The interface is back.",
                kind: StepKind::Check(Check::InterfaceBack(DeckId::A)),
                help: &[
                    "Use the same USB port as before.",
                    "Check that the plug is fully in.",
                    "Wait a few seconds for SLKTR to find it.",
                ],
            },
            Step {
                text: "Wait while the record takes control again.",
                expected: "Deck A follows the record again within 45 seconds.",
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Rel,
                }),
                help: &[
                    "Lift the needle and put it down again.",
                    "Check that Deck A is still on REL.",
                    "Try the step again.",
                ],
            },
        ],
    },
    TestDef {
        id: "V3",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: "LIVE unplugged",
        summary: "Unplugs the interface of a LIVE deck and checks that it goes to FILE, stays silent, and works on LIVE again after you click LIVE.",
        added_in: "0.2.2 Phase 3",
        minutes: 4,
        needs: &[Need::Turntable],
        steps: &[
            Step {
                text: "Set Deck A to LIVE (the FILE / LIVE button at the top of the deck) and play a record.",
                expected: "Deck A is playing on LIVE.",
                kind: StepKind::Check(Check::LiveRunning(DeckId::A)),
                help: &[
                    "Click LIVE at the top of Deck A.",
                    "Choose the turntable input in the audio window.",
                    "Start the turntable.",
                ],
            },
            Step {
                text: "Unplug the interface.",
                expected: "Deck A goes to FILE and stays silent for 3 seconds.",
                kind: StepKind::Check(Check::LiveFellToFile(DeckId::A)),
                help: &[
                    "Pull the USB plug out of the computer.",
                    "Wait three seconds.",
                    "If the interface also plays the main sound, the sound stops.",
                ],
            },
            Step {
                text: "Plug the interface in again.",
                expected: "The interface is back.",
                kind: StepKind::Do,
                help: &[
                    "Use the same USB port as before.",
                    "Wait a few seconds for SLKTR to find it.",
                    "Leave Deck A alone for now.",
                ],
            },
            Step {
                text: "Listen and watch Deck A after the interface comes back.",
                expected: "Deck A stays on FILE and stays silent.",
                kind: StepKind::Ask {
                    question: "Did Deck A stay on FILE with no sound starting by itself?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Wait a few seconds and listen.",
                    "Check that Deck A still shows FILE.",
                    "Check that the record is not playing through LIVE.",
                ],
            },
            Step {
                text: "Click LIVE on Deck A.",
                expected: "Deck A plays on LIVE again.",
                kind: StepKind::Check(Check::LiveRunning(DeckId::A)),
                help: &[
                    "Click LIVE at the top of Deck A.",
                    "Check that the turntable input is still chosen.",
                    "Start the turntable again if needed.",
                ],
            },
        ],
    },
    TestDef {
        id: "V4",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: "Record sticker",
        summary: "Drops the needle at a sticker ten times and checks that the raw record position at each lock is within 0.1 seconds.",
        added_in: "0.2.0",
        minutes: 5,
        needs: &[Need::Turntable, Need::TimecodeRecord],
        steps: &[
            Step {
                text: "Set Deck A to ABS (in the mode list at the top of the deck; first turn on ENABLE DVS in the menu) and play the control record.",
                expected: "Deck A follows the record.",
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                }),
                help: &[
                    "Turn on ENABLE DVS in the menu.",
                    "Choose ABS in the mode list on Deck A.",
                    "Start the control record and check the needle.",
                ],
            },
            Step {
                text: "Put the needle at your sticker and press SET STICKER LOCK. The button is in the deck's timecode window.",
                expected: "STICKER LOCK is set at your sticker.",
                kind: StepKind::Do,
                help: &[
                    "Wait until the ring on the deck is solid.",
                    "Put the needle at the place you want.",
                    "Press SET STICKER LOCK in the timecode window.",
                ],
            },
            Step {
                text: "Lift the needle and drop it at the sticker ten times.",
                expected: "The track starts in the same place each time, within 0.1 seconds.",
                kind: StepKind::Check(Check::StickerDrops {
                    deck: DeckId::A,
                    drops: 10,
                }),
                help: &[
                    "Drop the needle at the same sticker each time.",
                    "Keep the record turning at normal speed.",
                    "Check the needle for dust if a drop is missed.",
                ],
            },
        ],
    },
    TestDef {
        id: "V5",
        group: Group::Vinyl,
        audience: Audience::Developer,
        title: "Control-vinyl recordings",
        summary: "Records four real control-vinyl files and runs the developer check on them.",
        added_in: "0.2.0",
        minutes: 10,
        needs: &[],
        steps: &[
            Step {
                text: "Record the four control-vinyl files with the recording guide.",
                expected: "All four recording files exist.",
                kind: StepKind::Do,
                help: &[
                    "Use real turntables and the listed control records.",
                    "Follow the recording guide exactly.",
                    "Check the file names and lengths in the guide.",
                ],
            },
            Step {
                text: "Close SLKTR.",
                expected: "SLKTR is closed.",
                kind: StepKind::Do,
                help: &[
                    "Close SLKTR before the check runs.",
                    "Check the status bar for no recording.",
                    "Wait until the window is gone.",
                ],
            },
            Step {
                text: "In the source folder, run: pwsh -NoProfile -File scripts/verify.ps1 -DvsFixtures FOLDER. FOLDER is where the recordings are.",
                expected: "The command ends with all four files found and passed.",
                kind: StepKind::Do,
                help: &[
                    "Run the command from the App folder.",
                    "Never run cargo test directly.",
                    "Read the last lines of the output.",
                ],
            },
            Step {
                text: "Read the result of the developer check.",
                expected: "All four recordings pass.",
                kind: StepKind::Ask {
                    question: "Did all four recordings pass?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Look for the line that names each recording.",
                    "Check that every recording passed.",
                    "Keep the output for the report.",
                ],
            },
        ],
    },
    TestDef {
        id: "L1",
        group: Group::Library,
        audience: Audience::Everyone,
        title: "Load tracks in every way",
        summary: "Loads a track with each method and checks that the deck loads it without starting, and that a playing deck asks first.",
        added_in: "0.2.2 Phase 2",
        minutes: 6,
        needs: &[],
        steps: &[
            Step {
                text: "With both decks paused, load a different track with a double-click in the library.",
                expected: "The track loads and does not play.",
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    "Pause both decks first.",
                    "Double-click a track in the library.",
                    "Choose a different track from the one on the deck.",
                ],
            },
            Step {
                text: "Load a different track by dragging it to a deck.",
                expected: "The track loads and does not play.",
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    "Drag a track from the library to a deck.",
                    "Choose a different track.",
                    "Check that the deck does not start.",
                ],
            },
            Step {
                text: "Load a different track with the A button.",
                expected: "The track loads and does not play.",
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    "Select a track and click A in the library.",
                    "Choose a different track.",
                    "Check that Deck A does not start.",
                ],
            },
            Step {
                text: "Load a different track with the B button.",
                expected: "The track loads and does not play.",
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    "Select a track and click B in the library.",
                    "Choose a different track.",
                    "Check that Deck B does not start.",
                ],
            },
            Step {
                text: "Load a different track with the Enter key on the keyboard.",
                expected: "The track loads and does not play.",
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    "Select a track and use the Enter key.",
                    "Check which deck the ENTER heading shows.",
                    "Choose a different track.",
                ],
            },
            Step {
                text: "Load a different track from the right-click menu.",
                expected: "The track loads and does not play.",
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    "Right-click a track in the library.",
                    "Choose load on Deck A or Deck B.",
                    "Choose a different track.",
                ],
            },
            Step {
                text: "Load a different track by dropping a file from the desktop.",
                expected: "The track loads and does not play.",
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    "Drag a music file from the desktop to a deck.",
                    "Choose a file that is not already on the deck.",
                    "Check that the deck does not start.",
                ],
            },
            Step {
                text: "Play a track on Deck A.",
                expected: "Deck A is playing.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    "Load a track on Deck A and press PLAY.",
                    "Check that Deck A is not paused.",
                    "Stop waiting if the track does not play.",
                ],
            },
            Step {
                text: "Load a different track on Deck A and confirm LOAD when SLKTR asks.",
                expected: "Deck A stops and the new track waits.",
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    "Use any load method while Deck A plays.",
                    "Click LOAD in the question from SLKTR.",
                    "Check that the new track does not start.",
                ],
            },
        ],
    },
    TestDef {
        id: "L2",
        group: Group::Library,
        audience: Audience::Everyone,
        title: "RELINK a music folder",
        summary: "Adds a small test folder, saves a hot cue on a test track, moves the folder, checks that its tracks show MISSING, and checks that RELINK brings them back with the hot cue.",
        added_in: "0.2.2 Phase 2",
        minutes: 6,
        needs: &[],
        steps: &[
            Step {
                text: "SLKTR will add a small folder with short test tracks to your library. It copies your library first.",
                expected: "The test tracks are in the library.",
                kind: StepKind::Change(Action::AddTestTracks),
                help: &[
                    "Say yes so SLKTR can add its test tracks.",
                    "SLKTR copies your library first.",
                    "SLKTR removes its test tracks at the end.",
                ],
            },
            Step {
                text: "Load a test track on Deck A.",
                expected: "The test track is on Deck A.",
                kind: StepKind::Do,
                help: &[
                    "Find the test tracks in the library.",
                    "Load one on Deck A.",
                    "Do not start it.",
                ],
            },
            Step {
                text: "Click an empty hot cue on Deck A to save hot cue 1.",
                expected: "Hot cue 1 is saved with the test track.",
                kind: StepKind::Do,
                help: &[
                    "Move the track to the place you want.",
                    "Click an empty hot cue on Deck A.",
                    "Hot cue 1 is one of the four numbered boxes.",
                ],
            },
            Step {
                text: "SLKTR will move its test folder to a new place, so the library loses its test tracks.",
                expected: "The test folder is moved.",
                kind: StepKind::Change(Action::MoveTestTracks),
                help: &[
                    "Say yes so SLKTR can move its test folder.",
                    "Do not move any of your own files.",
                    "SLKTR removes its test tracks at the end.",
                ],
            },
            Step {
                text: "Wait while SLKTR checks the library.",
                expected: "The test tracks show MISSING.",
                kind: StepKind::Check(Check::TestTracksMissing),
                help: &[
                    "Look for MISSING beside the test tracks.",
                    "Wait for the library to finish loading.",
                    "Try again if the library is still busy.",
                ],
            },
            Step {
                text: "Click RELINK beside a test track that shows MISSING, and choose the moved test folder.",
                expected: "The test tracks are found again.",
                kind: StepKind::Do,
                help: &[
                    "The moved test folder is inside SLKTR's equipment test folder.",
                    "Choose the folder that holds the short test tracks.",
                    "Try again if the wrong folder is chosen.",
                ],
            },
            Step {
                text: "Wait while SLKTR checks the test tracks.",
                expected: "The test tracks are found again with their hot cue.",
                kind: StepKind::Check(Check::TestTracksRelinked),
                help: &[
                    "Check that the test tracks are no longer MISSING.",
                    "Check that hot cue 1 is still saved.",
                    "Try RELINK again if the tracks stay missing.",
                ],
            },
            Step {
                text: "SLKTR will remove its test tracks and put your library back.",
                expected: "The test tracks are removed.",
                kind: StepKind::Change(Action::RemoveTestTracks),
                help: &[
                    "Say yes so SLKTR can remove its test tracks.",
                    "Your own tracks and crates stay.",
                    "Check the library when it finishes.",
                ],
            },
        ],
    },
    TestDef {
        id: "P1",
        group: Group::Platform,
        audience: Audience::Mac,
        title: "First start on a Mac",
        summary: "Installs SLKTR on a clean Mac and checks the microphone question and the Privacy and Security list.",
        added_in: "0.2.0",
        minutes: 5,
        needs: &[],
        steps: &[
            Step {
                text: "On a Mac that has never run SLKTR, download the release and follow the Mac install steps in the manual.",
                expected: "SLKTR opens and every step matches the manual.",
                kind: StepKind::Do,
                help: &[
                    "Use a Mac that has never run SLKTR.",
                    "Follow the manual's Mac install steps exactly.",
                    "Write down anything that differs.",
                ],
            },
            Step {
                text: "Compare every install step with the manual.",
                expected: "Every install step matches.",
                kind: StepKind::Ask {
                    question: "Did every install step match what you saw?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Read each install step in the manual again.",
                    "Try again on a clean Mac if you can.",
                    "Write down the first step that differed.",
                ],
            },
            Step {
                text: "Set a deck to LIVE (the FILE / LIVE button at the top of the deck) or turn on MIC.",
                expected: "macOS asks for the microphone.",
                kind: StepKind::Do,
                help: &[
                    "Click LIVE at the top of a deck and choose an input.",
                    "Or turn on MIC in the top bar.",
                    "Watch for the macOS question.",
                ],
            },
            Step {
                text: "Look at the macOS question and at Privacy and Security in System Settings.",
                expected: "macOS asks for the microphone and SLKTR appears in Privacy and Security.",
                kind: StepKind::Ask {
                    question: "Did macOS ask for the microphone, and does SLKTR appear in Privacy and Security?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Open System Settings, then Privacy and Security.",
                    "Look under Microphone.",
                    "Check that the SLKTR switch is listed.",
                ],
            },
        ],
    },
    TestDef {
        id: "P2",
        group: Group::Platform,
        audience: Audience::Linux,
        title: "First start on Linux",
        summary: "Installs SLKTR on a clean Linux computer, plays a track and checks that no extra package is missing from the manual.",
        added_in: "0.2.0",
        minutes: 5,
        needs: &[],
        steps: &[
            Step {
                text: "On a computer that has never run SLKTR, download the release and follow the Linux install steps in the manual.",
                expected: "SLKTR opens and every step matches the manual.",
                kind: StepKind::Do,
                help: &[
                    "Use a computer that has never run SLKTR.",
                    "Follow the manual's Linux install steps exactly.",
                    "Write down anything that differs.",
                ],
            },
            Step {
                text: "Compare every install step with the manual.",
                expected: "Every install step matches.",
                kind: StepKind::Ask {
                    question: "Did every install step match what you saw?",
                    good: YesNo::Yes,
                },
                help: &[
                    "Read each install step in the manual again.",
                    "Try again on a clean computer if you can.",
                    "Write down the first step that differed.",
                ],
            },
            Step {
                text: "Play a track on Deck A.",
                expected: "Deck A plays sound.",
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    "Load a track on Deck A and press PLAY.",
                    "Choose an output in the audio window.",
                    "Check that Deck A is not paused.",
                ],
            },
            Step {
                text: "Check whether you had to install any package that the manual does not name.",
                expected: "No extra package was missing from the manual.",
                kind: StepKind::Ask {
                    question: "Did any package need to be installed that the manual does not name?",
                    good: YesNo::No,
                },
                help: &[
                    "Read the install steps in the manual again.",
                    "Write down the name of any extra package.",
                    "Try the install again on a clean computer.",
                ],
            },
        ],
    },
];

pub fn find(id: &str) -> Option<&'static TestDef> {
    TESTS.iter().find(|test| test.id.eq_ignore_ascii_case(id))
}

fn audience_text(audience: Audience) -> Option<&'static str> {
    match audience {
        Audience::Everyone => None,
        Audience::Windows => Some("Windows users"),
        Audience::Mac => Some("Mac users"),
        Audience::Linux => Some("Linux users"),
        Audience::Developer => Some("developers only"),
    }
}

fn need_text(need: Need) -> &'static str {
    match need {
        Need::AsioOutput => "an ASIO sound interface",
        Need::ChosenOutput => "a Windows sound output chosen by name, not System Default",
        Need::DefaultOutput => "Windows with System Default as the sound output",
        Need::Headphones => "a headphone output",
        Need::Controller => "a MIDI controller",
        Need::VolumeFaders => "a controller with volume faders",
        Need::BandKnob => "a controller with band knobs",
        Need::LoadButton => "a controller with a load button",
        Need::TwoControls => "two mapped controls that move one setting",
        Need::Turntable => "a turntable",
        Need::LineTurntable => "a turntable on a line input, without a phono preamp",
        Need::TimecodeRecord => "a timecode control record",
        Need::SplitterCable => "a stereo splitter cable",
        Need::OldMapping => "a mapping saved in 0.2.1 or earlier",
    }
}

fn needs_text(test: &TestDef) -> String {
    if test.needs.is_empty() {
        return "nothing extra".into();
    }
    let mut needs: Vec<&str> = test.needs.iter().map(|need| need_text(*need)).collect();
    if needs.iter().any(|need| need.starts_with("a controller")) {
        needs.retain(|need| *need != need_text(Need::Controller));
    }
    needs.join(", ")
}

/// Every test with its steps, as Markdown. The same input always gives the same text.
pub fn markdown() -> String {
    let mut out = String::new();
    for (index, test) in TESTS.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "### {}. {}\n\n{}\n\n",
            test.id, test.title, test.summary
        ));
        if let Some(audience) = audience_text(test.audience) {
            out.push_str(&format!("- For: {audience}\n"));
        }
        out.push_str(&format!("- Needs: {}\n", needs_text(test)));
        out.push_str(&format!("- Time: about {} minutes\n\n", test.minutes));
        for (step_index, step) in test.steps.iter().enumerate() {
            let mut line = |text: String| out.push_str(&format!("{text}\n"));
            line(format!("{}. {}", step_index + 1, step.text));
            let checked_by = match step.kind {
                StepKind::Ask { question, .. } => {
                    line(format!("   - **Question:** {question}"));
                    "you"
                }
                StepKind::Do => "you",
                StepKind::Check(_) => "SLKTR",
                StepKind::Change(_) => "SLKTR, after you say yes",
            };
            line(format!("   - **Expected:** {}", step.expected));
            line(format!("   - **Checked by:** {checked_by}"));
            line(format!("   - **If not:** {}", step.help.join(" ")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn all_text(test: &TestDef) -> Vec<String> {
        let mut texts = vec![test.title.to_string(), test.summary.to_string()];
        for step in test.steps {
            texts.push(step.text.to_string());
            texts.push(step.expected.to_string());
            if let StepKind::Ask { question, .. } = step.kind {
                texts.push(question.to_string());
            }
            for help in step.help {
                texts.push((*help).to_string());
            }
        }
        texts
    }

    #[test]
    fn ids_are_unique_and_in_order() {
        let expected = [
            "A1", "A2", "A3", "A4", "A5", "A6", "A7", "M1", "M2", "M3", "M4", "M5", "M6", "M7",
            "V1", "V2", "V3", "V4", "V5", "L1", "L2", "P1", "P2",
        ];
        let actual: Vec<&str> = TESTS.iter().map(|test| test.id).collect();
        assert_eq!(actual, expected);
        let unique: BTreeSet<&str> = actual.iter().copied().collect();
        assert_eq!(unique.len(), actual.len());
    }

    #[test]
    fn audiences_match_the_plan() {
        for test in TESTS {
            let expected = match test.id {
                "A1" | "A6" | "A7" => Audience::Windows,
                "P1" => Audience::Mac,
                "P2" => Audience::Linux,
                "V5" => Audience::Developer,
                _ => Audience::Everyone,
            };
            assert_eq!(test.audience, expected, "audience of {}", test.id);
        }
    }

    #[test]
    fn every_test_is_plain_short_and_complete() {
        for test in TESTS {
            assert!(
                !test.title.is_empty() && test.title.len() <= 40,
                "title of {}",
                test.id
            );
            assert!(test.summary.len() >= 30, "summary of {}", test.id);
            assert!(!test.steps.is_empty(), "steps of {}", test.id);
            assert!(test.steps.len() <= 11, "too many steps in {}", test.id);
            let mut waiting_minutes = 0u16;
            for step in test.steps {
                assert!(!step.text.trim().is_empty(), "text in {}", test.id);
                assert!(!step.expected.trim().is_empty(), "expected in {}", test.id);
                assert!(
                    (1..=3).contains(&step.help.len()),
                    "help count in {}",
                    test.id
                );
                for help in step.help {
                    assert!(!help.trim().is_empty(), "empty help in {}", test.id);
                }
                if let StepKind::Check(Check::NoNewDropouts { minutes }) = step.kind {
                    waiting_minutes = waiting_minutes.saturating_add(minutes);
                }
            }
            assert!(
                test.minutes >= waiting_minutes,
                "minutes of {} is shorter than its waiting steps",
                test.id
            );
            for text in all_text(test) {
                assert!(text.is_ascii(), "non-ASCII text in {}: {text:?}", test.id);
                let lower = text.to_ascii_lowercase();
                assert!(
                    !lower.contains("press enter"),
                    "press Enter in {}: {text:?}",
                    test.id
                );
                assert!(
                    !lower
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .any(|word| word == "type"),
                    "type in {}: {text:?}",
                    test.id
                );
            }
        }
    }

    #[test]
    fn every_check_and_action_is_used() {
        let mut checks = 0;
        let mut actions = 0;
        for test in TESTS {
            for step in test.steps {
                match step.kind {
                    StepKind::Check(_) => checks += 1,
                    StepKind::Change(_) => actions += 1,
                    _ => {}
                }
            }
        }
        assert!(checks >= 20);
        assert!(actions >= 10);
    }

    #[test]
    fn changes_are_put_back() {
        for test in TESTS {
            let steps = test.steps;
            let mut buffer_changed = false;
            let mut pickup_on = false;
            let mut added = false;
            let mut moved = false;
            for step in steps {
                if let StepKind::Change(action) = step.kind {
                    match action {
                        Action::SmallBuffer => {
                            assert!(!buffer_changed, "double small buffer in {}", test.id);
                            buffer_changed = true;
                        }
                        Action::NormalBuffer => {
                            assert!(
                                buffer_changed,
                                "normal buffer before small buffer in {}",
                                test.id
                            );
                            buffer_changed = false;
                        }
                        Action::PickupOn => {
                            pickup_on = true;
                        }
                        Action::PickupOff => {
                            pickup_on = false;
                        }
                        Action::AddTestTracks => added = true,
                        Action::MoveTestTracks => moved = true,
                        Action::RemoveTestTracks => {
                            assert!(added || moved, "remove without add in {}", test.id);
                            added = false;
                            moved = false;
                        }
                        Action::SetIsolator(_) | Action::IsolatorSweep => {}
                    }
                }
            }
            assert!(!buffer_changed, "small buffer left changed in {}", test.id);
            assert!(!pickup_on, "pickup left on in {}", test.id);
            assert!(!added && !moved, "test tracks left changed in {}", test.id);
        }
    }

    #[test]
    fn markdown_is_stable_ascii_and_has_lf_endings() {
        let first = markdown();
        let second = markdown();
        assert_eq!(first, second);
        assert!(first.is_ascii());
        assert!(!first.contains('\r'));
        for test in TESTS {
            assert!(
                first.contains(&format!("### {}. {}\n", test.id, test.title)),
                "heading missing for {}",
                test.id
            );
            assert!(first.contains(&format!("- Time: about {} minutes\n", test.minutes)));
        }
        assert!(first.contains("**Checked by:** SLKTR\n"));
        assert!(first.contains("**Checked by:** you\n"));
    }

    #[test]
    fn the_manual_lists_every_test() {
        let manual = include_str!("../../../docs/equipment-tests.md");
        let row = |test: &TestDef| {
            format!(
                "| `{}` | {} | {} | {} min |",
                test.id,
                test.title,
                needs_text(test),
                test.minutes
            )
        };
        let wanted: Vec<String> = TESTS
            .iter()
            .filter(|test| test.audience != Audience::Developer)
            .map(row)
            .collect();
        let listed: Vec<&str> = manual
            .lines()
            .map(str::trim_end)
            .filter(|line| line.starts_with("| `"))
            .collect();
        assert_eq!(listed, wanted, "Update docs/equipment-tests.md");
    }

    #[test]
    fn a7_has_the_required_words() {
        let a7 = find("A7").expect("A7 exists");
        let text: String = all_text(a7).join(" ");
        let lower = text.to_ascii_lowercase();
        assert!(lower.contains("close builds and other heavy programs first"));
        assert!(lower.contains("minimum"));
    }
}
