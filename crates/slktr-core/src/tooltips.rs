//! The tooltip of every interactive control. The text is in `locales/*.json`.

use serde::{Deserialize, Serialize};

pub use crate::i18n::TooltipId;

/// How much tooltip text the app shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TooltipMode {
    #[default]
    Detailed,
    Simple,
    Off,
}

impl TooltipMode {
    pub const ALL: [Self; 3] = [Self::Detailed, Self::Simple, Self::Off];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Detailed => "DETAILED",
            Self::Simple => "SIMPLE",
            Self::Off => "OFF",
        }
    }
}

/// Language used by the application. Each one has a file in `locales/`, in the same order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    #[default]
    En,
    Es,
}

impl Locale {
    pub const ALL: [Self; 2] = [Self::En, Self::Es];
    pub const COUNT: usize = Self::ALL.len();

    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Es => "es",
        }
    }
}

impl Serialize for Locale {
    fn serialize<S: serde::Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_str(self.code())
    }
}

/// A language that this version does not know, such as one from a newer SLKTR, becomes English. The
/// other settings in the file stay.
impl<'de> Deserialize<'de> for Locale {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let saved = serde_json::Value::deserialize(from)?;
        Ok(Self::ALL
            .into_iter()
            .find(|locale| saved.as_str() == Some(locale.code()))
            .unwrap_or_default())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooltipSpec {
    pub title: &'static str,
    pub detail: &'static str,
    pub shortcut: Option<&'static str>,
}

/// The tooltip for a control.
pub fn tooltip_for(id: TooltipId, locale: Locale) -> TooltipSpec {
    let (title, detail) = id.keys();
    TooltipSpec {
        title: title.text(locale),
        detail: detail.text(locale),
        shortcut: shortcut(id),
    }
}

/// The key that does the same, when there is one. It is the same in every language.
fn shortcut(id: TooltipId) -> Option<&'static str> {
    use TooltipId as Id;
    Some(match id {
        Id::LayoutSingleDeck => "\\",
        Id::LayoutDualDeck => "\\",
        Id::ThemeToggle => "/",
        Id::MidiLearn => "F6",
        Id::WindowClose => "Alt+F4",
        Id::PresetMenu => "F7",
        Id::SamplerToggle => "F2",
        Id::DeckPlay => "Space (A), K (B)",
        Id::DeckCue => "G (A), J (B); set: A, H",
        Id::DeckNudgeBack => "[ (A), - (B)",
        Id::DeckNudgeForward => "] (A), = (B)",
        Id::DeckBeatJumpBack => "Ctrl+Left (A), Ctrl+Shift+Left (B)",
        Id::DeckBeatJumpForward => "Ctrl+Right (A), Ctrl+Shift+Right (B)",
        Id::DeckAutoLoop => "N (A), Shift+N (B); whole track: L, O",
        Id::DeckInstantDoubles => "Alt+Right (A), Alt+Left (B)",
        Id::DeckHandoff => "F3 (A), F4 (B)",
        Id::DeckLoadTrack => "Enter",
        Id::MixerIsoHigh => "V (A), Shift+V (B); hold to cut",
        Id::MixerIsoMid => "C (A), Shift+C (B); hold to cut",
        Id::MixerIsoMidLow => "X (A), Shift+X (B); hold to cut",
        Id::MixerIsoLow => "Z (A), Shift+Z (B); hold to cut",
        Id::MixerIsoKill => "1-4 (A), 5-8 (B)",
        Id::LibrarySearch => "Ctrl+F",
        Id::LibraryAddFolder => "F8",
        Id::LibraryEnterTarget => "Enter",
        Id::LibraryQueueToggle => "F12",
        Id::LibraryCrateItem => "Up, Down",
        Id::LibraryAnalyze => "F10",
        Id::QueueAutoDjNext => "F5",
        Id::SamplerPad => "Q W E R T Y U I",
        Id::FxAuxPunch => "D (echo), F (reverb)",
        Id::FxDubSirenTrigger => "S",
        Id::FooterRecordToggle => "M",
        Id::FooterRecordMark => "Shift+M",
        Id::FooterStopAll => "Shift+Backspace",
        Id::SettingsClose => "Esc",
        Id::MidiLearnClearBinding => "Backspace",
        Id::MidiLearnExit => "Esc",
        Id::SmartCrateCancel => "Esc",
        Id::ExitModalCancel => "Esc",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_control_has_text_in_every_locale() {
        assert_eq!(TooltipMode::default(), TooltipMode::Detailed);
        assert_eq!(Locale::default(), Locale::En);

        for &id in TooltipId::ALL {
            let (en, es) = (tooltip_for(id, Locale::En), tooltip_for(id, Locale::Es));
            assert_ne!(
                (es.title, es.detail),
                (en.title, en.detail),
                "{id:?} must not silently copy English"
            );
        }
    }

    #[test]
    fn an_unknown_saved_language_becomes_english() {
        for (saved, locale) in [
            (r#""es""#, Locale::Es),
            (r#""en""#, Locale::En),
            (r#""fr""#, Locale::En),
            (r#""ES""#, Locale::En),
            ("null", Locale::En),
            ("7", Locale::En),
        ] {
            assert_eq!(serde_json::from_str::<Locale>(saved).unwrap(), locale);
        }
        assert_eq!(serde_json::to_string(&Locale::Es).unwrap(), r#""es""#);
    }
}
