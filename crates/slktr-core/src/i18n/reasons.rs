//! Spanish for the reasons that the library, the audio engine and the equipment tests give.
//!
//! Those parts make one English sentence, because the command line, assistants, logs and saved
//! reports use it. The screen shows [`reason`]. This is for display only: nothing may decide by it.
//! What is not in the list, such as text from Windows or a driver, stays as it is.
use super::{Text, tr};

/// The sentence in both languages, when this list has it.
pub fn reason(error: &(impl ToString + ?Sized)) -> Text {
    let sentence = error.to_string();
    if let Some(text) = translate(&sentence, 3) {
        return text;
    }
    // Several notes on one line.
    if sentence.contains(" · ") {
        let notes: Vec<Text> = sentence
            .split(" · ")
            .map(|note| translate(note, 3).unwrap_or_else(|| note.to_owned().into()))
            .collect();
        return Text::join(&notes, " · ");
    }
    sentence.into()
}

fn translate(sentence: &str, depth: usize) -> Option<Text> {
    let sentence = sentence.trim();
    // A rule that knows how the sentence starts is safer than one that starts with any value. Then
    // the rule with the most fixed letters says the most.
    let (spanish, values) = REASONS
        .iter()
        .filter_map(|(english, spanish)| {
            let fixed = english.len() - 3 * english.matches('{').count();
            let rank = (!english.starts_with('{'), fixed);
            matched(english, sentence).map(|values| (rank, *spanish, values))
        })
        .max_by_key(|(rank, ..)| *rank)
        .map(|(_, spanish, values)| (spanish, values))
        .or_else(|| {
            // Some callers add or drop the full stop, or start with a capital letter.
            REASONS.iter().find_map(|(english, spanish)| {
                let same = !english.contains('{')
                    && english
                        .trim_end_matches('.')
                        .eq_ignore_ascii_case(sentence.trim_end_matches('.'));
                same.then_some((*spanish, Vec::new()))
            })
        })?;
    let mut line = super::fill(spanish, |index| values.get(index).copied());
    if depth > 0 && !values.is_empty() {
        let values: Vec<_> = values
            .iter()
            .map(|value| {
                translate(value, depth - 1)
                    .map_or_else(|| (*value).to_owned(), |text| text.es.into_owned())
            })
            .collect();
        line = super::fill(spanish, |index| values.get(index).map(String::as_str));
    }
    // A reason keeps the full stop and the first letter that its English has.
    if sentence.ends_with('.') != line.ends_with('.') {
        if sentence.ends_with('.') {
            line.push('.');
        } else {
            line.pop();
        }
    }
    if sentence.starts_with(char::is_uppercase)
        && let Some(first) = line.chars().next()
    {
        line.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
    }
    Some(tr(sentence.to_owned(), line))
}

/// The values of `template` in `sentence`, in the order of their numbers.
fn matched<'a>(template: &str, sentence: &'a str) -> Option<Vec<&'a str>> {
    let mut parts = template.split('{');
    let mut rest = sentence.strip_prefix(parts.next()?)?;
    let mut values: Vec<&str> = Vec::new();
    for part in parts {
        let (index, fixed) = part.split_once('}')?;
        let index: usize = index.parse().ok()?;
        let end = if fixed.is_empty() {
            rest.len()
        } else {
            rest.find(fixed)?
        };
        let value = &rest[..end];
        if value.is_empty() || values.get(index).is_some_and(|known| *known != value) {
            return None;
        }
        if index == values.len() {
            values.push(value);
        }
        rest = &rest[end + fixed.len()..];
    }
    rest.is_empty().then_some(values)
}

/// English as its code writes it, then Spanish. `{0}` is the first value.
pub const REASONS: &[(&str, &str)] = &[
    (
        "hot cue slot {0} (no free slot)",
        "Hot Cue {0} (no queda ningún hueco libre)",
    ),
    ("unsupported hot cue slot", "un Hot Cue que SLKTR no admite"),
    ("repeated hot cue slot {0}", "Hot Cue {0} repetido"),
    (
        "Some audio files could not be read.",
        "No se pudieron leer algunos archivos de audio.",
    ),
    ("Choose an entry to keep", "Elige qué entrada conservar"),
    ("Deck A", "Plato A"),
    ("Deck B", "Plato B"),
    ("the library", "la biblioteca"),
    ("the queue", "la cola"),
    ("crate '{0}'", "el crate «{0}»"),
    ("sample pad {0}", "el pad {0}"),
    ("+{0} more", "y {0} más"),
    ("Crate Order", "orden del crate"),
    ("BPM ascending", "BPM de menor a mayor"),
    ("BPM descending", "BPM de mayor a menor"),
    ("Camelot key order", "tonalidad (Camelot)"),
    ("one supported audio file", "un archivo de audio compatible"),
    (
        "supported audio files or a folder",
        "archivos de audio compatibles o una carpeta",
    ),
    (
        "crate scan worker stopped unexpectedly",
        "la búsqueda se detuvo de forma inesperada",
    ),
    (
        "the loader stopped unexpectedly",
        "la carga se detuvo de forma inesperada",
    ),
    ("Session loader stopped", "la carga se detuvo"),
    (
        "the check could not run",
        "no se pudo hacer la comprobación",
    ),
    ("it ended early", "terminó antes de tiempo"),
    (
        "library database is unavailable",
        "la base de datos de la biblioteca no está disponible",
    ),
    ("the library is closed", "la biblioteca está cerrada"),
    (
        "a library job is running",
        "hay una tarea de la biblioteca en curso",
    ),
    (
        "the library worker stopped",
        "la tarea de la biblioteca se detuvo",
    ),
    (
        "this operation needs a file-backed library.db",
        "esto necesita una biblioteca guardada en el disco",
    ),
    (
        "wait for the current library job to finish",
        "espera a que termine la tarea actual de la biblioteca",
    ),
    (
        "restart SLKTR to reload settings",
        "reinicia SLKTR para recargar los ajustes",
    ),
    (
        "the id {0} is not allowed for a custom skin",
        "un tema personalizado no puede usar el identificador {0}",
    ),
    (
        "another file already uses the id {0}",
        "otro archivo ya usa el identificador {0}",
    ),
    (
        "no skin file for {0} in the skins folder",
        "no hay ningún archivo para {0} en la carpeta de temas",
    ),
    (
        "A recording is already running.",
        "Ya hay una grabación en curso.",
    ),
    (
        "SLKTR is still finishing the last recording.",
        "SLKTR aún está terminando la última grabación.",
    ),
    (
        "SLKTR is still exporting the last recording.",
        "SLKTR aún está exportando la última grabación.",
    ),
    (
        "No recording is running.",
        "No hay ninguna grabación en curso.",
    ),
    (
        "save or discard the last recording first",
        "primero guarda o borra la última grabación",
    ),
    (
        "the audio output is not running",
        "la salida de audio no funciona",
    ),
    (
        "no recording is running",
        "no hay ninguna grabación en curso",
    ),
    ("the recording has stopped", "la grabación se detuvo"),
    ("there is already a marker here", "ya hay una marca aquí"),
    (
        "the recording is not waiting",
        "la grabación no está pendiente",
    ),
    (
        "recording is no longer pending",
        "la grabación ya no está pendiente",
    ),
    (
        "the recorder stopped unexpectedly",
        "la grabadora se detuvo de forma inesperada",
    ),
    (
        "The export stopped unexpectedly.",
        "La exportación se detuvo de forma inesperada.",
    ),
    ("The export was cancelled.", "La exportación se canceló."),
    (
        "Files with these names exist already.",
        "Ya existen archivos con esos nombres.",
    ),
    (
        "A written file did not pass its check. Export again.",
        "Un archivo exportado no pasó la comprobación. Vuelve a exportar.",
    ),
    (
        "MP3 supports 32, 44.1 and 48 kHz. This recording is {0} kHz. Choose WAV or FLAC.",
        "MP3 admite 32, 44.1 y 48 kHz. Esta grabación es de {0} kHz. Elige WAV o FLAC.",
    ),
    (
        "The MP3 could not be made without clipping. Choose -1 dBFS or no MP3.",
        "No se pudo crear el MP3 sin saturación. Elige -1 dBFS o exporta sin MP3.",
    ),
    (
        "This recording has a channel layout that cannot be exported.",
        "No se pueden exportar los canales de esta grabación.",
    ),
    (
        "This recording has no audio.",
        "Esta grabación no tiene audio.",
    ),
    (
        "Choose another name. This one is the recording itself.",
        "Elige otro nombre. Este es el de la propia grabación.",
    ),
    ("Choose WAV, FLAC or MP3.", "Elige WAV, FLAC o MP3."),
    (
        "Choose Master, Music Only or Mic.",
        "Elige Master, Solo música o micrófono.",
    ),
    ("The drive is full.", "La unidad está llena."),
    (
        "This drive cannot hold a file this large. Drives with the FAT32 format stop at 4 GB.",
        "Esta unidad no admite un archivo tan grande. Las unidades FAT32 llegan hasta 4 GB.",
    ),
    (
        "The drive or folder is not available.",
        "La unidad o la carpeta no está disponible.",
    ),
    (
        "SLKTR may not write to this folder.",
        "SLKTR no tiene permiso para escribir en esta carpeta.",
    ),
    (
        "The recording file could not be used: {0}.",
        "No se pudo usar el archivo de la grabación: {0}.",
    ),
    (
        "This audio format cannot be recorded.",
        "No se puede grabar este formato de audio.",
    ),
    (
        "the take could not be locked",
        "no se pudo reservar la grabación",
    ),
    (
        "The recording received part of a frame.",
        "La grabación recibió audio incompleto.",
    ),
    (
        "this deck is already loading",
        "este plato ya está cargando una pista",
    ),
    (
        "audio retirement queue full; retry loading",
        "SLKTR está ocupado. Vuelve a cargar la pista",
    ),
    (
        "No track loaded on source deck",
        "no hay ninguna pista en el plato de origen",
    ),
    ("Superseded deck load", "otra carga ocupó su lugar"),
    ("load superseded", "otra carga ocupó su lugar"),
    (
        "cannot read file metadata for {0}",
        "no se pueden leer los datos del archivo {0}",
    ),
    ("cannot open {0}: {1}", "no se puede abrir {0}: {1}"),
    (
        "could not detect the audio format: {0}",
        "no se reconoce el formato de audio: {0}",
    ),
    (
        "could not read the tags: {0}",
        "no se pudieron leer las etiquetas: {0}",
    ),
    (
        "could not read tags: {0}",
        "no se pudieron leer las etiquetas: {0}",
    ),
    (
        "{0}; keeping tag metadata",
        "{0}. Se conservan los datos de las etiquetas",
    ),
    (
        "audio analysis panicked",
        "el análisis se detuvo por un error",
    ),
    (
        "audio analysis deferred",
        "el análisis queda para más tarde",
    ),
    ("audio analysis cancelled", "se canceló el análisis"),
    ("audio analysis failed: {0}", "falló el análisis: {0}"),
    ("Invalid analysis stream", "el audio no se puede analizar"),
    ("the track contains no audio", "la pista no tiene audio"),
    ("the track contains no frames", "la pista no tiene audio"),
    (
        "Missing supported audio stream",
        "el archivo no tiene audio compatible",
    ),
    (
        "Invalid or unsupported Opus header",
        "este archivo Opus está dañado o no es compatible",
    ),
    (
        "Unsupported Opus channel count",
        "SLKTR no admite los canales de este archivo Opus",
    ),
    (
        "Unsupported audio stream format",
        "formato de audio no compatible",
    ),
    (
        "Audio stream format changed mid-track",
        "el formato de audio cambia a mitad de la pista",
    ),
    (
        "the track exceeds the decoded sample limit of {0} samples",
        "la pista supera el límite de {0} muestras",
    ),
    (
        "the track is too long to decode",
        "la pista es demasiado larga",
    ),
    (
        "audio decode produced an unexpected frame count",
        "el audio de la pista está dañado",
    ),
    (
        "not enough memory to decode the track",
        "no hay memoria suficiente para cargar la pista",
    ),
    (
        "the track has an unsupported sample rate",
        "la frecuencia de muestreo de la pista no es compatible",
    ),
    (
        "could not design the audio resampler",
        "no se pudo adaptar la frecuencia de muestreo",
    ),
    (
        "the track has no sample rate",
        "la pista no indica su frecuencia de muestreo",
    ),
    ("keylock rate {0}: {1}", "Keylock {0}: {1}"),
    ("keylock stream: {0}", "Keylock: {0}"),
    ("keylock seek: {0}", "Keylock: {0}"),
    (
        "the keylock stream reported a fault while priming",
        "Keylock no pudo prepararse",
    ),
    ("Input off", "Entrada desactivada"),
    ("Input: {0}", "Entrada: {0}"),
    ("No audio input devices", "No hay entradas de audio"),
    ("Input error: {0}", "Error de la entrada: {0}"),
    ("Input lost: {0}", "Se perdió la entrada: {0}"),
    (
        "the device was disconnected",
        "el dispositivo se desconectó",
    ),
    (
        "the device settings changed",
        "cambiaron los ajustes del dispositivo",
    ),
    (
        "the audio driver reported an error",
        "el driver de audio dio un error",
    ),
    (
        "no usable format with {0} input channels",
        "no hay un formato compatible con {0} canales de entrada",
    ),
    (
        "the device is not connected",
        "el dispositivo no está conectado",
    ),
    (
        "unsupported sample format {0}",
        "formato de audio {0} no compatible",
    ),
    ("the driver did not start", "el driver no arrancó"),
    (
        "the driver did not describe itself",
        "el driver no dio sus datos",
    ),
    (
        "channels {0} are not available on {1} ({2} input channels)",
        "los canales {0} no están disponibles en {1}, que tiene {2} canales de entrada",
    ),
    ("the input ring is in use", "la entrada está ocupada"),
    (
        "the input stream is not responding",
        "la entrada no responde",
    ),
    (
        "no {0}-channel configuration at {1} Hz",
        "no funciona con {0} canales a {1} Hz",
    ),
    ("it has no channels {0}", "no tiene los canales {0}"),
    (
        "the device or its settings changed",
        "cambió el dispositivo o sus ajustes",
    ),
    (
        "Audio device lost: {0}",
        "se perdió el dispositivo de audio: {0}",
    ),
    ("Audio ended", "el audio terminó"),
    (
        "sample format {0} is not supported",
        "el formato de audio {0} no es compatible",
    ),
    ("Audio engine running", "Motor de audio activo"),
    ("PHONES OFF / SPLIT", "PHONES desactivado / dividido"),
    ("Audio unavailable: {0}", "El audio no está disponible: {0}"),
    ("Silent output: {0}", "Salida sin sonido: {0}"),
    (
        "{0} OUT {1} unavailable ({2}); using {3}",
        "{0} OUT {1} no está disponible ({2}). Se usa {3}",
    ),
    ("device not found", "no se encuentra el dispositivo"),
    (
        "OUT {0} unavailable ({1}); using System Default",
        "OUT {0} no está disponible ({1}). Se usa la salida predeterminada del sistema",
    ),
    (
        "{0} (requested layout failed: {1})",
        "{0} (falló la configuración pedida: {1})",
    ),
    (
        "previous output stream is still retiring",
        "la salida anterior aún se está cerrando",
    ),
    ("OUT {0} (Main Ch {1})", "OUT {0} (Principal Ch {1})"),
    (
        "{0} at {1}, because it did not accept {2}",
        "{0} a {1}, porque no aceptó {2}",
    ),
    (
        "current main OUT; choose Main Ch 3/4 or another device",
        "salida principal actual. Elige Principal Ch 3/4 u otro dispositivo",
    ),
    (
        "not available on main OUT",
        "no disponible en la salida principal",
    ),
    (
        "{0} OUT {1} lost ({2}); using {3}",
        "Se perdió {0} OUT {1} ({2}). Se usa {3}",
    ),
    (
        "OUT {0} lost; using System Default",
        "Se perdió OUT {0}. Se usa la salida predeterminada del sistema",
    ),
    (
        "System Default stopped; select an output to retry",
        "La salida predeterminada del sistema se detuvo. Elige una salida para reintentar",
    ),
    (
        "SLKTR closed unexpectedly while starting {0}, so it uses System Default. To try ASIO again, open the audio settings and press APPLY.",
        "SLKTR se cerró de forma inesperada al iniciar {0}, así que usa la salida predeterminada del sistema. Para probar ASIO de nuevo, abre los ajustes de audio y pulsa APLICAR.",
    ),
    (
        "invalid channel pair '{0}': expected 'N/M'",
        "par de canales no válido «{0}». Escribe N/M",
    ),
    (
        "invalid channel pair '{0}': bad left channel",
        "par de canales no válido «{0}»: revisa el canal izquierdo",
    ),
    (
        "invalid channel pair '{0}': bad right channel",
        "par de canales no válido «{0}»: revisa el canal derecho",
    ),
    (
        "invalid channel pair '{0}': channels must be consecutive 1-based integers",
        "par de canales no válido «{0}»: usa dos canales seguidos, desde el 1",
    ),
    (
        "invalid channel pair '{0}': channel index out of range",
        "par de canales no válido «{0}»: ese canal no existe",
    ),
    (
        "master pair {0} overlaps cue pair {1} on the same output device",
        "MASTER ({0}) y PHONES ({1}) usan los mismos canales de una salida",
    ),
    (
        "master pair {0} overlaps booth pair {1} on the same output device",
        "MASTER ({0}) y BOOTH ({1}) usan los mismos canales de una salida",
    ),
    (
        "cue pair {0} overlaps booth pair {1} on the same output device",
        "PHONES ({0}) y BOOTH ({1}) usan los mismos canales de una salida",
    ),
    ("MIDI unavailable: {0}", "MIDI no está disponible: {0}"),
    (
        "MIDI input not found: {0}",
        "No se encuentra la entrada MIDI: {0}",
    ),
    ("No MIDI input found", "No hay ninguna entrada MIDI"),
    ("MIDI connect failed: {0}", "No se pudo conectar MIDI: {0}"),
    (
        "MIDI output unavailable: {0}",
        "La salida MIDI no está disponible: {0}",
    ),
    (
        "MIDI output not found: {0}",
        "No se encuentra la salida MIDI: {0}",
    ),
    ("No MIDI output found", "No hay ninguna salida MIDI"),
    (
        "MIDI output connect failed: {0}",
        "No se pudo conectar la salida MIDI: {0}",
    ),
    (
        "MIDI output thread failed: {0}",
        "Falló la salida MIDI: {0}",
    ),
    (
        "MIDI preset name must have 1 to {0} characters",
        "el nombre debe tener de 1 a {0} caracteres",
    ),
    (
        "MIDI preset name must not start or end with a space",
        "el nombre no puede empezar ni terminar con un espacio",
    ),
    (
        "MIDI preset name can only use letters A-Z, digits, spaces, _ and -",
        "el nombre solo puede tener letras de la A a la Z, números, espacios, _ y -",
    ),
    (
        "{0} is a reserved name on Windows",
        "Windows no permite el nombre {0}",
    ),
    (
        "MIDI preset {0} not found",
        "no se encuentra el preajuste MIDI {0}",
    ),
    (
        "MIDI preset {0} already exists",
        "ya existe el preajuste MIDI {0}",
    ),
    (
        "unsupported preset schema version {0}",
        "SLKTR no admite la versión {0} de este preajuste",
    ),
    (
        "invalid preset JSON: {0}",
        "el archivo del preajuste no es válido: {0}",
    ),
    (
        "unsupported settings schema version {0}",
        "SLKTR no admite la versión {0} de estos ajustes",
    ),
    ("could not read {0}: {1}", "no se pudo leer {0}: {1}"),
    ("could not create {0}: {1}", "no se pudo crear {0}: {1}"),
    ("could not write {0}: {1}", "no se pudo escribir {0}: {1}"),
    (
        "could not replace {0}: {1}",
        "no se pudo reemplazar {0}: {1}",
    ),
    (
        "invalid JSON in {0}: {1}",
        "el archivo {0} no es válido: {1}",
    ),
    ("could not access {0}: {1}", "no se pudo usar {0}: {1}"),
    (
        "unsupported settings file version {0} (expected {1})",
        "SLKTR no admite la versión {0} de este archivo de ajustes. Espera la versión {1}",
    ),
    (
        "not a SLKTR settings file",
        "no es un archivo de ajustes de SLKTR",
    ),
    (
        "{0}: expected {1} FLAC files",
        "{0}: se esperaban {1} archivos FLAC",
    ),
    (
        "{0}: expected {1}<name>.flac",
        "{0}: se esperaba {1}<nombre>.flac",
    ),
    (
        "Unknown sample preset",
        "no se conoce ese preajuste de samples",
    ),
    (
        "invalid sample kit JSON in {0}: {1}",
        "el preajuste de samples {0} no es válido: {1}",
    ),
    (
        "unsupported sample kit schema version {0}",
        "SLKTR no admite la versión {0} de este preajuste de samples",
    ),
    (
        "smart crate name cannot be empty",
        "escribe un nombre para el crate inteligente",
    ),
    (
        "a smart crate named \"{0}\" already exists",
        "ya existe un crate inteligente llamado «{0}»",
    ),
    (
        "smart crate \"{0}\" not found",
        "no se encuentra el crate inteligente «{0}»",
    ),
    (
        "Unsupported crate file type .{0}; use Rekordbox XML, a Serato .crate or an M3U playlist",
        "SLKTR no admite archivos .{0}. Usa un XML de Rekordbox, un .crate de Serato o una lista M3U",
    ),
    (
        "Unsupported crate file; expected a .xml, .crate, .m3u or .m3u8 file",
        "SLKTR no admite este archivo. Usa .xml, .crate, .m3u o .m3u8",
    ),
    ("Library scan cancelled", "se canceló la comprobación"),
    (
        "The library changed. Create a new preview before applying.",
        "La biblioteca cambió. Vuelve a revisar antes de aplicar.",
    ),
    (
        "There is no library.db to back up",
        "no hay ninguna biblioteca para copiar",
    ),
    (
        "This file is not an Apple Music or iTunes library.",
        "Este archivo no es una biblioteca de Apple Music ni de iTunes.",
    ),
    (
        "The Apple Music file has too many levels.",
        "El archivo de Apple Music tiene demasiados niveles.",
    ),
    (
        "The Apple Music playlists have too many entries.",
        "Las listas de Apple Music tienen demasiadas entradas.",
    ),
    (
        "The Apple Music library has too many tracks.",
        "La biblioteca de Apple Music tiene demasiadas pistas.",
    ),
    (
        "The Apple Music library has too many playlists.",
        "La biblioteca de Apple Music tiene demasiadas listas.",
    ),
    (
        "Nothing was imported, because the backup failed: {0}",
        "No se importó nada, porque falló la copia de seguridad: {0}",
    ),
    (
        "This import would remove {0} of {1} tracks and {2} of {3} playlist entries that came from this source. Confirm that first.",
        "Esta importación quitaría {0} de {1} pistas y {2} de {3} entradas de listas que vinieron de este origen. Primero confírmalo.",
    ),
    ("Import: {0}", "Importación: {0}"),
    (
        "Import: the source was not saved",
        "Importación: no se guardó el origen",
    ),
    (
        "This Engine DJ database has too many rows in Information.",
        "La base de datos de Engine DJ tiene demasiadas filas en Information.",
    ),
    (
        "This Engine DJ database does not say which one it is.",
        "Esta base de datos de Engine DJ no indica cuál es.",
    ),
    (
        "Choose m.db in the folder Engine Library/Database2. Its paths start there, so a copy elsewhere cannot be read.",
        "Elige m.db en la carpeta Engine Library/Database2. Sus rutas empiezan ahí, así que SLKTR no puede leer una copia en otro sitio.",
    ),
    (
        "This Engine DJ database has version {0}. SLKTR reads versions 2 and 3. Update Engine DJ and open the library in it once.",
        "Esta base de datos de Engine DJ es la versión {0}. SLKTR lee las versiones 2 y 3. Actualiza Engine DJ y abre la biblioteca una vez en él.",
    ),
    (
        "The Engine DJ library is too large.",
        "La biblioteca de Engine DJ es demasiado grande.",
    ),
    (
        "This Engine DJ database does not say its version.",
        "Esta base de datos de Engine DJ no indica su versión.",
    ),
    (
        "SLKTR cannot export to this format.",
        "SLKTR no puede exportar a este formato.",
    ),
    (
        "{0} exists already. Nothing was written.",
        "{0} ya existe. No se escribió nada.",
    ),
    ("Could not create {0}: {1}", "No se pudo crear {0}: {1}"),
    (
        "{0}. Removed the new files of this export.",
        "{0}. Se borraron los archivos nuevos de esta exportación.",
    ),
    ("{0} is larger than {1} MB", "{0} supera los {1} MB"),
    (
        "one element is too large",
        "un elemento es demasiado grande",
    ),
    ("{0} is not a file name", "{0} no es un nombre de archivo"),
    ("{0} is a folder", "{0} es una carpeta"),
    ("{0} is read-only", "{0} es de solo lectura"),
    (
        "The new file did not pass its check, so {0} was not changed: {1}",
        "El archivo nuevo no pasó la comprobación, así que {0} no cambió: {1}",
    ),
    (
        "The crate {0} no longer exists.",
        "El crate {0} ya no existe.",
    ),
    (
        "The imported library {0} no longer exists.",
        "La biblioteca importada {0} ya no existe.",
    ),
    (
        "Imported playlists {0} are damaged: {1}",
        "Las listas importadas {0} están dañadas: {1}",
    ),
    ("Export cancelled", "Exportación cancelada"),
    ("Import cancelled", "Importación cancelada"),
    (
        "Could not read M3U playlist: {0}",
        "No se pudo leer la lista M3U: {0}",
    ),
    (
        "This is an internet stream, not a playlist of files.",
        "Esto es una emisión de internet, no una lista de archivos.",
    ),
    (
        "The playlist has too many entries.",
        "La lista tiene demasiadas entradas.",
    ),
    (
        "A playlist refers to a track that is not in the export",
        "Una lista incluye una pista que no está en la exportación",
    ),
    (
        "the playlist reads back differently",
        "la lista no quedó igual al comprobarla",
    ),
    (
        "the playlists read back differently",
        "las listas no quedaron igual al comprobarlas",
    ),
    (
        "{0} reads back differently",
        "{0} no quedó igual al comprobarlo",
    ),
    ("tracks are missing", "faltan pistas"),
    (
        "This Mixxx database has version {0}. SLKTR reads versions {1} and later. Update Mixxx and open it once.",
        "Esta base de datos de Mixxx es la versión {0}. SLKTR lee la versión {1} y las siguientes. Actualiza Mixxx y ábrelo una vez.",
    ),
    (
        "The Mixxx library is too large.",
        "La biblioteca de Mixxx es demasiado grande.",
    ),
    (
        "This Mixxx database does not say its version.",
        "Esta base de datos de Mixxx no indica su versión.",
    ),
    (
        "SLKTR's own library is not an import source.",
        "No puedes importar la propia biblioteca de SLKTR.",
    ),
    (
        "The library changed while it was read. Close the program it belongs to and try again.",
        "La biblioteca cambió mientras SLKTR la leía. Cierra su programa e inténtalo de nuevo.",
    ),
    (
        "SLKTR cannot read this version.",
        "SLKTR no puede leer esta versión.",
    ),
    (
        "OneLibrary USB drives are not supported yet.",
        "SLKTR aún no admite unidades USB OneLibrary.",
    ),
    (
        "The USB drive changed while it was read. Try again.",
        "La unidad USB cambió mientras SLKTR la leía. Inténtalo de nuevo.",
    ),
    (
        "SLKTR does not follow links on a USB drive.",
        "SLKTR no sigue enlaces en una unidad USB.",
    ),
    (
        "Could not read the USB drive: {0}",
        "No se pudo leer la unidad USB: {0}",
    ),
    (
        "The database of this USB drive is too large.",
        "La base de datos de esta unidad USB es demasiado grande.",
    ),
    (
        "The USB drive did not say which one it is. Connect it again and retry.",
        "La unidad USB no indicó cuál es. Conéctala de nuevo y reintenta.",
    ),
    (
        "There is no DJ library in this folder.",
        "No hay ninguna biblioteca de DJ en esta carpeta.",
    ),
    (
        "This XML file is not a library that SLKTR can read.",
        "Este archivo XML no es una biblioteca que SLKTR pueda leer.",
    ),
    (
        "This file is not a library that SLKTR can read.",
        "Este archivo no es una biblioteca que SLKTR pueda leer.",
    ),
    (
        "Could not open Rekordbox XML: {0}",
        "No se pudo abrir el XML de Rekordbox: {0}",
    ),
    (
        "Could not open Rekordbox XML: the file is too large",
        "No se pudo abrir el XML de Rekordbox: el archivo es demasiado grande",
    ),
    (
        "Malformed Rekordbox XML at byte {0}: {1}",
        "El XML de Rekordbox está dañado en el byte {0}: {1}",
    ),
    (
        "This XML file is not a Rekordbox library.",
        "Este archivo XML no es una biblioteca de Rekordbox.",
    ),
    (
        "it contains its own definitions, which are not allowed",
        "contiene definiciones propias, y SLKTR no las permite",
    ),
    ("the file ends too early", "el archivo está incompleto"),
    (
        "The Rekordbox library has too many tracks.",
        "La biblioteca de Rekordbox tiene demasiadas pistas.",
    ),
    (
        "The Rekordbox playlists have too many entries.",
        "Las listas de Rekordbox tienen demasiadas entradas.",
    ),
    (
        "The Rekordbox playlists have too many folders inside each other.",
        "Las listas de Rekordbox tienen demasiadas carpetas unas dentro de otras.",
    ),
    (
        "{0} is using this database, or did not close cleanly. Close {0} and try again. After a crash, open {0} once and close it.",
        "{0} está usando esta base de datos, o no se cerró bien. Cierra {0} e inténtalo de nuevo. Si se cerró por un fallo, abre {0} una vez y ciérralo.",
    ),
    (
        "Could not open the {0} database: {1}",
        "No se pudo abrir la base de datos de {0}: {1}",
    ),
    (
        "Could not read the {0} database, it may be damaged: {1}",
        "No se pudo leer la base de datos de {0}. Puede estar dañada: {1}",
    ),
    (
        "The temporary folder has no usable path.",
        "No se puede usar la carpeta temporal.",
    ),
    (
        "This is not a database file of {0}.",
        "Esto no es una base de datos de {0}.",
    ),
    (
        "Could not open the {0} database: the file is too large.",
        "No se pudo abrir la base de datos de {0}: el archivo es demasiado grande.",
    ),
    (
        "Could not copy the {0} database: {1}",
        "No se pudo copiar la base de datos de {0}: {1}",
    ),
    (
        "The {0} database changed while it was read. Close {0} and try again.",
        "La base de datos de {0} cambió mientras SLKTR la leía. Cierra {0} e inténtalo de nuevo.",
    ),
    (
        "This is not a {0} database, or it is cut off.",
        "Esto no es una base de datos de {0}, o está incompleta.",
    ),
    (
        "This is not a {0} database.",
        "Esto no es una base de datos de {0}.",
    ),
    (
        "This {0} database is cut off or damaged.",
        "Esta base de datos de {0} está incompleta o dañada.",
    ),
    (
        "This is not a {0} library that SLKTR knows: the table {1} is missing. {2}",
        "SLKTR no reconoce esta biblioteca de {0}: falta la tabla {1}. {2}",
    ),
    (
        "This is not a {0} library that SLKTR knows: the column {1}.{2} is missing.",
        "SLKTR no reconoce esta biblioteca de {0}: falta la columna {1}.{2}.",
    ),
    (
        "Could not make a temporary folder: {0}",
        "No se pudo crear una carpeta temporal: {0}",
    ),
    (
        "Could not open the Traktor file: {0}",
        "No se pudo abrir el archivo de Traktor: {0}",
    ),
    (
        "Could not open the Traktor file: the file is too large",
        "No se pudo abrir el archivo de Traktor: es demasiado grande",
    ),
    (
        "Malformed Traktor file at byte {0}: {1}",
        "El archivo de Traktor está dañado en el byte {0}: {1}",
    ),
    (
        "The Traktor collection has too many tracks.",
        "La colección de Traktor tiene demasiadas pistas.",
    ),
    (
        "The Traktor playlists have too many folders inside each other.",
        "Las listas de Traktor tienen demasiadas carpetas unas dentro de otras.",
    ),
    (
        "The Traktor playlists have too many entries.",
        "Las listas de Traktor tienen demasiadas entradas.",
    ),
    (
        "Could not write the path {0}",
        "No se pudo escribir la ruta {0}",
    ),
    (
        "{0} was not written by SLKTR and may be your Traktor collection. Choose another name.",
        "SLKTR no creó {0}, que puede ser tu colección de Traktor. Elige otro nombre.",
    ),
    (
        "This file is not a VirtualDJ database.",
        "Este archivo no es una base de datos de VirtualDJ.",
    ),
    (
        "The VirtualDJ database has too many tracks.",
        "La base de datos de VirtualDJ tiene demasiadas pistas.",
    ),
    (
        "The VirtualDJ lists have too many entries.",
        "Las listas de VirtualDJ tienen demasiadas entradas.",
    ),
    (
        "Something else is in SLKTR's work folder on the drive. Nothing was changed.",
        "Hay otra cosa en la carpeta de trabajo de SLKTR en la unidad. No cambió nada.",
    ),
    ("{0} is not a folder", "{0} no es una carpeta"),
    ("could not be read: {0}", "no se pudo leer: {0}"),
    (
        "The drive did not keep what was written.",
        "La unidad no guardó lo que SLKTR escribió.",
    ),
    (
        "something else has this name",
        "otra cosa tiene este nombre",
    ),
    (
        "SLKTR cannot tell which drive holds the operating system, so it will not write to this drive.",
        "SLKTR no sabe qué unidad tiene el sistema operativo, así que no escribirá en esta.",
    ),
    ("The copy was stopped.", "La copia se detuvo."),
    ("The drive was removed.", "La unidad se desconectó."),
    (
        "Another drive is in its place now.",
        "Ahora hay otra unidad en su lugar.",
    ),
    (
        "The drive does not let SLKTR write to it.",
        "La unidad no permite que SLKTR escriba en ella.",
    ),
    (
        "This drive does not say which one it is, so SLKTR cannot protect others from it.",
        "Esta unidad no indica cuál es, así que SLKTR no puede proteger las demás.",
    ),
    (
        "A newer SLKTR made this drive. Update SLKTR first.",
        "Una versión más nueva de SLKTR preparó esta unidad. Primero actualiza SLKTR.",
    ),
    (
        "The new Engine DJ database does not hold every track and playlist.",
        "La nueva base de datos de Engine DJ no tiene todas las pistas y listas.",
    ),
    (
        "a file with this name appeared",
        "apareció un archivo con este nombre",
    ),
    (
        "another program changed the copy on the drive",
        "otro programa cambió la copia de la unidad",
    ),
    (
        "it changed while it was copied",
        "cambió mientras SLKTR lo copiaba",
    ),
    (
        "another program changed the copy just now",
        "otro programa acaba de cambiar la copia",
    ),
    ("rare format", "formato poco común"),
    (
        "Engine DJ has this library open. Close Engine DJ and try again",
        "Engine DJ tiene esta biblioteca abierta. Ciérralo e inténtalo de nuevo",
    ),
    (
        "The library is not available",
        "La biblioteca no está disponible",
    ),
    (
        "SLKTR had a problem. Try again",
        "SLKTR tuvo un problema. Inténtalo de nuevo",
    ),
    ("You stopped waiting.", "Dejaste de esperar."),
    ("SLKTR is getting ready.", "SLKTR se está preparando."),
    (
        "Changing the isolator mode.",
        "Cambiando el modo del aislador.",
    ),
    ("Choose this folder: {0}", "Elige esta carpeta: {0}"),
    (
        "SLKTR closed or stopped answering.",
        "SLKTR se cerró o dejó de responder.",
    ),
    (
        "This SLKTR is too old for the test suite.",
        "Este SLKTR es demasiado antiguo para estas pruebas.",
    ),
    (
        "SLKTR could not answer this check.",
        "SLKTR no pudo responder a esta comprobación.",
    ),
    ("Not done.", "Sin hacer."),
    (
        "The change could not be saved first, so it was not made.",
        "No se pudo guardar el ajuste anterior, así que SLKTR no cambió nada.",
    ),
    (
        "The isolator mode was changed and put back.",
        "SLKTR cambió el modo del aislador y lo devolvió.",
    ),
    (
        "The isolator mode is already {0}.",
        "El modo del aislador ya es {0}.",
    ),
    (
        "The isolator mode is now {0}.",
        "El modo del aislador ahora es {0}.",
    ),
    (
        "This SLKTR is too old and does not report the sound buffer.",
        "Este SLKTR es demasiado antiguo y no indica el búfer de audio.",
    ),
    (
        "SLKTR did not report a sound output.",
        "SLKTR no indicó ninguna salida de audio.",
    ),
    (
        "The sound output device was not found in the device list.",
        "La salida de audio no está en la lista de dispositivos.",
    ),
    (
        "The sound output does not support a buffer of 64 frames or more.",
        "La salida de audio no admite un búfer de 64 frames o más.",
    ),
    (
        "SLKTR did not report the current sound buffer, so it cannot be put back.",
        "SLKTR no indicó el búfer de audio actual, así que no puede restaurarlo.",
    ),
    (
        "The sound buffer is already {0} frames.",
        "El búfer de audio ya es de {0} frames.",
    ),
    (
        "The sound buffer was set to {0} frames.",
        "SLKTR puso el búfer de audio en {0} frames.",
    ),
    (
        "The saved changes could not be read.",
        "No se pudieron leer los cambios guardados.",
    ),
    (
        "There is no earlier sound buffer to put back.",
        "No hay un búfer de audio anterior para restaurar.",
    ),
    (
        "The sound buffer was put back to {0} frames.",
        "SLKTR devolvió el búfer de audio a {0} frames.",
    ),
    ("PICKUP was already on.", "PICKUP ya estaba activado."),
    ("PICKUP was already off.", "PICKUP ya estaba desactivado."),
    ("PICKUP was turned on.", "SLKTR activó PICKUP."),
    ("PICKUP was turned off.", "SLKTR desactivó PICKUP."),
    (
        "The test tracks were added.",
        "SLKTR añadió las pistas de prueba.",
    ),
    (
        "The test folder was moved.",
        "SLKTR movió la carpeta de prueba.",
    ),
    (
        "The test tracks were removed.",
        "SLKTR quitó las pistas de prueba.",
    ),
    (
        "SLKTR could not change its test folder.",
        "SLKTR no pudo cambiar su carpeta de prueba.",
    ),
    ("SLKTR said no.", "SLKTR no lo permitió."),
    (
        "This SLKTR is too old and does not report {0}.",
        "Este SLKTR es demasiado antiguo y no indica {0}.",
    ),
    ("the dropout count", "el número de cortes"),
    ("the ENTER deck", "el plato de ENTER"),
    ("the audio inputs", "las entradas de audio"),
    ("the mixer values", "los valores del mezclador"),
    ("the AutoDJ state", "el estado de AutoDJ"),
    ("Waiting for {0} to play.", "Esperando a que suene {0}."),
    (
        "Listening for dropouts while {0} plays. Keep it playing.",
        "Buscando cortes mientras suena {0}. Déjalo sonar.",
    ),
    (
        "Waiting for a deck to play.",
        "Esperando a que suene un plato.",
    ),
    (
        "The deck stopped playing. The time starts again from the start.",
        "El plato dejó de sonar. El tiempo vuelve a empezar desde cero.",
    ),
    (
        "Waiting for a dropout while {0} plays. Keep it playing.",
        "Esperando un corte mientras suena {0}. Déjalo sonar.",
    ),
    (
        "Waiting for the interface of {0} to disappear.",
        "Esperando a que desaparezca la interfaz de {0}.",
    ),
    (
        "Waiting for the interface to come back.",
        "Esperando a que vuelva la interfaz.",
    ),
    (
        "Waiting for {0} to follow the record in {1}.",
        "Esperando a que {0} siga al vinilo en {1}.",
    ),
    (
        "Waiting for needle drops on {0}.",
        "Esperando a que bajes la aguja en {0}.",
    ),
    (
        "Waiting for {0} to go to FILE and stay silent.",
        "Esperando a que {0} pase a FILE y quede en silencio.",
    ),
    ("Checking the library.", "Comprobando la biblioteca."),
    (
        "Waiting for the test tracks to be found again.",
        "Esperando a encontrar de nuevo las pistas de prueba.",
    ),
    (
        "Waiting for the band setup step.",
        "Esperando el paso que prepara la banda.",
    ),
    ("SLKTR is checking.", "SLKTR está comprobando."),
    (
        "Waiting until SLKTR sees that you did it.",
        "Esperando a que SLKTR vea que lo hiciste.",
    ),
    (
        "The deck has no input set.",
        "El plato no tiene ninguna entrada elegida.",
    ),
    (
        "No sound band knob is mapped to a controller.",
        "Ninguna perilla de banda está asignada a un controlador.",
    ),
    (
        "No setting has two controls mapped.",
        "Ningún ajuste tiene dos controles asignados.",
    ),
    (
        "Run the band setup step first.",
        "Primero haz el paso que prepara la banda.",
    ),
    ("{0} reported a load error.", "{0} no pudo cargar la pista."),
    (
        "{0} is playing after {1} seconds.",
        "{0} suena después de {1} segundos.",
    ),
    (
        "{0} was not playing within {1} seconds.",
        "{0} no sonó en {1} segundos.",
    ),
    (
        "The sound output changed during the check.",
        "La salida de audio cambió durante la comprobación.",
    ),
    (
        "The dropout count went down during the check.",
        "El número de cortes bajó durante la comprobación.",
    ),
    (
        "A dropout was counted after {0} seconds.",
        "Hubo un corte a los {0} segundos.",
    ),
    (
        "No dropouts were counted in {0} minutes.",
        "No hubo cortes en {0} minutos.",
    ),
    (
        "The deck stopped playing, so the time could not be counted.",
        "El plato dejó de sonar, así que no se pudo contar el tiempo.",
    ),
    (
        "No deck played during the check.",
        "Ningún plato sonó durante la comprobación.",
    ),
    (
        "The dropout count rose by {0}.",
        "El número de cortes subió en {0}.",
    ),
    (
        "The dropout count did not rise within {0} seconds.",
        "El número de cortes no subió en {0} segundos.",
    ),
    (
        "The deck stopped playing, so the check could not finish.",
        "El plato dejó de sonar, así que no se pudo terminar la comprobación.",
    ),
    (
        "{0} is in the headphones after {1} seconds.",
        "{0} suena en los auriculares después de {1} segundos.",
    ),
    (
        "The headphone cue for {0} did not turn on within {1} seconds.",
        "La preescucha de {0} no se activó en {1} segundos.",
    ),
    (
        "SPLIT was on after {0} seconds.",
        "SPLIT se activó después de {0} segundos.",
    ),
    (
        "SPLIT did not turn on within {0} seconds.",
        "SPLIT no se activó en {0} segundos.",
    ),
    (
        "The volume of {0} is silent after {1} seconds.",
        "El volumen de {0} quedó en silencio después de {1} segundos.",
    ),
    (
        "The volume of {0} did not go silent within {1} seconds.",
        "El volumen de {0} no quedó en silencio en {1} segundos.",
    ),
    (
        "The volume of {0} moved away from silent to {1} dB.",
        "El volumen de {0} dejó el silencio y subió a {1} dB.",
    ),
    (
        "GAIN moved by {0} dB while the volume stayed silent.",
        "GAIN se movió {0} dB con el volumen en silencio.",
    ),
    (
        "GAIN did not move by 3 dB within {0} seconds.",
        "GAIN no se movió 3 dB en {0} segundos.",
    ),
    (
        "The volume went from silent to 0 dB after {0} seconds.",
        "El volumen pasó de silencio a 0 dB después de {0} segundos.",
    ),
    (
        "The volume was not silent when the step started.",
        "El volumen no estaba en silencio al empezar el paso.",
    ),
    (
        "The volume stopped at {0} dB instead of 0 dB.",
        "El volumen se quedó en {0} dB y no en 0 dB.",
    ),
    (
        "The volume did not return to 0 dB within {0} seconds.",
        "El volumen no volvió a 0 dB en {0} segundos.",
    ),
    (
        "The volume fader for {0} is not mapped to a controller.",
        "El fader de volumen de {0} no está asignado a un controlador.",
    ),
    (
        "GAIN moved by {0} dB during the check.",
        "GAIN se movió {0} dB durante la comprobación.",
    ),
    (
        "The controller moved {0} volume from silent to 0 dB after {1} seconds.",
        "El controlador llevó el volumen de {0} de silencio a 0 dB después de {1} segundos.",
    ),
    (
        "The volume of {0} reached 0 dB, but not from the controller.",
        "El volumen de {0} llegó a 0 dB, pero no lo movió el controlador.",
    ),
    (
        "The controller did not move {0} volume from silent to 0 dB within {1} seconds.",
        "El controlador no llevó el volumen de {0} de silencio a 0 dB en {1} segundos.",
    ),
    (
        "The isolator mode is not {0} now.",
        "El modo del aislador ya no es {0}.",
    ),
    (
        "The lowest position of the band knob is {0} dB instead of silent.",
        "La perilla de banda al mínimo da {0} dB y no silencio.",
    ),
    (
        "The middle of the band knob is {0} dB instead of 0 dB.",
        "El centro de la perilla de banda da {0} dB y no 0 dB.",
    ),
    (
        "The top of the band knob is {0} dB instead of {1} dB.",
        "La perilla de banda al máximo da {0} dB y no {1} dB.",
    ),
    (
        "The band knob reached silent, 0 dB and {0} dB.",
        "La perilla de banda llegó a silencio, 0 dB y {0} dB.",
    ),
    (
        "The band knob did not reach silent, 0 dB and {0} dB within {1} seconds.",
        "La perilla de banda no llegó a silencio, 0 dB y {0} dB en {1} segundos.",
    ),
    ("The band is set to {0} dB.", "La banda está en {0} dB."),
    (
        "A band is at {0} dB, but it was set from the screen, not from the controller.",
        "Una banda está en {0} dB, pero la moviste en la pantalla, no en el controlador.",
    ),
    (
        "The band did not reach about 3 dB within {0} seconds.",
        "La banda no llegó a unos 3 dB en {0} segundos.",
    ),
    (
        "The band jumped by {0} dB when PICKUP let go.",
        "La banda saltó {0} dB cuando PICKUP la soltó.",
    ),
    (
        "The band waited for PICKUP and then moved by {0} dB.",
        "La banda esperó a PICKUP y luego se movió {0} dB.",
    ),
    (
        "The band jumped by {0} dB without waiting for PICKUP.",
        "La banda saltó {0} dB sin esperar a PICKUP.",
    ),
    (
        "The band changed by {0} dB while PICKUP was waiting.",
        "La banda cambió {0} dB mientras PICKUP esperaba.",
    ),
    (
        "The band did not wait for PICKUP and move within {0} seconds.",
        "La banda no esperó a PICKUP ni se movió en {0} segundos.",
    ),
    (
        "AutoDJ was on after {0} seconds.",
        "AutoDJ se activó después de {0} segundos.",
    ),
    (
        "AutoDJ did not turn on within {0} seconds.",
        "AutoDJ no se activó en {0} segundos.",
    ),
    (
        "AutoDJ stopped when the held-back fader moved.",
        "AutoDJ se detuvo al mover el fader retenido.",
    ),
    (
        "AutoDJ was not on when the check started.",
        "AutoDJ no estaba activado al empezar la comprobación.",
    ),
    (
        "The fader moved the setting by {0} while AutoDJ was on.",
        "El fader movió el ajuste {0} con AutoDJ activado.",
    ),
    (
        "The fader moved the setting by {0} while PICKUP was waiting.",
        "El fader movió el ajuste {0} mientras PICKUP esperaba.",
    ),
    (
        "AutoDJ stayed on for 1 second while PICKUP held the fader back.",
        "AutoDJ siguió activado 1 segundo mientras PICKUP retenía el fader.",
    ),
    (
        "No held-back fader movement was seen within {0} seconds.",
        "SLKTR no vio moverse el fader retenido en {0} segundos.",
    ),
    (
        "AutoDJ stopped after the fader took over in {0} seconds.",
        "AutoDJ se detuvo cuando el fader tomó el control, en {0} segundos.",
    ),
    (
        "AutoDJ stayed on after the fader took over.",
        "AutoDJ siguió activado después de que el fader tomara el control.",
    ),
    (
        "No fader took over within {0} seconds.",
        "Ningún fader tomó el control en {0} segundos.",
    ),
    (
        "The second control moved the setting by {0} percent of its range.",
        "El segundo control movió el ajuste un {0} por ciento de su recorrido.",
    ),
    (
        "The second control jumped by {0} percent of its range.",
        "El segundo control hizo saltar el ajuste un {0} por ciento de su recorrido.",
    ),
    (
        "The two controls did not both move the setting within {0} seconds.",
        "Los dos controles no movieron el ajuste en {0} segundos.",
    ),
    (
        "The new track started playing.",
        "La pista nueva empezó a sonar.",
    ),
    ("The new track did not load.", "La pista nueva no se cargó."),
    (
        "The track loaded on {0} and did not play after {1} seconds.",
        "La pista se cargó en {0} y no sonó después de {1} segundos.",
    ),
    (
        "The track loaded on {0} instead of {1}.",
        "La pista se cargó en {0} y no en {1}.",
    ),
    (
        "No new track arrived on {0} within {1} seconds.",
        "No llegó ninguna pista nueva a {0} en {1} segundos.",
    ),
    (
        "{0} follows the record in {1} after {2} seconds.",
        "{0} sigue al vinilo en {1} después de {2} segundos.",
    ),
    (
        "{0} did not follow the record again within {1} seconds.",
        "{0} no volvió a seguir al vinilo en {1} segundos.",
    ),
    (
        "{0} did not follow the record in {1} within {2} seconds.",
        "{0} no siguió al vinilo en {1} en {2} segundos.",
    ),
    (
        "The interface for {0} went away after {1} seconds.",
        "La interfaz de {0} desapareció después de {1} segundos.",
    ),
    (
        "The interface for {0} did not go away within {1} seconds.",
        "La interfaz de {0} no desapareció en {1} segundos.",
    ),
    (
        "The interface did not come back within {0} seconds.",
        "La interfaz no volvió en {0} segundos.",
    ),
    (
        "A different sound device came back.",
        "Volvió otro dispositivo de audio.",
    ),
    (
        "The interface came back after {0} seconds.",
        "La interfaz volvió después de {0} segundos.",
    ),
    (
        "{0} is on LIVE with RIAA {1} after {2} seconds.",
        "{0} está en LIVE con RIAA {1} después de {2} segundos.",
    ),
    (
        "{0} is on LIVE, but RIAA is {1}.",
        "{0} está en LIVE, pero RIAA está {1}.",
    ),
    (
        "{0} was not switched to LIVE within {1} seconds.",
        "{0} no pasó a LIVE en {1} segundos.",
    ),
    (
        "{0} is running on LIVE after {1} seconds.",
        "{0} funciona en LIVE después de {1} segundos.",
    ),
    (
        "{0} is on LIVE but its input is not running.",
        "{0} está en LIVE, pero su entrada no funciona.",
    ),
    (
        "{0} went to FILE and stayed silent for 3 seconds.",
        "{0} pasó a FILE y quedó en silencio 3 segundos.",
    ),
    (
        "{0} left FILE or started playing again.",
        "{0} salió de FILE o volvió a sonar.",
    ),
    (
        "{0} did not go to FILE within {1} seconds.",
        "{0} no pasó a FILE en {1} segundos.",
    ),
    (
        "The drops differed by {0} seconds.",
        "Las caídas de la aguja variaron {0} segundos.",
    ),
    (
        "The {0} drops were within {1} seconds of each other.",
        "Las {0} caídas de la aguja variaron como máximo {1} segundos.",
    ),
    (
        "Only {0} of {1} drops were seen within {2} seconds.",
        "SLKTR solo vio {0} de {1} caídas de la aguja en {2} segundos.",
    ),
    (
        "A deck started playing after the load.",
        "Un plato empezó a sonar después de la carga.",
    ),
    (
        "The deck reported a load error.",
        "El plato no pudo cargar la pista.",
    ),
    (
        "The track loaded on {0} and nothing plays after {1} seconds.",
        "La pista se cargó en {0} y no suena nada después de {1} segundos.",
    ),
    (
        "No new track was loaded on either deck within {0} seconds.",
        "No se cargó ninguna pista nueva en {0} segundos.",
    ),
    (
        "The test tracks show as MISSING after {0} seconds.",
        "Las pistas de prueba muestran AUSENTE después de {0} segundos.",
    ),
    (
        "The test tracks still show as found after {0} seconds.",
        "Las pistas de prueba siguen teniendo archivo después de {0} segundos.",
    ),
    (
        "The test library could not be read.",
        "No se pudo leer la biblioteca de prueba.",
    ),
    (
        "The test tracks are found again with their hot cue after {0} seconds.",
        "Las pistas de prueba volvieron, con su Hot Cue, después de {0} segundos.",
    ),
    (
        "The test tracks were found, but their hot cue was not kept.",
        "Las pistas de prueba volvieron, pero sin su Hot Cue.",
    ),
    (
        "The test tracks were not found again within {0} seconds.",
        "Las pistas de prueba no volvieron en {0} segundos.",
    ),
    (
        "A test track is loaded or playing in SLKTR, so the test tracks were kept.",
        "Una pista de prueba está cargada o sonando, así que SLKTR conservó las pistas de prueba.",
    ),
    (
        "The test music folder {0} is not there. Start the test again.",
        "Falta la carpeta de música de prueba {0}. Vuelve a empezar la prueba.",
    ),
    (
        "Cannot move the test music folder: {0} already exists.",
        "No se puede mover la carpeta de prueba: {0} ya existe.",
    ),
    (
        "Could not move the test music folder: {0}",
        "No se pudo mover la carpeta de prueba: {0}",
    ),
    (
        "The test music folder was moved, but SLKTR did not reload: {0}",
        "La carpeta de prueba se movió, pero SLKTR no recargó la biblioteca: {0}",
    ),
    (
        "Isolator mode: now {0}, before {1}",
        "Modo del aislador: ahora {0}, antes {1}",
    ),
    (
        "Pickup: now {0}, before {1}",
        "PICKUP: ahora {0}, antes {1}",
    ),
    (
        "Sound buffer on {0}: now {1}, before {2}",
        "Búfer de audio de {0}: ahora {1}, antes {2}",
    ),
    (
        "Sound buffer: now {0}, before {1}",
        "Búfer de audio: ahora {0}, antes {1}",
    ),
    ("Test tracks: {0}", "Pistas de prueba: {0}"),
    (
        "SLKTR reports {0} after putting it back.",
        "Después de restaurarlo, SLKTR indica {0}.",
    ),
    (
        "SLKTR reports pickup {0} after putting it back.",
        "Después de restaurarlo, SLKTR indica PICKUP {0}.",
    ),
    (
        "SLKTR did not report its sound output.",
        "SLKTR no indicó su salida de audio.",
    ),
    (
        "SLKTR did not report its sound output after the change.",
        "SLKTR no indicó su salida de audio después del cambio.",
    ),
    (
        "SLKTR reports {0} after putting the buffer back.",
        "Después de restaurar el búfer, SLKTR indica {0}.",
    ),
    ("no buffer", "ningún búfer"),
    ("unknown buffer", "búfer desconocido"),
    ("on", "activado"),
    ("off", "desactivado"),
    ("A recording is running", "Hay una grabación en curso"),
    ("{0} is playing", "{0} está sonando"),
    ("{0} is on LIVE", "{0} está en LIVE"),
    ("AutoDJ is on", "AutoDJ está activado"),
    (
        "Another test window is already open in {0}. Close it first, then run this again.",
        "Ya hay otra ventana de pruebas abierta en {0}. Ciérrala y vuelve a empezar.",
    ),
    (
        "Could not lock the test folder {0}: {1}",
        "No se pudo reservar la carpeta de pruebas {0}: {1}",
    ),
    ("an ASIO sound interface", "una interfaz de audio ASIO"),
    ("a chosen sound output", "una salida de audio elegida"),
    (
        "the system default sound output",
        "la salida de audio predeterminada",
    ),
    ("a headphone cue output", "una salida de auriculares"),
    ("a MIDI controller", "un controlador MIDI"),
    (
        "a controller with volume faders",
        "un controlador con faders de volumen",
    ),
    (
        "a controller with band knobs",
        "un controlador con perillas de banda",
    ),
    (
        "a controller with a load button",
        "un controlador con botón de carga",
    ),
    (
        "two mapped controls for one setting",
        "dos controles asignados a un ajuste",
    ),
    (
        "a turntable connected to a deck input",
        "un tocadiscos conectado a la entrada de un plato",
    ),
    (
        "a turntable on a line input",
        "un tocadiscos en una entrada de línea",
    ),
    ("a timecode record", "un vinilo de control"),
    (
        "a splitter cable for the headphones",
        "un cable divisor para los auriculares",
    ),
    (
        "a MIDI mapping from SLKTR 0.2.1 or older",
        "una asignación MIDI de SLKTR 0.2.1 o anterior",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_follow_the_language_and_keep_unknown_detail() {
        let text = reason("Deck A is playing after 2.5 seconds.");
        assert_eq!(text.es, "Plato A suena después de 2.5 segundos.");
        assert_eq!(text.en(), "Deck A is playing after 2.5 seconds.");
        // A reason inside a reason, and the system's own words after it.
        let text = reason(
            "Audio unavailable: OUT Mixer unavailable (Acceso denegado); using System Default",
        );
        assert_eq!(
            text.es,
            "El audio no está disponible: OUT Mixer no está disponible (Acceso denegado). Se usa la salida predeterminada del sistema"
        );
        assert_eq!(
            reason("No recording is running").es,
            "No hay ninguna grabación en curso"
        );
        assert_eq!(reason("Acceso denegado.").es, "Acceso denegado.");
    }

    #[test]
    fn values_keep_their_place() {
        for (english, spanish) in REASONS {
            for index in 0..5 {
                let place = format!("{{{index}}}");
                assert!(
                    english.contains(&place) || !spanish.contains(&place),
                    "{spanish}"
                );
            }
            assert!(!spanish.trim().is_empty());
        }
    }
}
