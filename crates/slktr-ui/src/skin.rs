//! JSON skin files: the versioned schema, `#RRGGBB` parsing and the four embedded built-ins.
//!
//! Every loader that can fail on user input either returns a [`SkinError`] or falls back to the
//! static Matte palette and hands the error back for Diagnostics.

use std::fmt;
use std::path::{Path, PathBuf};

use rune::Color;
use serde::{Deserialize, Serialize};

use crate::theme::{MATTE, Palette, ThemeId};

/// The only skin schema version this build reads.
pub const SKIN_SCHEMA_VERSION: u32 = 1;

/// One skin file as written on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkinFile {
    pub schema_version: u32,
    /// Canonical slug, such as `matte`, or a user slug.
    pub id: String,
    /// Display name.
    pub name: String,
    pub colors: SkinColors,
}

/// The `#RRGGBB` colour strings of one skin. Optional entries are derived from the core colours.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkinColors {
    pub bg: String,
    pub panel: String,
    pub panel_hi: String,
    pub control_hover: String,
    pub control_hover_line: String,
    pub well: String,
    pub line: String,
    pub ink: String,
    pub muted: String,
    pub dim: String,
    pub green: String,
    pub red: String,
    pub amber: String,
    pub violet: String,
    pub blue: String,
    pub learn: String,
    pub deck_a: String,
    pub deck_b: String,
    pub slot_accents: [String; 4],
    pub band_colors: [String; 4],
    /// Waveform layer colours; defaults to `band_colors`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<[String; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_menu: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_tooltip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_tooltip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_ring: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_ok: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_warn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_conflict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dvs_meter_well: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dvs_meter_unlit: Option<String>,
}

/// Why a skin could not be loaded.
#[derive(Debug)]
pub enum SkinError {
    /// The file could not be read.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The text is not JSON, or does not match the schema.
    Json(serde_json::Error),
    UnsupportedSchemaVersion(u32),
    EmptyId,
    /// The value is not a `#RRGGBB` colour.
    InvalidHex(String),
}

impl fmt::Display for SkinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(f, "could not read skin {}: {source}", path.display())
            }
            Self::Json(error) => write!(f, "invalid skin JSON: {error}"),
            Self::UnsupportedSchemaVersion(version) => write!(
                f,
                "unsupported skin schema_version {version} (expected {SKIN_SCHEMA_VERSION})"
            ),
            Self::EmptyId => f.write_str("skin id is empty"),
            Self::InvalidHex(value) => {
                write!(f, "invalid skin colour {value:?} (expected #RRGGBB)")
            }
        }
    }
}

impl std::error::Error for SkinError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Json(error) => Some(error),
            Self::UnsupportedSchemaVersion(_) | Self::EmptyId | Self::InvalidHex(_) => None,
        }
    }
}

/// sRGB transfer function for one 8-bit channel.
fn srgb_to_linear(channel: u8) -> f32 {
    let c = f32::from(channel) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Parses an sRGB `#RRGGBB` string into an opaque linear-sRGB [`Color`].
pub fn parse_hex_color(value: &str) -> Result<Color, SkinError> {
    let invalid = || SkinError::InvalidHex(value.to_owned());
    let digits = value.strip_prefix('#').ok_or_else(invalid)?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let rgb = u32::from_str_radix(digits, 16).map_err(|_| invalid())?;
    let [_, r, g, b] = rgb.to_be_bytes();
    Ok(Color {
        r: srgb_to_linear(r),
        g: srgb_to_linear(g),
        b: srgb_to_linear(b),
        a: 1.0,
    })
}

fn parse_four(values: &[String; 4]) -> Result<[Color; 4], SkinError> {
    Ok([
        parse_hex_color(&values[0])?,
        parse_hex_color(&values[1])?,
        parse_hex_color(&values[2])?,
        parse_hex_color(&values[3])?,
    ])
}

fn parse_or(value: Option<&String>, fallback: Color) -> Result<Color, SkinError> {
    value.map_or(Ok(fallback), |hex| parse_hex_color(hex))
}

impl SkinFile {
    /// Validates the file and builds its palette, deriving any omitted optional colour.
    pub fn to_palette(&self) -> Result<Palette, SkinError> {
        if self.schema_version != SKIN_SCHEMA_VERSION {
            return Err(SkinError::UnsupportedSchemaVersion(self.schema_version));
        }
        if self.id.trim().is_empty() {
            return Err(SkinError::EmptyId);
        }
        let c = &self.colors;
        let panel_hi = parse_hex_color(&c.panel_hi)?;
        let control_hover_line = parse_hex_color(&c.control_hover_line)?;
        let well = parse_hex_color(&c.well)?;
        let line = parse_hex_color(&c.line)?;
        let green = parse_hex_color(&c.green)?;
        let red = parse_hex_color(&c.red)?;
        let amber = parse_hex_color(&c.amber)?;
        let learn = parse_hex_color(&c.learn)?;
        let band_colors = parse_four(&c.band_colors)?;
        // Status hues must keep their meaning on every skin, so their defaults come from Matte
        // and not from accents that a skin is free to recolour.
        Ok(Palette {
            bg: parse_hex_color(&c.bg)?,
            panel: parse_hex_color(&c.panel)?,
            panel_hi,
            control_hover: parse_hex_color(&c.control_hover)?,
            control_hover_line,
            well,
            line,
            ink: parse_hex_color(&c.ink)?,
            muted: parse_hex_color(&c.muted)?,
            dim: parse_hex_color(&c.dim)?,
            green,
            red,
            amber,
            violet: parse_hex_color(&c.violet)?,
            blue: parse_hex_color(&c.blue)?,
            learn,
            deck_a: parse_hex_color(&c.deck_a)?,
            deck_b: parse_hex_color(&c.deck_b)?,
            slot_accents: parse_four(&c.slot_accents)?,
            band_colors,
            layers: c.layers.as_ref().map_or(Ok(band_colors), parse_four)?,
            surface_menu: parse_or(c.surface_menu.as_ref(), panel_hi)?,
            surface_tooltip: parse_or(c.surface_tooltip.as_ref(), well)?,
            border_tooltip: parse_or(c.border_tooltip.as_ref(), control_hover_line)?,
            focus_ring: parse_or(c.focus_ring.as_ref(), learn)?,
            status_ok: parse_or(c.status_ok.as_ref(), MATTE.status_ok)?,
            status_warn: parse_or(c.status_warn.as_ref(), MATTE.status_warn)?,
            status_error: parse_or(c.status_error.as_ref(), MATTE.status_error)?,
            status_conflict: parse_or(c.status_conflict.as_ref(), MATTE.status_conflict)?,
            dvs_meter_well: parse_or(c.dvs_meter_well.as_ref(), well)?,
            dvs_meter_unlit: parse_or(c.dvs_meter_unlit.as_ref(), line)?,
        })
    }
}

/// The embedded JSON source of one built-in skin.
pub const fn builtin_skin_json(theme: ThemeId) -> &'static str {
    match theme {
        ThemeId::Matte => include_str!("../skins/matte.json"),
        ThemeId::Reggae => include_str!("../skins/reggae.json"),
        ThemeId::Preamp => include_str!("../skins/preamp.json"),
        ThemeId::Roots => include_str!("../skins/roots.json"),
    }
}

/// Parses one built-in skin. The embedded files are covered by tests; should one ever be broken,
/// this returns the Matte palette.
pub fn load_builtin_skin(theme: ThemeId) -> Palette {
    load_skin_str_or_matte(builtin_skin_json(theme)).0
}

/// Parses and validates a skin from JSON text.
pub fn load_skin_str(json: &str) -> Result<(SkinFile, Palette), SkinError> {
    // Windows editors often save a byte order mark, which JSON does not allow.
    let json = json.strip_prefix('\u{feff}').unwrap_or(json);
    let skin: SkinFile = serde_json::from_str(json).map_err(SkinError::Json)?;
    let palette = skin.to_palette()?;
    Ok((skin, palette))
}

/// Like [`load_skin_str`], falling back to Matte and returning the reason.
pub fn load_skin_str_or_matte(json: &str) -> (Palette, Option<SkinError>) {
    or_matte(load_skin_str(json))
}

/// Reads, parses and validates a skin file.
pub fn load_skin_file(path: &Path) -> Result<(SkinFile, Palette), SkinError> {
    let json = std::fs::read_to_string(path).map_err(|source| SkinError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    load_skin_str(&json)
}

/// Like [`load_skin_file`], falling back to Matte and returning the reason.
pub fn load_skin_file_or_matte(path: &Path) -> (Palette, Option<SkinError>) {
    or_matte(load_skin_file(path))
}

fn or_matte(loaded: Result<(SkinFile, Palette), SkinError>) -> (Palette, Option<SkinError>) {
    match loaded {
        Ok((_, palette)) => (palette, None),
        Err(error) => (MATTE, Some(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::palette;

    /// Every colour of a palette with its field name.
    fn swatches(p: &Palette) -> Vec<(&'static str, Color)> {
        let mut all = vec![
            ("bg", p.bg),
            ("panel", p.panel),
            ("panel_hi", p.panel_hi),
            ("control_hover", p.control_hover),
            ("control_hover_line", p.control_hover_line),
            ("well", p.well),
            ("line", p.line),
            ("ink", p.ink),
            ("muted", p.muted),
            ("dim", p.dim),
            ("green", p.green),
            ("red", p.red),
            ("amber", p.amber),
            ("violet", p.violet),
            ("blue", p.blue),
            ("learn", p.learn),
            ("deck_a", p.deck_a),
            ("deck_b", p.deck_b),
            ("surface_menu", p.surface_menu),
            ("surface_tooltip", p.surface_tooltip),
            ("border_tooltip", p.border_tooltip),
            ("focus_ring", p.focus_ring),
            ("status_ok", p.status_ok),
            ("status_warn", p.status_warn),
            ("status_error", p.status_error),
            ("status_conflict", p.status_conflict),
            ("dvs_meter_well", p.dvs_meter_well),
            ("dvs_meter_unlit", p.dvs_meter_unlit),
        ];
        all.extend(p.slot_accents.map(|c| ("slot_accents", c)));
        all.extend(p.band_colors.map(|c| ("band_colors", c)));
        all.extend(p.layers.map(|c| ("layers", c)));
        all
    }

    fn close(a: Color, b: Color) -> bool {
        // The static constants are rounded to six decimals.
        [a.r - b.r, a.g - b.g, a.b - b.b, a.a - b.a]
            .iter()
            .all(|d| d.abs() < 2.0e-5)
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (la, lb) = (a.luminance(), b.luminance());
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    fn builtin(theme: ThemeId) -> Palette {
        load_skin_str(builtin_skin_json(theme))
            .unwrap_or_else(|error| panic!("{}: {error}", theme.name()))
            .1
    }

    fn matte_file() -> SkinFile {
        load_skin_str(builtin_skin_json(ThemeId::Matte))
            .expect("built-in Matte")
            .0
    }

    #[test]
    fn builtin_skins_match_palettes_and_keep_contrast_floors() {
        {
            // Builtin skins match the static palettes.
            for theme in ThemeId::ALL {
                let (file, loaded) =
                    load_skin_str(builtin_skin_json(theme)).expect("built-in skin");
                assert_eq!(file.id, theme.name().to_ascii_lowercase());
                assert_eq!(file.name, theme.name().to_ascii_uppercase());
                for ((name, a), (_, b)) in
                    swatches(&loaded).into_iter().zip(swatches(palette(theme)))
                {
                    assert!(
                        close(a, b),
                        "{}: {name} differs: {a:?} vs {b:?}",
                        theme.name()
                    );
                }
                assert!(close(load_builtin_skin(theme).bg, palette(theme).bg));
            }
        }
        {
            // Builtin skins keep luminance and contrast floors.
            for theme in ThemeId::ALL {
                let p = builtin(theme);
                let name = theme.name();
                assert!(p.well.luminance() < p.bg.luminance(), "{name}: well vs bg");
                assert!(
                    p.well.luminance() < p.panel.luminance(),
                    "{name}: well vs panel"
                );
                assert!(
                    p.dvs_meter_well.luminance() < p.panel.luminance(),
                    "{name}: meter well vs panel"
                );
                assert!(
                    p.dvs_meter_unlit.luminance() > p.dvs_meter_well.luminance(),
                    "{name}: unlit bar vs meter well"
                );
                assert!(
                    p.panel.luminance() < p.panel_hi.luminance(),
                    "{name}: panel_hi step"
                );
                assert!(
                    p.dim.luminance() < p.muted.luminance()
                        && p.muted.luminance() < p.ink.luminance(),
                    "{name}: expected dim < muted < ink"
                );
                for (text, color) in [("ink", p.ink), ("muted", p.muted), ("dim", p.dim)] {
                    assert!(contrast(color, p.panel_hi) >= 4.5, "{name}: {text}");
                }
                for (surface_name, surface) in [
                    ("panel", p.panel),
                    ("panel_hi", p.panel_hi),
                    ("surface_menu", p.surface_menu),
                    ("surface_tooltip", p.surface_tooltip),
                ] {
                    for (status, color) in [
                        ("status_ok", p.status_ok),
                        ("status_warn", p.status_warn),
                        ("status_error", p.status_error),
                        ("status_conflict", p.status_conflict),
                        ("focus_ring", p.focus_ring),
                    ] {
                        assert!(
                            contrast(color, surface) >= 4.0,
                            "{name}: {status} on {surface_name} is {:.3}",
                            contrast(color, surface)
                        );
                    }
                    assert!(
                        contrast(p.ink, surface) >= 4.5,
                        "{name}: ink on {surface_name}"
                    );
                }
                assert!(p.status_ok.g > p.status_ok.r && p.status_ok.g > p.status_ok.b);
                assert!(p.status_warn.r > p.status_warn.g && p.status_warn.g > p.status_warn.b);
                assert!(p.status_error.r > 2.0 * p.status_error.g);
                assert!(p.status_conflict.r > 2.0 * p.status_conflict.g);
            }
        }
    }

    #[test]
    fn user_skins_parse_strictly_derive_optionals_and_fall_back() {
        {
            // Hex parsing accepts only six digit colours.
            let white = parse_hex_color("#FFffFF").expect("mixed case");
            assert!(close(white, Color::WHITE));
            for bad in [
                "", "#", "121316", "#12131", "#1213160", "#12131G", "#+12131", "#ééé",
            ] {
                assert!(
                    matches!(parse_hex_color(bad), Err(SkinError::InvalidHex(_))),
                    "{bad:?}"
                );
            }
        }
        {
            // Broken skins fall back to matte with a structured error.
            let error = assert_matte_fallback(load_skin_str_or_matte("{ not json"));
            assert!(matches!(error, SkinError::Json(_)), "{error}");

            let error = load_edited(|f| f.schema_version = 2);
            assert!(matches!(error, SkinError::UnsupportedSchemaVersion(2)));

            let error = load_edited(|f| f.id = "  ".to_owned());
            assert!(matches!(error, SkinError::EmptyId));

            let error = load_edited(|f| f.colors.band_colors[2] = "green".to_owned());
            assert!(matches!(error, SkinError::InvalidHex(value) if value == "green"));

            let missing = Path::new("definitely-missing-skin-directory/skin.json");
            let error = assert_matte_fallback(load_skin_file_or_matte(missing));
            assert!(matches!(error, SkinError::Io { .. }), "{error}");
        }
        {
            // Omitted optional colours are derived.
            let mut file = load_skin_str(builtin_skin_json(ThemeId::Roots))
                .expect("built-in Roots")
                .0;
            let c = &mut file.colors;
            c.layers = None;
            c.surface_menu = None;
            c.surface_tooltip = None;
            c.border_tooltip = None;
            c.focus_ring = None;
            c.status_ok = None;
            c.status_warn = None;
            c.status_error = None;
            c.status_conflict = None;
            c.dvs_meter_well = None;
            c.dvs_meter_unlit = None;
            let json = serde_json::to_string(&file).expect("serialise skin");
            assert!(!json.contains("status_ok"));

            let (_, p) = load_skin_str(&format!("\u{feff}{json}")).expect("minimal skin");
            assert_eq!(p.layers, p.band_colors);
            assert_eq!(p.surface_menu, p.panel_hi);
            assert_eq!(p.surface_tooltip, p.well);
            assert_eq!(p.border_tooltip, p.control_hover_line);
            assert_eq!(p.focus_ring, p.learn);
            assert_eq!(p.status_ok, MATTE.status_ok);
            assert_eq!(p.status_warn, MATTE.status_warn);
            assert_eq!(p.status_error, MATTE.status_error);
            assert_eq!(p.status_conflict, MATTE.status_conflict);
            assert_eq!(p.dvs_meter_well, p.well);
            assert_eq!(p.dvs_meter_unlit, p.line);
        }
    }

    fn assert_matte_fallback(result: (Palette, Option<SkinError>)) -> SkinError {
        assert_eq!(result.0.bg, MATTE.bg);
        assert_eq!(result.0.status_ok, MATTE.status_ok);
        result.1.expect("fallback must report why")
    }

    fn load_edited(edit: impl FnOnce(&mut SkinFile)) -> SkinError {
        let mut file = matte_file();
        edit(&mut file);
        let json = serde_json::to_string(&file).expect("serialise skin");
        assert_matte_fallback(load_skin_str_or_matte(&json))
    }
}
