//! What the IMPORT AND EXPORT window says, in English and Spanish. Merge, Mirror and the names of
//! programs and formats are the same in both.

use super::{ListKind, Notice};
use slktr_core::exchange::{
    Blocked, ExchangeFormat, Field, ImportSummary, KeepReason, TrackAction, TrackChange, Warning,
    WarningKind,
};
use slktr_core::i18n::TextKey;
use slktr_core::i18n::reason;
use slktr_core::tooltips::Locale;

pub(crate) fn pick<T>(locale: Locale, en: T, es: T) -> T {
    match locale {
        Locale::En => en,
        Locale::Es => es,
    }
}

/// `1,120`, and `1120` in Spanish, which groups from five digits on.
pub(crate) fn number(locale: Locale, count: usize) -> String {
    let digits = count.to_string();
    if locale == Locale::Es && digits.len() < 5 {
        return digits;
    }
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(pick(locale, ',', '.'));
        }
        out.push(digit);
    }
    out
}

/// `1 track` or `212 tracks`.
pub(crate) fn count(locale: Locale, n: usize, one: (&str, &str), many: (&str, &str)) -> String {
    let (en, es) = if n == 1 { one } else { many };
    format!("{} {}", number(locale, n), pick(locale, en, es))
}

pub(crate) fn tracks(locale: Locale, n: usize) -> String {
    count(locale, n, ("track", "pista"), ("tracks", "pistas"))
}

pub(crate) fn playlists(locale: Locale, n: usize) -> String {
    count(locale, n, ("playlist", "lista"), ("playlists", "listas"))
}

pub(crate) fn entries(locale: Locale, n: usize) -> String {
    count(
        locale,
        n,
        ("playlist entry", "entrada de lista"),
        ("playlist entries", "entradas de listas"),
    )
}

pub(crate) fn crates(locale: Locale, n: usize) -> String {
    count(locale, n, ("crate", "crate"), ("crates", "crates"))
}

pub(crate) fn music_files(locale: Locale, n: usize) -> String {
    count(
        locale,
        n,
        ("music file", "archivo de música"),
        ("music files", "archivos de música"),
    )
}

pub(crate) fn program(locale: Locale, format: ExchangeFormat) -> &'static str {
    match format {
        ExchangeFormat::M3u8 => pick(locale, "Playlist (M3U8)", "Lista (M3U8)"),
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
        ExchangeFormat::M3u8 => pick(locale, "the playlist", "la lista"),
        _ => program(locale, format),
    }
}

pub(crate) fn notice(locale: Locale, notice: &Notice) -> String {
    match notice {
        Notice::LibraryChanged => pick(
            locale,
            "Something changed. Check the numbers again.",
            "Algo ha cambiado. Revisa los números otra vez.",
        )
        .into(),
        Notice::ExportChanged => pick(
            locale,
            "Something changed. Check it again.",
            "Algo ha cambiado. Revísalo otra vez.",
        )
        .into(),
        Notice::Text(text) => text.clone(),
    }
}

pub(crate) fn list_title(locale: Locale, kind: ListKind, format: ExchangeFormat) -> String {
    let (en, es) = match kind {
        ListKind::New => ("NEW TRACKS", "PISTAS NUEVAS"),
        ListKind::Updated => ("UPDATED TRACKS", "PISTAS ACTUALIZADAS"),
        ListKind::Unchanged => ("UNCHANGED TRACKS", "PISTAS SIN CAMBIOS"),
        ListKind::Duplicates => ("DUPLICATES", "PISTAS DUPLICADAS"),
        ListKind::Missing => ("MISSING FILES", "PISTAS SIN ARCHIVO"),
        ListKind::Unsupported => ("NOT SUPPORTED", "PISTAS NO COMPATIBLES"),
        ListKind::OwnEdits => ("YOUR OWN EDITS", "TUS CAMBIOS"),
        ListKind::Gone => {
            let name = source(locale, format).to_uppercase();
            return pick(
                locale,
                format!("NO LONGER IN {name}"),
                format!("YA NO ESTÁ EN {name}"),
            );
        }
    };
    pick(locale, en, es).to_owned()
}

/// One line below the title of a list.
pub(crate) fn list_note(
    locale: Locale,
    kind: ListKind,
    rows: usize,
    summary: &ImportSummary,
) -> String {
    let (en, es) = match kind {
        ListKind::Gone => {
            let (gone, stay) = (summary.removed, rows - summary.removed.min(rows));
            return pick(
                locale,
                format!(
                    "{} {} removed. {} {}.",
                    tracks(locale, gone),
                    if gone == 1 { "is" } else { "are" },
                    number(locale, stay),
                    if stay == 1 { "stays" } else { "stay" }
                ),
                format!(
                    "Se {} {}. Se {} {}.",
                    if gone == 1 { "quita" } else { "quitan" },
                    tracks(locale, gone),
                    if stay == 1 { "queda" } else { "quedan" },
                    number(locale, stay)
                ),
            );
        }
        ListKind::Missing => (
            "SLKTR keeps their details until you find the files.",
            "SLKTR guarda sus datos hasta que encuentres los archivos.",
        ),
        ListKind::OwnEdits => (
            "SLKTR keeps what you changed.",
            "SLKTR conserva lo que cambiaste.",
        ),
        ListKind::Duplicates => (
            "The same file again. It is imported once.",
            "El mismo archivo otra vez. Se importa una vez.",
        ),
        ListKind::Unsupported => ("SLKTR cannot play them.", "SLKTR no puede reproducirlas."),
        _ => return tracks(locale, rows),
    };
    pick(locale, en, es).to_owned()
}

fn field(locale: Locale, field: Field) -> &'static str {
    let (en, es) = match field {
        Field::Title => ("title", "título"),
        Field::Artist => ("artist", "artista"),
        Field::Album => ("album", "álbum"),
        Field::Genre => ("genre", "género"),
        Field::Comments => ("comments", "comentarios"),
        Field::Tempo => ("BPM and beat grid", "BPM y beat grid"),
        Field::Key => ("key", "tono"),
        Field::Rating => ("rating", "nota"),
        Field::Color => ("color", "color"),
        Field::Cues => ("hot cues", "hot cues"),
        Field::Loops => ("loops", "loops"),
    };
    pick(locale, en, es)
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
    let t = |en: &str, es: &str| pick(locale, en, es).to_owned();
    match (kind, change.action) {
        (ListKind::OwnEdits, _) => fields(locale, &change.kept),
        (ListKind::Missing, _) => t("File not found", "Archivo no encontrado"),
        (_, TrackAction::Update) if !change.changed.is_empty() => fields(locale, &change.changed),
        (_, TrackAction::Add) if change.missing => t("New, file not found", "Nueva, sin archivo"),
        (_, TrackAction::Add) => t("New", "Nueva"),
        (_, TrackAction::Update) => t("Updated", "Actualizada"),
        (_, TrackAction::Unchanged) => t("Unchanged", "Sin cambios"),
        (_, TrackAction::Duplicate) => t("Duplicate", "Duplicada"),
        (_, TrackAction::Unsupported) => t("Not supported", "No compatible"),
        (_, TrackAction::NotOpened) => t("Left out", "No incluida"),
        (_, TrackAction::Remove) => t("Remove", "Quitar"),
        (_, TrackAction::Keep(reason)) => {
            let (en, es) = match reason {
                KeepReason::NotFromSource => ("you had it before", "ya la tenías"),
                KeepReason::OtherSource => ("another import has it", "está en otra importación"),
                KeepReason::LibraryFolder => ("in a library folder", "en una carpeta tuya"),
                KeepReason::InUse => ("in use or played", "en uso o tocada"),
                KeepReason::Edited => ("edited", "editada"),
            };
            pick(locale, format!("Keep: {en}"), format!("Queda: {es}"))
        }
    }
}

/// Why a music file did not get its cues, without the path in front.
pub(crate) fn not_changed(locale: Locale, reason: &str) -> String {
    let reason = reason
        .rsplit_once("was not changed: ")
        .map_or(reason, |(_, reason)| reason);
    let (en, es) = match reason {
        "it is on a deck" => ("on a deck", "en un plato"),
        "it is read-only or not a file" => ("read-only", "solo lectura"),
        "another program changed the file" => ("another program uses it", "otro programa lo usa"),
        "SLKTR cannot write cues into this kind of file" => ("not supported", "no compatible"),
        _ if locale == Locale::Es => ("", "etiquetas poco comunes o dañadas"),
        _ => (reason, ""),
    };
    pick(
        locale,
        format!("Not changed: {en}"),
        format!("Sin cambios: {es}"),
    )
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
    if locale == Locale::En {
        return name.to_owned();
    }
    for (en, es) in [
        (" on a deck", " en un plato"),
        (" not found", " sin encontrar"),
    ] {
        if let Some(count) = name.strip_suffix(en) {
            return format!("{count}{es}");
        }
    }
    let key = match name.to_ascii_lowercase().as_str() {
        "key" => TextKey::TransferFieldKey,
        "rating" => TextKey::TransferFieldRating,
        "tags" => TextKey::TransferFieldTags,
        "play history" => TextKey::TransferFieldPlayHistory,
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
    let n = number(locale, warning.count);
    let one = warning.count == 1;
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
        names += &pick(
            locale,
            format!(" and {more} more"),
            format!(" y {more} más"),
        );
    }
    // The English and Spanish noun for this number.
    let c = |single: (&'static str, &'static str), many: (&'static str, &'static str)| {
        count(locale, warning.count, single, many)
    };
    let track = || tracks(locale, warning.count);
    let value = || c(("value", "valor"), ("values", "valores"));
    let en_es = |en: String, es: String| pick(locale, en, es);
    let are = pick(
        locale,
        if one { "is" } else { "are" },
        if one { "se muestra" } else { "se muestran" },
    );
    use WarningKind::*;
    match warning.kind {
        UnsupportedLocation => en_es(
            format!("{} left out: the location cannot be used.", track()),
            format!("{} sin incluir: la ubicación no sirve.", track()),
        ),
        Stream => {
            let what = c(
                ("internet stream", "pista de internet"),
                ("internet streams", "pistas de internet"),
            );
            en_es(format!("{what} left out."), format!("{what} sin incluir."))
        }
        MissingTrackId => en_es(
            format!("{} left out: no ID.", track()),
            format!("{} sin incluir: no tienen ID.", track()),
        ),
        RepeatedTrackId => en_es(
            format!("{} with the ID of another one.", track()),
            format!("{} con el ID de otra.", track()),
        ),
        UnknownPlaylistTrack => {
            let what = entries(locale, warning.count);
            en_es(
                format!("{what} left out: the track is not there."),
                format!("{what} sin incluir: la pista no está."),
            )
        }
        CountMismatch => {
            let what = playlists(locale, warning.count);
            en_es(
                format!("{what} with more or fewer entries than stated."),
                format!("{what} con más o menos entradas de las indicadas."),
            )
        }
        InvalidCue | InvalidLoop | InvalidTempo | InvalidBpm | InvalidRating | InvalidColor => {
            let what = match warning.kind {
                InvalidCue => c(("hot cue", "hot cue"), ("hot cues", "hot cues")),
                InvalidLoop => c(("loop", "loop"), ("loops", "loops")),
                InvalidTempo => c(
                    ("tempo marker", "marca de tempo"),
                    ("tempo markers", "marcas de tempo"),
                ),
                InvalidBpm => c(
                    ("BPM value", "valor de BPM"),
                    ("BPM values", "valores de BPM"),
                ),
                InvalidRating => c(("rating", "nota"), ("ratings", "notas")),
                _ => c(("color", "color"), ("colors", "colores")),
            };
            en_es(
                format!("{what} left out: not valid."),
                format!("{what} sin incluir: no es válido."),
            )
        }
        UnknownKey => en_es(
            format!("{n} unknown keys left out: {names}."),
            format!("{n} tonos desconocidos sin incluir: {names}."),
        ),
        VariableTempo => en_es(
            format!("{} with a changing tempo. Check the beat grid.", track()),
            format!("{} con tempo variable. Revisa el beat grid.", track()),
        ),
        GuessedEncoding => en_es(
            "Check names with accents. The file has an old text type.".into(),
            "Revisa los nombres con acentos. El archivo usa un texto antiguo.".into(),
        ),
        DamagedText => en_es(
            format!("{} damaged and left out.", value()),
            format!("{} con daños, sin incluir.", value()),
        ),
        UnsupportedField => en_es(
            format!("SLKTR has no place for {}: {names}.", value()),
            format!("SLKTR no tiene lugar para {}: {names}.", value()),
        ),
        DamagedRecord => {
            let what = c(
                ("damaged entry", "entrada dañada"),
                ("damaged entries", "entradas dañadas"),
            );
            en_es(
                format!("{what} left out: {names}."),
                format!("{what} sin incluir: {names}."),
            )
        }
        UnreadableMarks => en_es(
            format!("Cues of {} could not be read: {names}.", track()),
            format!("No se pudieron leer los cues de {}: {names}.", track()),
        ),
        ProtectedFile => {
            let what = c(
                ("protected file", "archivo protegido"),
                ("protected files", "archivos protegidos"),
            );
            en_es(format!("{what} left out."), format!("{what} sin incluir."))
        }
        UnknownVersion => en_es(
            format!("SLKTR does not know version {names} of this library."),
            format!("SLKTR no conoce la versión {names} de esta biblioteca."),
        ),
        MissingPart => en_es(
            format!("Parts of the library were not found: {names}."),
            format!("No se encontraron partes de la biblioteca: {names}."),
        ),
        HiddenTrack => en_es(
            format!("{} left out: hidden in Mixxx.", track()),
            format!("{} sin incluir: están ocultas en Mixxx.", track()),
        ),
        UnorderedCrate => {
            let what = crates(locale, warning.count);
            en_es(
                format!("{what} without an order, sorted by artist."),
                format!("{what} sin orden, por artista."),
            )
        }
        PlaysFromDrive => en_es(
            "These tracks play only while this drive is connected.".into(),
            "Estas pistas solo suenan con esta unidad conectada.".into(),
        ),
        UnknownDrive => en_es(
            "This drive has no ID, so SLKTR cannot tell it from another one.".into(),
            "Esta unidad no tiene ID: SLKTR no puede distinguirla de otra.".into(),
        ),
        MemoryCue => {
            let what = c(("memory cue", "memory cue"), ("memory cues", "memory cues"));
            en_es(
                format!("{what} {are} not shown. SLKTR has hot cues only."),
                format!("{what} no {are}. SLKTR solo tiene hot cues."),
            )
        }
        CueType => {
            let what = c(
                ("fade or load marker", "marca de fundido o carga"),
                ("fade or load markers", "marcas de fundido o carga"),
            );
            en_es(
                format!("{what} {are} not shown."),
                format!("{what} no {are}."),
            )
        }
        CueBeyondPads => {
            let what = c(("hot cue", "hot cue"), ("hot cues", "hot cues"));
            en_es(
                format!("{what} {are} kept, but the deck shows four."),
                format!("{what} en reserva: el plato muestra cuatro."),
            )
        }
        RepeatedCueSlot => {
            let what = c(("hot cue", "hot cue"), ("hot cues", "hot cues"));
            en_es(
                format!("{what} in the slot of another one."),
                format!("{what} en el lugar de otro."),
            )
        }
        UnsupportedAudio => en_es(
            format!("{} left out: SLKTR cannot play the file.", track()),
            format!("{} sin incluir: SLKTR no lee el archivo.", track()),
        ),
        UntrustedNetwork => en_es(
            format!("{} on the network not opened.", track()),
            format!("{} en la red sin abrir.", track()),
        ),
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
        UnlistedTrack => en_es(
            format!("{} in no crate or playlist.", track()),
            format!("{} sin crate ni lista.", track()),
        ),
        MarksNotWritten => en_es(
            format!("Cues and loops of {}.", track()),
            format!("Cues y loops de {}.", track()),
        ),
        MarksRefused => {
            let what = music_files(locale, warning.count);
            en_es(
                format!("Cues and loops of {what}: {names}."),
                format!("Cues y loops de {what}: {names}."),
            )
        }
        UnwritablePath => en_es(
            format!("{}: the path cannot be written.", track()),
            format!("{}: la ruta no se puede escribir.", track()),
        ),
        RemovedCharacters => {
            let what = c(("name", "nombre"), ("names", "nombres"));
            en_es(
                format!("{what} without characters that are not allowed."),
                format!("{what} sin caracteres no permitidos."),
            )
        }
        AbsolutePath => en_es(
            format!("{} on another drive, with a full path.", track()),
            format!("{} en otra unidad, con ruta completa.", track()),
        ),
        MovedToMemory => {
            let what = c(
                ("cue or loop", "cue o loop"),
                ("cues or loops", "cues o loops"),
            );
            en_es(
                format!("{what} without a free slot."),
                format!("{what} sin lugar libre."),
            )
        }
        MovedSlot => {
            let what = c(("loop", "loop"), ("loops", "loops"));
            en_es(
                format!("{what} moved to another slot."),
                format!("{what} en otro lugar."),
            )
        }
        RoundedTempo => en_es(
            "Tempos have two decimals.".into(),
            "Los tempos tienen dos decimales.".into(),
        ),
        SmartCrate => c(
            ("Smart Crate.", "Smart Crate."),
            ("Smart Crates.", "Smart Crates."),
        ),
        UnreadableLoops => en_es(
            format!("Loops of {}.", track()),
            format!("Loops de {}.", track()),
        ),
        OtherDrive => {
            let what = tracks(locale, warning.count);
            en_es(
                format!("{what} on another drive."),
                format!("{what} en otra unidad."),
            )
        }
        RenamedPlaylist => {
            let what = playlists(locale, warning.count);
            en_es(
                format!("{what} with a changed name: {names}."),
                format!("{what} con otro nombre: {names}."),
            )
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
    let text = if locale == Locale::Es {
        text.replace('.', ",")
    } else {
        text
    };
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
        UsbList::Serato => pick(locale, "Serato crates", "crates de Serato"),
        UsbList::EngineDj => "Engine DJ",
    }
}

/// Why a kind of list stays off the drive.
pub(crate) fn left_out(locale: Locale, list: UsbList, reason: LeftOut) -> String {
    match (list, reason) {
        (UsbList::EngineDj, reason) => match reason {
            LeftOut::OtherLibrary => TextKey::UsbEngineOtherLibrary,
            LeftOut::InUse => TextKey::UsbEngineInUse,
            LeftOut::Unreadable => TextKey::UsbEngineUnreadable,
        }
        .text(locale)
        .to_owned(),
        (UsbList::Serato, LeftOut::OtherLibrary) => pick(
            locale,
            "Serato left out: this drive has its own _Serato_ folder.".to_owned(),
            "Sin Serato: la unidad ya tiene su propia carpeta _Serato_.".to_owned(),
        ),
        (UsbList::Rekordbox, _) => String::new(),
        (list, _) => {
            let name = list_name(locale, list);
            pick(
                locale,
                format!("{name} left out: SLKTR cannot be sure the drive is its own."),
                format!("Sin {name}: SLKTR no puede estar seguro de que la unidad sea suya."),
            )
        }
    }
}

/// The reason a copy got another name, on every row of the list.
pub(crate) fn rename_reason(locale: Locale, reason: RenameReason) -> &'static str {
    match reason {
        RenameReason::Characters => pick(
            locale,
            "Characters not allowed in a file name",
            "Caracteres no permitidos en un nombre",
        ),
        RenameReason::ReservedName => pick(
            locale,
            "Reserved name on Windows",
            "Nombre reservado en Windows",
        ),
        RenameReason::Duplicate => pick(
            locale,
            "Another file has this name",
            "Otro archivo tiene este nombre",
        ),
        RenameReason::TooLong => pick(
            locale,
            "Too long for the drive",
            "Demasiado largo para la unidad",
        ),
    }
}

/// Why older players may not play a file.
pub(crate) fn player_note(locale: Locale, note: &PlayerNote) -> String {
    let mut parts = Vec::new();
    let few = matches!(note.format, Some("Opus" | "Ogg" | "rare format"));
    if let Some(format) = note.format {
        parts.push(match format {
            "rare format" => pick(locale, "rare format", "formato poco común").to_owned(),
            other => other.to_owned(),
        });
    }
    if let Some(rate) = note.sample_rate {
        let text = format!("{} kHz", f64::from(rate) / 1000.0);
        parts.push(if locale == Locale::Es {
            text.replace('.', ",")
        } else {
            text
        });
    }
    if let Some(bits) = note.bits {
        parts.push(pick(locale, format!("{bits}-bit"), format!("{bits} bits")));
    }
    let mut text = parts.join(", ");
    if few {
        text.push_str(pick(
            locale,
            ": few players read it",
            ": pocos reproductores lo leen",
        ));
    }
    text
}

pub(crate) fn missing_reason(locale: Locale, reason: Missing) -> &'static str {
    match reason {
        Missing::NotFound => pick(
            locale,
            "Not on this computer",
            "No está en esta computadora",
        ),
        Missing::TooLarge => pick(
            locale,
            "4 GB or more: too large for FAT32",
            "4 GB o más: demasiado grande para FAT32",
        ),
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
    let s = |n: usize| if n == 1 { "" } else { "S" };
    let (title, caption) = if only_crates {
        (
            pick(
                locale,
                format!("REPLACE {crates} SERATO CRATE{}?", s(crates)),
                format!("¿REEMPLAZAR {crates} CRATE{} DE SERATO?", s(crates)),
            ),
            pick(
                locale,
                format!("REPLACE {crates} CRATE{}", s(crates)),
                format!("REEMPLAZAR {crates} CRATE{}", s(crates)),
            ),
        )
    } else {
        (
            pick(
                locale,
                format!("REPLACE {all} LIST{} ON THE DRIVE?", s(all)),
                format!("¿REEMPLAZAR {all} LISTA{} EN LA UNIDAD?", s(all)),
            ),
            pick(
                locale,
                format!("REPLACE {all} LIST{}", s(all)),
                format!("REEMPLAZAR {all} LISTA{}", s(all)),
            ),
        )
    };
    let detail = if only_crates {
        pick(
            locale,
            "Changes made in Serato are lost on the drive. SLKTR saves a copy on this computer first."
                .to_owned(),
            "Los cambios hechos en Serato se pierden en la unidad. SLKTR guarda antes una copia en esta computadora."
                .to_owned(),
        )
    } else {
        pick(
            locale,
            "Changes other programs made to these lists on the drive are lost. SLKTR saves a copy on this computer first."
                .to_owned(),
            "Los cambios que otros programas hicieron en estas listas de la unidad se pierden. SLKTR guarda antes una copia en esta computadora."
                .to_owned(),
        )
    };
    (title, detail, caption)
}
