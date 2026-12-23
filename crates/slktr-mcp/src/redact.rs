//! Applies the shared [`slktr_ipc::Redactor`] to everything this process writes.

use serde_json::Value;
use slktr_ipc::Redactor;
use std::io::{self, Write};
use std::sync::OnceLock;

static SECRETS: OnceLock<Redactor> = OnceLock::new();

/// Call once, before anything can be written.
pub fn protect(redactor: slktr_ipc::Redactor) {
    let _ = SECRETS.set(redactor);
}

pub fn text(text: &str) -> String {
    SECRETS
        .get()
        .map_or_else(|| text.to_owned(), |secrets| secrets.apply(text))
}

/// Redacts every string value, at any depth. Object keys and request IDs are left alone.
pub fn value(value: &mut Value) {
    match value {
        Value::String(string) => *string = text(string),
        Value::Array(items) => items.iter_mut().for_each(self::value),
        Value::Object(members) => members.values_mut().for_each(self::value),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// The only way to write to stderr. One line, safe to print, never panics.
pub fn log(message: &str) {
    // Redacted first, so a token containing a line break is still recognized.
    let line: String = text(message)
        .chars()
        .map(|c| match c {
            c if c.is_control() => ' ',
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => ' ',
            c => c,
        })
        .collect();
    // There is nowhere left to report a failure to.
    let _ = io::stderr()
        .lock()
        .write_all(format!("{line}\n").as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nested_strings_are_redacted_before_escaping() {
        // Process-wide: no other test prints this text.
        protect(Redactor::new(&[], Some(r#"se"c\ret"#.into())));
        let mut result = json!({ "id": 1, "a": [{ "b": r#"x se"c\ret y"# }] });
        value(&mut result);
        assert_eq!(result, json!({ "id": 1, "a": [{ "b": "x <redacted> y" }] }));
    }
}
