//! Reads and checks `locales/*.json`.
//!
//! The build script and the tests in `locale_gate.rs` share this file, so a rule cannot pass in one
//! and fail in the other.

use serde::de::{Deserializer, MapAccess, Visitor};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The language that decides which keys and placeholders exist.
pub const SOURCE: &str = "en";

/// Languages that must have every key. SLKTR falls back to English for a key that another language
/// does not have yet.
pub const COMPLETE: &[&str] = &["es"];

/// The keys and texts of one language, in the order of the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub code: String,
    pub entries: Vec<(String, String)>,
}

impl Catalog {
    /// Reads one file. A key that is there twice is an error: a normal JSON reader would keep the
    /// last one and say nothing.
    pub fn read(code: &str, json: &str) -> Result<Self, String> {
        let mut reader = serde_json::Deserializer::from_str(json);
        let entries = reader
            .deserialize_map(Entries)
            .and_then(|entries| reader.end().map(|()| entries))
            .map_err(|error| format!("{code}.json: {error}"))?;
        Ok(Self {
            code: code.to_owned(),
            entries,
        })
    }

    pub fn map(&self) -> BTreeMap<&str, &str> {
        self.entries
            .iter()
            .map(|(key, text)| (key.as_str(), text.as_str()))
            .collect()
    }
}

struct Entries;

impl<'de> Visitor<'de> for Entries {
    type Value = Vec<(String, String)>;

    fn expecting(&self, out: &mut fmt::Formatter) -> fmt::Result {
        out.write_str("one list of keys and texts")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut seen = BTreeSet::new();
        let mut entries = Vec::new();
        while let Some((key, text)) = map.next_entry::<String, String>()? {
            if !seen.insert(key.clone()) {
                return Err(serde::de::Error::custom(format!("{key} is there twice")));
            }
            entries.push((key, text));
        }
        Ok(entries)
    }
}

/// One part of a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part<'a> {
    Fixed(&'a str),
    Place(&'a str),
}

/// Splits `Cue set at {time}` into its parts. Only `{small_letters}` is a placeholder.
pub fn parts(text: &str) -> Result<Vec<Part<'_>>, String> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        let after = &rest[at + 1..];
        let end = after.find('}').filter(|_| rest[at..].starts_with('{'));
        let name = end.map(|end| &after[..end]).filter(|name| is_word(name));
        let (Some(end), Some(name)) = (end, name) else {
            return Err(format!("damaged placeholder in {text:?}"));
        };
        if at > 0 {
            parts.push(Part::Fixed(&rest[..at]));
        }
        parts.push(Part::Place(name));
        rest = &after[end + 1..];
    }
    if !rest.is_empty() {
        parts.push(Part::Fixed(rest));
    }
    Ok(parts)
}

/// Small letters, digits and `_`, starting with a letter.
fn is_word(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_lowercase())
        && word
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

/// Words that Rust keeps for itself, so a field cannot have them.
const RUST_WORDS: &[&str] = &[
    "as", "box", "break", "const", "crate", "do", "else", "enum", "false", "final", "fn", "for",
    "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
    "self", "static", "struct", "super", "trait", "true", "try", "type", "use", "where", "while",
];

/// The placeholders of a text, each one once, in the order they first appear.
pub fn places(text: &str) -> Result<Vec<&str>, String> {
    let mut names = Vec::new();
    for part in parts(text)? {
        if let Part::Place(name) = part
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    Ok(names)
}

/// The Rust name of a key: `recording.about_minutes` is `RecordingAboutMinutes`.
pub fn rust_name(key: &str) -> String {
    key.split(['.', '_'])
        .map(|word| {
            let (first, rest) = word.split_at(word.len().min(1));
            first.to_ascii_uppercase() + rest
        })
        .collect()
}

/// Each key with its text in every language. A language that is not finished shows English.
pub fn with_fallback<'a>(
    source: &'a Catalog,
    others: &'a [Catalog],
) -> Vec<(&'a str, Vec<&'a str>)> {
    let maps: Vec<_> = others.iter().map(Catalog::map).collect();
    source
        .entries
        .iter()
        .map(|(key, english)| {
            let translated = maps
                .iter()
                .map(|map| map.get(key.as_str()).copied().unwrap_or(english));
            let texts = std::iter::once(english.as_str()).chain(translated);
            (key.as_str(), texts.collect())
        })
        .collect()
}

/// What makes the files unusable. The build stops on these.
pub fn faults(source: &Catalog, others: &[Catalog]) -> Vec<String> {
    let mut faults = Vec::new();
    let english = source.map();

    let mut names = BTreeMap::new();
    for (key, _) in &source.entries {
        let shaped = key.contains('.')
            && key.split('.').all(|part| {
                !part.is_empty()
                    && part
                        .split('_')
                        .all(|word| !word.is_empty() && word.bytes().all(is_key_letter))
            })
            && key.starts_with(|c: char| c.is_ascii_lowercase());
        if !shaped {
            faults.push(format!(
                "{key}: write keys like `recording.status.ready`, in small letters"
            ));
        }
        if let Some(other) = names.insert(rust_name(key), key) {
            faults.push(format!("{key} and {other} have the same Rust name"));
        }
        for (this, that) in [(".one", ".other"), (".other", ".one")] {
            if let Some(stem) = key.strip_suffix(this)
                && !english.contains_key(format!("{stem}{that}").as_str())
            {
                faults.push(format!("{key} needs {stem}{that}"));
            }
        }
    }

    for catalog in std::iter::once(source).chain(others) {
        for (key, text) in &catalog.entries {
            if text.trim().is_empty() {
                faults.push(format!("{}.json: {key} is empty", catalog.code));
            }
            match places(text) {
                Err(fault) => faults.push(format!("{}.json: {key}: {fault}", catalog.code)),
                Ok(names) => {
                    for name in names.iter().filter(|name| RUST_WORDS.contains(name)) {
                        faults.push(format!(
                            "{}.json: {key}: {{{name}}} is a Rust word, so use a longer name",
                            catalog.code
                        ));
                    }
                }
            }
        }
    }

    for catalog in others {
        let code = &catalog.code;
        let texts = catalog.map();
        for (key, text) in &catalog.entries {
            let Some(original) = english.get(key.as_str()) else {
                faults.push(format!("{code}.json: {key} is not in {SOURCE}.json"));
                continue;
            };
            let set = |text| places(text).map(|names| names.into_iter().collect::<BTreeSet<_>>());
            if let (Ok(wanted), Ok(found)) = (set(original), set(text))
                && wanted != found
            {
                faults.push(format!(
                    "{code}.json: {key} has the placeholders {found:?}, and {SOURCE}.json has {wanted:?}"
                ));
            }
        }
        if COMPLETE.contains(&code.as_str()) {
            for key in english.keys().filter(|key| !texts.contains_key(*key)) {
                faults.push(format!("{code}.json: {key} is missing"));
            }
        }
    }
    for code in COMPLETE {
        if !others.iter().any(|catalog| catalog.code == *code) {
            faults.push(format!("{code}.json is missing"));
        }
    }
    faults
}

fn is_key_letter(letter: u8) -> bool {
    letter.is_ascii_lowercase() || letter.is_ascii_digit()
}
