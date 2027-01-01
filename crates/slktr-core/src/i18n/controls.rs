//! The names of mappable controls, as MIDI Learn and the footer show them.
//!
//! Presets and mappings are saved with the name in `ParamId`, so this is for display only.
use super::{CONTROLS, Text, TextKey, say};
use crate::params::ParamId;

/// The name of a control in every language.
pub fn control_name(id: ParamId) -> Text {
    let (place, key) = split(id.name());
    let Some(name) = find(&key) else {
        return id.name().into();
    };
    match place {
        Place::None => name.say(),
        Place::Deck(deck) => say::ControlForDeck { deck, name }.say(),
        Place::Pad(number) => say::ControlForPad { number, name }.say(),
    }
}

enum Place<'a> {
    None,
    Deck(&'a str),
    Pad(&'a str),
}

/// The deck or pad of a control, and the key of the name after it, without `control.`.
fn split(name: &str) -> (Place<'_>, String) {
    for (start, place) in [("Deck A ", Place::Deck("A")), ("Deck B ", Place::Deck("B"))] {
        if let Some(rest) = name.strip_prefix(start) {
            return (place, format!("part.{}", key(rest)));
        }
    }
    if let Some((number, rest)) = name
        .strip_prefix("Pad ")
        .and_then(|rest| rest.split_once(' '))
    {
        return (Place::Pad(number), format!("part.{}", key(rest)));
    }
    (Place::None, key(name))
}

/// `Sub / bass crossover` is `sub_bass_crossover`.
fn key(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    words.join("_")
}

fn find(key: &str) -> Option<TextKey> {
    let at = CONTROLS
        .binary_search_by_key(&key, |(known, _)| known)
        .ok()?;
    Some(CONTROLS[at].1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// The English text is the saved name today. If you change one on purpose, drop that name from
    /// this check: mappings keep the saved name.
    #[test]
    fn every_control_has_a_name_and_every_name_has_a_control() {
        let mut used = BTreeSet::new();
        for id in ParamId::all() {
            let (_, key) = split(id.name());
            assert!(find(&key).is_some(), "no control.{key} for {}", id.name());
            used.insert(key);
            assert_eq!(control_name(id).en(), id.name());
        }
        let unused: Vec<_> = CONTROLS
            .iter()
            .filter(|(key, _)| !used.contains(*key))
            .collect();
        assert!(unused.is_empty(), "no control has these names: {unused:?}");
    }
}
