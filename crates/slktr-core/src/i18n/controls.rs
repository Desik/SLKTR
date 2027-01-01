//! Spanish for the names of mappable controls, as MIDI Learn and the footer show them.
//!
//! Presets and mappings are saved with the English name, so this is for display only.
use super::{Text, tr};
use crate::params::ParamId;

/// The name of a control in both languages.
pub fn control_name(id: ParamId) -> Text {
    let name = id.name();
    let (place, rest) = split(name);
    let spanish = NAMES
        .iter()
        .find(|(english, _)| *english == rest)
        .map_or(rest, |(_, spanish)| *spanish);
    tr(name, format!("{place}{spanish}"))
}

/// The part that says which deck or pad, in Spanish, and the name after it.
fn split(name: &str) -> (String, &str) {
    for (english, spanish) in [("Deck A ", "Plato A: "), ("Deck B ", "Plato B: ")] {
        if let Some(rest) = name.strip_prefix(english) {
            return (spanish.to_owned(), rest);
        }
    }
    if let Some((number, rest)) = name
        .strip_prefix("Pad ")
        .and_then(|rest| rest.split_once(' '))
    {
        return (format!("Pad {number}: "), rest);
    }
    (String::new(), name)
}

const NAMES: &[(&str, &str)] = &[
    ("Sub gain", "Ganancia de subgraves"),
    ("Bass gain", "Ganancia de graves"),
    ("Mids gain", "Ganancia de medios"),
    ("Tops gain", "Ganancia de agudos"),
    ("Sub kill", "Corte de subgraves"),
    ("Bass kill", "Corte de graves"),
    ("Mids kill", "Corte de medios"),
    ("Tops kill", "Corte de agudos"),
    (
        "Sub kill momentary",
        "Corte de subgraves mientras lo mantienes",
    ),
    (
        "Bass kill momentary",
        "Corte de graves mientras lo mantienes",
    ),
    (
        "Mids kill momentary",
        "Corte de medios mientras lo mantienes",
    ),
    (
        "Tops kill momentary",
        "Corte de agudos mientras lo mantienes",
    ),
    ("Sub echo send", "Envío de subgraves al eco"),
    ("Bass echo send", "Envío de graves al eco"),
    ("Mids echo send", "Envío de medios al eco"),
    ("Tops echo send", "Envío de agudos al eco"),
    ("Sub reverb send", "Envío de subgraves a la reverb"),
    ("Bass reverb send", "Envío de graves a la reverb"),
    ("Mids reverb send", "Envío de medios a la reverb"),
    ("Tops reverb send", "Envío de agudos a la reverb"),
    ("Sub / bass crossover", "Cruce de subgraves y graves"),
    ("Bass / mids crossover", "Cruce de graves y medios"),
    ("Mids / tops crossover", "Cruce de medios y agudos"),
    ("Dub filter routing", "Ruta del Dub Filter"),
    ("Echo time", "Tiempo del eco"),
    ("Echo feedback", "Repeticiones del eco"),
    ("Echo tone", "Tono del eco"),
    ("Echo modulation", "Modulación del eco"),
    ("Echo return", "Retorno del eco"),
    ("Echo send", "Envío al eco"),
    ("Echo send bandpass", "Filtro del envío al eco"),
    ("Echo send bandpass Q", "Q del filtro del envío al eco"),
    ("Echo punch", "Golpe de eco"),
    ("Reverb decay", "Duración de la reverb"),
    ("Reverb damping", "Amortiguación de la reverb"),
    ("Reverb tone", "Tono de la reverb"),
    ("Reverb return", "Retorno de la reverb"),
    ("Reverb send", "Envío a la reverb"),
    ("Reverb send bandpass", "Filtro del envío a la reverb"),
    (
        "Reverb send bandpass Q",
        "Q del filtro del envío a la reverb",
    ),
    ("Reverb punch", "Golpe de reverb"),
    ("Filter cutoff", "Corte del filtro"),
    ("Filter resonance", "Resonancia del filtro"),
    ("Filter mode", "Modo del filtro"),
    ("Filter enabled", "Filtro activado"),
    ("Siren waveform", "Forma de onda de la sirena"),
    ("Siren pitch", "Tono de la sirena"),
    ("Siren rate", "Velocidad de la sirena"),
    ("Siren depth", "Profundidad de la sirena"),
    ("Siren trigger", "Disparar la sirena"),
    ("Siren echo send", "Envío de la sirena al eco"),
    ("Siren reverb send", "Envío de la sirena a la reverb"),
    ("Sampler through kills", "Sampler con los cortes"),
    ("Master gain", "Ganancia del Master"),
    ("Limiter ceiling", "Techo del limitador"),
    ("Tempo", "Tempo"),
    ("Deck gain", "Ganancia del plato"),
    ("Deck pitch", "Pitch del plato"),
    ("Deck loop", "Loop del plato"),
    ("Input gain", "Ganancia de entrada"),
    ("Cue point", "Punto de Cue"),
    ("Loop A", "Loop A"),
    ("Loop B", "Loop B"),
    ("A/B loop", "Loop A/B"),
    ("Input enabled", "Entrada activada"),
    ("Echo sync", "Sincronizar el eco"),
    ("Echo division", "División del eco"),
    ("Reverb type", "Tipo de reverb"),
    ("Siren dry level", "Nivel directo de la sirena"),
    ("Siren latch", "Mantener la sirena"),
    ("Crossfader", "Crossfader"),
    ("Crossfader curve", "Curva del crossfader"),
    ("Cue mix", "Mezcla de Cue"),
    ("Cue split mono", "Cue dividido en mono"),
    ("Single deck mode", "Modo de un plato"),
    ("Input routing", "Ruta de la entrada"),
    ("Echo enabled", "Eco activado"),
    ("Reverb enabled", "Reverb activada"),
    ("Aux punch enabled", "Aux Punch activado"),
    ("Siren enabled", "Sirena activada"),
    ("Dub drive enabled", "Dub Drive activado"),
    ("Dub drive amount", "Cantidad de Dub Drive"),
    ("Dub drive mix", "Mezcla de Dub Drive"),
    ("Tremolo enabled", "Trémolo activado"),
    ("Tremolo rate", "Velocidad del trémolo"),
    ("Tremolo depth", "Profundidad del trémolo"),
    ("Color filter enabled", "Filtro Color activado"),
    ("Color filter sweep", "Barrido del filtro Color"),
    ("Color filter resonance", "Resonancia del filtro Color"),
    ("Bus glue enabled", "Compresor Glue activado"),
    ("Bus glue threshold", "Umbral del compresor Glue"),
    ("Bus glue mix", "Mezcla del compresor Glue"),
    ("Phones level", "Nivel de los auriculares"),
    ("Siren LFO shape", "Forma del LFO de la sirena"),
    ("Echo clock sync", "Eco unido al reloj maestro"),
    ("Mic enabled", "Micrófono activado"),
    ("Mic gain", "Ganancia del micrófono"),
    ("Mic HPF", "HPF del micrófono"),
    ("Mic EQ low", "Graves del micrófono"),
    ("Mic EQ high", "Agudos del micrófono"),
    ("Mic mute", "Silenciar el micrófono"),
    ("Mic talkover enabled", "Talkover del micrófono activado"),
    ("Mic talkover depth", "Profundidad del talkover"),
    ("Mic talkover threshold", "Umbral del talkover"),
    ("Mic echo send", "Envío del micrófono al eco"),
    ("Mic reverb send", "Envío del micrófono a la reverb"),
    ("Echo ping pong", "Eco ping-pong"),
    ("Echo saturation", "Saturación del eco"),
    ("Echo to reverb send", "Envío del eco a la reverb"),
    ("Reverb pre delay", "Retardo previo de la reverb"),
    ("FX return HPF", "HPF del retorno de efectos"),
    ("FX return level", "Nivel del retorno de efectos"),
    ("FX return kill", "Cortar el retorno de efectos"),
    ("Isolator mode", "Modo del aislador"),
    ("Crossfader cut in", "Punto de entrada del crossfader"),
    ("Vinyl start", "Arranque del vinilo"),
    ("Vinyl brake", "Frenado del vinilo"),
    ("Filter drive", "Drive del filtro"),
    ("Filter LFO rate", "Velocidad del LFO del filtro"),
    ("Filter LFO depth", "Profundidad del LFO del filtro"),
    ("Filter mix", "Mezcla del filtro"),
    ("Filter LFO sync", "Sincronizar el LFO del filtro"),
    ("Filter LFO wave", "Forma de onda del LFO del filtro"),
    ("Echo time mode", "Modo de tiempo del eco"),
    ("Mic pitch", "Pitch del micrófono"),
    ("Mic voice filter", "Filtro de voz del micrófono"),
    ("gain", "ganancia"),
    ("pitch", "pitch"),
    ("loop", "Loop"),
    ("cue point", "punto de Cue"),
    ("loop A", "Loop A"),
    ("loop B", "Loop B"),
    ("nudge", "nudge"),
    ("cue", "Cue"),
    ("sub gain", "ganancia de subgraves"),
    ("bass gain", "ganancia de graves"),
    ("mids gain", "ganancia de medios"),
    ("tops gain", "ganancia de agudos"),
    ("sub kill", "corte de subgraves"),
    ("bass kill", "corte de graves"),
    ("mids kill", "corte de medios"),
    ("tops kill", "corte de agudos"),
    (
        "sub kill momentary",
        "corte de subgraves mientras lo mantienes",
    ),
    (
        "bass kill momentary",
        "corte de graves mientras lo mantienes",
    ),
    (
        "mids kill momentary",
        "corte de medios mientras lo mantienes",
    ),
    (
        "tops kill momentary",
        "corte de agudos mientras lo mantienes",
    ),
    ("echo send", "envío al eco"),
    ("reverb send", "envío a la reverb"),
    ("source", "fuente"),
    ("FX enabled", "efectos activados"),
    ("play mode", "modo de reproducción"),
    ("start", "inicio"),
    ("sync", "Sync"),
    ("master", "reloj maestro"),
    ("key lock", "bloqueo de tonalidad"),
    ("filter cutoff", "corte del filtro"),
    ("filter resonance", "resonancia del filtro"),
    ("fader", "fader"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_control_has_a_spanish_name() {
        for id in ParamId::all() {
            let (_, rest) = split(id.name());
            assert!(
                NAMES.iter().any(|(english, _)| *english == rest),
                "no Spanish for {}",
                id.name()
            );
        }
    }
}
