//! Turns `locales/*.json` into typed Rust. See `docs/translations.md`.

#[path = "build/locales.rs"]
mod locales;

use locales::{Catalog, SOURCE, faults, places, rust_name, with_fallback};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest folder"));
    let folder = root.join("../../locales");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build/locales.rs");
    println!("cargo:rerun-if-changed={}", folder.display());

    let (source, others) = read(&folder);
    let faults = faults(&source, &others);
    if !faults.is_empty() {
        for fault in &faults {
            eprintln!("error: {fault}");
        }
        panic!(
            "the language files have {} faults:\n{}",
            faults.len(),
            faults.join("\n")
        );
    }
    for catalog in &others {
        let missing = source.entries.len() - catalog.entries.len();
        if missing > 0 {
            println!(
                "cargo:warning={}.json has no text for {missing} keys, so SLKTR shows English there",
                catalog.code
            );
        }
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("output folder"));
    std::fs::write(out.join("texts.rs"), generate(&source, &others)).expect("write texts.rs");
}

/// English, then the other languages by name.
fn read(folder: &Path) -> (Catalog, Vec<Catalog>) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap_or_else(|error| panic!("{}: {error}", folder.display()))
        .map(|entry| entry.expect("read the locales folder").path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "json"))
        .collect();
    files.sort();
    let mut catalogs: Vec<Catalog> = files
        .iter()
        .map(|path| {
            println!("cargo:rerun-if-changed={}", path.display());
            let code = path.file_stem().unwrap_or_default().to_string_lossy();
            let json = std::fs::read_to_string(path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            Catalog::read(&code, &json).unwrap_or_else(|fault| panic!("{fault}"))
        })
        .collect();
    let at = catalogs
        .iter()
        .position(|catalog| catalog.code == SOURCE)
        .expect("en.json is missing");
    let source = catalogs.remove(at);
    (source, catalogs)
}

/// A key, its Rust name and its text in every language.
struct Entry<'a> {
    key: &'a str,
    name: String,
    texts: Vec<&'a str>,
}

impl Entry<'_> {
    fn texts(&self) -> String {
        format!("{:?}", self.texts)
    }

    fn doc(&self, indent: &str) -> String {
        format!("{indent}#[doc = {:?}]\n", self.texts[0])
    }
}

fn generate(source: &Catalog, others: &[Catalog]) -> String {
    let (mut plain, mut filled, mut reasons) = (Vec::new(), Vec::new(), Vec::new());
    for (key, texts) in with_fallback(source, others) {
        let entry = Entry {
            key,
            name: rust_name(key),
            texts,
        };
        if key.starts_with("reason.") {
            reasons.push(entry);
        } else if key.ends_with(".one") || key.ends_with(".other") || entry.texts[0].contains('{') {
            filled.push(entry);
        } else {
            plain.push(entry);
        }
    }

    let count = others.len() + 1;
    let mut out = String::new();
    let codes: Vec<&str> = std::iter::once(SOURCE)
        .chain(others.iter().map(|catalog| catalog.code.as_str()))
        .collect();
    writeln!(
        out,
        "/// The language files, English first.\npub const LANGUAGES: [&str; {count}] = {codes:?};\n"
    )
    .unwrap();
    keys(&mut out, &plain, count);
    tooltips(&mut out, &plain);
    controls(&mut out, &plain);
    writeln!(
        out,
        "/// Every `reason.` text, in every language.\npub static REASONS: [[&str; {count}]; {}] = [",
        reasons.len()
    )
    .unwrap();
    for entry in &reasons {
        writeln!(out, "    {},", entry.texts()).unwrap();
    }
    out.push_str("];\n\n");
    messages(&mut out, &filled);
    out
}

/// Texts without values: one `TextKey` each.
fn keys(out: &mut String, plain: &[Entry], count: usize) {
    out.push_str(
        "/// A text without values.\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]\npub enum TextKey {\n",
    );
    for entry in plain {
        writeln!(out, "{}    {},", entry.doc("    "), entry.name).unwrap();
    }
    out.push_str("}\n\nimpl TextKey {\n    pub const ALL: &'static [Self] = &[\n");
    for entry in plain {
        writeln!(out, "        Self::{},", entry.name).unwrap();
    }
    out.push_str("    ];\n}\n\n");
    writeln!(out, "static KEYS: [&str; {}] = [", plain.len()).unwrap();
    for entry in plain {
        writeln!(out, "    {:?},", entry.key).unwrap();
    }
    writeln!(
        out,
        "];\n\nstatic TEXTS: [[&str; {count}]; {}] = [",
        plain.len()
    )
    .unwrap();
    for entry in plain {
        writeln!(out, "    {},", entry.texts()).unwrap();
    }
    out.push_str("];\n\n");
}

/// One `TooltipId` for each `tooltip.….title` and `tooltip.….detail`.
fn tooltips(out: &mut String, plain: &[Entry]) {
    let part = |end: &str| -> Vec<&str> {
        plain
            .iter()
            .filter_map(|entry| entry.key.strip_prefix("tooltip.")?.strip_suffix(end))
            .collect()
    };
    let (titles, details) = (part(".title"), part(".detail"));
    assert_eq!(
        titles.iter().collect::<BTreeSet<_>>(),
        details.iter().collect::<BTreeSet<_>>(),
        "every tooltip needs a title and a detail"
    );
    out.push_str(
        "/// One interactive control.\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]\npub enum TooltipId {\n",
    );
    for title in &titles {
        writeln!(out, "    {},", rust_name(title)).unwrap();
    }
    out.push_str("}\n\nimpl TooltipId {\n    pub const ALL: &'static [Self] = &[\n");
    for title in &titles {
        writeln!(out, "        Self::{},", rust_name(title)).unwrap();
    }
    out.push_str("    ];\n\n    /// The title, then the detail.\n");
    out.push_str("    pub const fn keys(self) -> (TextKey, TextKey) {\n        match self {\n");
    for title in &titles {
        let name = rust_name(title);
        writeln!(
            out,
            "            Self::{name} => (TextKey::Tooltip{name}Title, TextKey::Tooltip{name}Detail),"
        )
        .unwrap();
    }
    out.push_str("        }\n    }\n}\n\n");
}

/// The names of the controls, in the order of their keys.
fn controls(out: &mut String, plain: &[Entry]) {
    let mut names: Vec<(&str, &str)> = plain
        .iter()
        .filter_map(|entry| Some((entry.key.strip_prefix("control.")?, entry.name.as_str())))
        .collect();
    names.sort_unstable();
    writeln!(
        out,
        "static CONTROLS: [(&str, TextKey); {}] = [",
        names.len()
    )
    .unwrap();
    for (key, name) in names {
        writeln!(out, "    ({key:?}, TextKey::{name}),").unwrap();
    }
    out.push_str("];\n\n");
}

/// Texts with values: one struct each, with a field for every placeholder. `….one` and `….other`
/// make one struct, and its `count` picks the text.
fn messages(out: &mut String, filled: &[Entry]) {
    out.push_str("/// Texts with values. Each placeholder is a field, so a missing or a wrong one does not compile.\npub mod say {\n    use super::{Amount, Locale, Text, Value, fill};\n\n");
    for entry in filled {
        if entry.key.ends_with(".other") {
            continue;
        }
        let stem = entry.key.strip_suffix(".one");
        let other = stem.and_then(|stem| {
            let key = format!("{stem}.other");
            filled.iter().find(|entry| entry.key == key)
        });
        let name = stem.map_or_else(|| entry.name.clone(), rust_name);
        let mut fields = places(entry.texts[0]).expect("checked");
        if let Some(other) = other {
            fields.extend(places(other.texts[0]).expect("checked"));
            fields.insert(0, "count");
            let mut seen = BTreeSet::new();
            fields.retain(|field| seen.insert(*field));
        }
        let types: Vec<String> = (0..fields.len()).map(|at| format!("T{at}")).collect();
        let list = types.join(", ");
        let bounds: Vec<String> = types
            .iter()
            .enumerate()
            .map(|(at, kind)| {
                let bound = if other.is_some() && at == 0 {
                    "Amount"
                } else {
                    "Value"
                };
                format!("{kind}: {bound}")
            })
            .collect();
        out.push_str(&entry.doc("    "));
        writeln!(
            out,
            "    #[derive(Clone, Copy, Debug)]\n    pub struct {name}<{list}> {{"
        )
        .unwrap();
        for (field, kind) in fields.iter().zip(&types) {
            writeln!(out, "        pub {field}: {kind},").unwrap();
        }
        writeln!(
            out,
            "    }}\n\n    impl<{}> {name}<{list}> {{",
            bounds.join(", ")
        )
        .unwrap();
        let values: Vec<String> = fields
            .iter()
            .map(|field| format!("({field:?}, &self.{field} as &dyn Value)"))
            .collect();
        let texts = match other {
            Some(other) => format!(
                "if self.count.is_one() {{ {} }} else {{ {} }}",
                entry.texts(),
                other.texts()
            ),
            None => entry.texts(),
        };
        writeln!(
            out,
            "        /// In one language.\n        pub fn with(&self, locale: Locale) -> String {{\n            let texts = {texts};\n            fill(texts[locale as usize], locale, &[{}])\n        }}\n",
            values.join(", ")
        )
        .unwrap();
        out.push_str("        /// In every language.\n        pub fn say(&self) -> Text {\n            Text::each(|locale| self.with(locale))\n        }\n    }\n\n");
    }
    out.push_str("}\n");
}
