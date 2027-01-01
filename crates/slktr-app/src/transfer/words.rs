//! What the IMPORT AND EXPORT window says, in English and Spanish. Merge, Mirror and the names of
//! programs and formats are the same in both.

use super::{ListKind, Notice};
use slktr_core::exchange::{
    Blocked, ExchangeFormat, Field, ImportSummary, KeepReason, TrackAction, TrackChange, Warning,
    WarningKind,
};
use slktr_core::i18n::{Amount, TextKey, Value, reason, say};
use slktr_core::tooltips::Locale;

/// `1,120`, and `1120` in Spanish, which groups from five digits on.
pub(crate) fn number(locale: Locale, count: usize) -> String {
    let digits = count.to_string();
    let group_from = match locale {
        Locale::En => 4,
        Locale::Es => 5,
    };
    if digits.len() < group_from {
        return digits;
    }
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push_str(TextKey::NumberThousands.text(locale));
        }
        out.push(digit);
    }
    out
}

/// A count in a sentence, written as [`number`] does.
#[derive(Clone, Copy)]
pub(crate) struct Grouped(pub(crate) usize);

impl Value for Grouped {
    fn write(&self, locale: Locale, out: &mut String) {
        out.push_str(&number(locale, self.0));
    }
}

impl Amount for Grouped {
    fn is_one(&self) -> bool {
        self.0 == 1
    }
}

/// `1 track` or `212 tracks`.
pub(crate) fn tracks(locale: Locale, n: usize) -> String {
    say::TransferTrackCount { count: Grouped(n) }.with(locale)
}

pub(crate) fn playlists(locale: Locale, n: usize) -> String {
    say::TransferPlaylistCount { count: Grouped(n) }.with(locale)
}

pub(crate) fn entries(locale: Locale, n: usize) -> String {
    say::TransferEntryCount { count: Grouped(n) }.with(locale)
}

pub(crate) fn crates(locale: Locale, n: usize) -> String {
    say::TransferCrateCount { count: Grouped(n) }.with(locale)
}

pub(crate) fn files(locale: Locale, n: usize) -> String {
    say::TransferFileCount { count: Grouped(n) }.with(locale)
}

pub(crate) fn music_files(locale: Locale, n: usize) -> String {
    say::TransferMusicFileCount { count: Grouped(n) }.with(locale)
}

pub(crate) fn program(locale: Locale, format: ExchangeFormat) -> &'static str {
    match format {
        ExchangeFormat::M3u8 => TextKey::TransferPlaylistM3u8.text(locale),
        _ => format.program(),
    }
}

/// Why a library that was found has no REVIEW button.
pub(crate) fn blocked(locale: Locale, reason: Blocked) -> &'static str {
    match reason {
        Blocked::UnknownVersion => TextKey::TransferUnknownVersion,
        Blocked::OneLibrary => TextKey::TransferOneLibrary,
    }
    .text(locale)
}

/// The program in a sentence. A playlist file is not a program.
pub(crate) fn source(locale: Locale, format: ExchangeFormat) -> &'static str {
    match format {
        ExchangeFormat::M3u8 => TextKey::TransferThePlaylist.text(locale),
        _ => program(locale, format),
    }
}

pub(crate) fn notice(locale: Locale, notice: &Notice) -> String {
    match notice {
        Notice::LibraryChanged => TextKey::TransferLibraryChanged.text(locale).into(),
        Notice::ExportChanged => TextKey::TransferExportChanged.text(locale).into(),
        Notice::Text(text) => text.clone(),
    }
}

pub(crate) fn list_title(locale: Locale, kind: ListKind, format: ExchangeFormat) -> String {
    let title = match kind {
        ListKind::New => TextKey::TransferNewTracks,
        ListKind::Updated => TextKey::TransferListUpdated,
        ListKind::Unchanged => TextKey::TransferUnchangedTracks,
        ListKind::Duplicates => TextKey::TransferListDuplicates,
        ListKind::Missing => TextKey::TransferListMissing,
        ListKind::Unsupported => TextKey::TransferListUnsupported,
        ListKind::OwnEdits => TextKey::TransferListOwnEdits,
        ListKind::Gone => {
            let name = source(locale, format).to_uppercase();
            return say::TransferListGone { name }.with(locale);
        }
    };
    title.text(locale).to_owned()
}

/// One line below the title of a list.
pub(crate) fn list_note(
    locale: Locale,
    kind: ListKind,
    rows: usize,
    summary: &ImportSummary,
) -> String {
    let note = match kind {
        ListKind::Gone => {
            let gone = summary.removed;
            let stay = rows - gone.min(rows);
            let removed = say::TransferListGoneRemoved {
                count: Grouped(gone),
            };
            let kept = say::TransferListGoneKept {
                count: Grouped(stay),
            };
            return format!("{} {}", removed.with(locale), kept.with(locale));
        }
        ListKind::Missing => TextKey::TransferListMissingNote,
        ListKind::OwnEdits => TextKey::TransferListOwnEditsNote,
        ListKind::Duplicates => TextKey::TransferListDuplicatesNote,
        ListKind::Unsupported => TextKey::TransferListUnsupportedNote,
        _ => return tracks(locale, rows),
    };
    note.text(locale).to_owned()
}

fn field(locale: Locale, field: Field) -> &'static str {
    match field {
        Field::Title => TextKey::TransferFieldTitle,
        Field::Artist => TextKey::TransferFieldArtist,
        Field::Album => TextKey::TransferFieldAlbum,
        Field::Genre => TextKey::TransferFieldGenre,
        Field::Comments => TextKey::TransferFieldComments,
        Field::Tempo => TextKey::TransferChangeBpmAndBeatGrid,
        Field::Key => TextKey::TransferFieldKey,
        Field::Rating => TextKey::TransferFieldRating,
        Field::Color => TextKey::TransferChangeColor,
        Field::Cues => TextKey::TransferChangeHotCues,
        Field::Loops => TextKey::TransferChangeLoops,
    }
    .text(locale)
}

fn fields(locale: Locale, list: &[Field]) -> String {
    let names: Vec<_> = list.iter().map(|name| field(locale, *name)).collect();
    let text = names.join(", ");
    let mut letters = text.chars();
    letters
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(letters)
        .collect()
}

/// What happens to one track of a list.
pub(crate) fn outcome(locale: Locale, kind: ListKind, change: &TrackChange) -> String {
    let t = |key: TextKey| key.text(locale).to_owned();
    match (kind, change.action) {
        (ListKind::OwnEdits, _) => fields(locale, &change.kept),
        (ListKind::Missing, _) => t(TextKey::TransferOutcomeFileNotFound),
        (_, TrackAction::Update) if !change.changed.is_empty() => fields(locale, &change.changed),
        (_, TrackAction::Add) if change.missing => t(TextKey::TransferOutcomeNewFileNotFound),
        (_, TrackAction::Add) => t(TextKey::TransferOutcomeNew),
        (_, TrackAction::Update) => t(TextKey::TransferOutcomeUpdated),
        (_, TrackAction::Unchanged) => t(TextKey::TransferOutcomeUnchanged),
        (_, TrackAction::Duplicate) => t(TextKey::TransferOutcomeDuplicate),
        (_, TrackAction::Unsupported) => t(TextKey::TransferOutcomeNotSupported),
        (_, TrackAction::NotOpened) => t(TextKey::TransferOutcomeLeftOut),
        (_, TrackAction::Remove) => t(TextKey::TransferOutcomeRemove),
        (_, TrackAction::Keep(reason)) => {
            let why = match reason {
                KeepReason::NotFromSource => TextKey::TransferKeepYouHadItBefore,
                KeepReason::OtherSource => TextKey::TransferKeepAnotherImportHasIt,
                KeepReason::LibraryFolder => TextKey::TransferKeepInALibraryFolder,
                KeepReason::InUse => TextKey::TransferKeepInUseOrPlayed,
                KeepReason::Edited => TextKey::TransferKeepEdited,
            };
            say::TransferKeepBecause { why }.with(locale)
        }
    }
}

/// Why a music file did not get its cues, without the path in front.
pub(crate) fn not_changed(locale: Locale, reason: &str) -> String {
    let reason = reason
        .rsplit_once("was not changed: ")
        .map_or(reason, |(_, reason)| reason);
    let why = match reason {
        "it is on a deck" => TextKey::TransferOnADeck,
        "it is read-only or not a file" => TextKey::TransferWhyReadOnly,
        "another program changed the file" => TextKey::TransferWhyInUse,
        "SLKTR cannot write cues into this kind of file" => TextKey::TransferWhyNotSupported,
        // English shows the reason itself.
        _ if locale == Locale::En => {
            return say::TransferNotChanged { reason }.with(locale);
        }
        _ => TextKey::TransferWhyRareOrDamagedTags,
    };
    say::TransferNotChanged { reason: why }.with(locale)
}

/// An application-level reason. Preserve unexpected system and parser details.
pub(crate) fn failure(locale: Locale, problem: &str) -> String {
    let detail = problem.trim().trim_end_matches('.');
    let key = match detail {
        "Engine DJ has this library open. Close Engine DJ and try again" => {
            TextKey::TransferEngineOpen
        }
        "The library is not available" => TextKey::TransferLibraryUnavailable,
        "SLKTR had a problem. Try again" => TextKey::TransferProblemTryAgain,
        _ => {
            let detail = reason(detail);
            let mut letters = detail.get(locale).chars();
            let first: String = letters
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .collect();
            return format!("{first}{}.", letters.as_str());
        }
    };
    key.text(locale).to_owned()
}

/// As many letters as one line of the window holds.
pub(crate) const LINE: usize = 84;

/// One short sentence for each thing that is lost or needs attention. It fits in one line, and says
/// how many names it left out.
pub(crate) fn warning(locale: Locale, warning: &Warning) -> String {
    let all = whole_warning(locale, warning);
    let fields = matches!(
        warning.kind,
        WarningKind::NotInFormat | WarningKind::UnsupportedField | WarningKind::MarksRefused
    );
    let total = warning.examples.len();
    if !fields || all.chars().count() <= LINE {
        return all;
    }
    (1..total)
        .rev()
        .map(|shown| sentence(locale, warning, shown))
        .find(|text| text.chars().count() <= LINE)
        .unwrap_or(all)
}

/// The same with every name, for a tooltip.
pub(crate) fn whole_warning(locale: Locale, warning: &Warning) -> String {
    sentence(locale, warning, warning.examples.len())
}

/// A name that the engine gives to something it leaves out.
fn left_name(locale: Locale, name: &str) -> String {
    // The engine's own name is English.
    if locale == Locale::En {
        return name.to_owned();
    }
    if let Some(count) = name.strip_suffix(" on a deck") {
        return say::TransferLeftOnADeck { count }.with(locale);
    }
    if let Some(count) = name.strip_suffix(" not found") {
        return say::TransferLeftNotFound { count }.with(locale);
    }
    let key = match name.to_ascii_lowercase().as_str() {
        "key" => TextKey::TransferFieldKey,
        "rating" => TextKey::TransferFieldRating,
        "tags" => TextKey::TransferFieldTags,
        "play history" => TextKey::TransferFieldPlayHistory,
        "last played date" => TextKey::TransferFieldLastPlayedDate,
        "comments" => TextKey::TransferFieldComments,
        "genre" => TextKey::TransferFieldGenre,
        "album" => TextKey::TransferFieldAlbum,
        "title" => TextKey::TransferFieldTitle,
        "artist" => TextKey::TransferFieldArtist,
        "time signature" => TextKey::TransferFieldTimeSignature,
        "position of the first beat" => TextKey::TransferFieldPositionOfTheFirstBeat,
        "exact track color" => TextKey::TransferFieldExactTrackColor,
        "second entry of one file" => TextKey::TransferFieldSecondEntryOfOneFile,
        "folders" => TextKey::TransferFieldFolders,
        "composer" => TextKey::TransferFieldComposer,
        "label" => TextKey::TransferFieldLabel,
        "year" => TextKey::TransferFieldYear,
        "grouping" => TextKey::TransferFieldGrouping,
        "album artist" | "album_artist" => TextKey::TransferFieldAlbumArtist,
        "original artist" => TextKey::TransferFieldOriginalArtist,
        "intro and outro" => TextKey::TransferFieldIntroAndOutro,
        "tracknumber" | "track_number" | "track number" => TextKey::TransferFieldTrackNumber,
        "discnumber" | "disc_number" | "disc number" => TextKey::TransferFieldDiscNumber,
        "remix" | "mix" => TextKey::TransferFieldRemix,
        "remixer" => TextKey::TransferFieldRemixer,
        "producer" => TextKey::TransferFieldProducer,
        "catalog_no" => TextKey::TransferFieldCatalogNumber,
        "key_lyrics" => TextKey::TransferFieldKeyLyrics,
        "release_date" => TextKey::TransferFieldReleaseDate,
        "playcount" | "play count" => TextKey::TransferFieldPlayCount,
        "user1" => TextKey::TransferFieldUserOne,
        "user2" => TextKey::TransferFieldUserTwo,
        "jump cues" => TextKey::TransferFieldJumpCues,
        "label color" => TextKey::TransferFieldLabelColor,
        "length" => TextKey::TransferFieldLength,
        "remix set" => TextKey::TransferFieldRemixSet,
        "stems" => TextKey::TransferFieldStems,
        "fluid beat grid" => TextKey::TransferFieldFluidBeatGrid,
        "custommix" | "custom mix" => TextKey::TransferFieldCustomMix,
        "automix points" => TextKey::TransferFieldAutomixPoints,
        "repeated playlist tracks" => TextKey::TransferFieldRepeatedPlaylistTracks,
        "beat grid" => TextKey::TransferFieldBeatGrid,
        "color" => TextKey::TransferFieldColor,
        _ => return name.to_owned(),
    };
    key.text(locale).to_owned()
}

fn sentence(locale: Locale, warning: &Warning, shown: usize) -> String {
    let count = Grouped(warning.count);
    let mut names = warning.examples[..shown]
        .iter()
        .map(|name| match warning.kind {
            WarningKind::NotInFormat
            | WarningKind::UnsupportedField
            | WarningKind::MarksRefused => left_name(locale, name),
            _ => name.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let more = warning.examples.len() - shown;
    if more > 0 {
        names = say::TransferWarningMoreNames { names, more }.with(locale);
    }
    use WarningKind::*;
    match warning.kind {
        UnsupportedLocation => say::TransferWarningUnsupportedLocation { count }.with(locale),
        Stream => say::TransferWarningStream { count }.with(locale),
        MissingTrackId => say::TransferWarningMissingTrackId { count }.with(locale),
        RepeatedTrackId => say::TransferWarningRepeatedTrackId { count }.with(locale),
        UnknownPlaylistTrack => say::TransferWarningUnknownPlaylistTrack { count }.with(locale),
        CountMismatch => say::TransferWarningCountMismatch { count }.with(locale),
        InvalidCue => say::TransferWarningInvalidCue { count }.with(locale),
        InvalidLoop => say::TransferWarningInvalidLoop { count }.with(locale),
        InvalidTempo => say::TransferWarningInvalidTempo { count }.with(locale),
        InvalidBpm => say::TransferWarningInvalidBpm { count }.with(locale),
        InvalidRating => say::TransferWarningInvalidRating { count }.with(locale),
        InvalidColor => say::TransferWarningInvalidColor { count }.with(locale),
        UnknownKey => say::TransferWarningUnknownKey { count, names }.with(locale),
        VariableTempo => say::TransferWarningVariableTempo { count }.with(locale),
        GuessedEncoding => TextKey::TransferWarningGuessedEncoding.text(locale).into(),
        DamagedText => say::TransferWarningDamagedText { count }.with(locale),
        UnsupportedField => say::TransferWarningUnsupportedField { count, names }.with(locale),
        DamagedRecord => say::TransferWarningDamagedRecord { count, names }.with(locale),
        UnreadableMarks => say::TransferWarningUnreadableMarks { count, names }.with(locale),
        ProtectedFile => say::TransferWarningProtectedFile { count }.with(locale),
        UnknownVersion => say::TransferWarningUnknownVersion { names }.with(locale),
        MissingPart => say::TransferWarningMissingPart { names }.with(locale),
        HiddenTrack => say::TransferWarningHiddenTrack { count }.with(locale),
        UnorderedCrate => say::TransferWarningUnorderedCrate { count }.with(locale),
        PlaysFromDrive => TextKey::TransferWarningPlaysFromDrive.text(locale).into(),
        UnknownDrive => TextKey::TransferWarningUnknownDrive.text(locale).into(),
        MemoryCue => say::TransferWarningMemoryCue { count }.with(locale),
        CueType => say::TransferWarningCueType { count }.with(locale),
        CueBeyondPads => say::TransferWarningCueBeyondPads { count }.with(locale),
        RepeatedCueSlot => say::TransferWarningRepeatedCueSlot { count }.with(locale),
        UnsupportedAudio => say::TransferWarningUnsupportedAudio { count }.with(locale),
        UntrustedNetwork => say::TransferWarningUntrustedNetwork { count }.with(locale),
        UnlistedTrack => say::TransferWarningUnlistedTrack { count }.with(locale),
        MarksNotWritten => say::TransferWarningMarksNotWritten { count }.with(locale),
        MarksRefused => say::TransferWarningMarksRefused { count, names }.with(locale),
        UnwritablePath => say::TransferWarningUnwritablePath { count }.with(locale),
        RemovedCharacters => say::TransferWarningRemovedCharacters { count }.with(locale),
        AbsolutePath => say::TransferWarningAbsolutePath { count }.with(locale),
        MovedToMemory => say::TransferWarningMovedToMemory { count }.with(locale),
        MovedSlot => say::TransferWarningMovedSlot { count }.with(locale),
        RoundedTempo => TextKey::TransferWarningRoundedTempo.text(locale).into(),
        SmartCrate => say::TransferWarningSmartCrate { count }.with(locale),
        UnreadableLoops => say::TransferWarningUnreadableLoops { count }.with(locale),
        OtherDrive => say::TransferWarningOtherDrive { count }.with(locale),
        RenamedPlaylist => say::TransferWarningRenamedPlaylist { count, names }.with(locale),
        NotInFormat => {
            let mut letters = names.chars();
            let first = letters.next().map(|letter| letter.to_uppercase());
            first
                .into_iter()
                .flatten()
                .chain(letters)
                .collect::<String>()
                + "."
        }
    }
}

// ── USB drive ─────────────────────────────────────────────────────────────────────────────

use slktr_core::usb_export::{LeftOut, Missing, PlayerNote, RenameReason, UsbDrive, UsbList};

/// `3.1 GB`, `480 MB`; a comma for the decimal in Spanish.
pub(crate) fn bytes(locale: Locale, bytes: u64) -> String {
    let (div, unit) = if bytes >= 1_000_000_000 {
        (1_000_000_000.0, "GB")
    } else {
        (1_000_000.0, "MB")
    };
    let value = bytes as f64 / div;
    let text = if value >= 100.0 || value < 0.05 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    };
    let text = text.replace('.', TextKey::NumberDecimal.text(locale));
    format!("{text} {unit}")
}

/// `E:`, or the folder where the drive is mounted.
pub(crate) fn drive_place(drive: &UsbDrive) -> String {
    drive
        .root
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_owned()
}

/// `E: DJ STICK`.
pub(crate) fn drive_title(drive: &UsbDrive) -> String {
    let place = drive_place(drive);
    let label = drive.label.trim();
    let same = place
        .rsplit(['\\', '/'])
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case(label));
    if label.is_empty() || same {
        place
    } else {
        format!("{place} {label}")
    }
}

pub(crate) fn list_name(locale: Locale, list: UsbList) -> &'static str {
    match list {
        UsbList::Rekordbox => "Rekordbox XML",
        UsbList::Serato => TextKey::TransferUsbSeratoCrates.text(locale),
        UsbList::EngineDj => "Engine DJ",
    }
}

/// Why a kind of list stays off the drive.
pub(crate) fn left_out(locale: Locale, list: UsbList, reason: LeftOut) -> String {
    match (list, reason) {
        (UsbList::EngineDj, reason) => match reason {
            LeftOut::OtherLibrary => TextKey::TransferUsbEngineOtherLibrary,
            LeftOut::InUse => TextKey::TransferUsbEngineInUse,
            LeftOut::Unreadable => TextKey::TransferUsbEngineUnreadable,
        }
        .text(locale)
        .to_owned(),
        (UsbList::Serato, LeftOut::OtherLibrary) => TextKey::TransferUsbSeratoLeftOutThisDriveHas
            .text(locale)
            .to_owned(),
        (UsbList::Rekordbox, _) => String::new(),
        (list, _) => {
            let name = list_name(locale, list);
            say::TransferUsbNotItsOwn { name }.with(locale)
        }
    }
}

/// The reason a copy got another name, on every row of the list.
pub(crate) fn rename_reason(locale: Locale, reason: RenameReason) -> &'static str {
    match reason {
        RenameReason::Characters => TextKey::TransferUsbCharactersNotAllowedInAFile.text(locale),
        RenameReason::ReservedName => TextKey::TransferUsbReservedNameOnWindows.text(locale),
        RenameReason::Duplicate => TextKey::TransferUsbAnotherFileHasThisName.text(locale),
        RenameReason::TooLong => TextKey::TransferUsbTooLongForTheDrive.text(locale),
    }
}

/// Why older players may not play a file.
pub(crate) fn player_note(locale: Locale, note: &PlayerNote) -> String {
    let mut parts = Vec::new();
    let few = matches!(note.format, Some("Opus" | "Ogg" | "rare format"));
    if let Some(format) = note.format {
        parts.push(match format {
            "rare format" => TextKey::TransferUsbRareFormat.text(locale).to_owned(),
            other => other.to_owned(),
        });
    }
    if let Some(rate) = note.sample_rate {
        let text = format!("{} kHz", f64::from(rate) / 1000.0);
        parts.push(text.replace('.', TextKey::NumberDecimal.text(locale)));
    }
    if let Some(bits) = note.bits {
        parts.push(say::TransferUsbBits { bits }.with(locale));
    }
    let mut text = parts.join(", ");
    if few {
        text.push_str(TextKey::TransferUsbFewPlayers.text(locale));
    }
    text
}

pub(crate) fn missing_reason(locale: Locale, reason: Missing) -> &'static str {
    match reason {
        Missing::NotFound => TextKey::TransferUsbNotOnThisComputer.text(locale),
        Missing::TooLarge => TextKey::TransferUsb4GbOrMoreTooLarge.text(locale),
    }
}

/// Title, text and button of the question before replacing lists on a USB drive.
pub(crate) fn replace_lists_question(
    locale: Locale,
    changed: &[String],
) -> (String, String, String) {
    let crates = changed
        .iter()
        .filter(|path| path.to_ascii_lowercase().starts_with("_serato_/"))
        .count();
    let all = changed.len();
    let only_crates = crates == all && crates > 0;
    let count = all;
    let (title, caption) = if only_crates {
        (
            say::TransferUsbReplaceCratesQuestion { count }.with(locale),
            say::TransferUsbReplaceCrates { count }.with(locale),
        )
    } else {
        (
            say::TransferUsbReplaceListsQuestion { count }.with(locale),
            say::TransferUsbReplaceLists { count }.with(locale),
        )
    };
    let detail = if only_crates {
        TextKey::TransferUsbChangesMadeInSeratoAreLost
            .text(locale)
            .to_owned()
    } else {
        TextKey::TransferUsbChangesOtherProgramsMadeToThese
            .text(locale)
            .to_owned()
    };
    (title, detail, caption)
}
