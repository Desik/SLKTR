//! Executable repository invariants promoted from unstructured prose in `AGENTS.md` and
//! `Cargo.toml` comments. Each test runs in < 5 ms with zero extra dependencies.

use std::fs;
use std::path::{Path, PathBuf};

// The translation gate. It also runs alone, before the app is built.
#[path = "../../slktr-core/tests/locale_gate.rs"]
mod locale_gate;

fn app_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("slktr-app lives at App/crates/slktr-app")
        .to_path_buf()
}

/// Calls `visit` with the path and text of every `.rs` file in `dir` and its subfolders.
fn visit_rs_files(dir: &Path, visit: &mut dyn FnMut(&Path, &str)) {
    for entry in fs::read_dir(dir).expect("read source dir") {
        let path = entry.expect("read source dir entry").path();
        if path.is_dir() {
            visit_rs_files(&path, visit);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            visit(&path, &fs::read_to_string(&path).expect("read rust source"));
        }
    }
}

fn extract_quoted<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key} = \"");
    let start = line.find(&needle)? + needle.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

#[test]
fn rune_patches_match_dependency_rev() {
    let cargo_toml = fs::read_to_string(app_root().join("Cargo.toml")).expect("read Cargo.toml");
    let mut rune_git: Option<&str> = None;
    let mut rune_rev: Option<&str> = None;
    let mut in_patch_section = false;
    let mut patch_count = 0usize;

    for raw_line in cargo_toml.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') {
            in_patch_section = line == "[patch.crates-io]";
            continue;
        }
        if line.starts_with("rune = ") {
            rune_git = Some(extract_quoted(line, "git").expect("rune dep has git URL"));
            rune_rev = Some(extract_quoted(line, "rev").expect("rune dep has rev"));
        } else if in_patch_section && !line.is_empty() && !line.starts_with('#') {
            let git = extract_quoted(line, "git").expect("patch entry has git URL");
            let rev = extract_quoted(line, "rev").expect("patch entry has rev");
            assert_eq!(
                Some(git),
                rune_git,
                "[patch.crates-io] git URL drifted from rune: {line}"
            );
            assert_eq!(
                Some(rev),
                rune_rev,
                "[patch.crates-io] rev drifted from rune: {line}"
            );
            patch_count += 1;
        }
    }

    assert!(rune_rev.is_some(), "expected rune dependency in Cargo.toml");
    assert!(
        patch_count > 0,
        "expected [patch.crates-io] entries matching rune"
    );
}

#[test]
fn interprocess_uses_blocking_sockets_only() {
    let cargo_toml = fs::read_to_string(app_root().join("Cargo.toml")).expect("read Cargo.toml");
    let line = cargo_toml
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("interprocess = "))
        .expect("interprocess dependency in workspace Cargo.toml");

    assert!(
        line.contains("default-features = false"),
        "interprocess must disable default features: {line}"
    );
    assert!(
        !line.contains("tokio"),
        "interprocess must never enable tokio: {line}"
    );
}

#[test]
fn fs4_reads_disk_space_only() {
    let cargo_toml = fs::read_to_string(app_root().join("Cargo.toml")).expect("read Cargo.toml");
    let line = cargo_toml
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("fs4 = "))
        .expect("fs4 dependency in workspace Cargo.toml");

    assert!(
        line.contains("default-features = false"),
        "fs4 must disable default features: {line}"
    );
    // Files are locked with std::fs::File, so no fs4 feature is needed.
    for feature in ["tokio", "smol", "async-std", "fs-err"] {
        assert!(
            !line.contains(feature),
            "fs4 must never enable {feature}: {line}"
        );
    }
}

#[test]
fn clean_checkout_has_no_dev_repo_coupling() {
    let root = app_root();

    let gitignore = fs::read_to_string(root.join(".gitignore")).expect("read .gitignore");
    assert!(
        gitignore.lines().any(|line| line.trim() == "/AGENTS.md"),
        "App/.gitignore must keep /AGENTS.md local and ignored"
    );
    assert!(
        !root.join("dev").exists(),
        "App/dev/ must not be recreated; use ../App-dev/"
    );
    assert!(
        !root.join("web").exists(),
        "App/web/ must not be recreated; use ../Web/"
    );

    // App/docs/ holds user-facing manual pages only; internal audits/plans/reports belong in App-dev.
    let mut internal_docs = Vec::new();
    for entry in fs::read_dir(root.join("docs"))
        .expect("read App/docs")
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.ends_with(".md")
            && (name.contains("phase")
                || name.contains("audit")
                || name.contains("report")
                || name.contains("plan")
                || name.contains("pre-tag"))
        {
            internal_docs.push(entry.path().display().to_string());
        }
    }
    assert!(
        internal_docs.is_empty(),
        "App/docs/ is for user-facing manual pages only; move internal docs to ../App-dev/docs/<version>/: {internal_docs:?}"
    );

    let mut violations = Vec::new();
    visit_rs_files(&root.join("crates"), &mut |path, content| {
        if path.file_name().and_then(|s| s.to_str()) != Some("repo_invariants.rs")
            && (content.contains("App-dev") || content.contains("Web-dev"))
        {
            violations.push(path.display().to_string());
        }
    });
    assert!(
        violations.is_empty(),
        "Rust sources must work from a clean checkout without App-dev/Web-dev: {violations:?}"
    );
}

#[test]
fn ui_forbids_vertical_side_accent_borders() {
    let mut violations = Vec::new();

    for ui_dir in [
        app_root().join("crates/slktr-app/src/ui"),
        app_root().join("crates/slktr-ui/src"),
    ] {
        visit_rs_files(&ui_dir, &mut |path, content| {
            for (idx, line) in content.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with("//") {
                    continue;
                }
                if trimmed.contains("border_left(") || trimmed.contains("border_right(") {
                    violations.push(format!("{}:{}", path.display(), idx + 1));
                }
            }
        });
    }

    assert!(
        violations.is_empty(),
        "Never use vertical side-accent borders on UI items; use fills or full borders: {violations:?}"
    );
}

#[test]
fn readme_param_count_matches_core() {
    let readme = fs::read_to_string(app_root().join("README.md")).expect("read README.md");
    let expected = format!("`ParamId::COUNT` is {}", slktr_core::params::ParamId::COUNT);
    assert!(
        readme.contains(&expected),
        "App/README.md ParamId::COUNT documentation drifted; expected {expected:?}"
    );
}

#[test]
fn release_workflow_param_count_matches_core() {
    let root = app_root();
    let workflow = fs::read_to_string(root.join(".github/workflows/release.yml"))
        .expect("read .github/workflows/release.yml");
    let expected = format!(
        "pub const COUNT: usize = {}",
        slktr_core::params::ParamId::COUNT
    );
    assert!(
        workflow.contains(&expected),
        ".github/workflows/release.yml ParamId::COUNT check drifted; expected {expected:?}"
    );

    let reviewed = fs::read_to_string(root.join("docs/reviewed-for.txt"))
        .expect("read App/docs/reviewed-for.txt");
    assert_eq!(
        reviewed.trim(),
        env!("CARGO_PKG_VERSION"),
        "App/docs/reviewed-for.txt must match workspace version before release"
    );
}

#[test]
fn every_crate_root_forbids_unsafe_code() {
    let crates = app_root().join("crates");
    for root in [
        "slktr-core/src/lib.rs",
        "slktr-ipc/src/lib.rs",
        "slktr-hwtest/src/lib.rs",
        "slktr-cli/src/main.rs",
        "slktr-mcp/src/main.rs",
        "slktr-ui/src/lib.rs",
        "slktr-ui/examples/gallery.rs",
        "slktr-app/src/lib.rs",
        "slktr-app/src/main.rs",
    ] {
        let source = fs::read_to_string(crates.join(root)).expect("read crate root");
        assert!(
            source
                .lines()
                .any(|line| line.trim() == "#![forbid(unsafe_code)]"),
            "{root} must forbid unsafe code"
        );
    }
}

#[test]
fn slktr_ui_has_zero_slktr_dependencies() {
    let manifest = fs::read_to_string(app_root().join("crates/slktr-ui/Cargo.toml"))
        .expect("read crates/slktr-ui/Cargo.toml");
    let mut in_deps = false;
    let mut violations = Vec::new();
    for (idx, raw_line) in manifest.lines().enumerate() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_deps = line.contains("dependencies");
            continue;
        }
        if in_deps && line.contains("slktr-") {
            violations.push(format!("crates/slktr-ui/Cargo.toml:{}: {line}", idx + 1));
        }
    }
    assert!(
        violations.is_empty(),
        "crates/slktr-ui must have zero slktr-* dependencies: {violations:?}"
    );
}

/// Text that nothing shows would be translated for nothing. Tooltips, controls and reasons have
/// their own checks.
#[test]
fn every_text_has_a_reference() {
    use std::collections::HashSet;

    let mut referenced = HashSet::new();
    for name in ["slktr-core", "slktr-app", "slktr-hwtest"] {
        visit_rs_files(
            &app_root().join("crates").join(name).join("src"),
            &mut |_, source| {
                for prefix in ["TextKey::", "say::"] {
                    for (index, _) in source.match_indices(prefix) {
                        let name: String = source[index + prefix.len()..]
                            .chars()
                            .take_while(char::is_ascii_alphanumeric)
                            .collect();
                        referenced.insert(name);
                    }
                }
            },
        );
    }
    let (english, _) = locale_gate::read_all();
    let unused: Vec<_> = english
        .entries
        .iter()
        .map(|(key, _)| key.as_str())
        .filter(|key| {
            let own_check = ["tooltip.", "control.", "reason."]
                .iter()
                .any(|group| key.starts_with(group));
            let stem = key.strip_suffix(".one").or(key.strip_suffix(".other"));
            !own_check
                && !referenced.contains(&locale_gate::locales::rust_name(stem.unwrap_or(key)))
        })
        .collect();
    assert!(unused.is_empty(), "nothing shows these texts: {unused:#?}");
}

/// Every registered tooltip must be attached to a live control in `src/ui`, so unused entries
/// do not accumulate and translated text stays in step with what the app can show.
#[test]
fn every_tooltip_is_referenced_in_the_ui() {
    use slktr_core::tooltips::TooltipId;
    use std::collections::HashSet;

    let ui = app_root().join("crates/slktr-app/src/ui");
    let mut referenced = HashSet::new();
    visit_rs_files(&ui, &mut |_, source| {
        for line in source.lines() {
            let code = line.split("//").next().unwrap_or("");
            for prefix in ["TooltipId::", "Tip::"] {
                let mut rest = code;
                while let Some(at) = rest.find(prefix) {
                    rest = &rest[at + prefix.len()..];
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if !name.is_empty() {
                        referenced.insert(name);
                    }
                }
            }
        }
    });
    let missing: Vec<_> = TooltipId::ALL
        .iter()
        .map(|id| format!("{id:?}"))
        .filter(|name| !referenced.contains(name))
        .collect();
    assert!(
        missing.is_empty(),
        "every TooltipId must be attached to a live control in src/ui: {missing:?}"
    );
}

/// Rune draws its own tooltip for `help`, which would double up with `ui/tooltip.rs`.
#[test]
fn ui_uses_only_the_slktr_tooltip_overlay() {
    for ui in [
        app_root().join("crates/slktr-app/src/ui"),
        app_root().join("crates/slktr-ui/src"),
    ] {
        visit_rs_files(&ui, &mut |path, source| {
            for (index, line) in source.lines().enumerate() {
                assert!(
                    !line.contains(".help(") && !line.contains(".help_when_truncated("),
                    "{}:{}: use `TooltipExt` instead of Rune's `help`",
                    path.display(),
                    index + 1
                );
            }
        });
    }
}

/// A string literal in Rust source.
struct Literal {
    line: usize,
    /// As written, without the line breaks that `\` continues.
    text: String,
    /// The call it is a direct argument of, such as `label`. Empty inside a tuple, list or block.
    call: String,
}

/// Every string literal of `source`, without comments.
fn string_literals(source: &str) -> Vec<Literal> {
    let bytes = source.as_bytes();
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut found = Vec::new();
    let mut open: Vec<String> = Vec::new();
    let (mut at, mut line, mut counted) = (0, 1, 0);
    while at < bytes.len() {
        let rest = &source[at..];
        if rest.starts_with("//") {
            at += rest.find('\n').unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with("/*") {
            at += rest.find("*/").map_or(rest.len(), |end| end + 2);
            continue;
        }
        // `r"…"`, `r#"…"#` and so on.
        if rest.starts_with('r') && (at == 0 || !word(bytes[at - 1])) {
            let hashes = rest[1..].bytes().take_while(|byte| *byte == b'#').count();
            if rest[1 + hashes..].starts_with('"') {
                let close = format!("\"{}", "#".repeat(hashes));
                let start = 2 + hashes;
                let end = rest[start..].find(&close).expect("raw string ends");
                at += start + end + close.len();
                continue;
            }
        }
        let byte = bytes[at];
        match byte {
            b'"' => {
                let start = at + 1;
                let mut end = start;
                while bytes[end] != b'"' {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                let mut text = String::new();
                let mut lines = source[start..end].split("\\\n");
                text.push_str(lines.next().unwrap_or_default());
                lines.for_each(|line| text.push_str(line.trim_start()));
                // `format!` only builds the text for the call around it.
                let call = open.iter().rev().find(|call| *call != "format!");
                line += source[counted..at].matches('\n').count();
                counted = at;
                found.push(Literal {
                    line,
                    text,
                    call: call.cloned().unwrap_or_default(),
                });
                at = end;
            }
            b'\'' => {
                // A character, and not a lifetime.
                let mut chars = rest[1..].char_indices();
                let first = chars.next().map(|(_, first)| first);
                let end = if first == Some('\\') {
                    rest[3..].find('\'').map(|end| end + 3)
                } else {
                    chars
                        .next()
                        .filter(|(_, next)| *next == '\'')
                        .map(|(end, _)| end + 1)
                };
                at += end.unwrap_or(0);
            }
            b'(' => {
                let before = source[..at].trim_end();
                let name = before
                    .bytes()
                    .rev()
                    .take_while(|byte| word(*byte) || *byte == b'!')
                    .count();
                open.push(before[before.len() - name..].to_owned());
            }
            b'[' | b'{' => open.push(String::new()),
            b')' | b']' | b'}' => {
                open.pop();
            }
            _ => {}
        }
        at += source[at..].chars().next().map_or(1, char::len_utf8);
    }
    found
}

/// Text that is drawn must come from `locales/*.json`. This reads the text
/// that the screen code gives straight to a function or a method. It does not see text that a
/// constant, a tuple or a `match` arm hands on.
#[test]
fn the_screen_code_has_no_text_in_one_language() {
    // These do not draw.
    const NOT_DRAWN: &[&str] = &[
        "Named",
        "Other",
        "concat!",
        "contains",
        "debug_assert!",
        "ends_with",
        "eq_ignore_ascii_case",
        "eprintln!",
        "error",
        "expect",
        "features",
        "filter",
        "filter_label",
        "key",
        "log",
        "shows",
        "starts_with",
        "strip_prefix",
        "strip_suffix",
        "unreachable!",
        "warn",
    ];
    // Names, and words that equipment shows in English everywhere.
    const SAME: &[&str] = &[
        "Absolute",
        "Booth",
        "Dub / Steppers",
        "Lead-in",
        "MIDI Learn",
        "Manual ↗",
        "Riddim",
        "Roots, Steppers, Dub",
        "Sleng Teng",
        "Sticker Lock",
        "Timecode",
        "© 2026 Eclecty",
        // A key, not text.
        "transfer-list-Gone",
    ];

    let mut faults = Vec::new();
    visit_rs_files(
        &app_root().join("crates/slktr-app/src/ui"),
        &mut |path, source| {
            let end = source.find("\n#[cfg(test)]\nmod ").unwrap_or(source.len());
            for Literal { line, text, call } in string_literals(&source[..end]) {
                let skipped = call.is_empty()
                    || NOT_DRAWN.contains(&call.as_str())
                    || SAME.contains(&text.as_str());
                // Without the values, a sentence or a word still has small letters, and a space
                // or a capital letter. Keys and roles have neither.
                let mut fixed = String::new();
                let mut depth = 0;
                for letter in text.chars() {
                    match letter {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ if depth == 0 => fixed.push(letter),
                        _ => {}
                    }
                }
                let small = fixed
                    .as_bytes()
                    .windows(2)
                    .any(|pair| pair.iter().all(u8::is_ascii_lowercase));
                let worded = fixed.contains(char::is_uppercase)
                    || fixed.trim().contains(char::is_whitespace);
                // Every switch takes its word from the catalog, however it gets to the screen.
                let switch = ["ON", "OFF", "On", "Off"].contains(&text.as_str());
                if switch || (!skipped && small && worded) {
                    faults.push(format!("{}:{line}: {call}({text:?})", path.display()));
                }
            }
        },
    );
    assert!(
        faults.is_empty(),
        "put these in locales/*.json and use their `TextKey`:\n{}",
        faults.join("\n")
    );
}

/// A translation in the code would not change with `locales/*.json`, and the next language would not
/// have it.
#[test]
fn no_translation_sits_in_the_code() {
    // Each language names itself, and a preset and an effect keep their names.
    const NAMES: &[&str] = &["Español", "Sonidero Clásico", "Dub Siren"];

    let (english, others) = locale_gate::read_all();
    let source: std::collections::HashSet<&str> = english.map().into_values().collect();
    let translations: std::collections::HashSet<&str> = others
        .iter()
        .flat_map(|language| language.map())
        .filter(|(_, text)| !source.contains(text) && (text.contains(' ') || !text.is_ascii()))
        .map(|(_, text)| text)
        .collect();
    let mut faults = Vec::new();
    visit_rs_files(&app_root().join("crates"), &mut |path, source| {
        let place = path.to_string_lossy().replace('\\', "/");
        if place.contains("/tests/") || place.ends_with("tests.rs") {
            return;
        }
        let end = source.find("\n#[cfg(test)]\nmod ").unwrap_or(source.len());
        for Literal { line, text, .. } in string_literals(&source[..end]) {
            let accents = text.contains(|letter| "áéíóúñ¿¡ÁÉÍÓÚÑ".contains(letter));
            if (accents || translations.contains(text.as_str())) && !NAMES.contains(&text.as_str())
            {
                faults.push(format!("{place}:{line}: {text:?}"));
            }
        }
    });
    assert!(
        faults.is_empty(),
        "put these in locales/*.json:\n{}",
        faults.join("\n")
    );
}

/// Desik chose other words for these. "Plato" stays for the part of the turntable that turns, and
/// the old words still find their Settings page.
#[test]
fn dropped_spanish_words_do_not_return() {
    const ANY_CASE: &[&str] = &[
        "plato",
        "platos",
        "preajuste",
        "preajustes",
        "ausente",
        "ausentes",
        "valoración",
        "auditoría",
    ];
    // The same words in small letters are normal Spanish.
    const LABELS: &[&str] = &[
        "FIJAR",
        "ALTERNATIVA",
        "CUMPLIR",
        "SUPERADA",
        "Superadas",
        "FALLIDA",
        "Fallidas",
        "DUDOSA",
        "Dudosas",
        "Propio",
        "PROPIO",
        "Personalizado",
        "NO EJECUTADA",
        "UNITARIA",
        "Vuelta automática",
    ];
    const PLATTER: &[&str] = &["Plato del deck", "Plato con timecode"];

    let dropped = |text: &str| {
        !PLATTER.iter().any(|start| text.starts_with(start))
            && (text
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| ANY_CASE.contains(&word.to_lowercase().as_str()))
                || LABELS.iter().any(|label| text.contains(label)))
    };
    let (_, others) = locale_gate::read_all();
    let spanish = others.iter().find(|catalog| catalog.code == "es");
    let mut faults: Vec<String> = spanish
        .expect("es.json")
        .entries
        .iter()
        .filter(|(key, text)| !key.ends_with(".search") && dropped(text))
        .map(|(key, text)| format!("es.json: {key}: {text:?}"))
        .collect();
    assert!(dropped("el plato A") && !dropped("Plato del deck A"));
    for name in ["slktr-core", "slktr-app", "slktr-hwtest", "slktr-ui"] {
        visit_rs_files(
            &app_root().join("crates").join(name).join("src"),
            &mut |path, source| {
                for Literal { line, text, .. } in string_literals(source) {
                    if dropped(&text) {
                        faults.push(format!("{}:{line}: {text:?}", path.display()));
                    }
                }
            },
        );
    }
    assert!(
        faults.is_empty(),
        "use the new words:\n{}",
        faults.join("\n")
    );
}

/// `reason` finds a translation by the English sentence. That sentence is in the code that gives the
/// reason and in `en.json`, so a change in only one of them would lose the translation silently.
#[test]
fn every_translated_reason_is_still_said_somewhere() {
    use std::collections::{HashMap, HashSet};

    // `{error}`, `{}` and `{0}` are the same place.
    fn shape(text: &str) -> String {
        let mut shape = String::new();
        let mut parts = text.split('{');
        shape.push_str(parts.next().unwrap_or_default());
        for part in parts {
            shape.push_str("{}");
            shape.push_str(part.split_once('}').map_or("", |(_, rest)| rest));
        }
        shape.replace("\\\"", "\"")
    }
    fn words(text: &str) -> HashSet<&str> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect()
    }

    let mut said = HashMap::new();
    for part in ["core", "app", "hwtest", "ipc"] {
        let root = app_root().join(format!("crates/slktr-{part}/src"));
        visit_rs_files(&root, &mut |path, source| {
            if !path.ends_with("reasons.rs") {
                for literal in string_literals(source) {
                    said.entry(shape(&literal.text))
                        .or_insert_with(|| format!("{}:{}", path.display(), literal.line));
                }
            }
        });
    }
    let (english, _) = locale_gate::read_all();
    let lost: Vec<String> = english
        .entries
        .iter()
        .filter(|(key, text)| key.starts_with("reason.") && !said.contains_key(&shape(text)))
        .map(|(key, text)| {
            // The sentence that changed still has most of its words.
            let wanted = words(text);
            let close = said
                .iter()
                .map(|(sentence, place)| {
                    let found = words(sentence);
                    let same = wanted.intersection(&found).count();
                    (
                        2 * same * 100 / (wanted.len() + found.len()).max(1),
                        sentence,
                        place,
                    )
                })
                .max();
            let (_, sentence, place) = close.expect("the code has text");
            format!("{key}\n  en.json: {text:?}\n  closest: {sentence:?}\n  in {place}")
        })
        .collect();
    assert!(
        lost.is_empty(),
        "these must be the same in en.json and in the code:\n{}",
        lost.join("\n")
    );
}
