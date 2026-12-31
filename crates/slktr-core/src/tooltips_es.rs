//! Spanish tooltip text for every control.
//!
//! Hardware cues and universal faceplate terms (`CUE`, `ISO`, `THRU`, `HPF`, `PP`, `RET`, `ABS`,
//! `REL`, `DVS`, `BPM`, `MIDI`, `INT`, `CAL`, `0 RPM`, `RE-LOCK`, `FILE`, `LIVE`) stay
//! in English so they match the faceplate labels. Every entry uses the same shortcut as the
//! English table.

use super::{TooltipId, TooltipSpec, key, tip};

/// Spanish text. The match has no wildcard arm, so a new control cannot be left without Spanish
/// text once `TooltipId::LanguageSelector` is added.
pub(crate) fn es_spec(id: TooltipId) -> Option<TooltipSpec> {
    use TooltipId as Id;
    match id {
        // Header and layout
        Id::HamburgerMenu => Some(tip("Ajustes", "Abre o cierra los ajustes.")),
        Id::KeybindModeToggle => Some(tip(
            "Modo de teclas",
            "Haz clic en un control iluminado y pulsa la tecla que quieras asignarle.",
        )),
        Id::LayoutSingleDeck => Some(key(
            "Diseño de un plato",
            "Muestra un solo plato grande a la vez.",
            "\\",
        )),
        Id::LayoutDualDeck => Some(key(
            "Diseño de dos platos",
            "Muestra el plato A y el plato B uno al lado del otro.",
            "\\",
        )),
        Id::ConsoleSelector => Some(tip(
            "Consola de selector",
            "Muestra los controles dispuestos para reproducir un disco tras otro.",
        )),
        Id::ConsoleMaster => Some(tip(
            "Consola de DJ",
            "Muestra los controles del mezclador dispuestos para combinar dos platos.",
        )),
        Id::ThemeToggle => Some(key(
            "Cambiar tema",
            "Elige un tema de color de la lista.",
            "/",
        )),
        Id::MidiLearn => Some(key(
            "Aprendizaje MIDI",
            "Asigna un botón o una perilla de tu controlador a un control de la app.",
            "F6",
        )),
        Id::AutoDjToggle => Some(tip(
            "AutoDJ activado o desactivado",
            "Deja que SLKTR cargue y mezcle la siguiente pista por ti.",
        )),
        Id::AutoDjSettings => Some(tip(
            "Ajustes de AutoDJ",
            "Elige cómo AutoDJ escoge y mezcla las pistas.",
        )),
        Id::MixToggle => Some(tip(
            "Mezcla automática",
            "Activa o desactiva las transiciones automáticas entre los platos.",
        )),
        Id::MixNow => Some(tip("Mezclar ahora", "Mezcla con la siguiente pista ahora.")),
        Id::MixSettings => Some(tip(
            "Ajustes de mezcla",
            "Elige el estilo y la duración de las transiciones automáticas.",
        )),
        Id::WindowMinimize => Some(tip(
            "Minimizar ventana",
            "Oculta la ventana mientras el audio sigue sonando.",
        )),
        Id::WindowMaximize => Some(tip(
            "Maximizar ventana",
            "Hace que la ventana ocupe todo el escritorio o restaura su tamaño.",
        )),
        Id::WindowClose => Some(key(
            "Cerrar SLKTR",
            "Cierra la app y detiene todo el audio.",
            "Alt+F4",
        )),
        Id::AudioMatrix => Some(tip(
            "Enrutamiento de audio",
            "Elige qué dispositivos y canales de sonido usa SLKTR.",
        )),
        Id::DvsScopeOpen => Some(tip(
            "Osciloscopio de timecode",
            "Revisa la señal de tus discos de timecode o reproductores.",
        )),
        Id::DvsEnableToggle => Some(tip(
            "Activar vinilo de timecode",
            "Muestra los controles para tocar pistas con vinilos de timecode.",
        )),
        Id::TooltipModeSelector => Some(tip(
            "Detalle de las ayudas emergentes",
            "Elige ayudas detalladas, ayudas breves o ninguna.",
        )),
        Id::CheckUpdatesToggle => Some(tip(
            "Buscar actualizaciones",
            "Busca una versión más nueva de SLKTR una vez al día.",
        )),
        Id::HelpManual => Some(tip(
            "Ayuda / Manual",
            "Abre el manual de SLKTR en tu navegador.",
        )),
        Id::CareScan => Some(tip(
            "Analizar biblioteca",
            "Comprueba los archivos, los enlaces y las carátulas guardadas.",
        )),
        Id::CareAudit => Some(tip(
            "Análisis de audio detallado",
            "Comprueba el ancho de banda sin cambiar los archivos.",
        )),
        Id::CareMerge => Some(tip(
            "Combinar duplicados",
            "Revisa las entradas duplicadas antes de combinar sus datos.",
        )),
        Id::CareRelink => Some(tip(
            "Reconectar pistas",
            "Busca las pistas que faltan en una carpeta y revisa las coincidencias.",
        )),
        Id::CareFormat => Some(tip(
            "Formato de copia",
            "Guarda las copias nuevas como un archivo ZIP o como una carpeta.",
        )),
        Id::CareBackup => Some(tip(
            "Crear copia de seguridad",
            "Guarda la biblioteca y los ajustes sin copiar la música.",
        )),
        Id::CareRestore => Some(tip(
            "Restaurar copia",
            "Revisa la copia antes de reemplazar la biblioteca y los ajustes.",
        )),
        Id::ResetLibrary => Some(tip(
            "Restablecer biblioteca",
            "Quita todas las pistas y crates de la biblioteca, pero conserva tus archivos de música.",
        )),
        Id::PresetMenu => Some(key(
            "Preajustes de sonido",
            "Guarda o recupera un conjunto de ajustes de sonido.",
            "F7",
        )),
        Id::SamplerToggle => Some(key(
            "Mostrar sampler",
            "Abre o cierra los pads de muestras.",
            "F2",
        )),
        // Decks
        Id::DeckPlay => Some(key(
            "Reproducir o pausar",
            "Inicia o pausa la pista de este plato.",
            "Space (A), K (B)",
        )),
        Id::DeckCue => Some(key(
            "Punto CUE",
            "Salta al punto CUE guardado. Shift+Click, o la tecla de fijar, guarda uno nuevo.",
            "G (A), J (B); set: A, H",
        )),
        Id::DeckSync => Some(tip(
            "Sincronizar tempo",
            "Iguala el tempo de este plato al del otro.",
        )),
        Id::DeckKeyLock => Some(tip(
            "Bloqueo de tonalidad",
            "Mantiene la misma tonalidad cuando cambias el tempo.",
        )),
        Id::DeckPitchFader => Some(tip(
            "Fader de pitch",
            "Aumenta o reduce la velocidad de este plato.",
        )),
        Id::DeckPitchReset => Some(tip(
            "Restablecer pitch",
            "Devuelve este plato a su velocidad normal.",
        )),
        Id::DeckPitchRange => Some(tip(
            "Rango de pitch",
            "Elige cuánto puede cambiar la velocidad el fader de pitch.",
        )),
        Id::DeckNudgeBack => Some(key(
            "Nudge hacia atrás",
            "Mantén pulsado para frenar un momento el plato y alinear los beats.",
            "[ (A), - (B)",
        )),
        Id::DeckNudgeForward => Some(key(
            "Nudge hacia adelante",
            "Mantén pulsado para acelerar un momento el plato y alinear los beats.",
            "] (A), = (B)",
        )),
        Id::DeckBeatJumpBack => Some(key(
            "Saltar atrás",
            "Retrocede la cantidad elegida de beats.",
            "Ctrl+Left (A), Ctrl+Shift+Left (B)",
        )),
        Id::DeckBeatJumpForward => Some(key(
            "Saltar adelante",
            "Avanza la cantidad elegida de beats.",
            "Ctrl+Right (A), Ctrl+Shift+Right (B)",
        )),
        Id::DeckBeatJumpSize => Some(tip(
            "Tamaño del salto",
            "Elige cuántos beats mueve cada salto.",
        )),
        Id::DeckAutoLoop => Some(key(
            "Bucle automático",
            "Repite la cantidad elegida de beats hasta que lo desactives. Shift+Click repite la pista completa.",
            "N (A), Shift+N (B); whole track: L, O",
        )),
        Id::DeckLoopHalve => Some(tip(
            "Reducir bucle a la mitad",
            "Hace el bucle la mitad de largo o mantén Shift para fijar su inicio.",
        )),
        Id::DeckLoopDouble => Some(tip(
            "Duplicar bucle",
            "Hace el bucle el doble de largo o mantén Shift para fijar su final.",
        )),
        Id::DeckHotCue => Some(tip(
            "Hot CUE",
            "Salta directo a un punto guardado de la pista.",
        )),
        Id::DeckInstantDoubles => Some(key(
            "Doble instantáneo",
            "Copia esta pista y su posición al otro plato.",
            "Alt+Right (A), Alt+Left (B)",
        )),
        Id::DeckSourceFile => Some(tip(
            "Fuente de archivo",
            "Reproduce archivos de música de tu biblioteca en este plato.",
        )),
        Id::DeckSourceLive => Some(tip(
            "Fuente en vivo",
            "Envía un tocadiscos o reproductor conectado a través de este plato.",
        )),
        Id::DeckDvsMode => Some(tip(
            "Modo DVS",
            "Muestra el modo actual de este plato. Haz clic para elegir INT, ABS, REL o THRU.",
        )),
        Id::DeckDvsInt => Some(tip(
            "Control interno",
            "Controla este plato en la app, sin timecode.",
        )),
        Id::DeckDvsAbs => Some(tip(
            "Timecode ABS",
            "Sigue tanto la velocidad como la posición de la aguja en el vinilo de timecode.",
        )),
        Id::DeckDvsRel => Some(tip(
            "Timecode REL",
            "Sigue la velocidad del vinilo, pero ignora dónde apoyas la aguja.",
        )),
        Id::DeckDvsThru => Some(tip(
            "Modo THRU",
            "Reproduce el vinilo o reproductor conectado a este plato como audio normal.",
        )),
        Id::DeckDvsCalibrate => Some(tip(
            "Calibrar timecode",
            "Abre el osciloscopio de timecode y su calibración, o pulsa CAL en el aviso de la forma de onda cuando se pierde la señal. También puedes hacer clic en el medidor de señal de la segunda fila del plato.",
        )),
        Id::DeckDvsSignal => Some(tip(
            "Señal de timecode",
            "Muestra la barra de calidad de la señal en vivo cuando el timecode está bloqueado, o una barra apagada cuando está en espera, detenido o se pierde la señal. Haz clic para abrir el osciloscopio DVS y la calibración.",
        )),
        Id::DeckDvsRelock => Some(tip(
            "Volver a bloquear el timecode",
            "Pulsa RE-LOCK en el aviso de la forma de onda para salir de FALLBACK INT y volver a seguir el vinilo de timecode.",
        )),
        Id::DeckSwap => Some(tip(
            "Cambiar pista en espera",
            "Elige otra pista para que espere como la siguiente.",
        )),
        Id::DeckHandoff => Some(key(
            "Pasar a la siguiente pista",
            "Mezcla desde este plato a la siguiente pista ahora mismo.",
            "F3 (A), F4 (B)",
        )),
        Id::DeckLoadTrack => Some(key(
            "Cargar pista",
            "Coloca la pista seleccionada de la biblioteca en este plato.",
            "Enter",
        )),
        Id::DeckQuantize => Some(tip(
            "Cuantizar",
            "Alinea los CUE y los bucles con el beat más cercano.",
        )),
        Id::DeckTrimGain => Some(tip(
            "Ajuste de nivel del plato",
            "Ajusta cuán fuerte suena esta pista antes del aislador y los auriculares.",
        )),
        Id::DeckKnobGain => Some(tip(
            "La perilla muestra el ajuste",
            "Usa esta perilla para el nivel antes del aislador y los auriculares.",
        )),
        Id::DeckKnobVol => Some(tip(
            "La perilla muestra el volumen",
            "Usa esta perilla como volumen del plato, igual que A VOL o B VOL.",
        )),
        Id::DeckHiddenFader => Some(tip(
            "Fader de canal oculto por debajo de 0 dB",
            "El volumen de este plato está bajado y su fader no está en pantalla. En los auriculares lo sigues oyendo a su nivel normal.",
        )),
        Id::DeckLiveRiaa => Some(tip(
            "Corrección fonográfica",
            "Actívala solo si el tocadiscos va conectado directamente a una entrada de línea. Déjala desactivada con una entrada de fono o un preamplificador, o los graves sonarán demasiado fuertes.",
        )),

        // Mixer
        Id::MixerIsoHigh => Some(key(
            "Aislador de agudos",
            "Sube o baja los sonidos agudos.",
            "V (A), Shift+V (B); hold to cut",
        )),
        Id::MixerIsoMid => Some(key(
            "Aislador de medios",
            "Sube o baja los sonidos medios.",
            "C (A), Shift+C (B); hold to cut",
        )),
        Id::MixerIsoMidLow => Some(key(
            "Aislador de medios-graves",
            "Sube o baja los graves.",
            "X (A), Shift+X (B); hold to cut",
        )),
        Id::MixerIsoLow => Some(key(
            "Aislador de subgraves",
            "Sube o baja los subgraves más profundos.",
            "Z (A), Shift+Z (B); hold to cut",
        )),
        Id::MixerIsoBand => Some(tip(
            "Banda del aislador",
            "Sube o baja esta parte del sonido.",
        )),
        Id::MixerIsoKill => Some(key(
            "Cortar banda",
            "Silencia esta parte del sonido o vuelve a activarla.",
            "1-4 (A), 5-8 (B)",
        )),
        Id::MixerChannelGain => Some(tip(
            "Ganancia de canal",
            "Establece cuán fuerte suena este canal antes del aislador y los auriculares.",
        )),
        Id::MixerChannelFader => Some(tip(
            "Fader de canal",
            "Establece cuánto de este canal va a los altavoces. Funciona después del CUE en auriculares y 0 dB está arriba.",
        )),
        Id::MixerChannelCue => Some(tip(
            "CUE en auriculares",
            "Escucha este plato en tus auriculares antes que el público.",
        )),
        Id::MixerChannelFxPunch => Some(tip(
            "Mantener FX",
            "Mantén pulsado para invertir un momento los efectos de este plato.",
        )),
        Id::MixerChannelFxSend => Some(tip(
            "FX activados o desactivados",
            "Elige si este plato pasa por los efectos.",
        )),
        Id::MixerMasterGain => Some(tip(
            "Volumen maestro",
            "Establece cuán fuertes suenan los altavoces principales.",
        )),
        Id::MixerMicPower => Some(tip(
            "Encender o apagar el micrófono",
            "Activa o desactiva el canal del micrófono.",
        )),
        Id::MixerMicMute => Some(tip("Silenciar micrófono", "Apaga o enciende el micrófono.")),
        Id::MixerMicPtt => Some(tip(
            "Pulsar para hablar",
            "Mantén pulsado para abrir el micrófono mientras hablas.",
        )),
        Id::MixerMicGain => Some(tip(
            "Ganancia del micrófono",
            "Establece cuán fuerte suena tu voz.",
        )),
        Id::MixerMicTone => Some(tip(
            "Tono del micrófono",
            "Hace que tu voz suene más grave o más brillante.",
        )),
        Id::MixerMicFxSend => Some(tip(
            "Efectos del micrófono",
            "Establece cuánto de tu voz va a los efectos.",
        )),
        Id::MixerMicPitch => Some(tip(
            "Tono del micrófono en semitonos",
            "Baja o sube tu voz en semitonos. Con 0 st no cambia.",
        )),
        Id::MixerMicVoice => Some(tip(
            "Filtro de voz",
            "Añade a tu voz un sonido de megáfono. Con 0% no cambia.",
        )),
        Id::MixerLimiterGr => Some(tip(
            "Reducción del limitador",
            "Se ilumina desde arriba cuando el limitador máster baja los picos. Apagado significa que no actúa.",
        )),
        Id::MixerPhonesGain => Some(tip(
            "Volumen de auriculares",
            "Establece cuán fuertes suenan tus auriculares.",
        )),
        Id::MixerCueMix => Some(tip(
            "Mezcla CUE",
            "Equilibra el plato en CUE y la mezcla principal en tus auriculares.",
        )),
        Id::MixerSplitCue => Some(tip(
            "CUE dividido",
            "Escucha el CUE en un oído y la mezcla principal en el otro.",
        )),
        Id::MixerCrossfader => Some(tip(
            "Fader cruzado",
            "Pasa del sonido del plato A al del plato B.",
        )),
        Id::MixerCrossfaderCurve => Some(tip(
            "Curva del crossfader",
            "Elige cuán brusco cambia el crossfader de un plato al otro.",
        )),
        // Library, crates, queue and sampler
        Id::LibrarySearch => Some(key(
            "Buscar en la biblioteca",
            "Escribe para encontrar pistas por nombre, artista u otros datos.",
            "Ctrl+F",
        )),
        Id::LibrarySearchClear => Some(tip(
            "Borrar búsqueda",
            "Vacía el cuadro de búsqueda y vuelve a mostrar todas las pistas.",
        )),
        Id::LibraryAddFolder => Some(key(
            "Agregar carpeta de música",
            "Elige una carpeta de música para agregar a la biblioteca.",
            "F8",
        )),
        Id::LibraryEnterTarget => Some(key(
            "Destino de ENTER",
            "Elige qué plato carga la pista seleccionada al pulsar la tecla de carga. Haz clic para cambiar de plato.",
            "Enter",
        )),
        Id::LibraryRelink => Some(tip(
            "Volver a vincular pistas faltantes",
            "Elige la carpeta donde ahora está tu música. SLKTR busca cada pista faltante por su nombre de archivo.",
        )),
        Id::LibraryBpmMultiplier => Some(tip(
            "BPM a la mitad o al doble",
            "Corrige un tempo que SLKTR detectó a la mitad o al doble. La sincronización y los bucles también lo usan.",
        )),
        Id::LibraryQueueToggle => Some(key(
            "Mostrar cola",
            "Abre o cierra la lista de pistas que esperan para sonar.",
            "F12",
        )),
        Id::LibraryNewCrate => Some(tip(
            "Nuevo crate",
            "Crea una lista vacía donde puedes reunir pistas.",
        )),
        Id::LibraryNewSmartCrate => Some(tip(
            "Nuevo crate inteligente",
            "Crea un crate que se llena solo con las reglas que elijas.",
        )),
        Id::LibraryCrateItem => Some(key(
            "Abrir crate",
            "Muestra las pistas de este crate.",
            "Up, Down",
        )),
        Id::LibraryAnalyze => Some(key(
            "Analizar pistas",
            "Encuentra el tempo, la tonalidad y el volumen de tus pistas.",
            "F10",
        )),
        Id::LibrarySortColumn => Some(tip(
            "Ordenar pistas",
            "Haz clic para ordenar por esta columna y otra vez para invertir el orden.",
        )),
        Id::QueueAutoDjNext => Some(key(
            "Reproducir la siguiente ahora",
            "Hace que AutoDJ empiece ahora la transición a la siguiente pista.",
            "F5",
        )),
        Id::QueueClear => Some(tip(
            "Vaciar cola",
            "Quita todas las pistas que esperan en la cola.",
        )),
        Id::QueueClearPlayed => Some(tip(
            "Borrar pistas reproducidas",
            "Permite que AutoDJ vuelva a elegir las pistas marcadas como reproducidas.",
        )),
        Id::QueueRemoveItem => Some(tip("Quitar de la cola", "Saca esta pista de la cola.")),
        Id::SamplerPad => Some(key(
            "Pad de muestras",
            "Reproduce el sonido de este pad.",
            "Q W E R T Y U I",
        )),
        Id::SamplerPadClear => Some(tip("Vaciar pad", "Quita el sonido de este pad.")),
        Id::SamplerGain => Some(tip(
            "Volumen del sampler",
            "Establece cuán fuertes suenan los pads de muestras.",
        )),
        Id::SamplerBank => Some(tip(
            "Banco de muestras",
            "Cambia a otro conjunto de pads de muestras.",
        )),

        // Sound system FX rack
        Id::FxTapeEchoToggle => Some(tip(
            "Eco de cinta",
            "Activa o desactiva el eco que se repite.",
        )),
        Id::FxTapeEchoTime => Some(tip(
            "Tiempo de eco",
            "Establece el intervalo entre las repeticiones del eco.",
        )),
        Id::FxTapeEchoFeedback => Some(tip(
            "Realimentación del eco",
            "Establece cuántas veces se repite el eco.",
        )),
        Id::FxTapeEchoMix => Some(tip("Nivel del eco", "Establece cuán fuerte suena el eco.")),
        Id::FxTapeEchoFilter => Some(tip("Filtro del eco", "Elige qué sonidos entran al eco.")),
        Id::FxTapeEchoModeTape => Some(tip(
            "Tiempo de eco TAPE",
            "Al cambiar el tiempo, las repeticiones se desafinan como en una máquina de cinta.",
        )),
        Id::FxTapeEchoModeClean => Some(tip(
            "Tiempo de eco CLEAN",
            "Al cambiar el tiempo, las repeticiones se funden sin cambiar de tono.",
        )),
        Id::FxReverbToggle => Some(tip(
            "Reverberación",
            "Activa o desactiva el efecto de sala que prolonga el sonido.",
        )),
        Id::FxReverbDecay => Some(tip(
            "Duración de la reverberación",
            "Establece cuánto dura la cola de la reverberación.",
        )),
        Id::FxReverbDamp => Some(tip(
            "Amortiguación de la reverberación",
            "Suaviza los sonidos agudos de la reverberación.",
        )),
        Id::FxReverbMix => Some(tip(
            "Nivel de la reverberación",
            "Establece cuán fuerte suena la reverberación.",
        )),
        Id::FxDubFilterToggle => Some(tip(
            "Filtro dub",
            "Activa o desactiva el filtro que barre el sonido.",
        )),
        Id::FxDubFilterFreq => Some(tip(
            "Frecuencia del filtro",
            "Barre el filtro desde los sonidos graves hasta los agudos.",
        )),
        Id::FxDubFilterRes => Some(tip(
            "Resonancia del filtro",
            "Hace que el barrido del filtro suene más marcado.",
        )),
        Id::FxDubFilterDrive => Some(tip(
            "Saturación del filtro",
            "Empuja el sonido hacia el filtro para un tono cálido y áspero.",
        )),
        Id::FxDubFilterLfoRate => Some(tip(
            "Velocidad del barrido",
            "Ajusta lo rápido que se mueve el filtro solo. Con SYNC, elige el número de tiempos.",
        )),
        Id::FxDubFilterLfoDepth => Some(tip(
            "Profundidad del barrido",
            "Ajusta cuánto se mueve el filtro solo. En cero se queda quieto.",
        )),
        Id::FxDubFilterMix => Some(tip(
            "Mezcla del filtro",
            "Mezcla el sonido limpio con el sonido filtrado.",
        )),
        Id::FxDubFilterLfoSync => Some(tip(
            "Sincronía del barrido",
            "Ajusta el barrido del filtro al ritmo.",
        )),
        Id::FxDubFilterLfoWave => Some(tip(
            "Forma del barrido",
            "Elige cómo se mueve el filtro: suave, recto, ascendente o a saltos.",
        )),
        Id::FxDubFilterMode => Some(tip(
            "Tipo de filtro",
            "Elige qué sonidos deja pasar el filtro.",
        )),
        Id::FxAuxPunch => Some(key(
            "Pulso de efectos",
            "Mantén pulsado para enviar una ráfaga corta de sonido al eco o a la reverberación.",
            "D (echo), F (reverb)",
        )),
        Id::FxDubSirenTrigger => Some(key(
            "Sirena dub",
            "Mantén pulsado para reproducir la sirena.",
            "S",
        )),
        Id::FxDubSirenFreq => Some(tip(
            "Tono de la sirena",
            "Establece cuán aguda o grave suena la sirena.",
        )),
        Id::FxDubSirenRate => Some(tip(
            "Velocidad de la sirena",
            "Establece cuán rápido oscila la sirena.",
        )),
        Id::FxDubSirenDepth => Some(tip(
            "Profundidad de la sirena",
            "Establece cuánto varía el tono de la sirena.",
        )),
        Id::FxDubSirenMode => Some(tip(
            "Sonido de la sirena",
            "Elige la forma del sonido de la sirena.",
        )),
        Id::FxPresetStepPill => Some(tip(
            "Preajuste de efectos",
            "Haz clic para elegir un preajuste. Usa el clic derecho o la rueda del ratón para cambiar de preajuste; Mayús+clic derecho vuelve al anterior.",
        )),

        // Footer and updates
        Id::FooterRecordToggle => Some(key(
            "Grabar mezcla",
            "Empieza o detiene la grabación de lo que reproduces.",
            "M",
        )),
        Id::FooterRecordSave => Some(tip(
            "Guardar grabación",
            "Elige qué archivos crear a partir de la grabación. Con Quick Save activado, SLKTR los crea al momento.",
        )),
        Id::FooterRecordDiscard => Some(tip(
            "Descartar grabación",
            "Borra la grabación que acabas de hacer.",
        )),
        Id::FooterRecordMark => Some(key(
            "Marcar este momento",
            "Añade una marca a la lista de temas. Úsala con vinilos y entradas en vivo.",
            "Shift+M",
        )),
        Id::FooterExportProgress => Some(tip(
            "Exportación",
            "Mira cuánto falta o cancela. Puedes seguir mezclando.",
        )),
        Id::TransferOpen => Some(tip(
            "Importar y exportar",
            "Trae o entrega una biblioteca de otro programa de DJ.",
        )),
        Id::TransferClose => Some(tip("Cerrar", "Una importación o exportación continúa.")),
        Id::TransferSearch => Some(tip(
            "Buscar de nuevo",
            "Mira donde los programas de DJ guardan sus bibliotecas. Nunca en la red.",
        )),
        Id::TransferFile => Some(tip(
            "Elegir un archivo",
            "XML, NML, M3U8, un crate de Serato o una base de datos.",
        )),
        Id::TransferFolder => Some(tip(
            "Elegir una carpeta",
            "Una carpeta _Serato_, Engine o Traktor, o una unidad USB.",
        )),
        Id::TransferReview => Some(tip("Revisar", "Mira qué cambia antes de importar.")),
        Id::TransferReimport => Some(tip(
            "Importar otra vez",
            "Añade y actualiza. No quita nada.",
        )),
        Id::TransferMerge => Some(tip("Merge", "Añade y actualiza. No quita nada.")),
        Id::TransferMirror => Some(tip(
            "Mirror",
            "También quita lo que esta fuente trajo y ya no tiene.",
        )),
        Id::TransferNetwork => Some(tip(
            "Archivos de la red",
            "SLKTR solo abre archivos de otro equipo si aceptas.",
        )),
        Id::TransferImport => Some(tip(
            "Importar",
            "Guarda antes una copia. Tus archivos de música no cambian.",
        )),
        Id::TransferCancel => Some(tip("Cancelar", "No cambia nada más.")),
        Id::TransferHide => Some(tip("Ocultar", "La línea inferior avisa cuando termina.")),
        Id::TransferWhat => Some(tip(
            "Qué exportar",
            "Toda la biblioteca, o algunos crates con sus pistas.",
        )),
        Id::TransferFormat => Some(tip("Formato", "El programa de DJ que lee la exportación.")),
        Id::TransferPaths => Some(tip("Rutas", "Cómo una lista apunta a la música.")),
        Id::TransferCues => Some(tip(
            "Cues en los archivos",
            "Serato lee los cues de los archivos. No se puede deshacer.",
        )),
        Id::TransferExport => Some(tip(
            "Exportar",
            "Escribe archivos para otro programa de DJ y los comprueba.",
        )),
        Id::ExportClose => Some(tip(
            "Cerrar",
            "La grabación se conserva. Una exportación en curso continúa.",
        )),
        Id::ExportStems => Some(tip(
            "Audio que exportar",
            "Music Only y Mic se graban antes de los efectos y del limitador del máster.",
        )),
        Id::ExportMain => Some(tip(
            "Calidad completa",
            "El archivo para guardar o editar. FLAC ocupa menos que WAV y suena igual.",
        )),
        Id::ExportMp3 => Some(tip(
            "MP3",
            "Un archivo pequeño para compartir. V0 ocupa menos que 320 kbps y suena casi igual.",
        )),
        Id::ExportTrim => Some(tip(
            "Recortar silencio",
            "Quita el silencio antes del primer sonido y después del último.",
        )),
        Id::ExportLevel => Some(tip(
            "Nivel más alto",
            "KEEP solo cambia el nivel para evitar la saturación. Los demás ajustan el momento más fuerte a ese nivel.",
        )),
        Id::ExportLists => Some(tip(
            "Archivos de la lista",
            "CUE para reproductores, TXT para Mixcloud y YouTube, JSON para otros programas.",
        )),
        Id::ExportStart => Some(tip(
            "Exportar",
            "Crea los archivos y los comprueba. El original se conserva hasta que lo borres.",
        )),
        Id::ExportHide => Some(tip(
            "Ocultar",
            "Vuelve a la mezcla. La exportación continúa.",
        )),
        Id::ExportCancel => Some(tip(
            "Cancelar exportación",
            "Detiene y borra los archivos sin terminar. La grabación se conserva.",
        )),
        Id::ExportKeep => Some(tip(
            "Conservar original",
            "Cierra y deja la grabación original en espera.",
        )),
        Id::ExportMore => Some(tip(
            "Exportar más",
            "Crea otros archivos a partir de la misma grabación.",
        )),
        Id::ExportDeleteOriginal => Some(tip(
            "Borrar original",
            "Borra la grabación original de tu disco. Los archivos exportados se conservan. No se puede deshacer.",
        )),
        Id::ExportListEdit => Some(tip(
            "Cambiar el nombre",
            "Escríbelo como Artista - Título. El audio no cambia.",
        )),
        Id::ExportListRemove => Some(tip(
            "Quitar o recuperar",
            "Quita esta línea de la lista de temas o la recupera. El audio no cambia.",
        )),
        Id::RecordMultitrack => Some(tip(
            "Multipista",
            "El cambio se aplica desde la próxima grabación.",
        )),
        Id::RecordQuickSave => Some(tip(
            "Guardado rápido",
            "El original solo se borra cuando todos los archivos están comprobados.",
        )),
        Id::RecordTrackSeconds => Some(tip(
            "Añadir a la lista de temas tras",
            "Cuánto tiempo debe oír el público un tema para que entre en la lista.",
        )),
        Id::FooterStopAll => Some(key(
            "Detener todo el audio",
            "Detiene todos los sonidos a la vez.",
            "Shift+Backspace",
        )),
        Id::FooterUpdateBadge => Some(tip(
            "Actualización disponible",
            "Abre la página de descarga de la versión más reciente.",
        )),

        // Modals
        Id::AudioSettingsDevice => Some(tip(
            "Dispositivo de sonido",
            "Elige la tarjeta de sonido o los altavoces que quieres usar.",
        )),
        Id::AudioSettingsSampleRate => Some(tip(
            "Frecuencia de muestreo",
            "SLKTR funciona a 44,1 o 48 kHz. Usa la frecuencia a la que está ajustada tu interfaz. La mayoría de los archivos de música son de 44,1 kHz. Al cambiarla, el audio se reinicia un momento.",
        )),
        Id::AudioSettingsBufferSize => Some(tip(
            "Tamaño del búfer",
            "Usa un tamaño menor para menos retraso, o uno mayor para evitar chasquidos.",
        )),
        Id::AudioSettingsChannelPair => Some(tip(
            "Canales de salida",
            "Elige qué par de conectores del dispositivo recibe este sonido.",
        )),
        Id::AudioSettingsApply => Some(tip(
            "Aplicar ajustes de audio",
            "Usa ahora estas opciones de audio.",
        )),
        Id::AudioSettingsCancel => Some(tip(
            "Deshacer cambios sin aplicar",
            "Vuelve a los ajustes de audio que se están usando.",
        )),
        Id::AudioSettingsRefresh => Some(tip(
            "Actualizar dispositivos",
            "Busca de nuevo dispositivos de sonido conectados.",
        )),
        Id::AudioAsioRescan => Some(tip(
            "Buscar controladores ASIO de nuevo",
            "Vuelve a mirar en el registro de Windows si hay controladores ASIO instalados.",
        )),
        Id::AudioAsioFlexAsio => Some(tip(
            "Guía de FlexASIO",
            "Abre la página oficial de FlexASIO en tu navegador. SLKTR nunca descarga ni instala controladores.",
        )),
        Id::AudioAsioAsio4All => Some(tip(
            "Guía de ASIO4ALL",
            "Abre la página oficial de ASIO4ALL en tu navegador. SLKTR nunca descarga ni instala controladores.",
        )),
        Id::AudioAsioGuide => Some(tip(
            "Guía de configuración de ASIO",
            "Abre la guía de configuración de audio de SLKTR en tu navegador.",
        )),
        Id::AudioBackendWasapi => Some(tip(
            "Motor de audio WASAPI",
            "Usa Windows Audio (WASAPI) para los dispositivos de salida.",
        )),
        Id::AudioBackendAsio => Some(tip(
            "Motor de audio ASIO",
            "Cambia los dispositivos de salida a ASIO para baja latencia. SLKTR solo carga el controlador que elijas.",
        )),
        Id::AudioBackendAsioLocked => Some(tip(
            "ASIO no disponible en esta compilación",
            "Este binario solo usa WASAPI y requiere una compilación con ASIO activado para cambiar a ASIO.",
        )),
        Id::AudioBackendAsioSdk => Some(tip(
            "ASIO (SDK de Steinberg)",
            "Usa ASIO mediante el backend clásico del SDK de Steinberg. Pruébalo si un controlador no funciona con ASIO.",
        )),
        Id::DvsScopeDeckSelect => Some(tip(
            "Plato del timecode",
            "Elige la señal de timecode de qué plato quieres ver.",
        )),
        Id::DvsScopeFormatSelect => Some(tip(
            "Tipo de timecode",
            "Elige la clase de vinilo o CD de timecode que usas.",
        )),
        Id::DvsScopeRiaaToggle => Some(tip(
            "Corrección fonográfica",
            "Actívala si el tocadiscos no está conectado a una entrada de fono.",
        )),
        Id::DvsScopeGainTrim => Some(tip(
            "Ajuste de entrada",
            "Sube o baja el nivel de la señal de timecode.",
        )),
        Id::DvsScopeNoiseThreshold => Some(tip(
            "Umbral de ruido",
            "Ignora las señales más bajas que este nivel.",
        )),
        Id::DvsScopeCalibrate => Some(tip(
            "Calibrar señal",
            "Mide la señal de timecode y la configura por ti.",
        )),
        Id::DvsStickerLockSet => Some(tip(
            "Fijar Sticker Lock",
            "Usa la posición bloqueada actual del vinilo como punto cero del timecode ABS.",
        )),
        Id::DvsStickerLockReset => Some(tip(
            "Restablecer Sticker Lock",
            "Devuelve el punto cero del timecode ABS al inicio del vinilo.",
        )),
        Id::SettingsClose => Some(key(
            "Cerrar ajustes",
            "Cierra los ajustes y vuelve a la app.",
            "Esc",
        )),
        Id::MidiLearnPresetPicker => Some(tip(
            "Preajuste del controlador MIDI",
            "Carga un conjunto de asignaciones MIDI.",
        )),
        Id::MidiLearnPickupToggle => Some(tip(
            "Captura suave",
            "Ignora un mando hasta que alcanza el valor actual, para evitar saltos.",
        )),
        Id::MidiLearnLedToggle => Some(tip(
            "Luces del controlador",
            "Permite que SLKTR encienda las luces de tu controlador.",
        )),
        Id::MidiLearnClearBinding => Some(key(
            "Borrar asignación",
            "Quita la asignación del controlador a este control.",
            "Backspace",
        )),
        Id::MidiLearnExit => Some(key(
            "Salir de aprendizaje MIDI",
            "Termina de asignar controles y vuelve al uso normal.",
            "Esc",
        )),
        Id::SmartCrateAddRule => Some(tip(
            "Agregar regla",
            "Agrega otra condición que se comprueba en las pistas.",
        )),
        Id::SmartCrateRemoveRule => Some(tip(
            "Quitar regla",
            "Borra esta condición del crate inteligente.",
        )),
        Id::SmartCrateSave => Some(tip(
            "Guardar crate inteligente",
            "Guarda estas reglas y muestra las pistas que coinciden.",
        )),
        Id::SmartCrateCancel => Some(key(
            "Cancelar crate inteligente",
            "Cierra sin guardar tus cambios.",
            "Esc",
        )),
        Id::ExitModalCancel => Some(key(
            "Mantener SLKTR abierto",
            "Vuelve a la app sin detener el audio.",
            "Esc",
        )),
        Id::ExitModalConfirm => Some(tip(
            "Confirmar salida",
            "Cierra SLKTR y detiene todo el audio.",
        )),
        Id::PresetReplace => Some(tip(
            "Reemplazar preajuste de usuario",
            "Al guardar se reemplaza el preajuste de sonido que guardaste antes. Cancelar lo conserva.",
        )),
        Id::LanguageSelector => Some(tip(
            "Idioma de las ayudas emergentes",
            "Elige si las ayudas emergentes aparecen en inglés o en español.",
        )),
        Id::WaveformMode => Some(tip(
            "Modo de color de onda",
            "Alterna entre onda mono de un color y 3 bandas de graves, medios y agudos.",
        )),
        Id::WaveformStyle => Some(tip(
            "Estilo de onda",
            "Alterna entre silueta continua suave y barras verticales clásicas.",
        )),
        Id::WaveformColorPreset => Some(tip(
            "Preajuste de color de onda",
            "Elige la paleta de colores de 3 bandas y stems usada en las ondas de los decks.",
        )),
        Id::IsolatorMode => Some(tip(
            "Modo del aislador",
            "Elige las bandas de sonido de los dos platos. System tiene cuatro bandas y el mayor realce, Club tiene cuatro bandas y Standard tiene tres bandas y un filtro.",
        )),
        Id::KeyNotation => Some(tip(
            "Notación de tonalidad",
            "Elige cómo SLKTR muestra las tonalidades: STANDARD, CAMELOT u OPEN KEY.",
        )),
    }
}
