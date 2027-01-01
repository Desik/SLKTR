//! Application display text in the selected language.
//!
//! The text itself is in `locales/*.json`. The build script turns it into [`TextKey`], [`say`],
//! [`TooltipId`] and [`REASONS`], so a missing key or a wrong placeholder does not compile. See
//! `docs/translations.md`.

mod controls;
mod reasons;
pub use controls::control_name;
pub use reasons::reason;

use std::borrow::Cow;

use crate::tooltips::Locale;

include!(concat!(env!("OUT_DIR"), "/texts.rs"));

// A language file without a `Locale`, or the other way round, does not compile.
const _: [&str; Locale::COUNT] = LANGUAGES;

impl TextKey {
    pub const fn text(self, locale: Locale) -> &'static str {
        TEXTS[self as usize][locale as usize]
    }

    /// The text in every language.
    pub fn say(self) -> Text {
        self.into()
    }

    /// The name of the text in `locales/*.json`.
    pub const fn key(self) -> &'static str {
        KEYS[self as usize]
    }

    /// The English text, which logs, the command line and assistants use.
    pub const fn en(self) -> &'static str {
        self.text(Locale::En)
    }
}

/// Something that fills a placeholder.
pub trait Value {
    fn write(&self, locale: Locale, out: &mut String);
}

/// A number that also picks between `….one` and `….other`.
pub trait Amount: Value {
    fn is_one(&self) -> bool;
}

/// Puts values in the named places of a text. The build script has checked the names. A place
/// without a value would stay empty: a wrong sentence must never stop the music.
fn fill(template: &str, locale: Locale, values: &[(&str, &dyn Value)]) -> String {
    let mut parts = template.split('{');
    let mut line = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (name, rest) = part.split_once('}').unwrap_or((part, ""));
        let value = values.iter().find(|(known, _)| *known == name);
        debug_assert!(value.is_some(), "no value for {{{name}}} in {template:?}");
        if let Some((_, value)) = value {
            value.write(locale, &mut line);
        }
        line.push_str(rest);
    }
    line
}

/// One message in every language. The screen picks the language when it draws, so a message that
/// is already showing follows a change of language. Logs, the command line and assistants always
/// use [`Text::en`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text([Cow<'static, str>; Locale::COUNT]);

impl Text {
    /// Makes the message in each language.
    pub fn each<T: Into<Cow<'static, str>>>(make: impl Fn(Locale) -> T) -> Self {
        Self(Locale::ALL.map(|locale| make(locale).into()))
    }

    pub fn get(&self, locale: Locale) -> &str {
        &self.0[locale as usize]
    }

    /// The language of logs, the command line and assistants.
    pub fn en(&self) -> &str {
        self.get(Locale::En)
    }

    pub fn is_empty(&self) -> bool {
        self.en().is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Several messages as one, with `separator` between them.
    pub fn join(parts: &[Self], separator: &str) -> Self {
        let mut line = Self::default();
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                line.push(separator);
            }
            line.push(part);
        }
        line
    }

    pub fn push(&mut self, more: impl Into<Text>) {
        let more = more.into();
        for (line, more) in self.0.iter_mut().zip(more.0) {
            line.to_mut().push_str(&more);
        }
    }
}

/// Data such as a track or device name, which reads the same in every language.
impl From<String> for Text {
    fn from(data: String) -> Self {
        Self::each(|_| data.clone())
    }
}

impl From<&str> for Text {
    fn from(data: &str) -> Self {
        data.to_owned().into()
    }
}

impl From<&String> for Text {
    fn from(data: &String) -> Self {
        data.to_owned().into()
    }
}

impl From<&Text> for Text {
    fn from(text: &Text) -> Self {
        text.clone()
    }
}

impl From<TextKey> for Text {
    fn from(key: TextKey) -> Self {
        Self::each(|locale| key.text(locale))
    }
}

impl<T: Value + ?Sized> Value for &T {
    fn write(&self, locale: Locale, out: &mut String) {
        (**self).write(locale, out);
    }
}

impl<T: Amount + ?Sized> Amount for &T {
    fn is_one(&self) -> bool {
        (**self).is_one()
    }
}

impl Value for Text {
    fn write(&self, locale: Locale, out: &mut String) {
        out.push_str(self.get(locale));
    }
}

impl Value for TextKey {
    fn write(&self, locale: Locale, out: &mut String) {
        out.push_str(self.text(locale));
    }
}

/// A number, and how to write it.
impl Value for (usize, String) {
    fn write(&self, _: Locale, out: &mut String) {
        out.push_str(&self.1);
    }
}

impl Amount for (usize, String) {
    fn is_one(&self) -> bool {
        self.0 == 1
    }
}

macro_rules! plain {
    ($($kind:ty),*) => {$(
        /// Reads the same in every language.
        impl Value for $kind {
            fn write(&self, _: Locale, out: &mut String) {
                use std::fmt::Write as _;
                let _ = write!(out, "{self}");
            }
        }
    )*};
}
plain!(
    str,
    String,
    Cow<'_, str>,
    std::fmt::Arguments<'_>,
    std::path::Display<'_>,
    char,
    usize,
    u64,
    u32,
    u16,
    u8,
    i32
);

macro_rules! amounts {
    ($($kind:ty),*) => {$(
        impl Amount for $kind {
            fn is_one(&self) -> bool {
                *self == 1
            }
        }
    )*};
}
amounts!(usize, u64, u32, u16, u8, i32);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_and_files_are_in_the_same_order() {
        assert_eq!(Locale::ALL.map(Locale::code), LANGUAGES);
    }

    #[test]
    fn a_count_picks_one_or_other() {
        let line = |count: u64| say::TimeHours { count }.say();
        assert_eq!(line(1).get(Locale::En), "1 hour");
        assert_eq!(line(2).get(Locale::En), "2 hours");
        assert_eq!(line(1).get(Locale::Es), "1 hora");
        assert_eq!(line(0).get(Locale::Es), "0 horas");
    }

    /// Track names and error details are not templates.
    #[test]
    fn a_value_is_copied_as_it_is() {
        let name = r#"{count} "Río" {deck}\n"#;
        let line = say::TransferListGone { name }.say();
        assert_eq!(line.get(Locale::En), format!("NO LONGER IN {name}"));
        assert_eq!(line.get(Locale::Es), format!("YA NO ESTÁ EN {name}"));
        // A value in another language's words, and a data name beside it.
        let line = say::ControlForDeck {
            deck: name,
            name: TextKey::ControlPartCuePoint,
        }
        .say();
        assert_eq!(line.en(), format!("Deck {name} cue point"));
        assert_eq!(line.get(Locale::Es), format!("Deck {name}: punto de Cue"));
    }

    #[test]
    fn texts_join_in_every_language() {
        let parts = [TextKey::CommonCancel.say(), "MIC {1}".into()];
        let line = Text::join(&parts, " · ");
        for locale in Locale::ALL {
            let cancel = TextKey::CommonCancel.text(locale);
            assert_eq!(line.get(locale), format!("{cancel} · MIC {{1}}"));
        }
    }
}
