//! Keeping the TCP token out of everything a companion tool prints.

use std::ffi::OsString;

/// Removes known tokens from text. Build it before anything can be printed, including argument
/// errors, which may quote what the user typed.
#[derive(Clone, Default)]
pub struct Redactor {
    needles: Vec<String>,
}

impl Redactor {
    /// Collects the token from raw process arguments (including the program name) and the
    /// environment, without relying on a successful parse.
    pub fn new(args: &[OsString], environment: Option<OsString>) -> Self {
        Self {
            needles: needles(secrets(args, environment)),
        }
    }

    pub fn apply(&self, text: &str) -> String {
        redact_all(text, &self.needles)
    }
}

impl std::fmt::Debug for Redactor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Redactor")
    }
}

/// Every value given as the token, found without relying on a successful parse.
fn secrets(args: &[OsString], environment: Option<OsString>) -> Vec<String> {
    // A forgotten value must not make the next flag's name secret.
    const FLAGS: [&str; 7] = [
        "--json",
        "--db",
        "--endpoint",
        "--tcp",
        "--token",
        "--no-reload",
        "--help",
    ];
    let mut secrets: Vec<String> = environment
        .map(|value| value.to_string_lossy().into_owned())
        .into_iter()
        .collect();
    let mut follows_flag = false;
    for arg in args {
        let arg = arg.to_string_lossy();
        if follows_flag && !FLAGS.contains(&arg.as_ref()) {
            secrets.push(arg.clone().into_owned());
        }
        follows_flag = arg == "--token";
        // Also the mistyped `--tokenSECRET`.
        if let Some(rest) = arg.strip_prefix("--token") {
            secrets.push(rest.strip_prefix('=').unwrap_or(rest).to_owned());
        }
    }
    secrets
}

/// Every form a secret can take in a message, longest first.
fn needles(secrets: Vec<String>) -> Vec<String> {
    let mut needles = Vec::new();
    for secret in secrets {
        for form in [secret.as_str(), secret.trim()] {
            if form.trim().is_empty() {
                continue;
            }
            // Errors that quote with `{:?}` escape the value.
            let quoted = format!("{form:?}");
            needles.push(quoted[1..quoted.len() - 1].to_owned());
            needles.push(form.to_owned());
            // clap quotes only the part before `=` of something that looks like a flag.
            if let Some((name, _)) = form.split_once('=')
                && name.starts_with('-')
                && name.len() > 2
            {
                needles.push(name.to_owned());
            }
        }
    }
    needles.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    needles.dedup();
    needles
}

/// One pass, so a short secret cannot match inside the replacement.
fn redact_all(text: &str, needles: &[String]) -> String {
    let mut redacted = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(next) = rest.chars().next() {
        match needles.iter().find(|n| rest.starts_with(n.as_str())) {
            Some(needle) => {
                redacted.push_str("<redacted>");
                rest = &rest[needle.len()..];
            }
            None => {
                redacted.push(next);
                rest = &rest[next.len_utf8()..];
            }
        }
    }
    redacted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_of_a_token_is_removed() {
        let secrets = needles(vec![r" se\cret ".into(), "--a=b".into()]);
        let message = r#"'se\cret' "se\\cret" unexpected '--a' --a=b"#;
        assert_eq!(
            redact_all(message, &secrets),
            r#"'<redacted>' "<redacted>" unexpected '<redacted>' <redacted>"#
        );
        assert_eq!(redact_all("a b", &needles(vec![" ".into()])), "a b");
    }
}
