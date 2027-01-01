//! Application display text in the selected language.

use crate::tooltips::Locale;

macro_rules! catalog {
    ($($key:ident => ($en:literal, $es:literal),)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum TextKey {
            $($key,)+
        }

        impl TextKey {
            pub const ALL: &'static [Self] = &[$(Self::$key,)+];

            pub const fn text(self, locale: Locale) -> &'static str {
                match (self, locale) {
                    $((Self::$key, Locale::En) => $en,
                    (Self::$key, Locale::Es) => $es,)+
                }
            }
        }
    };
}

impl TextKey {
    /// Insert numbered values into a translated sentence. Values are copied as-is.
    pub fn with(self, locale: Locale, values: &[&str]) -> String {
        let template = self.text(locale);
        let mut parts = template.split('{');
        let mut line = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            let (index, suffix) = part.split_once('}').expect("catalog placeholder");
            let index: usize = index.parse().expect("catalog placeholder index");
            line.push_str(values[index]);
            line.push_str(suffix);
        }
        line
    }
}

catalog! {
    UsbEngineTrial => ("Engine DJ is a test. No player has confirmed it yet. Try it before a gig.", "Engine DJ está en pruebas. Aún no se ha comprobado con ningún reproductor. Pruébalo antes de actuar."),
    UsbEngineOtherLibrary => ("Engine DJ left out: the drive has an Engine Library that SLKTR did not create.", "Sin Engine DJ: la unidad tiene una biblioteca Engine Library que SLKTR no creó."),
    UsbEngineInUse => ("Engine DJ left out: another program may be using the library.", "Sin Engine DJ: puede que otro programa esté usando la biblioteca."),
    UsbEngineUnreadable => ("Engine DJ left out: SLKTR could not verify the library on the drive.", "Sin Engine DJ: SLKTR no pudo verificar la biblioteca de la unidad."),
}
