//! What an import or export could not carry over, counted by kind so that a screen can translate it.

/// How many examples a warning keeps.
const EXAMPLES: usize = 5;
/// Names of fields are not examples, so all of them are kept. This only stops a hostile file.
const NAMES: usize = 60;

/// What an export can leave out, the most important first.
const FIELDS: [&str; 17] = [
    "cues",
    "loops",
    "memory cues",
    "beat grid",
    "BPM",
    "key",
    "rating",
    "color",
    "tags",
    "riddim",
    "play history",
    "last played date",
    "comments",
    "genre",
    "album",
    "title",
    "artist",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WarningKind {
    // Reading
    /// The location is empty, damaged or not a file on a drive.
    UnsupportedLocation,
    /// An internet stream, not a file.
    Stream,
    MissingTrackId,
    /// Two tracks with one ID. Playlists use the first.
    RepeatedTrackId,
    UnknownPlaylistTrack,
    /// The file announces more or fewer entries than it has.
    CountMismatch,
    InvalidCue,
    InvalidLoop,
    InvalidTempo,
    InvalidBpm,
    UnknownKey,
    InvalidRating,
    InvalidColor,
    VariableTempo,
    /// Text that is not valid Unicode, read as Western European.
    GuessedEncoding,
    /// An attribute that could not be decoded.
    DamagedText,
    /// Values that SLKTR has no field for, named in the examples.
    UnsupportedField,
    /// A crate, record or row that could not be read.
    DamagedRecord,
    /// The cues, loops or grid of a track could not be read. They may well exist.
    UnreadableMarks,
    /// Bought or rented music that only its shop's program can play.
    ProtectedFile,
    /// A version of the source that SLKTR does not know. The read can lack something.
    UnknownVersion,
    /// A file or folder that belongs to the source is not there.
    MissingPart,
    /// Tracks that the DJ took out of the source, which only hides them there.
    HiddenTrack,
    /// Crates whose source keeps no order. The tracks are sorted by artist and title.
    UnorderedCrate,
    /// The music is on the drive of the source, and is gone when that drive is.
    PlaysFromDrive,
    /// The drive does not say which one it is, so another one could take its place.
    UnknownDrive,
    // Fitting into SLKTR
    /// Memory cues have no place in SLKTR. They stay with the source record.
    MemoryCue,
    /// Fade and load markers. They stay with the source record too.
    CueType,
    /// Kept, but the deck shows only the first four slots.
    CueBeyondPads,
    /// Two cues in one slot. The second became a memory cue.
    RepeatedCueSlot,
    UnsupportedAudio,
    /// Tracks on a network computer that the library does not use yet. They were not opened.
    UntrustedNetwork,
    // Writing
    /// A playlist file has no place for this, named in the examples.
    NotInFormat,
    /// The path cannot be written in this format.
    UnwritablePath,
    /// Characters that the format does not allow were removed.
    RemovedCharacters,
    /// Written as an absolute path, because no relative one exists.
    AbsolutePath,
    /// A hot cue or loop had no free slot and became a memory cue or loop.
    MovedToMemory,
    /// A loop shared its slot with a hot cue and moved to a free one.
    MovedSlot,
    /// Rekordbox stores two decimals.
    RoundedTempo,
    /// Smart Crates are rules, not lists.
    SmartCrate,
    /// Saved loops that this build of SLKTR does not understand.
    UnreadableLoops,
    /// Serato keeps one folder for each drive, and these tracks are on another one.
    OtherDrive,
    /// A name that the format or the drive does not allow was changed.
    RenamedPlaylist,
    /// The format has playlists only, and these tracks are in none.
    UnlistedTrack,
    /// Tracks whose hot cues and loops would have to go into the music files.
    MarksNotWritten,
    /// Music files that do not get their cues and loops. The examples are numbers with a reason:
    /// `9 M4A`, `2 on a deck`.
    MarksRefused,
}

impl WarningKind {
    /// How many different examples are kept.
    fn limit(self) -> usize {
        match self {
            Self::NotInFormat | Self::UnsupportedField | Self::MarksRefused => NAMES,
            _ => EXAMPLES,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub kind: WarningKind,
    pub count: usize,
    /// The first few names or values. All of them for [`WarningKind::NotInFormat`],
    /// [`WarningKind::UnsupportedField`] and [`WarningKind::MarksRefused`].
    pub examples: Vec<String>,
}

impl Warning {
    /// One plain English sentence. Screens can build their own from the kind and count.
    pub fn text(&self) -> String {
        let n = self.count;
        let examples = self.examples.join(", ");
        use WarningKind::*;
        match self.kind {
            UnsupportedLocation => format!("Skipped {n} track(s) whose location cannot be used."),
            Stream => format!("Skipped {n} internet stream(s)."),
            MissingTrackId => format!("Skipped {n} track(s) without an ID."),
            RepeatedTrackId => format!("{n} track(s) are in the source more than once."),
            UnknownPlaylistTrack => {
                format!("Skipped {n} playlist entry(ies) with unknown track IDs.")
            }
            CountMismatch => {
                format!("{n} list(s) do not have the number of entries that the file states.")
            }
            InvalidCue => format!("Skipped {n} hot cue(s) with invalid start times."),
            InvalidLoop => format!("Skipped {n} loop(s) with invalid times."),
            InvalidTempo => format!("Skipped {n} invalid tempo marker(s)."),
            InvalidBpm => format!("Skipped {n} BPM value(s) outside 40 to 300."),
            UnknownKey => format!("Skipped {n} unknown key(s): {examples}."),
            InvalidRating => format!("Skipped {n} invalid rating(s)."),
            InvalidColor => format!("Skipped {n} invalid color(s)."),
            VariableTempo => {
                format!("Imported {n} variable-tempo beat grid(s); review tempo changes.")
            }
            GuessedEncoding => "The text is not Unicode. Check names with accents.".to_owned(),
            DamagedText => format!("Skipped {n} damaged text value(s)."),
            UnsupportedField => format!("SLKTR has no place for {n} value(s): {examples}."),
            DamagedRecord => format!("Skipped {n} damaged entry(ies): {examples}."),
            UnreadableMarks => {
                format!("Could not read the cues or beat grid of {n} track(s): {examples}.")
            }
            ProtectedFile => format!("Skipped {n} copy-protected file(s)."),
            UnknownVersion => format!("SLKTR does not know version {examples} of this library."),
            MissingPart => format!("{n} part(s) of the library were not found: {examples}."),
            HiddenTrack => format!("Left out {n} track(s) that are hidden there."),
            UnorderedCrate => format!("{n} crate(s) have no order there: sorted by artist."),
            PlaysFromDrive => "These tracks play only while this drive is connected.".to_owned(),
            UnknownDrive => {
                "This drive has no ID, so SLKTR cannot tell it from another one.".to_owned()
            }
            MemoryCue => {
                format!("{n} memory cue(s) are not shown, because SLKTR has hot cues only.")
            }
            CueType => format!("{n} fade or load marker(s) are not shown."),
            CueBeyondPads => format!("{n} hot cue(s) are kept, but the deck shows four."),
            RepeatedCueSlot => format!("{n} hot cue(s) share a slot with another one."),
            UnsupportedAudio => format!("Skipped {n} file(s) that SLKTR cannot play."),
            UntrustedNetwork => format!("Did not open {n} track(s) on the network: {examples}."),
            NotInFormat => format!("This format cannot hold: {examples}."),
            UnwritablePath => format!("Left out {n} track(s) whose path cannot be written."),
            RemovedCharacters => format!("Removed unsupported characters from {n} text(s)."),
            AbsolutePath => format!("Wrote {n} full path(s), because they are on another drive."),
            MovedToMemory => format!("{n} hot cue(s) or loop(s) have no free slot there."),
            MovedSlot => format!("{n} loop(s) moved to another slot, next to the hot cues."),
            RoundedTempo => format!("Rounded {n} tempo value(s) to two decimals."),
            SmartCrate => format!("Left out {n} Smart Crate(s)."),
            UnreadableLoops => format!("Left out the saved loops of {n} track(s)."),
            OtherDrive => format!("Left out {n} entry(ies) on another drive: {examples}."),
            RenamedPlaylist => format!("Changed {n} playlist name(s): {examples}."),
            UnlistedTrack => format!("Left out {n} track(s) that are in no crate or playlist."),
            MarksNotWritten => format!(
                "Left out the hot cues and loops of {n} track(s), because they go into the music \
                 files."
            ),
            MarksRefused => {
                format!("Left out the hot cues and loops of {n} music file(s): {examples}.")
            }
        }
    }
}

/// Warnings in the order they first came up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Warnings(Vec<Warning>);

impl Warnings {
    pub fn add(&mut self, kind: WarningKind, example: impl Into<String>) {
        self.add_many(kind, 1, example);
    }

    pub fn add_many(&mut self, kind: WarningKind, count: usize, example: impl Into<String>) {
        if count == 0 {
            return;
        }
        let index = self
            .0
            .iter()
            .position(|w| w.kind == kind)
            .unwrap_or_else(|| {
                self.0.push(Warning {
                    kind,
                    count: 0,
                    examples: Vec::new(),
                });
                self.0.len() - 1
            });
        let warning = &mut self.0[index];
        warning.count += count;
        if warning.examples.len() < kind.limit() {
            // A hostile file can put megabytes into one name.
            let example: String = example.into().chars().take(120).collect();
            if !example.is_empty() && !warning.examples.contains(&example) {
                warning.examples.push(example);
                if kind == WarningKind::NotInFormat {
                    let rank = |name: &String| FIELDS.iter().position(|field| field == name);
                    warning
                        .examples
                        .sort_by_key(|name| rank(name).unwrap_or(FIELDS.len()));
                }
            }
        }
    }

    pub(super) fn remove(&mut self, kind: WarningKind) {
        self.0.retain(|warning| warning.kind != kind);
    }

    pub fn extend(&mut self, other: &Self) {
        for warning in &other.0 {
            let mut examples = warning.examples.iter();
            self.add_many(
                warning.kind,
                warning.count,
                examples.next().cloned().unwrap_or_default(),
            );
            for example in examples {
                self.add_many(warning.kind, 1, example.clone());
                self.0
                    .iter_mut()
                    .filter(|w| w.kind == warning.kind)
                    .for_each(|w| w.count -= 1);
            }
        }
    }

    pub fn count(&self, kind: WarningKind) -> usize {
        self.0
            .iter()
            .find(|w| w.kind == kind)
            .map_or(0, |w| w.count)
    }

    /// Whether something in the source may be missing from the read, so that nothing may be
    /// concluded from what is not there.
    pub(super) fn say_incomplete(&self) -> bool {
        [
            WarningKind::UnsupportedLocation,
            WarningKind::MissingTrackId,
            WarningKind::RepeatedTrackId,
            WarningKind::UnknownPlaylistTrack,
            WarningKind::CountMismatch,
            WarningKind::DamagedText,
            WarningKind::DamagedRecord,
            WarningKind::UnreadableMarks,
            WarningKind::OtherDrive,
            WarningKind::UnknownVersion,
            WarningKind::MissingPart,
            WarningKind::UnknownDrive,
        ]
        .into_iter()
        .any(|kind| self.count(kind) > 0)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Warning> {
        self.0.iter()
    }
}
