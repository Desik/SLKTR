//! Types shared by every part of the suite.

use serde::{Deserialize, Serialize};
use slktr_core::tooltips::Locale;
use slktr_ipc::protocol::{DeckId, DvsMode, IsolatorMode};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Audio,
    Midi,
    Vinyl,
    Library,
    Platform,
}

/// Who sees a test in the normal list. The Markdown list shows all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    Everyone,
    Windows,
    Mac,
    Linux,
    /// Needs the source code.
    Developer,
}

/// What a test needs. SLKTR detects the first group; the suite asks about the second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    AsioOutput,
    /// A Windows output chosen by name.
    ChosenOutput,
    DefaultOutput,
    Headphones,
    Controller,
    VolumeFaders,
    BandKnob,
    LoadButton,
    /// Two mapped controls that move one setting.
    TwoControls,

    Turntable,
    /// A line input without a phono preamp, and a normal record.
    LineTurntable,
    TimecodeRecord,
    SplitterCable,
    OldMapping,
}

/// One sentence of a test in every language. The compiler asks for both.
///
/// The terminal, assistants, reports and the documentation use `en`. The window of SLKTR shows
/// [`Line::get`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub en: &'static str,
    pub es: &'static str,
}

/// English, then Spanish.
pub(crate) const fn t(en: &'static str, es: &'static str) -> Line {
    Line { en, es }
}

impl Line {
    pub fn get(self, locale: Locale) -> &'static str {
        match locale {
            Locale::En => self.en,
            Locale::Es => self.es,
        }
    }
}

/// One test, in the order its steps run.
#[derive(Clone, Copy, Debug)]
pub struct TestDef {
    /// Stable, e.g. `A1`. Never reuse one.
    pub id: &'static str,
    pub group: Group,
    pub audience: Audience,
    /// Short and plain, e.g. `Sound dropouts`.
    pub title: Line,
    /// One or two sentences: what happens and what is checked.
    pub summary: Line,
    pub added_in: &'static str,
    pub minutes: u16,
    pub needs: &'static [Need],
    pub steps: &'static [Step],
}

#[derive(Clone, Copy, Debug)]
pub struct Step {
    /// What the person does, in plain words.
    pub text: Line,
    /// What should happen. Also printed in the documentation.
    pub expected: Line,
    pub kind: StepKind,
    /// What to try when it does not work.
    pub help: &'static [Line],
}

#[derive(Clone, Copy, Debug)]
pub enum StepKind {
    /// The person does something that SLKTR cannot see, then goes on.
    Do,
    /// Only eyes or ears can tell. `good` is the answer that passes.
    Ask { question: Line, good: YesNo },
    /// SLKTR measures it.
    Check(Check),
    /// SLKTR changes something, after a yes.
    Change(Action),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum YesNo {
    Yes,
    No,
}

/// What SLKTR can measure. Every check ends as passed, failed or "could not tell".
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Check {
    /// A file plays on the deck.
    DeckPlaying(DeckId),
    /// The dropout count does not rise for this long while a deck plays.
    NoNewDropouts {
        minutes: u16,
    },
    /// The dropout count rises.
    NewDropouts,
    HeadphoneCueOn(DeckId),
    SplitOn,
    /// The volume is silent.
    VolumeSilent(DeckId),
    /// GAIN moves by at least 3 dB while the volume stays silent.
    GainMoves(DeckId),
    /// The volume goes from silent to 0 dB.
    VolumeBackToNormal(DeckId),
    /// A controller moves the volume from silent to 0 dB, and GAIN stays.
    VolumeFaderRange(DeckId),
    /// One mapped band knob reaches silent, exactly 0 dB in its middle, and the mode's top.
    BandKnobRange(IsolatorMode),
    /// A mapped band is set to about +3 dB. Remembers which band, for [`Check::BandWaitsForPickup`].
    BandAt3Db,
    /// That band first waits for pickup, then follows without a jump.
    BandWaitsForPickup,
    AutoDjOn,
    /// A held-back volume fader or crossfader moves, and AutoDJ stays on.
    BumpKeepsAutoDj,
    /// A volume fader or crossfader takes over, and AutoDJ stops.
    TakeoverStopsAutoDj,
    /// Two controls move one setting, one after the other, without a jump.
    TwoControlsNoJump,
    /// A track arrives on the ENTER deck and does not play.
    LoadButtonWaits,
    /// The deck is set to this timecode mode and locked to the record.
    FollowsRecord {
        deck: DeckId,
        mode: DvsMode,
    },
    InterfaceGone(DeckId),
    InterfaceBack(DeckId),
    LiveWithRiaa {
        deck: DeckId,
        riaa: bool,
    },
    LiveRunning(DeckId),
    /// The deck went to FILE and stays silent.
    LiveFellToFile(DeckId),
    /// Needle drops at the sticker, with the spread between their start positions.
    StickerDrops {
        deck: DeckId,
        drops: u8,
    },
    /// A new track is on a deck and no deck plays.
    LoadedAndWaiting,
    /// The suite's own tracks show as missing.
    TestTracksMissing,
    /// They are found again, with their cue.
    TestTracksRelinked,
}

/// What SLKTR changes for a test. All of it is put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    /// Club, Standard and Sound System, two seconds apart, then the DJ's own mode.
    IsolatorSweep,
    SetIsolator(IsolatorMode),
    /// The smallest buffer the output supports, at least 64 frames.
    SmallBuffer,
    NormalBuffer,
    PickupOn,
    PickupOff,
    /// A small folder with its own short tracks, added to the library.
    AddTestTracks,
    MoveTestTracks,
    RemoveTestTracks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Failed,
    /// Not sure, a skipped step, a time limit or a missing device.
    NotSure,
    /// Skipped or never started.
    NotTested,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnsweredBy {
    /// Typed in the guided test.
    Person,
    /// Passed on by an assistant or a script, which says a person gave it.
    PersonThroughAssistant,
    /// Never counts for an eye or ear question.
    Assistant,
    /// Measured.
    Slktr,
}

/// What happened in one step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepRecord {
    /// From 0.
    pub step: usize,
    pub outcome: Outcome,
    /// One plain sentence, e.g. `The interface came back after 6 seconds.`
    pub finding: String,
    pub answered_by: AnsweredBy,
    pub attempts: u32,
    /// Numbers behind the finding. Never text from the DJ's library or computer.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub measured: BTreeMap<String, f64>,
}

/// The equipment and versions of a test. No user names, paths or addresses.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gear {
    pub slktr_version: String,
    pub slktr_built: Option<String>,
    pub system: String,
    pub output: Option<String>,
    pub output_kind: Option<String>,
    pub sample_rate: Option<u32>,
    pub buffer_frames: Option<u32>,
    pub headphones: Option<String>,
    pub controller: Option<String>,
    pub deck_inputs: Vec<String>,
    /// What SLKTR cannot detect: turntable, needle and record.
    pub told: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResultRecord {
    pub id: String,
    pub outcome: Outcome,
    /// UTC, e.g. `2026-12-28 21:40`.
    pub finished: String,
    pub gear: Gear,
    pub steps: Vec<StepRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The current time as `2026-12-28 21:40`, UTC.
pub fn utc_text(unix_seconds: u64) -> String {
    // Days to a civil date, after Howard Hinnant's algorithm.
    let days = (unix_seconds / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let minutes = unix_seconds / 60;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        minutes / 60 % 24,
        minutes % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_right_across_leap_days_and_years() {
        assert_eq!(utc_text(0), "1970-01-01 00:00");
        assert_eq!(utc_text(951_782_400), "2000-02-29 00:00");
        assert_eq!(utc_text(1_798_502_340), "2026-12-28 23:59");
        assert_eq!(utc_text(1_798_761_600), "2027-01-01 00:00");
    }
}
