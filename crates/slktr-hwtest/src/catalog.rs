//! The tests. This is their only source: the terminal, MCP and the documentation all read it.

use crate::model::{Action, Audience, Check, Group, Need, Step, StepKind, TestDef, YesNo};
use slktr_core::i18n::TextKey;
use slktr_ipc::protocol::{DeckId, DvsMode, IsolatorMode};

pub static TESTS: &[TestDef] = &[
    TestDef {
        id: "A1",
        group: Group::Audio,
        audience: Audience::Windows,
        title: TextKey::AssistedTestA1Title,
        summary: TextKey::AssistedTestA1Summary,
        added_in: "0.2.2 Phase 1",
        minutes: 14,
        needs: &[Need::AsioOutput],
        steps: &[
            Step {
                text: TextKey::AssistedTestA1Step1Do,
                expected: TextKey::AssistedTestA1Step1Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedSharedOpenSettingsAudioRouting,
                    TextKey::AssistedTestA1Step1Help1,
                    TextKey::AssistedSharedClickApply,
                ],
            },
            Step {
                text: TextKey::AssistedSharedPlayATrackOnDeckA,
                expected: TextKey::AssistedSharedDeckAIsPlaying,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedLoadATrackOnDeckA,
                    TextKey::AssistedTestA1Step2Help1,
                    TextKey::AssistedSharedStopWaitingIfTheTrackDoes,
                ],
            },
            Step {
                text: TextKey::AssistedTestA1Step3Do,
                expected: TextKey::AssistedSharedNoNewDropoutsAreCountedIn,
                kind: StepKind::Check(Check::NoNewDropouts { minutes: 10 }),
                help: &[
                    TextKey::AssistedSharedKeepDeckAPlayingTheWhole,
                    TextKey::AssistedSharedStartThisStepAgainIfThe,
                    TextKey::AssistedSharedStopWaitingIfYouNeedTo,
                ],
            },
            Step {
                text: TextKey::AssistedTestA1Step4Do,
                expected: TextKey::AssistedSharedDeckAIsPaused,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedSharedClickPlayOnDeckASo,
                    TextKey::AssistedSharedSetALiveDeckToFile,
                ],
            },
            Step {
                text: TextKey::AssistedTestA1Step5Do,
                expected: TextKey::AssistedTestA1Step5Expected,
                kind: StepKind::Change(Action::SmallBuffer),
                help: &[
                    TextKey::AssistedTestA1Step5Help1,
                    TextKey::AssistedSharedPauseBothDecksFirst,
                    TextKey::AssistedSharedCheckTheSoundBufferSizeIn,
                ],
            },
            Step {
                text: TextKey::AssistedTestA1Step6Do,
                expected: TextKey::AssistedSharedTheDropoutCountRisesWhenYou,
                kind: StepKind::Check(Check::NewDropouts),
                help: &[
                    TextKey::AssistedSharedKeepDeckAPlaying,
                    TextKey::AssistedSharedStartAVideoExportOrAnother,
                    TextKey::AssistedSharedStopWaitingIfTheCountDoes,
                ],
            },
            Step {
                text: TextKey::AssistedSharedThinkBackToTheLastStep,
                expected: TextKey::AssistedSharedYouHeardADropout,
                kind: StepKind::Ask {
                    question: TextKey::AssistedSharedDidYouHearADropout,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedSharedListenOnSpeakersYouCanHear,
                    TextKey::AssistedSharedTurnTheSpeakersUpALittle,
                    TextKey::AssistedSharedTryAgainIfYouAreNot,
                ],
            },
            Step {
                text: TextKey::AssistedTestA1Step8Do,
                expected: TextKey::AssistedSharedDeckAIsPaused,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedSharedClickPlayOnDeckASo,
                    TextKey::AssistedSharedSetALiveDeckToFile,
                ],
            },
            Step {
                text: TextKey::AssistedTestA1Step9Do,
                expected: TextKey::AssistedTestA1Step9Expected,
                kind: StepKind::Change(Action::NormalBuffer),
                help: &[
                    TextKey::AssistedTestA1Step9Help1,
                    TextKey::AssistedSharedCheckTheSoundBufferSizeIn,
                    TextKey::AssistedTestA1Step9Help2,
                ],
            },
        ],
    },
    TestDef {
        id: "A2",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestA2Title,
        summary: TextKey::AssistedTestA2Summary,
        added_in: "0.2.2 Phase 1",
        minutes: 3,
        needs: &[Need::Headphones],
        steps: &[
            Step {
                text: TextKey::AssistedSharedTurnOnDeckAsHeadphoneButton,
                expected: TextKey::AssistedSharedDeckAIsInTheHeadphones,
                kind: StepKind::Check(Check::HeadphoneCueOn(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedClickTheHeadphoneSignOnThe,
                    TextKey::AssistedTestA2Step1Help1,
                    TextKey::AssistedTestA2Step1Help2,
                ],
            },
            Step {
                text: TextKey::AssistedSharedPlayATrackOnDeckA,
                expected: TextKey::AssistedSharedDeckAIsPlaying,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedLoadATrackOnDeckA,
                    TextKey::AssistedSharedCheckThatDeckAIsNot,
                    TextKey::AssistedSharedStopWaitingIfTheTrackDoes,
                ],
            },
            Step {
                text: TextKey::AssistedTestA2Step3Do,
                expected: TextKey::AssistedTestA2Step3Expected,
                kind: StepKind::Check(Check::VolumeSilent(DeckId::A)),
                help: &[
                    TextKey::AssistedTestA2Step3Help1,
                    TextKey::AssistedTestA2Step3Help2,
                    TextKey::AssistedTestA2Step3Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestA2Step4Do,
                expected: TextKey::AssistedTestA2Step4Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestA2Step4Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestA2Step4Help1,
                    TextKey::AssistedTestA2Step4Help2,
                    TextKey::AssistedTestA2Step4Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestA2Step5Do,
                expected: TextKey::AssistedTestA2Step5Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestA2Step5Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedSharedTurnPhonesUpALittle,
                    TextKey::AssistedSharedTurnCueMixToTheLeft,
                    TextKey::AssistedTestA2Step5Help1,
                ],
            },
            Step {
                text: TextKey::AssistedTestA2Step6Do,
                expected: TextKey::AssistedTestA2Step6Expected,
                kind: StepKind::Check(Check::GainMoves(DeckId::A)),
                help: &[
                    TextKey::AssistedTestA2Step6Help1,
                    TextKey::AssistedTestA2Step6Help2,
                    TextKey::AssistedTestA2Step6Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestA2Step7Do,
                expected: TextKey::AssistedTestA2Step7Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestA2Step7Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedSharedTurnPhonesUpALittle,
                    TextKey::AssistedTestA2Step7Help1,
                    TextKey::AssistedTestA2Step7Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestA2Step8Do,
                expected: TextKey::AssistedTestA2Step8Expected,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::B)),
                help: &[
                    TextKey::AssistedSharedLoadATrackOnDeckB,
                    TextKey::AssistedTestA2Step8Help1,
                    TextKey::AssistedTestA2Step8Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestA2Step9Do,
                expected: TextKey::AssistedTestA2Step9Expected,
                kind: StepKind::Check(Check::VolumeSilent(DeckId::B)),
                help: &[
                    TextKey::AssistedSharedPressTabToShowTheTall,
                    TextKey::AssistedTestA2Step9Help1,
                    TextKey::AssistedTestA2Step9Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestA2Step10Do,
                expected: TextKey::AssistedTestA2Step10Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestA2Step10Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestA2Step10Help1,
                    TextKey::AssistedSharedTurnPhonesUpALittle,
                    TextKey::AssistedTestA2Step10Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestA2Step11Do,
                expected: TextKey::AssistedTestA2Step11Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestA2Step11Help1,
                    TextKey::AssistedTestA2Step11Help2,
                ],
            },
        ],
    },
    TestDef {
        id: "A3",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestA3Title,
        summary: TextKey::AssistedTestA3Summary,
        added_in: "0.2.2 Phase 1",
        minutes: 2,
        needs: &[],
        steps: &[
            Step {
                text: TextKey::AssistedTestA3Step1Do,
                expected: TextKey::AssistedSharedDeckAIsPlaying,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    TextKey::AssistedTestA3Step1Help1,
                    TextKey::AssistedTestA3Step1Help2,
                    TextKey::AssistedTestA3Step1Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestA3Step2Do,
                expected: TextKey::AssistedTestA3Step2Expected,
                kind: StepKind::Change(Action::IsolatorSweep),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanChange,
                    TextKey::AssistedTestA3Step2Help1,
                    TextKey::AssistedSharedYourOwnIsolatorModeComesBack,
                ],
            },
            Step {
                text: TextKey::AssistedTestA3Step3Do,
                expected: TextKey::AssistedSharedNoClickOrGapIsHeard,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestA3Step3Question,
                    good: YesNo::No,
                },
                help: &[
                    TextKey::AssistedTestA3Step3Help1,
                    TextKey::AssistedTestA3Step3Help2,
                    TextKey::AssistedTestA3Step3Help3,
                ],
            },
        ],
    },
    TestDef {
        id: "A4",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestA4Title,
        summary: TextKey::AssistedTestA4Summary,
        added_in: "0.2.2 Phase 1",
        minutes: 2,
        needs: &[],
        steps: &[
            Step {
                text: TextKey::AssistedSharedPlayATrackOnDeckA,
                expected: TextKey::AssistedSharedDeckAIsPlaying,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedLoadATrackOnDeckA,
                    TextKey::AssistedSharedCheckThatDeckAIsNot,
                    TextKey::AssistedSharedStopWaitingIfTheTrackDoes,
                ],
            },
            Step {
                text: TextKey::AssistedTestA4Step2Do,
                expected: TextKey::AssistedTestA4Step2Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestA4Step2Help1,
                    TextKey::AssistedTestA4Step2Help2,
                    TextKey::AssistedSharedPressTabToSeeTheVolume,
                ],
            },
            Step {
                text: TextKey::AssistedTestA4Step3Do,
                expected: TextKey::AssistedTestA4Step3Expected,
                kind: StepKind::Check(Check::VolumeSilent(DeckId::A)),
                help: &[
                    TextKey::AssistedTestA4Step3Help1,
                    TextKey::AssistedSharedCheckThatGainVolShowsVol,
                    TextKey::AssistedSharedPressTabToSeeTheVolume,
                ],
            },
            Step {
                text: TextKey::AssistedTestA4Step4Do,
                expected: TextKey::AssistedTestA4Step4Expected,
                kind: StepKind::Check(Check::VolumeBackToNormal(DeckId::A)),
                help: &[
                    TextKey::AssistedTestA4Step4Help1,
                    TextKey::AssistedSharedCheckThatGainVolShowsVol,
                    TextKey::AssistedTestA4Step4Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestA4Step5Do,
                expected: TextKey::AssistedTestA4Step5Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestA4Step5Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestA4Step5Help1,
                    TextKey::AssistedTestA4Step5Help2,
                    TextKey::AssistedTestA4Step5Help3,
                ],
            },
        ],
    },
    TestDef {
        id: "A5",
        group: Group::Audio,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestA5Title,
        summary: TextKey::AssistedTestA5Summary,
        added_in: "0.2.0",
        minutes: 2,
        needs: &[Need::SplitterCable],
        steps: &[
            Step {
                text: TextKey::AssistedTestA5Step1Do,
                expected: TextKey::AssistedTestA5Step1Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestA5Step1Help1,
                    TextKey::AssistedTestA5Step1Help2,
                    TextKey::AssistedTestA5Step1Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestA5Step2Do,
                expected: TextKey::AssistedTestA5Step2Expected,
                kind: StepKind::Check(Check::SplitOn),
                help: &[
                    TextKey::AssistedTestA5Step2Help1,
                    TextKey::AssistedTestA5Step2Help2,
                    TextKey::AssistedTestA5Step2Help3,
                ],
            },
            Step {
                text: TextKey::AssistedSharedTurnOnDeckAsHeadphoneButton,
                expected: TextKey::AssistedSharedDeckAIsInTheHeadphones,
                kind: StepKind::Check(Check::HeadphoneCueOn(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedClickTheHeadphoneSignOnThe,
                    TextKey::AssistedSharedTurnCueMixToTheLeft,
                    TextKey::AssistedTestA5Step3Help1,
                ],
            },
            Step {
                text: TextKey::AssistedSharedPlayATrackOnDeckA,
                expected: TextKey::AssistedSharedDeckAIsPlaying,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedLoadATrackOnDeckA,
                    TextKey::AssistedTestA5Step4Help1,
                    TextKey::AssistedTestA5Step4Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestA5Step5Do,
                expected: TextKey::AssistedTestA5Step5Expected,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::B)),
                help: &[
                    TextKey::AssistedSharedLoadATrackOnDeckB,
                    TextKey::AssistedTestA5Step5Help1,
                    TextKey::AssistedTestA5Step5Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestA5Step6Do,
                expected: TextKey::AssistedTestA5Step6Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestA5Step6Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestA5Step6Help1,
                    TextKey::AssistedTestA5Step6Help2,
                    TextKey::AssistedTestA5Step6Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestA5Step7Do,
                expected: TextKey::AssistedTestA5Step7Expected,
                kind: StepKind::Do,
                help: &[TextKey::AssistedTestA5Step7Help1],
            },
        ],
    },
    TestDef {
        id: "A6",
        group: Group::Audio,
        audience: Audience::Windows,
        title: TextKey::AssistedTestA6Title,
        summary: TextKey::AssistedTestA6Summary,
        added_in: "0.2.2 Phase 4",
        minutes: 14,
        needs: &[Need::ChosenOutput],
        steps: &[
            Step {
                text: TextKey::AssistedTestA6Step1Do,
                expected: TextKey::AssistedTestA6Step1Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedSharedOpenSettingsAudioRouting,
                    TextKey::AssistedTestA6Step1Help1,
                    TextKey::AssistedSharedClickApply,
                ],
            },
            Step {
                text: TextKey::AssistedSharedPlayATrackOnDeckA,
                expected: TextKey::AssistedTestA6Step2Expected,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedLoadATrackOnDeckA,
                    TextKey::AssistedTestA6Step2Help1,
                    TextKey::AssistedSharedListenOnSpeakersYouCanHear,
                ],
            },
            Step {
                text: TextKey::AssistedTestA6Step3Do,
                expected: TextKey::AssistedSharedNoNewDropoutsAreCountedIn,
                kind: StepKind::Check(Check::NoNewDropouts { minutes: 10 }),
                help: &[
                    TextKey::AssistedSharedKeepDeckAPlayingTheWhole,
                    TextKey::AssistedSharedStartThisStepAgainIfThe,
                    TextKey::AssistedSharedStopWaitingIfYouNeedTo,
                ],
            },
            Step {
                text: TextKey::AssistedTestA6Step4Do,
                expected: TextKey::AssistedSharedTheDropoutCountRisesWhenYou,
                kind: StepKind::Check(Check::NewDropouts),
                help: &[
                    TextKey::AssistedSharedKeepDeckAPlaying,
                    TextKey::AssistedSharedStartAVideoExportOrAnother,
                    TextKey::AssistedSharedStopWaitingIfTheCountDoes,
                ],
            },
            Step {
                text: TextKey::AssistedSharedThinkBackToTheLastStep,
                expected: TextKey::AssistedSharedYouHeardADropout,
                kind: StepKind::Ask {
                    question: TextKey::AssistedSharedDidYouHearADropout,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedSharedListenOnSpeakersYouCanHear,
                    TextKey::AssistedSharedTurnTheSpeakersUpALittle,
                    TextKey::AssistedSharedTryAgainIfYouAreNot,
                ],
            },
        ],
    },
    TestDef {
        id: "A7",
        group: Group::Audio,
        audience: Audience::Windows,
        title: TextKey::AssistedTestA7Title,
        summary: TextKey::AssistedTestA7Summary,
        added_in: "0.2.2 Phase 4",
        minutes: 12,
        needs: &[Need::DefaultOutput],
        steps: &[
            Step {
                text: TextKey::AssistedSharedCloseBuildsAndOtherHeavyPrograms,
                expected: TextKey::AssistedTestA7Step1Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedSharedCloseBuildsAndOtherHeavyPrograms,
                    TextKey::AssistedTestA7Step1Help1,
                    TextKey::AssistedTestA7Step1Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestA7Step2Do,
                expected: TextKey::AssistedTestA7Step2Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedSharedOpenSettingsAudioRouting,
                    TextKey::AssistedTestA7Step2Help1,
                    TextKey::AssistedSharedClickApply,
                ],
            },
            Step {
                text: TextKey::AssistedSharedPlayATrackOnDeckA,
                expected: TextKey::AssistedTestA7Step3Expected,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedLoadATrackOnDeckA,
                    TextKey::AssistedTestA7Step3Help1,
                    TextKey::AssistedSharedListenOnSpeakersYouCanHear,
                ],
            },
            Step {
                text: TextKey::AssistedTestA7Step4Do,
                expected: TextKey::AssistedTestA7Step4Expected,
                kind: StepKind::Check(Check::NoNewDropouts { minutes: 10 }),
                help: &[
                    TextKey::AssistedTestA7Step4Help1,
                    TextKey::AssistedSharedKeepDeckAPlayingTheWhole,
                ],
            },
            Step {
                text: TextKey::AssistedTestA7Step5Do,
                expected: TextKey::AssistedSharedNoClickOrGapIsHeard,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestA7Step5Question,
                    good: YesNo::No,
                },
                help: &[
                    TextKey::AssistedSharedListenOnSpeakersYouCanHear,
                    TextKey::AssistedTestA7Step5Help1,
                    TextKey::AssistedSharedTryAgainIfYouAreNot,
                ],
            },
        ],
    },
    TestDef {
        id: "M1",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestM1Title,
        summary: TextKey::AssistedTestM1Summary,
        added_in: "0.2.2 Phase 1",
        minutes: 3,
        needs: &[Need::Controller, Need::VolumeFaders],
        steps: &[
            Step {
                text: TextKey::AssistedTestM1Step1Do,
                expected: TextKey::AssistedTestM1Step1Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestM1Step1Help1,
                    TextKey::AssistedTestM1Step1Help2,
                    TextKey::AssistedTestM1Step1Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestM1Step2Do,
                expected: TextKey::AssistedSharedAVolMovesFromSilentTo,
                kind: StepKind::Check(Check::VolumeFaderRange(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedTurnPickupOffIfItIs,
                    TextKey::AssistedSharedMoveTheFaderSlowlyFromThe,
                    TextKey::AssistedTestM1Step2Help1,
                ],
            },
            Step {
                text: TextKey::AssistedTestM1Step3Do,
                expected: TextKey::AssistedTestM1Step3Expected,
                kind: StepKind::Check(Check::VolumeFaderRange(DeckId::B)),
                help: &[
                    TextKey::AssistedSharedTurnPickupOffIfItIs,
                    TextKey::AssistedSharedMoveTheFaderSlowlyFromThe,
                    TextKey::AssistedTestM1Step3Help1,
                ],
            },
        ],
    },
    TestDef {
        id: "M2",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestM2Title,
        summary: TextKey::AssistedTestM2Summary,
        added_in: "0.2.2 Phase 1",
        minutes: 6,
        needs: &[Need::Controller, Need::BandKnob],
        steps: &[
            Step {
                text: TextKey::AssistedTestM2Step1Do,
                expected: TextKey::AssistedSharedTheIsolatorModeIsClub,
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::Club)),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanChange,
                    TextKey::AssistedSharedYourOwnIsolatorModeComesBack,
                    TextKey::AssistedSharedNoMusicIsNeededForThis,
                ],
            },
            Step {
                text: TextKey::AssistedTestM2Step2Do,
                expected: TextKey::AssistedSharedFullyLeftIsSilentTheMiddle,
                kind: StepKind::Check(Check::BandKnobRange(IsolatorMode::Club)),
                help: &[
                    TextKey::AssistedSharedClickFxIsoInTheTop,
                    TextKey::AssistedSharedTurnTheKnobSlowlyThroughThe,
                    TextKey::AssistedSharedCheckInTheMidiRowThat,
                ],
            },
            Step {
                text: TextKey::AssistedTestM2Step3Do,
                expected: TextKey::AssistedTestM2Step3Expected,
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::Standard)),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanChange,
                    TextKey::AssistedSharedKeepYourHandsOffTheKnob,
                    TextKey::AssistedSharedYourOwnIsolatorModeComesBack,
                ],
            },
            Step {
                text: TextKey::AssistedSharedTurnTheSameSoundBandKnob,
                expected: TextKey::AssistedSharedFullyLeftIsSilentTheMiddle,
                kind: StepKind::Check(Check::BandKnobRange(IsolatorMode::Standard)),
                help: &[
                    TextKey::AssistedSharedTurnTheKnobSlowlyThroughThe,
                    TextKey::AssistedSharedUseTheSameKnobAsBefore,
                    TextKey::AssistedSharedCheckInTheMidiRowThat,
                ],
            },
            Step {
                text: TextKey::AssistedTestM2Step5Do,
                expected: TextKey::AssistedSharedTheIsolatorModeIsSoundSystem,
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::SoundSystem)),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanChange,
                    TextKey::AssistedSharedKeepYourHandsOffTheKnob,
                    TextKey::AssistedSharedYourOwnIsolatorModeComesBack,
                ],
            },
            Step {
                text: TextKey::AssistedSharedTurnTheSameSoundBandKnob,
                expected: TextKey::AssistedTestM2Step6Expected,
                kind: StepKind::Check(Check::BandKnobRange(IsolatorMode::SoundSystem)),
                help: &[
                    TextKey::AssistedSharedTurnTheKnobSlowlyThroughThe,
                    TextKey::AssistedSharedUseTheSameKnobAsBefore,
                    TextKey::AssistedSharedCheckInTheMidiRowThat,
                ],
            },
        ],
    },
    TestDef {
        id: "M3",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestM3Title,
        summary: TextKey::AssistedTestM3Summary,
        added_in: "0.2.2 Phase 1",
        minutes: 5,
        needs: &[Need::Controller, Need::BandKnob],
        steps: &[
            Step {
                text: TextKey::AssistedSharedSlktrWillTurnOnPickupPress,
                expected: TextKey::AssistedSharedPickupIsOn,
                kind: StepKind::Change(Action::PickupOn),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanTurn,
                    TextKey::AssistedSharedPickupIsInTheMidiRow,
                    TextKey::AssistedSharedSlktrPutsYourSettingBackAt,
                ],
            },
            Step {
                text: TextKey::AssistedTestM3Step2Do,
                expected: TextKey::AssistedSharedTheIsolatorModeIsClub,
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::Club)),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanChange,
                    TextKey::AssistedSharedNoMusicIsNeededForThis,
                    TextKey::AssistedSharedYourOwnIsolatorModeComesBack,
                ],
            },
            Step {
                text: TextKey::AssistedTestM3Step3Do,
                expected: TextKey::AssistedTestM3Step3Expected,
                kind: StepKind::Check(Check::BandAt3Db),
                help: &[
                    TextKey::AssistedSharedClickFxIsoInTheTop,
                    TextKey::AssistedTestM3Step3Help1,
                    TextKey::AssistedSharedCheckInTheMidiRowThat,
                ],
            },
            Step {
                text: TextKey::AssistedTestM3Step4Do,
                expected: TextKey::AssistedSharedTheIsolatorModeIsSoundSystem,
                kind: StepKind::Change(Action::SetIsolator(IsolatorMode::SoundSystem)),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanChange,
                    TextKey::AssistedTestM3Step4Help1,
                    TextKey::AssistedSharedYourOwnIsolatorModeComesBack,
                ],
            },
            Step {
                text: TextKey::AssistedTestM3Step5Do,
                expected: TextKey::AssistedTestM3Step5Expected,
                kind: StepKind::Check(Check::BandWaitsForPickup),
                help: &[
                    TextKey::AssistedTestM3Step5Help1,
                    TextKey::AssistedTestM3Step5Help2,
                    TextKey::AssistedTestM3Step5Help3,
                ],
            },
            Step {
                text: TextKey::AssistedSharedSlktrWillTurnPickupOff,
                expected: TextKey::AssistedSharedPickupIsOff,
                kind: StepKind::Change(Action::PickupOff),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanPut,
                    TextKey::AssistedSharedIfPickupWasOnBeforeThe,
                    TextKey::AssistedSharedCheckPickupInTheMidiRow,
                ],
            },
        ],
    },
    TestDef {
        id: "M4",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestM4Title,
        summary: TextKey::AssistedTestM4Summary,
        added_in: "0.2.2 Phase 1",
        minutes: 5,
        needs: &[Need::Controller, Need::OldMapping],
        steps: &[
            Step {
                text: TextKey::AssistedTestM4Step1Do,
                expected: TextKey::AssistedTestM4Step1Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedSharedOpenTheMidiRowAtThe,
                    TextKey::AssistedTestM4Step1Help1,
                    TextKey::AssistedTestM4Step1Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestM4Step2Do,
                expected: TextKey::AssistedSharedAVolMovesFromSilentTo,
                kind: StepKind::Check(Check::VolumeFaderRange(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedTurnPickupOffIfItIs,
                    TextKey::AssistedTestM4Step2Help1,
                    TextKey::AssistedTestM4Step2Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestM4Step3Do,
                expected: TextKey::AssistedTestM4Step3Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestM4Step3Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestM4Step3Help1,
                    TextKey::AssistedTestM4Step3Help2,
                    TextKey::AssistedTestM4Step3Help3,
                ],
            },
            Step {
                text: TextKey::AssistedSharedCloseSlktr,
                expected: TextKey::AssistedSharedSlktrIsClosed,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedSharedCloseSlktr,
                    TextKey::AssistedSharedKeepTheOldMappingLoaded,
                    TextKey::AssistedSharedWaitUntilTheWindowIsGone,
                ],
            },
            Step {
                text: TextKey::AssistedTestM4Step5Do,
                expected: TextKey::AssistedTestM4Step5Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestM4Step5Help1,
                    TextKey::AssistedTestM4Step5Help2,
                    TextKey::AssistedSharedKeepTheOldMappingLoaded,
                ],
            },
            Step {
                text: TextKey::AssistedTestM4Step6Do,
                expected: TextKey::AssistedTestM4Step6Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestM4Step6Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestM4Step6Help1,
                    TextKey::AssistedTestM4Step6Help2,
                    TextKey::AssistedTestM4Step6Help3,
                ],
            },
            Step {
                text: TextKey::AssistedSharedLoadYourOwnMappingAgainIn,
                expected: TextKey::AssistedSharedYourOwnMappingIsBack,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestM4Step7Help1,
                    TextKey::AssistedSharedSlktrAlsoKeepsASafetyCopy,
                ],
            },
        ],
    },
    TestDef {
        id: "M5",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestM5Title,
        summary: TextKey::AssistedTestM5Summary,
        added_in: "0.2.2 Phase 2",
        minutes: 3,
        needs: &[Need::Controller, Need::LoadButton],
        steps: &[
            Step {
                text: TextKey::AssistedTestM5Step1Do,
                expected: TextKey::AssistedTestM5Step1Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestM5Step1Help1,
                    TextKey::AssistedTestM5Step1Help2,
                    TextKey::AssistedTestM5Step1Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestM5Step2Do,
                expected: TextKey::AssistedTestM5Step2Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestM5Step2Help1,
                    TextKey::AssistedTestM5Step2Help2,
                    TextKey::AssistedTestM5Step2Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestM5Step3Do,
                expected: TextKey::AssistedTestM5Step3Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestM5Step3Help1,
                    TextKey::AssistedTestM5Step3Help2,
                    TextKey::AssistedTestM5Step3Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestM5Step4Do,
                expected: TextKey::AssistedTestM5Step4Expected,
                kind: StepKind::Check(Check::LoadButtonWaits),
                help: &[
                    TextKey::AssistedTestM5Step4Help1,
                    TextKey::AssistedTestM5Step4Help2,
                    TextKey::AssistedTestM5Step4Help3,
                ],
            },
        ],
    },
    TestDef {
        id: "M6",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestM6Title,
        summary: TextKey::AssistedTestM6Summary,
        added_in: "0.2.2 Phase 4",
        minutes: 6,
        needs: &[Need::Controller, Need::VolumeFaders],
        steps: &[
            Step {
                text: TextKey::AssistedSharedSlktrWillTurnOnPickupPress,
                expected: TextKey::AssistedSharedPickupIsOn,
                kind: StepKind::Change(Action::PickupOn),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanTurn,
                    TextKey::AssistedSharedPickupIsInTheMidiRow,
                    TextKey::AssistedTestM6Step1Help1,
                ],
            },
            Step {
                text: TextKey::AssistedTestM6Step2Do,
                expected: TextKey::AssistedTestM6Step2Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedSharedPressTabToShowTheTall,
                    TextKey::AssistedTestM6Step2Help1,
                    TextKey::AssistedTestM6Step2Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestM6Step3Do,
                expected: TextKey::AssistedSharedAutodjIsOn,
                kind: StepKind::Check(Check::AutoDjOn),
                help: &[
                    TextKey::AssistedTestM6Step3Help1,
                    TextKey::AssistedSharedClickAutoInTheTopBar,
                    TextKey::AssistedSharedWaitUntilADeckStartsPlaying,
                ],
            },
            Step {
                text: TextKey::AssistedTestM6Step4Do,
                expected: TextKey::AssistedTestM6Step4Expected,
                kind: StepKind::Check(Check::BumpKeepsAutoDj),
                help: &[
                    TextKey::AssistedSharedKeepPickupOn,
                    TextKey::AssistedTestM6Step4Help1,
                    TextKey::AssistedTestM6Step4Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestM6Step5Do,
                expected: TextKey::AssistedTestM6Step5Expected,
                kind: StepKind::Check(Check::TakeoverStopsAutoDj),
                help: &[
                    TextKey::AssistedTestM6Step5Help1,
                    TextKey::AssistedSharedKeepPickupOn,
                    TextKey::AssistedTestM6Step5Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestM6Step6Do,
                expected: TextKey::AssistedTestM6Step6Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestM6Step6Help1,
                    TextKey::AssistedTestM6Step6Help2,
                    TextKey::AssistedSharedKeepPickupOn,
                ],
            },
            Step {
                text: TextKey::AssistedTestM6Step7Do,
                expected: TextKey::AssistedSharedAutodjIsOn,
                kind: StepKind::Check(Check::AutoDjOn),
                help: &[
                    TextKey::AssistedSharedClickAutoInTheTopBar,
                    TextKey::AssistedSharedWaitUntilADeckStartsPlaying,
                    TextKey::AssistedTestM6Step7Help1,
                ],
            },
            Step {
                text: TextKey::AssistedTestM6Step8Do,
                expected: TextKey::AssistedTestM6Step8Expected,
                kind: StepKind::Check(Check::BumpKeepsAutoDj),
                help: &[
                    TextKey::AssistedSharedKeepPickupOn,
                    TextKey::AssistedTestM6Step8Help1,
                    TextKey::AssistedTestM6Step8Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestM6Step9Do,
                expected: TextKey::AssistedTestM6Step9Expected,
                kind: StepKind::Check(Check::TakeoverStopsAutoDj),
                help: &[
                    TextKey::AssistedTestM6Step9Help1,
                    TextKey::AssistedSharedKeepPickupOn,
                    TextKey::AssistedTestM6Step9Help2,
                ],
            },
            Step {
                text: TextKey::AssistedSharedSlktrWillTurnPickupOff,
                expected: TextKey::AssistedSharedPickupIsOff,
                kind: StepKind::Change(Action::PickupOff),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanPut,
                    TextKey::AssistedSharedIfPickupWasOnBeforeThe,
                    TextKey::AssistedSharedCheckPickupInTheMidiRow,
                ],
            },
        ],
    },
    TestDef {
        id: "M7",
        group: Group::Midi,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestM7Title,
        summary: TextKey::AssistedTestM7Summary,
        added_in: "0.2.2 Phase 4",
        minutes: 4,
        needs: &[Need::Controller, Need::TwoControls],
        steps: &[
            Step {
                text: TextKey::AssistedTestM7Step1Do,
                expected: TextKey::AssistedTestM7Step1Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestM7Step1Help1,
                    TextKey::AssistedSharedOpenTheMidiRowAtThe,
                    TextKey::AssistedTestM7Step1Help2,
                ],
            },
            Step {
                text: TextKey::AssistedSharedSlktrWillTurnOnPickupPress,
                expected: TextKey::AssistedSharedPickupIsOn,
                kind: StepKind::Change(Action::PickupOn),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanTurn,
                    TextKey::AssistedSharedPickupIsInTheMidiRow,
                    TextKey::AssistedSharedSlktrPutsYourSettingBackAt,
                ],
            },
            Step {
                text: TextKey::AssistedTestM7Step3Do,
                expected: TextKey::AssistedTestM7Step3Expected,
                kind: StepKind::Check(Check::TwoControlsNoJump),
                help: &[
                    TextKey::AssistedSharedKeepPickupOn,
                    TextKey::AssistedTestM7Step3Help1,
                    TextKey::AssistedTestM7Step3Help2,
                ],
            },
            Step {
                text: TextKey::AssistedSharedSlktrWillTurnPickupOff,
                expected: TextKey::AssistedSharedPickupIsOff,
                kind: StepKind::Change(Action::PickupOff),
                help: &[
                    TextKey::AssistedSharedSayYesSoSlktrCanPut,
                    TextKey::AssistedSharedIfPickupWasOnBeforeThe,
                    TextKey::AssistedSharedCheckPickupInTheMidiRow,
                ],
            },
            Step {
                text: TextKey::AssistedSharedLoadYourOwnMappingAgainIn,
                expected: TextKey::AssistedSharedYourOwnMappingIsBack,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestM7Step5Help1,
                    TextKey::AssistedSharedSlktrAlsoKeepsASafetyCopy,
                ],
            },
        ],
    },
    TestDef {
        id: "V1",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestV1Title,
        summary: TextKey::AssistedTestV1Summary,
        added_in: "0.2.2 Phase 3",
        minutes: 5,
        needs: &[Need::LineTurntable],
        steps: &[
            Step {
                text: TextKey::AssistedTestV1Step1Do,
                expected: TextKey::AssistedTestV1Step1Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestV1Step1Help1,
                    TextKey::AssistedTestV1Step1Help2,
                    TextKey::AssistedTestV1Step1Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestV1Step2Do,
                expected: TextKey::AssistedSharedDeckAIsPlayingOnLive,
                kind: StepKind::Check(Check::LiveRunning(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedStartTheTurntable,
                    TextKey::AssistedSharedCheckThatDeckAShowsLive,
                    TextKey::AssistedTestV1Step2Help1,
                ],
            },
            Step {
                text: TextKey::AssistedTestV1Step3Do,
                expected: TextKey::AssistedSharedDeckAIsOnLiveWith,
                kind: StepKind::Check(Check::LiveWithRiaa {
                    deck: DeckId::A,
                    riaa: true,
                }),
                help: &[
                    TextKey::AssistedSharedClickRiaaSoItLightsUp,
                    TextKey::AssistedSharedCheckThatDeckAShowsLive,
                    TextKey::AssistedSharedKeepTheRecordPlaying,
                ],
            },
            Step {
                text: TextKey::AssistedTestV1Step4Do,
                expected: TextKey::AssistedTestV1Step4Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestV1Step4Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestV1Step4Help1,
                    TextKey::AssistedTestV1Step4Help2,
                    TextKey::AssistedTestV1Step4Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestV1Step5Do,
                expected: TextKey::AssistedTestV1Step5Expected,
                kind: StepKind::Check(Check::LiveWithRiaa {
                    deck: DeckId::A,
                    riaa: false,
                }),
                help: &[
                    TextKey::AssistedTestV1Step5Help1,
                    TextKey::AssistedSharedKeepTheRecordPlaying,
                    TextKey::AssistedSharedCheckThatDeckAStillShows,
                ],
            },
            Step {
                text: TextKey::AssistedTestV1Step6Do,
                expected: TextKey::AssistedSharedDeckAIsOnLiveWith,
                kind: StepKind::Check(Check::LiveWithRiaa {
                    deck: DeckId::A,
                    riaa: true,
                }),
                help: &[
                    TextKey::AssistedSharedClickRiaaSoItLightsUp,
                    TextKey::AssistedSharedKeepTheRecordPlaying,
                    TextKey::AssistedSharedCheckThatDeckAStillShows,
                ],
            },
            Step {
                text: TextKey::AssistedTestV1Step7Do,
                expected: TextKey::AssistedTestV1Step7Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestV1Step7Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestV1Step7Help1,
                    TextKey::AssistedTestV1Step7Help2,
                    TextKey::AssistedTestV1Step7Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestV1Step8Do,
                expected: TextKey::AssistedTestV1Step8Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestV1Step8Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestV1Step8Help1,
                    TextKey::AssistedTestV1Step8Help2,
                    TextKey::AssistedTestV1Step8Help3,
                ],
            },
        ],
    },
    TestDef {
        id: "V2",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestV2Title,
        summary: TextKey::AssistedTestV2Summary,
        added_in: "0.2.2 Phase 3",
        minutes: 8,
        needs: &[Need::Turntable, Need::TimecodeRecord],
        steps: &[
            Step {
                text: TextKey::AssistedTestV2Step1Do,
                expected: TextKey::AssistedSharedDeckAFollowsTheRecord,
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                }),
                help: &[
                    TextKey::AssistedSharedTurnOnEnableDvsInSettings,
                    TextKey::AssistedSharedChooseAbsInTheModeList,
                    TextKey::AssistedSharedStartTheControlRecordAndCheck,
                ],
            },
            Step {
                text: TextKey::AssistedTestV2Step2Do,
                expected: TextKey::AssistedSharedTheInterfaceIsGoneAndSlktr,
                kind: StepKind::Check(Check::InterfaceGone(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedPullTheUsbPlugOutOf,
                    TextKey::AssistedSharedLeaveTheRecordTurning,
                    TextKey::AssistedSharedIfTheInterfaceAlsoPlaysThe,
                ],
            },
            Step {
                text: TextKey::AssistedTestV2Step3Do,
                expected: TextKey::AssistedSharedTheInterfaceIsBack,
                kind: StepKind::Check(Check::InterfaceBack(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedUseTheSameUsbPortAs,
                    TextKey::AssistedSharedCheckThatThePlugIsFully,
                    TextKey::AssistedSharedWaitAFewSecondsForSlktr,
                ],
            },
            Step {
                text: TextKey::AssistedSharedWaitWhileTheRecordTakesControl,
                expected: TextKey::AssistedSharedDeckAFollowsTheRecordAgain,
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                }),
                help: &[
                    TextKey::AssistedSharedLiftTheNeedleAndPutIt,
                    TextKey::AssistedTestV2Step4Help1,
                    TextKey::AssistedSharedTryTheStepAgain,
                ],
            },
            Step {
                text: TextKey::AssistedTestV2Step5Do,
                expected: TextKey::AssistedTestV2Step5Expected,
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Rel,
                }),
                help: &[
                    TextKey::AssistedTestV2Step5Help1,
                    TextKey::AssistedTestV2Step5Help2,
                    TextKey::AssistedTestV2Step5Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestV2Step6Do,
                expected: TextKey::AssistedSharedTheInterfaceIsGoneAndSlktr,
                kind: StepKind::Check(Check::InterfaceGone(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedPullTheUsbPlugOutOf,
                    TextKey::AssistedSharedLeaveTheRecordTurning,
                    TextKey::AssistedTestV2Step6Help1,
                ],
            },
            Step {
                text: TextKey::AssistedTestV2Step7Do,
                expected: TextKey::AssistedSharedTheInterfaceIsBack,
                kind: StepKind::Check(Check::InterfaceBack(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedUseTheSameUsbPortAs,
                    TextKey::AssistedSharedCheckThatThePlugIsFully,
                    TextKey::AssistedSharedWaitAFewSecondsForSlktr,
                ],
            },
            Step {
                text: TextKey::AssistedSharedWaitWhileTheRecordTakesControl,
                expected: TextKey::AssistedSharedDeckAFollowsTheRecordAgain,
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Rel,
                }),
                help: &[
                    TextKey::AssistedSharedLiftTheNeedleAndPutIt,
                    TextKey::AssistedTestV2Step8Help1,
                    TextKey::AssistedSharedTryTheStepAgain,
                ],
            },
        ],
    },
    TestDef {
        id: "V3",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestV3Title,
        summary: TextKey::AssistedTestV3Summary,
        added_in: "0.2.2 Phase 3",
        minutes: 4,
        needs: &[Need::Turntable],
        steps: &[
            Step {
                text: TextKey::AssistedTestV3Step1Do,
                expected: TextKey::AssistedSharedDeckAIsPlayingOnLive,
                kind: StepKind::Check(Check::LiveRunning(DeckId::A)),
                help: &[
                    TextKey::AssistedTestV3Step1Help1,
                    TextKey::AssistedTestV3Step1Help2,
                    TextKey::AssistedSharedStartTheTurntable,
                ],
            },
            Step {
                text: TextKey::AssistedTestV3Step2Do,
                expected: TextKey::AssistedTestV3Step2Expected,
                kind: StepKind::Check(Check::InterfaceGone(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedPullTheUsbPlugOutOf,
                    TextKey::AssistedTestV3Step2Help1,
                    TextKey::AssistedSharedIfTheInterfaceAlsoPlaysThe,
                ],
            },
            Step {
                text: TextKey::AssistedTestV3Step3Do,
                expected: TextKey::AssistedTestV3Step3Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestV3Step3Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedSharedCheckThatDeckAStillShows,
                    TextKey::AssistedTestV3Step3Help1,
                ],
            },
            Step {
                text: TextKey::AssistedTestV3Step4Do,
                expected: TextKey::AssistedSharedTheInterfaceIsBack,
                kind: StepKind::Check(Check::InterfaceBack(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedUseTheSameUsbPortAs,
                    TextKey::AssistedSharedWaitAFewSecondsForSlktr,
                    TextKey::AssistedTestV3Step4Help1,
                ],
            },
            Step {
                text: TextKey::AssistedTestV3Step5Do,
                expected: TextKey::AssistedTestV3Step5Expected,
                kind: StepKind::Check(Check::LiveRunning(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedCheckThatDeckAStillShows,
                    TextKey::AssistedTestV3Step5Help1,
                    TextKey::AssistedTestV3Step5Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestV3Step6Do,
                expected: TextKey::AssistedTestV3Step6Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestV3Step6Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestV3Step6Help1,
                    TextKey::AssistedTestV3Step6Help2,
                ],
            },
        ],
    },
    TestDef {
        id: "V4",
        group: Group::Vinyl,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestV4Title,
        summary: TextKey::AssistedTestV4Summary,
        added_in: "0.2.0",
        minutes: 5,
        needs: &[Need::Turntable, Need::TimecodeRecord],
        steps: &[
            Step {
                text: TextKey::AssistedTestV4Step1Do,
                expected: TextKey::AssistedSharedDeckAFollowsTheRecord,
                kind: StepKind::Check(Check::FollowsRecord {
                    deck: DeckId::A,
                    mode: DvsMode::Abs,
                }),
                help: &[
                    TextKey::AssistedSharedTurnOnEnableDvsInSettings,
                    TextKey::AssistedSharedChooseAbsInTheModeList,
                    TextKey::AssistedSharedStartTheControlRecordAndCheck,
                ],
            },
            Step {
                text: TextKey::AssistedTestV4Step2Do,
                expected: TextKey::AssistedTestV4Step2Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestV4Step2Help1,
                    TextKey::AssistedTestV4Step2Help2,
                    TextKey::AssistedTestV4Step2Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestV4Step3Do,
                expected: TextKey::AssistedTestV4Step3Expected,
                kind: StepKind::Check(Check::StickerDrops {
                    deck: DeckId::A,
                    drops: 10,
                }),
                help: &[
                    TextKey::AssistedTestV4Step3Help1,
                    TextKey::AssistedTestV4Step3Help2,
                    TextKey::AssistedTestV4Step3Help3,
                ],
            },
        ],
    },
    TestDef {
        id: "V5",
        group: Group::Vinyl,
        audience: Audience::Developer,
        title: TextKey::AssistedTestV5Title,
        summary: TextKey::AssistedTestV5Summary,
        added_in: "0.2.0",
        minutes: 10,
        needs: &[],
        steps: &[
            Step {
                text: TextKey::AssistedTestV5Step1Do,
                expected: TextKey::AssistedTestV5Step1Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestV5Step1Help1,
                    TextKey::AssistedTestV5Step1Help2,
                    TextKey::AssistedTestV5Step1Help3,
                ],
            },
            Step {
                text: TextKey::AssistedSharedCloseSlktr,
                expected: TextKey::AssistedSharedSlktrIsClosed,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestV5Step2Help1,
                    TextKey::AssistedTestV5Step2Help2,
                    TextKey::AssistedSharedWaitUntilTheWindowIsGone,
                ],
            },
            Step {
                text: TextKey::AssistedTestV5Step3Do,
                expected: TextKey::AssistedTestV5Step3Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestV5Step3Help1,
                    TextKey::AssistedTestV5Step3Help2,
                    TextKey::AssistedTestV5Step3Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestV5Step4Do,
                expected: TextKey::AssistedTestV5Step4Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestV5Step4Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestV5Step4Help1,
                    TextKey::AssistedTestV5Step4Help2,
                    TextKey::AssistedTestV5Step4Help3,
                ],
            },
        ],
    },
    TestDef {
        id: "L1",
        group: Group::Library,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestL1Title,
        summary: TextKey::AssistedTestL1Summary,
        added_in: "0.2.2 Phase 2",
        minutes: 6,
        needs: &[],
        steps: &[
            Step {
                text: TextKey::AssistedTestL1Step1Do,
                expected: TextKey::AssistedSharedTheTrackLoadsAndDoesNot,
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    TextKey::AssistedSharedPauseBothDecksFirst,
                    TextKey::AssistedTestL1Step1Help1,
                    TextKey::AssistedTestL1Step1Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestL1Step2Do,
                expected: TextKey::AssistedSharedTheTrackLoadsAndDoesNot,
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    TextKey::AssistedTestL1Step2Help1,
                    TextKey::AssistedSharedChooseADifferentTrack,
                    TextKey::AssistedSharedCheckThatTheDeckDoesNot,
                ],
            },
            Step {
                text: TextKey::AssistedTestL1Step3Do,
                expected: TextKey::AssistedSharedTheTrackLoadsAndDoesNot,
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    TextKey::AssistedTestL1Step3Help1,
                    TextKey::AssistedSharedChooseADifferentTrack,
                    TextKey::AssistedTestL1Step3Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestL1Step4Do,
                expected: TextKey::AssistedSharedTheTrackLoadsAndDoesNot,
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    TextKey::AssistedTestL1Step4Help1,
                    TextKey::AssistedSharedChooseADifferentTrack,
                    TextKey::AssistedTestL1Step4Help2,
                ],
            },
            Step {
                text: TextKey::AssistedTestL1Step5Do,
                expected: TextKey::AssistedSharedTheTrackLoadsAndDoesNot,
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    TextKey::AssistedTestL1Step5Help1,
                    TextKey::AssistedTestL1Step5Help2,
                    TextKey::AssistedSharedChooseADifferentTrack,
                ],
            },
            Step {
                text: TextKey::AssistedTestL1Step6Do,
                expected: TextKey::AssistedSharedTheTrackLoadsAndDoesNot,
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    TextKey::AssistedTestL1Step6Help1,
                    TextKey::AssistedTestL1Step6Help2,
                    TextKey::AssistedSharedChooseADifferentTrack,
                ],
            },
            Step {
                text: TextKey::AssistedTestL1Step7Do,
                expected: TextKey::AssistedSharedTheTrackLoadsAndDoesNot,
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    TextKey::AssistedTestL1Step7Help1,
                    TextKey::AssistedTestL1Step7Help2,
                    TextKey::AssistedSharedCheckThatTheDeckDoesNot,
                ],
            },
            Step {
                text: TextKey::AssistedSharedPlayATrackOnDeckA,
                expected: TextKey::AssistedSharedDeckAIsPlaying,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedLoadATrackOnDeckA,
                    TextKey::AssistedSharedCheckThatDeckAIsNot,
                    TextKey::AssistedSharedStopWaitingIfTheTrackDoes,
                ],
            },
            Step {
                text: TextKey::AssistedTestL1Step9Do,
                expected: TextKey::AssistedTestL1Step9Expected,
                kind: StepKind::Check(Check::LoadedAndWaiting),
                help: &[
                    TextKey::AssistedTestL1Step9Help1,
                    TextKey::AssistedTestL1Step9Help2,
                    TextKey::AssistedTestL1Step9Help3,
                ],
            },
        ],
    },
    TestDef {
        id: "L2",
        group: Group::Library,
        audience: Audience::Everyone,
        title: TextKey::AssistedTestL2Title,
        summary: TextKey::AssistedTestL2Summary,
        added_in: "0.2.2 Phase 2",
        minutes: 6,
        needs: &[],
        steps: &[
            Step {
                text: TextKey::AssistedTestL2Step1Do,
                expected: TextKey::AssistedTestL2Step1Expected,
                kind: StepKind::Change(Action::AddTestTracks),
                help: &[
                    TextKey::AssistedTestL2Step1Help1,
                    TextKey::AssistedTestL2Step1Help2,
                    TextKey::AssistedSharedSlktrRemovesItsTestTracksAt,
                ],
            },
            Step {
                text: TextKey::AssistedTestL2Step2Do,
                expected: TextKey::AssistedTestL2Step2Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestL2Step2Help1,
                    TextKey::AssistedTestL2Step2Help2,
                    TextKey::AssistedTestL2Step2Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestL2Step3Do,
                expected: TextKey::AssistedTestL2Step3Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestL2Step3Help1,
                    TextKey::AssistedTestL2Step3Help2,
                    TextKey::AssistedTestL2Step3Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestL2Step4Do,
                expected: TextKey::AssistedTestL2Step4Expected,
                kind: StepKind::Change(Action::MoveTestTracks),
                help: &[
                    TextKey::AssistedTestL2Step4Help1,
                    TextKey::AssistedTestL2Step4Help2,
                    TextKey::AssistedSharedSlktrRemovesItsTestTracksAt,
                ],
            },
            Step {
                text: TextKey::AssistedTestL2Step5Do,
                expected: TextKey::AssistedTestL2Step5Expected,
                kind: StepKind::Check(Check::TestTracksMissing),
                help: &[
                    TextKey::AssistedTestL2Step5Help1,
                    TextKey::AssistedTestL2Step5Help2,
                    TextKey::AssistedTestL2Step5Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestL2Step6Do,
                expected: TextKey::AssistedTestL2Step6Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestL2Step6Help1,
                    TextKey::AssistedTestL2Step6Help2,
                    TextKey::AssistedTestL2Step6Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestL2Step7Do,
                expected: TextKey::AssistedTestL2Step7Expected,
                kind: StepKind::Check(Check::TestTracksRelinked),
                help: &[
                    TextKey::AssistedTestL2Step7Help1,
                    TextKey::AssistedTestL2Step7Help2,
                    TextKey::AssistedTestL2Step7Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestL2Step8Do,
                expected: TextKey::AssistedTestL2Step8Expected,
                kind: StepKind::Change(Action::RemoveTestTracks),
                help: &[
                    TextKey::AssistedTestL2Step8Help1,
                    TextKey::AssistedTestL2Step8Help2,
                    TextKey::AssistedTestL2Step8Help3,
                ],
            },
        ],
    },
    TestDef {
        id: "P1",
        group: Group::Platform,
        audience: Audience::Mac,
        title: TextKey::AssistedTestP1Title,
        summary: TextKey::AssistedTestP1Summary,
        added_in: "0.2.0",
        minutes: 5,
        needs: &[],
        steps: &[
            Step {
                text: TextKey::AssistedTestP1Step1Do,
                expected: TextKey::AssistedSharedSlktrOpensAndEveryStepMatches,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestP1Step1Help1,
                    TextKey::AssistedTestP1Step1Help2,
                    TextKey::AssistedSharedWriteDownAnythingThatDiffers,
                ],
            },
            Step {
                text: TextKey::AssistedSharedCompareEveryInstallStepWithThe,
                expected: TextKey::AssistedSharedEveryInstallStepMatches,
                kind: StepKind::Ask {
                    question: TextKey::AssistedSharedDidEveryInstallStepMatchWhat,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedSharedReadEachInstallStepInThe,
                    TextKey::AssistedTestP1Step2Help1,
                    TextKey::AssistedSharedWriteDownTheFirstStepThat,
                ],
            },
            Step {
                text: TextKey::AssistedTestP1Step3Do,
                expected: TextKey::AssistedTestP1Step3Expected,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestP1Step3Help1,
                    TextKey::AssistedTestP1Step3Help2,
                    TextKey::AssistedTestP1Step3Help3,
                ],
            },
            Step {
                text: TextKey::AssistedTestP1Step4Do,
                expected: TextKey::AssistedTestP1Step4Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestP1Step4Question,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedTestP1Step4Help1,
                    TextKey::AssistedTestP1Step4Help2,
                    TextKey::AssistedTestP1Step4Help3,
                ],
            },
        ],
    },
    TestDef {
        id: "P2",
        group: Group::Platform,
        audience: Audience::Linux,
        title: TextKey::AssistedTestP2Title,
        summary: TextKey::AssistedTestP2Summary,
        added_in: "0.2.0",
        minutes: 5,
        needs: &[],
        steps: &[
            Step {
                text: TextKey::AssistedTestP2Step1Do,
                expected: TextKey::AssistedSharedSlktrOpensAndEveryStepMatches,
                kind: StepKind::Do,
                help: &[
                    TextKey::AssistedTestP2Step1Help1,
                    TextKey::AssistedTestP2Step1Help2,
                    TextKey::AssistedSharedWriteDownAnythingThatDiffers,
                ],
            },
            Step {
                text: TextKey::AssistedSharedCompareEveryInstallStepWithThe,
                expected: TextKey::AssistedSharedEveryInstallStepMatches,
                kind: StepKind::Ask {
                    question: TextKey::AssistedSharedDidEveryInstallStepMatchWhat,
                    good: YesNo::Yes,
                },
                help: &[
                    TextKey::AssistedSharedReadEachInstallStepInThe,
                    TextKey::AssistedTestP2Step2Help1,
                    TextKey::AssistedSharedWriteDownTheFirstStepThat,
                ],
            },
            Step {
                text: TextKey::AssistedSharedPlayATrackOnDeckA,
                expected: TextKey::AssistedTestP2Step3Expected,
                kind: StepKind::Check(Check::DeckPlaying(DeckId::A)),
                help: &[
                    TextKey::AssistedSharedLoadATrackOnDeckA,
                    TextKey::AssistedTestP2Step3Help1,
                    TextKey::AssistedSharedCheckThatDeckAIsNot,
                ],
            },
            Step {
                text: TextKey::AssistedTestP2Step4Do,
                expected: TextKey::AssistedTestP2Step4Expected,
                kind: StepKind::Ask {
                    question: TextKey::AssistedTestP2Step4Question,
                    good: YesNo::No,
                },
                help: &[
                    TextKey::AssistedTestP2Step4Help1,
                    TextKey::AssistedTestP2Step4Help2,
                    TextKey::AssistedTestP2Step4Help3,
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
            test.id,
            test.title.en(),
            test.summary.en()
        ));
        if let Some(audience) = audience_text(test.audience) {
            out.push_str(&format!("- For: {audience}\n"));
        }
        out.push_str(&format!("- Needs: {}\n", needs_text(test)));
        out.push_str(&format!("- Time: about {} minutes\n\n", test.minutes));
        for (step_index, step) in test.steps.iter().enumerate() {
            let mut line = |text: String| out.push_str(&format!("{text}\n"));
            line(format!("{}. {}", step_index + 1, step.text.en()));
            let checked_by = match step.kind {
                StepKind::Ask { question, .. } => {
                    line(format!("   - **Question:** {}", question.en()));
                    "you"
                }
                StepKind::Do => "you",
                StepKind::Check(_) => "SLKTR",
                StepKind::Change(_) => "SLKTR, after you say yes",
            };
            let help: Vec<&str> = step.help.iter().map(|line| line.en()).collect();
            line(format!("   - **Expected:** {}", step.expected.en()));
            line(format!("   - **Checked by:** {checked_by}"));
            line(format!("   - **If not:** {}", help.join(" ")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_core::tooltips::Locale;
    use std::collections::BTreeSet;

    fn all_text(test: &TestDef) -> Vec<String> {
        let mut texts = vec![test.title.en().to_string(), test.summary.en().to_string()];
        for step in test.steps {
            texts.push(step.text.en().to_string());
            texts.push(step.expected.en().to_string());
            if let StepKind::Ask { question, .. } = step.kind {
                texts.push(question.en().to_string());
            }
            for help in step.help {
                texts.push(help.en().to_string());
            }
        }
        texts
    }

    #[test]
    fn every_test_is_unique_complete_and_puts_changes_back() {
        // Ids are unique and in order.
        {
            let expected = [
                "A1", "A2", "A3", "A4", "A5", "A6", "A7", "M1", "M2", "M3", "M4", "M5", "M6", "M7",
                "V1", "V2", "V3", "V4", "V5", "L1", "L2", "P1", "P2",
            ];
            let actual: Vec<&str> = TESTS.iter().map(|test| test.id).collect();
            assert_eq!(actual, expected);
            let unique: BTreeSet<&str> = actual.iter().copied().collect();
            assert_eq!(unique.len(), actual.len());
        }
        // Every test is plain short and complete.
        {
            for test in TESTS {
                assert!(
                    !test.title.en().is_empty() && test.title.en().len() <= 40,
                    "title of {}",
                    test.id
                );
                assert!(test.summary.en().len() >= 30, "summary of {}", test.id);
                assert!(!test.steps.is_empty(), "steps of {}", test.id);
                assert!(test.steps.len() <= 11, "too many steps in {}", test.id);
                let mut waiting_minutes = 0u16;
                for step in test.steps {
                    assert!(!step.text.en().trim().is_empty(), "text in {}", test.id);
                    assert!(
                        !step.expected.en().trim().is_empty(),
                        "expected in {}",
                        test.id
                    );
                    assert!(
                        (1..=3).contains(&step.help.len()),
                        "help count in {}",
                        test.id
                    );
                    for help in step.help {
                        assert!(!help.en().trim().is_empty(), "empty help in {}", test.id);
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
        // Changes are put back.
        {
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
    }

    #[test]
    fn every_line_says_the_same_in_spanish() {
        let digits = |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
        for test in TESTS {
            assert!(
                test.title.text(Locale::Es).chars().count() <= 40,
                "Spanish title of {}",
                test.id
            );
            let mut lines = vec![test.title, test.summary];
            for step in test.steps {
                lines.extend([step.text, step.expected]);
                lines.extend(step.help);
                if let StepKind::Ask { question, .. } = step.kind {
                    assert!(
                        question.text(Locale::Es).contains('¿')
                            && question.text(Locale::Es).ends_with('?'),
                        "{}",
                        question.text(Locale::Es)
                    );
                    lines.push(question);
                }
            }
            for line in lines {
                assert!(
                    !line.text(Locale::Es).trim().is_empty() && line.text(Locale::Es) != line.en(),
                    "{}: no Spanish for {:?}",
                    test.id,
                    line.en()
                );
                // A lost number changes a limit or a wait.
                assert_eq!(
                    digits(line.text(Locale::Es)),
                    digits(line.en()),
                    "{}",
                    line.text(Locale::Es)
                );
            }
        }
    }

    #[test]
    fn the_manual_lists_every_test() {
        let manual = include_str!("../../../docs/equipment-tests.md");
        let row = |test: &TestDef| {
            format!(
                "| `{}` | {} | {} | {} min |",
                test.id,
                test.title.en(),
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
}
