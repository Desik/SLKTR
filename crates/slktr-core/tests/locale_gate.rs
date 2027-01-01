//! The translation gate: checks `locales/*.json`.
//!
//! The build already stops on a missing key, a wrong placeholder, an empty text and a key that is
//! there twice. These tests check the same, and also the protected words and the length of labels.
//! They run alone in a few seconds (`cargo test -p slktr-core --test locale_gate`), and again as a
//! part of `repo_invariants.rs`.

#[path = "../build/locales.rs"]
pub mod locales;

use locales::{Catalog, SOURCE, faults, parts, with_fallback};
use std::path::Path;

/// Names that read the same in every language.
const PROTECTED: &[&str] = &[
    "MERGE",
    "MIRROR",
    "SLKTR",
    "Rekordbox XML",
    "Serato",
    "Traktor NML",
    "Engine DJ",
    "M3U8",
];

/// Spanish that Desik approved with other words, and why.
const OTHER_WORDS: &[(&str, &str)] = &[
    // Joining two entries of one file. MERGE is the name of a way to import.
    ("library.merge_duplicates", "MERGE"),
    ("library_health.after_merge", "MERGE"),
    ("library_health.merge_into_entry", "MERGE"),
    // Spanish puts the format first: "XML de Rekordbox".
    ("reason.could_not_open_rekordbox_xml", "Rekordbox XML"),
    (
        "reason.could_not_open_rekordbox_xml_the_file",
        "Rekordbox XML",
    ),
    ("reason.malformed_rekordbox_xml_at_byte", "Rekordbox XML"),
    (
        "reason.unsupported_crate_file_type_use_rekordbox_xml",
        "Rekordbox XML",
    ),
    ("transfer.save_rekordbox", "Rekordbox XML"),
    ("transfer.save_traktor", "Traktor NML"),
    // Titles of file windows, and a short button note. The app that shows them is SLKTR.
    ("dialog.load_kit", "SLKTR"),
    ("dialog.new_kit", "SLKTR"),
    ("dialog.save_kit", "SLKTR"),
    ("transfer.back_up_slktr_and_write_the_changes", "SLKTR"),
];

/// Long labels that fit where they are. Phase 10 of 0.2.5 checked them on the smallest window.
const ROOM_FOR_MORE: &[&str] = &[
    "autodj.bpm_match",
    "confirm.clear_played",
    "confirm.reset_library",
    // Names for screen readers. The list itself shows the device.
    "controls.list.route_deck_a",
    "controls.list.route_deck_b",
    "controls.list.route_mic",
    "deck.drop_to_load_deck_a_caps",
    "deck.drop_to_load_deck_b_caps",
    "library.health",
    "library.relink_caps",
    "message.next_no_source_track",
    "settings.backup.title",
    "settings.workspace",
];

/// A protected word of the English text that the translation changed or left out.
fn lost_words(source: &Catalog, other: &Catalog) -> Vec<(String, &'static str)> {
    let texts = other.map();
    let mut lost = Vec::new();
    for (key, english) in &source.entries {
        let Some(text) = texts.get(key.as_str()) else {
            continue;
        };
        for word in PROTECTED {
            if has_word(english, word) && !has_word(text, word) {
                lost.push((key.clone(), *word));
            }
        }
    }
    lost
}

/// `MERGE` is in `MERGE OR MIRROR`, and not in `MERGED`.
fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        !letter(text[..at].chars().next_back()) && !letter(text[at + word.len()..].chars().next())
    })
}

/// Letters that are always on the screen.
fn fixed_letters(text: &str) -> String {
    parts(text)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|part| match part {
            locales::Part::Fixed(fixed) => Some(fixed),
            locales::Part::Place(_) => None,
        })
        .collect()
}

/// Buttons, headers and states are in capital letters, and they have little room.
fn is_compact(english: &str) -> bool {
    let fixed = fixed_letters(english);
    let capitals = fixed.chars().filter(|c| c.is_uppercase()).count();
    capitals >= 2 && !fixed.chars().any(char::is_lowercase)
}

/// Half as long again, or 8 letters more for a short word.
fn room(english: &str) -> usize {
    let letters = fixed_letters(english).chars().count();
    (letters + 8).max(letters * 3 / 2)
}

/// Compact labels with a translation that may not fit.
fn long_labels(source: &Catalog, other: &Catalog) -> Vec<String> {
    let texts = other.map();
    source
        .entries
        .iter()
        .filter(|(key, english)| {
            !key.starts_with("reason.")
                && is_compact(english)
                && texts
                    .get(key.as_str())
                    .is_some_and(|text| fixed_letters(text).chars().count() > room(english))
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// English, then every other language.
pub fn read_all() -> (Catalog, Vec<Catalog>) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let mut catalogs: Vec<Catalog> = std::fs::read_dir(&folder)
        .expect("read the locales folder")
        .map(|entry| entry.expect("read the locales folder").path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "json"))
        .map(|path| {
            let code = path.file_stem().expect("file name").to_string_lossy();
            let json = std::fs::read_to_string(&path).expect("read a language file");
            Catalog::read(&code, &json).unwrap_or_else(|fault| panic!("{fault}"))
        })
        .collect();
    catalogs.sort_by(|a, b| a.code.cmp(&b.code));
    let at = catalogs
        .iter()
        .position(|catalog| catalog.code == SOURCE)
        .expect("en.json");
    let source = catalogs.remove(at);
    (source, catalogs)
}

#[test]
fn locales_have_the_same_keys_and_placeholders() {
    let (source, others) = read_all();
    let faults = faults(&source, &others);
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn locales_keep_the_protected_words() {
    let (source, others) = read_all();
    for other in &others {
        let lost = lost_words(&source, other);
        let allowed =
            |key: &str, word: &str| other.code == "es" && OTHER_WORDS.contains(&(key, word));
        let faults: Vec<_> = lost
            .iter()
            .filter(|(key, word)| !allowed(key, word))
            .map(|(key, word)| format!("{}.json: {key} must keep {word:?}", other.code))
            .collect();
        assert!(faults.is_empty(), "{}", faults.join("\n"));
        if other.code == "es" {
            for (key, word) in OTHER_WORDS {
                assert!(
                    lost.iter().any(|(k, w)| k == key && w == word),
                    "{key} keeps {word:?} now, so take it off OTHER_WORDS"
                );
            }
        }
    }
}

#[test]
fn locales_have_labels_that_fit() {
    let (source, others) = read_all();
    for other in &others {
        let long = long_labels(&source, other);
        let (english, texts) = (source.map(), other.map());
        let faults: Vec<_> = long
            .iter()
            .filter(|key| !ROOM_FOR_MORE.contains(&key.as_str()))
            .map(|key| {
                let key = key.as_str();
                format!(
                    "{}.json: {key}: {:?} has more than {} letters. Make it shorter, or look at the screen and add it to ROOM_FOR_MORE",
                    other.code,
                    texts[key],
                    room(english[key])
                )
            })
            .collect();
        assert!(faults.is_empty(), "{}", faults.join("\n"));
        for key in ROOM_FOR_MORE.iter().filter(|_| other.code == "es") {
            assert!(
                long.iter().any(|long| long == key),
                "{key} is short now, so take it off ROOM_FOR_MORE"
            );
        }
    }
}

/// Every check must find its own fault.
#[test]
fn the_locale_gate_finds_each_fault() {
    let read = |code: &str, json: &str| Catalog::read(code, json).unwrap();
    let check = |en: &str, es: &str| faults(&read("en", en), &[read("es", es)]).join("\n");
    let good = r#"{"a.cue": "Cue at {time}", "a.hours.one": "{count} hour", "a.hours.other": "{count} hours"}"#;
    assert_eq!(check(good, good), "");

    for (en, es, fault) in [
        (
            r#"{"a.b": "x", "a.c": "y"}"#,
            r#"{"a.b": "x"}"#,
            "es.json: a.c is missing",
        ),
        (
            r#"{"a.b": "x"}"#,
            r#"{"a.b": "x", "a.c": "y"}"#,
            "es.json: a.c is not in en.json",
        ),
        (
            r#"{"a.b": "at {time}"}"#,
            r#"{"a.b": "a las {hora}"}"#,
            "a.b has the placeholders",
        ),
        (
            r#"{"a.b": "at {time}"}"#,
            r#"{"a.b": "a las"}"#,
            "a.b has the placeholders",
        ),
        (
            r#"{"a.b": "x"}"#,
            r#"{"a.b": " "}"#,
            "es.json: a.b is empty",
        ),
        (
            r#"{"a.b": "{time"}"#,
            r#"{"a.b": "{time}"}"#,
            "en.json: a.b: damaged placeholder",
        ),
        (
            r#"{"a.b": "{time}"}"#,
            r#"{"a.b": "{time}}"}"#,
            "es.json: a.b: damaged placeholder",
        ),
        (
            r#"{"a.b": "{0}"}"#,
            r#"{"a.b": "{0}"}"#,
            "en.json: a.b: damaged placeholder",
        ),
        (
            r#"{"a.b": "{crate}"}"#,
            r#"{"a.b": "{crate}"}"#,
            "{crate} is a Rust word",
        ),
        (
            r#"{"a.h.one": "x"}"#,
            r#"{"a.h.one": "x"}"#,
            "a.h.one needs a.h.other",
        ),
        (
            r#"{"a.b_c": "x", "a.b.c": "x"}"#,
            r#"{"a.b_c": "x", "a.b.c": "x"}"#,
            "the same Rust name",
        ),
        (r#"{"Title": "x"}"#, r#"{"Title": "x"}"#, "write keys like"),
    ] {
        let found = check(en, es);
        assert!(found.contains(fault), "{en} {es} gave {found:?}");
    }
    for (json, fault) in [
        (r#"{"a.b": "x", "a.b": "y"}"#, "a.b is there twice"),
        (r#"{"a.b": "x",}"#, "es.json"),
        (r#"{"a.b": {"c": "x"}}"#, "es.json"),
        (r#"{"a.b": "x"} more"#, "es.json"),
    ] {
        let found = Catalog::read("es", json).unwrap_err();
        assert!(found.contains(fault), "{json} gave {found:?}");
    }
    assert!(faults(&read("en", good), &[]).contains(&"es.json is missing".to_owned()));

    let lost = |en: &str, es: &str| {
        let file = |code: &str, text: &str| Catalog {
            code: code.to_owned(),
            entries: vec![("a.b".to_owned(), text.to_owned())],
        };
        (
            !lost_words(&file("en", en), &file("es", es)).is_empty(),
            !long_labels(&file("en", en), &file("es", es)).is_empty(),
        )
    };
    for word in PROTECTED {
        assert!(lost(&format!("Use {word} now"), "Usa esto").0, "{word}");
        assert!(!lost(&format!("Use {word} now"), &format!("Usa {word}")).0);
        assert!(lost(word, &word.to_lowercase()).0, "{word}");
    }
    assert!(!lost("MERGED", "UNIDO").0);
    assert!(lost("SAVE", "GUARDAR TODO YA").1);
    assert!(!lost("SAVE", "GUARDAR").1);
    assert!(!lost("Save", "Guardar todo ahora mismo").1);
    assert!(lost("REPLACE {count} FILES ON THE DRIVE", &"A".repeat(50)).1);
}

/// Spanish must be complete. Another language may have gaps, and shows English there.
#[test]
fn a_language_in_progress_shows_english_for_missing_text() {
    let en = Catalog::read("en", r#"{"a.b": "Play", "a.c": "Stop at {time}"}"#).unwrap();
    let es = Catalog::read("es", r#"{"a.b": "Tocar", "a.c": "Parar a las {time}"}"#).unwrap();
    let new = Catalog::read("xx", r#"{"a.b": "Pley"}"#).unwrap();
    let others = [es.clone(), new];
    assert_eq!(faults(&en, &others), Vec::<String>::new());
    assert_eq!(
        with_fallback(&en, &others),
        [
            ("a.b", vec!["Play", "Tocar", "Pley"]),
            (
                "a.c",
                vec!["Stop at {time}", "Parar a las {time}", "Stop at {time}"]
            ),
        ]
    );
    // What it does have must still be right.
    for json in [r#"{"a.z": "x"}"#, r#"{"a.c": "no time"}"#, r#"{"a.b": ""}"#] {
        let wrong = Catalog::read("xx", json).unwrap();
        assert_eq!(faults(&en, &[es.clone(), wrong]).len(), 1, "{json}");
    }
}
