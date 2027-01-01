//! Executable repository invariants promoted from unstructured prose in `AGENTS.md` and
//! `Cargo.toml` comments. Each test runs in < 5 ms with zero extra dependencies.

use std::fs;
use std::path::{Path, PathBuf};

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

#[test]
fn every_text_key_has_two_usable_translations_and_a_reference() {
    use slktr_core::i18n::TextKey;
    use slktr_core::tooltips::Locale;
    use std::collections::HashSet;

    fn placeholders(template: &str) -> Vec<usize> {
        let mut indices: Vec<_> = template
            .split('{')
            .skip(1)
            .map(|part| {
                let (index, _) = part
                    .split_once('}')
                    .expect("placeholder has a closing brace");
                index.parse().expect("placeholder index is a number")
            })
            .collect();
        indices.sort_unstable();
        indices.dedup();
        indices
    }

    let mut referenced = HashSet::new();
    visit_rs_files(
        &app_root().join("crates/slktr-app/src"),
        &mut |_, source| {
            for (index, prefix) in source.match_indices("TextKey::") {
                let name: String = source[index + prefix.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                referenced.insert(name);
            }
        },
    );

    for &key in TextKey::ALL {
        let en = key.text(Locale::En);
        let es = key.text(Locale::Es);
        assert!(!en.trim().is_empty() && !es.trim().is_empty(), "{key:?}");
        let slots = placeholders(en);
        assert_eq!(slots, placeholders(es), "{key:?}");
        assert!(slots.iter().copied().eq(0..slots.len()), "{key:?}");
        assert!(
            referenced.contains(&format!("{key:?}")),
            "{key:?} is unused"
        );
    }
}

#[test]
fn every_tooltip_has_text_and_falls_back_to_english() {
    use slktr_core::tooltips::{Locale, TooltipId, tooltip_for};

    for &id in TooltipId::ALL {
        for locale in [Locale::En, Locale::Es] {
            let spec = tooltip_for(id, locale);
            assert!(
                !spec.title.trim().is_empty() && !spec.detail.trim().is_empty(),
                "{id:?} has no tooltip text for {locale:?}"
            );
        }
    }
}

#[test]
fn every_tooltip_has_explicit_spanish_translation() {
    use slktr_core::tooltips::{Locale, TooltipId, localized_spec};

    for &id in TooltipId::ALL {
        let en = localized_spec(id, Locale::En).expect("English spec must exist");
        let es = localized_spec(id, Locale::Es)
            .unwrap_or_else(|| panic!("{id:?} is missing a Locale::Es translation"));
        assert!(
            !es.title.trim().is_empty() && !es.detail.trim().is_empty(),
            "{id:?} has blank Locale::Es title or detail"
        );
        assert_ne!(
            (es.title, es.detail),
            (en.title, en.detail),
            "{id:?} Locale::Es entry matches English silently"
        );
        assert_eq!(
            es.shortcut, en.shortcut,
            "{id:?} Locale::Es shortcut drifted from English"
        );
    }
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

/// Text that is drawn must come from the catalog, or sit beside its Spanish. This reads the text
/// that the screen code gives straight to a function or a method. It does not see text that a
/// constant, a tuple or a `match` arm hands on.
#[test]
fn the_screen_code_has_no_text_in_one_language() {
    // These take both languages.
    const PAIRS: &[&str] = &[
        "tr",
        "pick",
        "t",
        "named",
        "identified",
        "stepper",
        "of",
        "pair_button",
        "step_button",
    ];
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
                    || PAIRS.contains(&call.as_str())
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
        "give these a `TextKey`, or their Spanish beside them:\n{}",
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

    let mut faults = Vec::new();
    for name in ["slktr-core", "slktr-app", "slktr-hwtest", "slktr-ui"] {
        visit_rs_files(
            &app_root().join("crates").join(name).join("src"),
            &mut |path, source| {
                let lines: Vec<&str> = source.lines().collect();
                for Literal { line, text, .. } in string_literals(source) {
                    let search = lines[line - 1].contains("Search => (");
                    if search || PLATTER.iter().any(|start| text.starts_with(start)) {
                        continue;
                    }
                    let dropped = text
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|word| ANY_CASE.contains(&word.to_lowercase().as_str()))
                        || LABELS.iter().any(|label| text.contains(label));
                    if dropped {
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

/// `reason` finds Spanish by the English sentence, so a changed sentence would lose it silently.
#[test]
fn every_translated_reason_is_still_said_somewhere() {
    use std::collections::HashSet;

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

    let mut said = HashSet::new();
    for part in ["core", "app", "hwtest", "ipc"] {
        let root = app_root().join(format!("crates/slktr-{part}/src"));
        visit_rs_files(&root, &mut |path, source| {
            if !path.ends_with("reasons.rs") {
                said.extend(
                    string_literals(source)
                        .iter()
                        .map(|literal| shape(&literal.text)),
                );
            }
        });
    }
    let lost: Vec<_> = slktr_core::i18n::REASONS
        .iter()
        .map(|(english, _)| english)
        .filter(|english| !said.contains(&shape(english)))
        .collect();
    assert!(lost.is_empty(), "nothing says these any more: {lost:#?}");
}
