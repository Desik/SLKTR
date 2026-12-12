//! Matte hardware visual tokens: sharp faceplates, recessed wells, crisp
//! silkscreen type and backlit LED accents. Four swappable palettes, no
//! gradients and no shadows; corners stay at [`HARDWARE_RADIUS`].

use crate::preset::Theme;
use rune::{Color, El, TextStyle, col, el, row, text};

/// Corner radius ceiling for every panel, well and control on the rack.
pub(crate) const HARDWARE_RADIUS: f32 = 2.0;

// ── Typography scale ────────────────────────────────────────────────────────
// One silkscreen tier per role. Every 10 pt readout is a first-class size, not a
// fallback: the palette keeps `muted`/`dim` bright enough to read at that size.

/// Faceplate and drawer titles.
pub(crate) const TYPE_PANEL_TITLE: f32 = 13.5;
/// Rack section headers.
pub(crate) const TYPE_SECTION_TITLE: f32 = 12.5;
/// Standard chip and momentary labels.
pub(crate) const TYPE_BUTTON: f32 = 11.5;
/// Dense rows and small hardware buttons.
pub(crate) const TYPE_BUTTON_SMALL: f32 = 11.0;
/// Knob silkscreen captions.
pub(crate) const TYPE_KNOB: f32 = 10.5;
/// Knob value readouts.
pub(crate) const TYPE_VALUE: f32 = 10.0;
/// Secondary hints, counts and statuses beside a title.
pub(crate) const TYPE_META: f32 = 10.0;
/// Wordmark.
pub(crate) const TYPE_BRAND: f32 = 18.0;
/// Deck identity line.
pub(crate) const TYPE_DECK: f32 = 14.5;
/// Track name beside or below the deck identity.
pub(crate) const TYPE_TRACK: f32 = 12.5;
/// Transport time readouts.
pub(crate) const TYPE_TIME: f32 = 11.0;
/// Footer hints and utility text.
pub(crate) const TYPE_FOOTER: f32 = 10.0;

// ── Typographic layout ──────────────────────────────────────────────────────

/// Global header band height.
pub(crate) const HEADER_H: f32 = 54.0;
/// Global footer band height.
pub(crate) const FOOTER_H: f32 = 30.0;
/// Standard control height.
pub(crate) const CONTROL_H: f32 = 28.0;
/// Dense control height.
pub(crate) const CONTROL_H_SMALL: f32 = 24.0;
/// One row in a hardware dropdown.
pub(crate) const DROPDOWN_ROW_H: f32 = 28.0;
/// Dropdown surface inset around its rows.
pub(crate) const DROPDOWN_PAD: f32 = 4.0;
/// Upper bound on visible dropdown rows before the list scrolls.
pub(crate) const DROPDOWN_MAX_ROWS: usize = 6;

/// Linear-sRGB colour, decoded from the sRGB hex noted above each constant.
const fn lin(r: f32, g: f32, b: f32) -> Color {
    Color { r, g, b, a: 1.0 }
}

/// `#121316` — matte charcoal faceplate.
pub(crate) const BG: Color = lin(0.006_049, 0.006_512, 0.008_023);
/// `#0C0D10` — sub-panel plate.
pub(crate) const PANEL: Color = lin(0.003_677, 0.004_025, 0.005_182);
/// `#181A20` — raised sub-panel / control face.
pub(crate) const PANEL_HI: Color = lin(0.009_134, 0.010_330, 0.014_444);
/// `#060608` — deep recessed well.
pub(crate) const WELL: Color = lin(0.001_821, 0.001_821, 0.002_428);
/// `#2A2D35` — crisp 1 px silkscreen rule.
pub(crate) const LINE: Color = lin(0.023_153, 0.026_241, 0.035_601);
/// `#20232B` — lifted control face while hovered.
const CONTROL_HOVER: Color = lin(0.014_444, 0.016_807, 0.024_158);
/// `#3A3F4A` — brighter hover hairline on controls.
const CONTROL_HOVER_LINE: Color = lin(0.042_311, 0.049_707, 0.068_478);
/// `#E8EAEE` — white silkscreen ink.
pub(crate) const INK: Color = lin(0.806_952, 0.822_786, 0.854_993);
/// `#AEB4BF` — secondary silkscreen grey, readable at 10 pt.
pub(crate) const MUTED: Color = lin(0.423_268, 0.456_411, 0.520_996);
/// `#737A86` — unlit silkscreen / inactive hardware, still legible at 10 pt.
pub(crate) const DIM: Color = lin(0.171_441, 0.194_618, 0.238_398);
/// `#3FE0B0` — backlit green LED.
pub(crate) const GREEN: Color = lin(0.049_707, 0.745_404, 0.434_154);
/// `#FF4F47` — clipping / record LED.
pub(crate) const RED: Color = lin(1.000_000, 0.078_187, 0.063_010);
/// `#FFC24D` — amber silkscreen and lamp.
pub(crate) const AMBER: Color = lin(1.000_000, 0.539_479, 0.074_214);
/// `#B08CFF` — violet auxiliary LED.
pub(crate) const VIOLET: Color = lin(0.434_154, 0.262_251, 1.000_000);
/// `#5CC8FF` — cyan silkscreen and indicator.
pub(crate) const BLUE: Color = lin(0.107_023, 0.577_580, 1.000_000);
/// `#40E8FF` — learn-mode cue LED.
pub(crate) const LEARN: Color = lin(0.051_269, 0.806_952, 1.000_000);
/// `#3FE0B0` — deck A accent, green/cyan.
pub(crate) const DECK_A: Color = lin(0.049_707, 0.745_404, 0.434_154);
/// `#63B7FF` — deck B accent, icy blue.
pub(crate) const DECK_B: Color = lin(0.124_772, 0.473_531, 1.000_000);

/// Band LEDs, matte: bright red, yellow, green and blue.
pub(crate) const BAND_COLORS: [Color; 4] = [
    // `#FF5C5C` — SUB red
    lin(1.000_000, 0.107_023, 0.107_023),
    // `#FFD84D` — BASS yellow
    lin(1.000_000, 0.686_685, 0.074_214),
    // `#59F28B` — MIDS green
    lin(0.099_899, 0.887_923, 0.258_183),
    // `#4FB3FF` — TOPS blue
    lin(0.078_187, 0.450_786, 1.000_000),
];

/// The colour vocabulary of one hardware faceplate.
pub(crate) struct Palette {
    pub bg: Color,
    pub panel: Color,
    pub panel_hi: Color,
    pub control_hover: Color,
    pub control_hover_line: Color,
    pub well: Color,
    pub line: Color,
    pub ink: Color,
    pub muted: Color,
    pub dim: Color,
    pub green: Color,
    pub red: Color,
    pub amber: Color,
    pub violet: Color,
    pub blue: Color,
    pub learn: Color,
    pub deck_a: Color,
    pub deck_b: Color,
    pub band_colors: [Color; 4],
}

/// Matte charcoal studio hardware — the default faceplate.
static MATTE: Palette = Palette {
    bg: BG,
    panel: PANEL,
    panel_hi: PANEL_HI,
    control_hover: CONTROL_HOVER,
    control_hover_line: CONTROL_HOVER_LINE,
    well: WELL,
    line: LINE,
    ink: INK,
    muted: MUTED,
    dim: DIM,
    green: GREEN,
    red: RED,
    amber: AMBER,
    violet: VIOLET,
    blue: BLUE,
    learn: LEARN,
    deck_a: DECK_A,
    deck_b: DECK_B,
    band_colors: BAND_COLORS,
};

/// Bright pitch-black sound-system hardware with a strict red/yellow/green vocabulary.
static RASTA: Palette = Palette {
    // `#070709` — true pitch-black faceplate.
    bg: lin(0.002_125, 0.002_125, 0.002_732),
    // `#0E0F11` — sub-panel plate.
    panel: lin(0.004_391, 0.004_777, 0.005_605),
    // `#151311` — warm raised sub-panel / control face.
    panel_hi: lin(0.007_499, 0.006_512, 0.005_605),
    // `#1E1B17` — lifted warm control face on hover.
    control_hover: lin(0.012_983, 0.010_960, 0.008_568),
    // `#3E382F` — brighter warm hover hairline.
    control_hover_line: lin(0.048_172, 0.039_546, 0.028_426),
    // `#030304` — deep recessed well.
    well: lin(0.000_911, 0.000_911, 0.001_214),
    // `#2E2B27` — warm charcoal 1 px silkscreen rule.
    line: lin(0.027_321, 0.024_158, 0.020_289),
    // `#EDE8DC` — bone-white silkscreen ink.
    ink: lin(0.846_873, 0.806_952, 0.715_694),
    // `#C2BAAB` — warm secondary silkscreen, readable at 10 pt.
    muted: lin(0.539_479, 0.491_021, 0.407_240),
    // `#827A6E` — unlit silkscreen / inactive hardware, still legible at 10 pt.
    dim: lin(0.223_228, 0.194_618, 0.155_926),
    // `#A6FF4D` — bright lime-green Tape Echo / play LED.
    green: lin(0.381_326, 1.000_000, 0.074_214),
    // `#FF2E2E` — bright crimson kill / clip / record / siren LED.
    red: lin(1.000_000, 0.027_321, 0.027_321),
    // `#FF6B2C` — red-orange Dub Filter shade.
    amber: lin(1.000_000, 0.147_027, 0.025_187),
    // `#FFB81F` — warm gold Reverb shade.
    violet: lin(1.000_000, 0.479_320, 0.013_702),
    // `#FFD426` — vivid yellow auxiliary shade.
    blue: lin(1.000_000, 0.658_375, 0.019_382),
    // `#FFF3A1` — high-contrast pale-yellow learn cue.
    learn: lin(1.000_000, 0.896_269, 0.356_400),
    // `#22E55E` — deck A bright roots green.
    deck_a: lin(0.015_996, 0.783_538, 0.111_932),
    // `#FFC41F` — deck B vivid gold.
    deck_b: lin(1.000_000, 0.552_011, 0.013_702),
    // Band LEDs: bright crimson, rich amber-gold, vivid yellow, bright roots green.
    band_colors: [
        lin(1.000_000, 0.027_321, 0.027_321),
        lin(1.000_000, 0.341_914, 0.010_960),
        lin(1.000_000, 0.658_375, 0.019_382),
        lin(0.015_996, 0.783_538, 0.111_932),
    ],
};

/// Warm anodized-steel preamp with tungsten lamp glow and cream silkscreen.
static PREAMP: Palette = Palette {
    // `#161412` — warm dark anodized steel faceplate.
    bg: lin(0.008_023, 0.006_995, 0.006_049),
    // `#1C1916` — sub-panel plate.
    panel: lin(0.011_612, 0.009_721, 0.008_023),
    // `#262119` — raised sub-panel / control face.
    panel_hi: lin(0.019_382, 0.015_209, 0.009_721),
    // `#322B21` — lifted anodized control face on hover.
    control_hover: lin(0.031_896, 0.024_158, 0.015_209),
    // `#4B4234` — brighter anodized hover hairline.
    control_hover_line: lin(0.070_360, 0.054_480, 0.034_340),
    // `#0B0907` — deep recessed well.
    well: lin(0.003_347, 0.002_732, 0.002_125),
    // `#3B342B` — crisp 1 px silkscreen rule.
    line: lin(0.043_735, 0.034_340, 0.024_158),
    // `#E9DEC8` — muted cream silkscreen ink.
    ink: lin(0.814_847, 0.730_461, 0.577_580),
    // `#CBB99D` — secondary silkscreen buff, readable at 10 pt.
    muted: lin(0.597_202, 0.485_150, 0.337_164),
    // `#8C7D63` — unlit silkscreen / inactive hardware, still legible at 10 pt.
    dim: lin(0.262_251, 0.205_079, 0.124_772),
    // `#8FAE6A` — subdued tube green LED.
    green: lin(0.274_677, 0.423_268, 0.144_128),
    // `#E0533D` — tungsten record LED.
    red: lin(0.745_404, 0.086_500, 0.046_665),
    // `#F0A93B` — warm amber lamp.
    amber: lin(0.871_367, 0.396_755, 0.043_735),
    // `#C77D3A` — warm copper Reverb / Spring accent.
    violet: lin(0.571_125, 0.205_079, 0.042_311),
    // `#B47A45` — warm bronze auxiliary indicator.
    blue: lin(0.456_411, 0.194_618, 0.059_511),
    // `#FF9F45` — learn-mode cue LED.
    learn: lin(1.000_000, 0.346_704, 0.059_511),
    // `#F0A93B` — deck A accent, tungsten amber.
    deck_a: lin(0.871_367, 0.396_755, 0.043_735),
    // `#E8732E` — deck B accent, warm orange.
    deck_b: lin(0.806_952, 0.171_441, 0.027_321),
    // Band LEDs: warm amber, tungsten, gold, orange.
    band_colors: [
        lin(0.871_367, 0.396_755, 0.043_735),
        lin(1.000_000, 0.577_580, 0.171_441),
        lin(0.693_872, 0.381_326, 0.045_186),
        lin(0.806_952, 0.171_441, 0.027_321),
    ],
};

/// Aged 1970s Rasta hardware: warm anodized steel with red/yellow/green only.
static VINTAGE_RASTA: Palette = Palette {
    // `#171411` — warm dark anodized steel faceplate.
    bg: lin(0.008_568, 0.006_995, 0.005_605),
    // `#201C18` — sub-panel plate.
    panel: lin(0.014_444, 0.011_612, 0.009_134),
    // `#2A241E` — raised sub-panel / control face.
    panel_hi: lin(0.023_153, 0.017_642, 0.012_983),
    // `#352E26` — lifted aged-steel control face on hover.
    control_hover: lin(0.035_601, 0.027_321, 0.019_382),
    // `#4C4236` — brighter aged-steel hover hairline.
    control_hover_line: lin(0.072_272, 0.054_480, 0.036_889),
    // `#0C0A08` — deep recessed well.
    well: lin(0.003_677, 0.003_035, 0.002_428),
    // `#3A3229` — warm bronze-gray 1 px hairline.
    line: lin(0.042_311, 0.031_896, 0.022_174),
    // `#EAE0CE` — cream silkscreen ink.
    ink: lin(0.822_786, 0.745_404, 0.617_207),
    // `#C4B7A1` — secondary silkscreen buff, readable at 10 pt.
    muted: lin(0.552_011, 0.473_531, 0.356_400),
    // `#8A7D69` — unlit silkscreen / inactive hardware, still legible at 10 pt.
    dim: lin(0.254_152, 0.205_079, 0.141_263),
    // `#7FB36A` — light sage-green Tape Echo / play LED.
    green: lin(0.212_231, 0.450_786, 0.144_128),
    // `#D94A36` — vermilion kill / clip / record LED.
    red: lin(0.693_872, 0.068_478, 0.036_889),
    // `#B95A38` — rust-red Dub Filter shade.
    amber: lin(0.485_150, 0.102_242, 0.039_546),
    // `#D9A244` — warm ochre Reverb / Spring shade.
    violet: lin(0.693_872, 0.361_307, 0.057_805),
    // `#6F9F5E` — aged sage-green auxiliary indicator.
    blue: lin(0.158_961, 0.346_704, 0.111_932),
    // `#F7DF9C` — warm cream-gold learn cue.
    learn: lin(0.930_111, 0.737_910, 0.332_452),
    // `#4CB35A` — deck A analog phosphor green.
    deck_a: lin(0.072_272, 0.450_786, 0.102_242),
    // `#E8AE38` — deck B tungsten gold.
    deck_b: lin(0.806_952, 0.423_268, 0.039_546),
    // Band LEDs: bakelite red, burnt ochre, tungsten gold, phosphor green.
    band_colors: [
        lin(0.737_910, 0.057_805, 0.035_601),
        lin(0.693_872, 0.223_228, 0.024_158),
        lin(0.806_952, 0.423_268, 0.039_546),
        lin(0.072_272, 0.450_786, 0.102_242),
    ],
};

/// Returns the active hardware palette.
pub(crate) fn palette(theme: Theme) -> &'static Palette {
    match theme {
        Theme::Matte => &MATTE,
        Theme::Rasta => &RASTA,
        Theme::Preamp => &PREAMP,
        Theme::VintageRasta => &VINTAGE_RASTA,
    }
}

pub(crate) fn label(value: &str, size: f32, weight: f32, color: Color) -> El {
    text(value.to_owned())
        .font(TextStyle::new(size, weight))
        .color(color)
}

pub(crate) fn mono(value: String, size: f32, weight: f32, color: Color) -> El {
    text(value)
        .font(TextStyle::new(size, weight).mono().features("'tnum' 1"))
        .color(color)
}

/// A flat sub-panel: sharp corners, a single hairline border and no shadow.
pub(crate) fn panel_col(p: &Palette) -> El {
    col()
        .fill(p.panel)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .padding(14.0)
}

/// Silkscreen section header: title left, hint right.
pub(crate) fn section_title(p: &Palette, title: &str, hint: &str) -> El {
    row()
        .w_full()
        .justify_between()
        .items_center()
        .child(label(title, TYPE_SECTION_TITLE, 750.0, p.ink))
        .child(label(hint, TYPE_META, 600.0, p.muted))
}

/// A single-pixel silkscreen rule.
pub(crate) fn divider(p: &Palette) -> El {
    el().h(1.0).w_full().fill(p.line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typography_tiers_descend_by_role() {
        let tiers = [
            TYPE_BRAND,
            TYPE_DECK,
            TYPE_PANEL_TITLE,
            TYPE_SECTION_TITLE,
            TYPE_BUTTON,
            TYPE_BUTTON_SMALL,
            TYPE_KNOB,
            TYPE_VALUE,
        ];
        assert!(tiers.windows(2).all(|pair| pair[0] >= pair[1]));
        let meta = [TYPE_VALUE, TYPE_META, TYPE_FOOTER];
        assert!(
            meta.iter()
                .all(|&size| (size - TYPE_VALUE).abs() < f32::EPSILON)
        );
    }

    #[test]
    fn hover_surfaces_are_lifted_in_every_theme() {
        fn luma(c: Color) -> f32 {
            c.r * 0.2126 + c.g * 0.7152 + c.b * 0.0722
        }
        for theme in Theme::ALL {
            let p = palette(theme);
            assert!(
                luma(p.control_hover) > luma(p.panel_hi),
                "{theme:?} hover face must sit above panel_hi"
            );
            assert!(
                luma(p.control_hover_line) > luma(p.line),
                "{theme:?} hover hairline must sit above line"
            );
        }
    }

    #[test]
    fn warm_skins_never_expose_blue_or_violet_accents() {
        for theme in [Theme::Rasta, Theme::Preamp, Theme::VintageRasta] {
            let p = palette(theme);
            let accents = [
                ("green", p.green),
                ("red", p.red),
                ("amber", p.amber),
                ("violet", p.violet),
                ("blue", p.blue),
                ("learn", p.learn),
                ("deck_a", p.deck_a),
                ("deck_b", p.deck_b),
                ("band_0", p.band_colors[0]),
                ("band_1", p.band_colors[1]),
                ("band_2", p.band_colors[2]),
                ("band_3", p.band_colors[3]),
            ];
            for (name, color) in accents {
                assert!(
                    color.b <= color.r.max(color.g) + 1.0e-6,
                    "{theme:?} {name} must stay warm with zero blue/purple bleed"
                );
            }
        }
    }
}
