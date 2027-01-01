//! Translations of the reasons that the library, the audio engine and the equipment tests give.
//!
//! Those parts make one English sentence, because the command line, assistants, logs and saved
//! reports use it. The screen shows [`reason`]. This is for display only: nothing may decide by it.
//! What is not in the list, such as text from Windows or a driver, stays as it is.
//!
//! The list is every `reason.` text in `locales/*.json`. Its English must match the sentence in the
//! code, letter for letter.
use super::{REASONS, Text};
use crate::tooltips::Locale;

/// The sentence in every language, when the list has it.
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

type Values<'a> = Vec<(&'static str, &'a str)>;

fn translate(sentence: &str, depth: usize) -> Option<Text> {
    let sentence = sentence.trim();
    let (texts, values) = rule(sentence)?;
    // A value can be a reason too.
    let values: Vec<(&str, Text)> = values
        .into_iter()
        .map(|(name, value)| {
            let inner = (depth > 0).then(|| translate(value, depth - 1)).flatten();
            (name, inner.unwrap_or_else(|| value.into()))
        })
        .collect();
    let places: Vec<(&str, &dyn super::Value)> = values
        .iter()
        .map(|(name, value)| (*name, value as &dyn super::Value))
        .collect();
    Some(Text::each(|locale| {
        if locale == Locale::En {
            return sentence.to_owned();
        }
        let line = super::fill(texts[locale as usize], locale, &places);
        like(sentence, line)
    }))
}

/// The list entry that fits a sentence, and the values in it.
fn rule(sentence: &str) -> Option<(&'static [&'static str; Locale::COUNT], Values<'_>)> {
    // A rule that knows how the sentence starts is safer than one that starts with any value. Then
    // the rule with the most fixed letters says the most.
    REASONS
        .iter()
        .filter_map(|texts| {
            let english = texts[0];
            let fixed: usize = english
                .split('{')
                .enumerate()
                .map(|(at, part)| match part.split_once('}') {
                    Some((_, rest)) if at > 0 => rest.len(),
                    _ => part.len(),
                })
                .sum();
            let rank = (!english.starts_with('{'), fixed);
            matched(english, sentence).map(|values| (rank, texts, values))
        })
        .max_by_key(|(rank, ..)| *rank)
        .map(|(_, texts, values)| (texts, values))
        .or_else(|| {
            // Some callers add or drop the full stop, or start with a capital letter.
            REASONS.iter().find_map(|texts| {
                let same = !texts[0].contains('{')
                    && texts[0]
                        .trim_end_matches('.')
                        .eq_ignore_ascii_case(sentence.trim_end_matches('.'));
                same.then_some((texts, Vec::new()))
            })
        })
}

/// A reason keeps the full stop and the first letter that its English has.
fn like(sentence: &str, mut line: String) -> String {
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
    line
}

/// The values of `template` in `sentence`, with their names.
fn matched<'a>(template: &'static str, sentence: &'a str) -> Option<Values<'a>> {
    let mut parts = template.split('{');
    let mut rest = sentence.strip_prefix(parts.next()?)?;
    let mut values = Values::new();
    for part in parts {
        let (name, fixed) = part.split_once('}')?;
        let end = if fixed.is_empty() {
            rest.len()
        } else {
            rest.find(fixed)?
        };
        let value = &rest[..end];
        if value.is_empty() {
            return None;
        }
        match values.iter().find(|(known, _)| *known == name) {
            Some((_, known)) if *known != value => return None,
            Some(_) => {}
            None => values.push((name, value)),
        }
        rest = &rest[end + fixed.len()..];
    }
    rest.is_empty().then_some(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn es(sentence: &str) -> String {
        reason(sentence).get(Locale::Es).to_owned()
    }

    #[test]
    fn reasons_follow_the_language_and_keep_unknown_detail() {
        let text = reason("Deck A is playing after 2.5 seconds.");
        assert_eq!(
            text.get(Locale::Es),
            "Deck A suena después de 2.5 segundos."
        );
        assert_eq!(text.en(), "Deck A is playing after 2.5 seconds.");
        // A reason inside a reason, and the system's own words after it.
        assert_eq!(
            es("Audio unavailable: OUT Mixer unavailable (Acceso denegado); using System Default"),
            "El audio no está disponible: OUT Mixer no está disponible (Acceso denegado). Se usa la salida predeterminada del sistema"
        );
        assert_eq!(
            es("No recording is running"),
            "No hay ninguna grabación en curso"
        );
        assert_eq!(es("Acceso denegado."), "Acceso denegado.");
    }

    /// These errors come from the code itself, with odd values in them.
    #[test]
    fn a_real_error_keeps_its_values() {
        use crate::audio::routing::ChannelPair;
        use std::path::Path;

        // A value with braces is not a placeholder, and quotes do not end a value.
        for pair in [r#"{pair}-"x""#, "{0}", "a'b: {error}", r"D:\Sets\1-2"] {
            let error = pair.parse::<ChannelPair>().unwrap_err();
            assert_eq!(reason(&error).en(), error);
            assert_eq!(
                es(&error),
                format!("par de canales no válido «{pair}». Escribe N/M")
            );
        }

        for id in [r#"the "{id}" crate"#, "C:/Dub {name}: 1"] {
            let crates = crate::smart_crate::SmartCrate {
                id: id.into(),
                name: "Dub".into(),
                match_mode: Default::default(),
                rules: Vec::new(),
            };
            let error = crate::library::LibraryState::default()
                .update_smart_crate(crates)
                .unwrap_err();
            assert_eq!(reason(&error).en(), error);
            assert_eq!(
                es(&error),
                format!("no se encuentra el crate inteligente «{id}»")
            );
        }

        // A file path, and the system's own words after it.
        let folder = std::env::temp_dir().join("slktr {path} 'Río' & co");
        for name in ["{error} #1.json", "it's [a] {0}.json"] {
            let path = folder.join(name);
            let error = crate::sample_kit::load_file(path.clone()).err().unwrap();
            let start = format!("could not read {}: ", path.display());
            let detail = error.strip_prefix(&start).unwrap();
            assert_eq!(reason(&error).en(), error);
            assert_eq!(
                es(&error),
                format!("no se pudo leer {}: {detail}", path.display())
            );
        }
        let error = crate::importers::import_file(Path::new("Dub {format}.a{b}")).unwrap_err();
        assert_eq!(
            es(&error),
            "SLKTR no admite archivos .a{b}. Usa un XML de Rekordbox, un .crate de Serato o una lista M3U"
        );
    }
}
