//! Matte hardware visual tokens: sharp faceplates, recessed wells, crisp
//! silkscreen type and backlit LED accents. Four swappable palettes, no
//! gradients and no shadows; corners stay at [`HARDWARE_RADIUS`].

use rune::{Color, El, TextStyle, col, el, text};

/// The hardware palette identifiers shared by the app and the UI kit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeId {
    #[default]
    Matte,
    Reggae,
    Preamp,
    Roots,
}

impl ThemeId {
    /// Every palette in menu order.
    pub const ALL: [ThemeId; 4] = [
        ThemeId::Matte,
        ThemeId::Reggae,
        ThemeId::Preamp,
        ThemeId::Roots,
    ];

    /// Human-readable palette name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Matte => "Matte",
            Self::Reggae => "Reggae",
            Self::Preamp => "Preamp",
            Self::Roots => "Roots",
        }
    }
}

/// Corner radius ceiling for every panel, well and control on the rack.
pub const HARDWARE_RADIUS: f32 = 2.0;

// ── Typography scale ────────────────────────────────────────────────────────
// One silkscreen tier per role. Every 10 pt readout is a first-class size, not a
// fallback: the palette keeps `muted`/`dim` bright enough to read at that size.

/// Faceplate and drawer titles.
pub const TYPE_PANEL_TITLE: f32 = 13.5;
/// Rack section headers.
pub const TYPE_SECTION_TITLE: f32 = 12.5;
/// Standard chip and momentary labels.
pub const TYPE_BUTTON: f32 = 11.5;
/// Dense rows and small hardware buttons.
pub const TYPE_BUTTON_SMALL: f32 = 11.0;
/// Knob silkscreen captions.
pub const TYPE_KNOB: f32 = 10.5;
/// Knob value readouts.
pub const TYPE_VALUE: f32 = 10.0;
/// Secondary hints, counts and statuses beside a title.
pub const TYPE_META: f32 = 10.0;
/// Wordmark.
pub const TYPE_BRAND: f32 = 18.0;
/// Track name beside or below the deck identity.
pub const TYPE_TRACK: f32 = 12.5;
/// Footer hints and utility text.
pub const TYPE_FOOTER: f32 = 10.0;

// ── Icon size scale ─────────────────────────────────────────────────────────
// Shared icon sizing tokens matching the pixel-aligned grids in `icons.rs`.

/// Micro indicators and compact chevrons.
pub const ICON_XS: f32 = 10.0;
/// Dense transport, sort, menu, and dropdown icons.
pub const ICON_SM: f32 = 12.0;
/// Standard control, window, and sidebar icons.
pub const ICON_MD: f32 = 14.0;
/// Prominent compact keycaps, headphones, and action icons.
pub const ICON_LG: f32 = 16.0;

// ── Typographic layout ──────────────────────────────────────────────────────

/// Global header band height.
pub const HEADER_H: f32 = 34.0;
/// Height of the bottom utility bar, which holds 22 px buttons.
pub const FOOTER_H: f32 = 24.0;
/// Standard control height.
pub const CONTROL_H: f32 = 28.0;
/// Dense control height.
pub const CONTROL_H_SMALL: f32 = 24.0;
/// One row in a hardware dropdown.
pub const DROPDOWN_ROW_H: f32 = 28.0;
/// Dropdown surface inset around its rows.
pub const DROPDOWN_PAD: f32 = 4.0;
/// Upper bound on visible dropdown rows before the list scrolls.
pub const DROPDOWN_MAX_ROWS: usize = 6;

/// Linear-sRGB colour, decoded from the sRGB hex noted above each constant.
const fn lin(r: f32, g: f32, b: f32) -> Color {
    Color { r, g, b, a: 1.0 }
}

/// `#121316` — matte charcoal faceplate.
pub const BG: Color = lin(0.006_049, 0.006_512, 0.008_023);
/// `#0C0D10` — sub-panel plate.
pub const PANEL: Color = lin(0.003_677, 0.004_025, 0.005_182);
/// `#181A20` — raised sub-panel / control face.
pub const PANEL_HI: Color = lin(0.009_134, 0.010_330, 0.014_444);
/// `#060608` — deep recessed well.
pub const WELL: Color = lin(0.001_821, 0.001_821, 0.002_428);
/// `#2A2D35` — crisp 1 px silkscreen rule.
pub const LINE: Color = lin(0.023_153, 0.026_241, 0.035_601);
/// `#20232B` — lifted control face while hovered.
pub const CONTROL_HOVER: Color = lin(0.014_444, 0.016_807, 0.024_158);
/// `#3A3F4A` — brighter hover hairline on controls.
pub const CONTROL_HOVER_LINE: Color = lin(0.042_311, 0.049_707, 0.068_478);
/// `#E8EAEE` — white silkscreen ink.
pub const INK: Color = lin(0.806_952, 0.822_786, 0.854_993);
/// `#AEB4BF` — secondary silkscreen grey, readable at 10 pt.
pub const MUTED: Color = lin(0.423_268, 0.456_411, 0.520_996);
/// `#7E8592` — unlit silkscreen / inactive hardware, still legible at 10 pt.
pub const DIM: Color = lin(0.208_637, 0.234_551, 0.287_441);
/// `#3FE0B0` — backlit green LED.
pub const GREEN: Color = lin(0.049_707, 0.745_404, 0.434_154);
/// `#FF4F47` — clipping / record LED.
pub const RED: Color = lin(1.000_000, 0.078_187, 0.063_010);
/// `#FFC24D` — amber silkscreen and lamp.
pub const AMBER: Color = lin(1.000_000, 0.539_479, 0.074_214);
/// `#B08CFF` — violet auxiliary LED.
pub const VIOLET: Color = lin(0.434_154, 0.262_251, 1.000_000);
/// `#5CC8FF` — cyan silkscreen and indicator.
pub const BLUE: Color = lin(0.107_023, 0.577_580, 1.000_000);
/// `#40E8FF` — learn-mode cue LED.
pub const LEARN: Color = lin(0.051_269, 0.806_952, 1.000_000);
/// `#3FE0B0` — deck A accent, green/cyan.
pub const DECK_A: Color = lin(0.049_707, 0.745_404, 0.434_154);
/// `#63B7FF` — deck B accent, icy blue.
pub const DECK_B: Color = lin(0.124_772, 0.473_531, 1.000_000);

/// Band LEDs, matte: bright red, yellow, green and blue.
pub const BAND_COLORS: [Color; 4] = [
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
#[derive(Debug, Clone, Copy)]
pub struct Palette {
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
    pub slot_accents: [Color; 4],
    pub band_colors: [Color; 4],
    /// Optional skin-tuned waveform layer colours: `[Low / Drums, Mid / Bass, High / Vocals, Aux / Other]`.
    /// Kept for compatibility only; the canonical source for waveform layer colours across every
    /// faceplate is [`crate::waveform::WaveformColorPreset::colors`].
    pub layers: [Color; 4],
    /// Fill behind dropdown and context menus.
    pub surface_menu: Color,
    /// Fill of hover tooltip cards.
    pub surface_tooltip: Color,
    /// Hairline around tooltip cards.
    pub border_tooltip: Color,
    /// Keyboard focus outline.
    pub focus_ring: Color,
    /// Healthy status, always green.
    pub status_ok: Color,
    /// Warning status, always amber.
    pub status_warn: Color,
    /// Error status, always red.
    pub status_error: Color,
    /// Binding conflict status, high-contrast coral.
    pub status_conflict: Color,
    /// Recessed well behind the DVS signal meter and preset chips.
    pub dvs_meter_well: Color,
    /// Unlit DVS signal meter bar.
    pub dvs_meter_unlit: Color,
}

/// Matte charcoal studio hardware — the default faceplate.
pub static MATTE: Palette = Palette {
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
    slot_accents: [RED, AMBER, VIOLET, BLUE],
    band_colors: BAND_COLORS,
    // Corals, amber, cyan-teal and violet-indigo: warm-to-cool band separation without neon.
    layers: [
        // `#F56F62` — Low / Drums, warm coral red.
        lin(0.913_099, 0.158_961, 0.122_139),
        // `#FFB454` — Mid / Bass, amber gold.
        lin(1.000_000, 0.456_411, 0.088_656),
        // `#3FD4D6` — High / Vocals, cool cyan teal.
        lin(0.049_707, 0.658_375, 0.672_443),
        // `#A593FF` — Aux / Other, soft violet indigo.
        lin(0.376_262, 0.291_771, 1.000_000),
    ],
    // `#181A20`
    surface_menu: lin(0.009_134, 0.010_330, 0.014_444),
    // `#111313`
    surface_tooltip: lin(0.005_605, 0.006_512, 0.006_512),
    // `#2D3333`
    border_tooltip: lin(0.026_241, 0.033_105, 0.033_105),
    // `#40E8FF`
    focus_ring: lin(0.051_269, 0.806_952, 1.000_000),
    // `#4ADE80`
    status_ok: lin(0.068_478, 0.730_461, 0.215_861),
    // `#FFC24D`
    status_warn: lin(1.000_000, 0.539_479, 0.074_214),
    // `#FF4F47`
    status_error: lin(1.000_000, 0.078_187, 0.063_010),
    // `#FF7F50`
    status_conflict: lin(1.000_000, 0.212_231, 0.080_220),
    // `#090B0C`
    dvs_meter_well: lin(0.002_732, 0.003_347, 0.003_677),
    // `#1C2226`
    dvs_meter_unlit: lin(0.011_612, 0.015_996, 0.019_382),
};

/// Bright pitch-black reggae sound-system hardware with a strict red/yellow/green vocabulary.
pub static REGGAE: Palette = Palette {
    // `#070709` — true pitch-black faceplate.
    bg: lin(0.002_125, 0.002_125, 0.002_732),
    // `#0E0F11` — sub-panel plate.
    panel: lin(0.004_391, 0.004_777, 0.005_605),
    // `#1D1916` — warm raised sub-panel / control face.
    panel_hi: lin(0.012_286, 0.009_721, 0.008_023),
    // `#28241E` — lifted warm control face on hover.
    control_hover: lin(0.021_219, 0.017_642, 0.012_983),
    // `#443D34` — brighter warm hover hairline.
    control_hover_line: lin(0.057_805, 0.046_665, 0.034_340),
    // `#030304` — deep recessed well.
    well: lin(0.000_911, 0.000_911, 0.001_214),
    // `#2E2B27` — warm charcoal 1 px silkscreen rule.
    line: lin(0.027_321, 0.024_158, 0.020_289),
    // `#EDE8DC` — bone-white silkscreen ink.
    ink: lin(0.846_873, 0.806_952, 0.715_694),
    // `#C2BAAB` — warm secondary silkscreen, readable at 10 pt.
    muted: lin(0.539_479, 0.491_021, 0.407_240),
    // `#8C8377` — unlit silkscreen / inactive hardware, still legible at 10 pt.
    dim: lin(0.262_251, 0.226_966, 0.184_475),
    // `#A6FF4D` — bright lime-green Tape Echo / play LED.
    green: lin(0.381_326, 1.000_000, 0.074_214),
    // `#FF2E2E` — bright crimson kill / clip / record / siren LED.
    red: lin(1.000_000, 0.027_321, 0.027_321),
    // `#FF8A1F` — vivid orange Dub Filter shade, distinct from crimson.
    amber: lin(1.000_000, 0.254_152, 0.013_702),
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
    slot_accents: [
        lin(1.000_000, 0.027_321, 0.027_321),
        lin(1.000_000, 0.147_027, 0.025_187),
        lin(1.000_000, 0.658_375, 0.019_382),
        lin(0.015_996, 0.783_538, 0.111_932),
    ],
    // Band LEDs: bright crimson, rich amber-gold, vivid yellow, bright roots green.
    band_colors: [
        lin(1.000_000, 0.027_321, 0.027_321),
        lin(1.000_000, 0.341_914, 0.010_960),
        lin(1.000_000, 0.658_375, 0.019_382),
        lin(0.015_996, 0.783_538, 0.111_932),
    ],
    // Roots crimson, gold-amber, bright roots green and warm bone-cream against pitch black.
    layers: [
        // `#E9383A` — Low / Drums, roots crimson.
        lin(0.814_847, 0.039_546, 0.042_311),
        // `#FFB627` — Mid / Bass, rich gold amber.
        lin(1.000_000, 0.467_784, 0.020_289),
        // `#45DE5C` — High / Vocals, bright roots green.
        lin(0.059_511, 0.730_461, 0.107_023),
        // `#EDE1C2` — Aux / Other, warm bone cream.
        lin(0.846_873, 0.752_942, 0.539_479),
    ],
    // `#1D1916`
    surface_menu: lin(0.012_286, 0.009_721, 0.008_023),
    // `#121010`
    surface_tooltip: lin(0.006_049, 0.005_182, 0.005_182),
    // `#443D34`
    border_tooltip: lin(0.057_805, 0.046_665, 0.034_340),
    // `#FFF3A1`
    focus_ring: lin(1.000_000, 0.896_269, 0.356_400),
    // `#22E55E`
    status_ok: lin(0.015_996, 0.783_538, 0.111_932),
    // `#FFC41F`
    status_warn: lin(1.000_000, 0.552_011, 0.013_702),
    // `#FF3B36`
    status_error: lin(1.000_000, 0.043_735, 0.036_889),
    // `#FF7A45`
    status_conflict: lin(1.000_000, 0.194_618, 0.059_511),
    // `#09090A`
    dvs_meter_well: lin(0.002_732, 0.002_732, 0.003_035),
    // `#221F1B`
    dvs_meter_unlit: lin(0.015_996, 0.013_702, 0.010_960),
};

/// Warm anodized-steel preamp with tungsten lamp glow and cream silkscreen.
pub static PREAMP: Palette = Palette {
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
    // `#9A8A6E` — unlit silkscreen / inactive hardware, still legible at 10 pt.
    dim: lin(0.323_143, 0.254_152, 0.155_926),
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
    slot_accents: [
        lin(0.745_404, 0.086_500, 0.046_665),
        lin(0.871_367, 0.396_755, 0.043_735),
        lin(0.814_847, 0.730_461, 0.577_580),
        lin(0.274_677, 0.423_268, 0.144_128),
    ],
    // Band LEDs: warm amber, tungsten, gold, orange.
    band_colors: [
        lin(0.871_367, 0.396_755, 0.043_735),
        lin(1.000_000, 0.577_580, 0.171_441),
        lin(0.693_872, 0.381_326, 0.045_186),
        lin(0.806_952, 0.171_441, 0.027_321),
    ],
    // Anodized tungsten rust, brass amber, cream ivory and a cool steel-blue counterpoint.
    layers: [
        // `#D65A24` — Low / Drums, deep tungsten rust orange.
        lin(0.672_443, 0.102_242, 0.017_642),
        // `#E8AC4E` — Mid / Bass, warm brass amber.
        lin(0.806_952, 0.412_543, 0.076_185),
        // `#F0E3C6` — High / Vocals, cream ivory.
        lin(0.871_367, 0.768_151, 0.564_712),
        // `#6F9FCB` — Aux / Other, cool steel blue.
        lin(0.158_961, 0.346_704, 0.597_202),
    ],
    // `#262119`
    surface_menu: lin(0.019_382, 0.015_209, 0.009_721),
    // `#1C1813`
    surface_tooltip: lin(0.011_612, 0.009_134, 0.006_512),
    // `#4B4234`
    border_tooltip: lin(0.070_360, 0.054_480, 0.034_340),
    // `#FFD08A`
    focus_ring: lin(1.000_000, 0.630_757, 0.254_152),
    // `#7FC46A`
    status_ok: lin(0.212_231, 0.552_011, 0.144_128),
    // `#F0A93B`
    status_warn: lin(0.871_367, 0.396_755, 0.043_735),
    // `#E8573F`
    status_error: lin(0.806_952, 0.095_307, 0.049_707),
    // `#FF8552`
    status_conflict: lin(1.000_000, 0.234_551, 0.084_376),
    // `#100D0A`
    dvs_meter_well: lin(0.005_182, 0.004_025, 0.003_035),
    // `#2A241C`
    dvs_meter_unlit: lin(0.023_153, 0.017_642, 0.011_612),
};

/// Aged 1970s roots hardware: warm anodized steel with red/yellow/green only.
pub static ROOTS: Palette = Palette {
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
    // `#9A8D76` — unlit silkscreen / inactive hardware, still legible at 10 pt.
    dim: lin(0.323_143, 0.266_356, 0.181_164),
    // `#7FB36A` — light sage-green Tape Echo / play LED.
    green: lin(0.212_231, 0.450_786, 0.144_128),
    // `#E45B40` — warm vermilion kill / clip / record LED.
    red: lin(0.775_822, 0.104_616, 0.051_269),
    // `#D0843A` — burnt amber Dub Filter shade, distinct from vermilion.
    amber: lin(0.630_757, 0.230_740, 0.042_311),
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
    slot_accents: [
        lin(0.693_872, 0.068_478, 0.036_889),
        lin(0.806_952, 0.423_268, 0.039_546),
        lin(0.930_111, 0.737_910, 0.332_452),
        lin(0.072_272, 0.450_786, 0.102_242),
    ],
    // Band LEDs: bakelite red, burnt ochre, tungsten gold, phosphor green.
    band_colors: [
        lin(0.737_910, 0.057_805, 0.035_601),
        lin(0.693_872, 0.223_228, 0.024_158),
        lin(0.806_952, 0.423_268, 0.039_546),
        lin(0.072_272, 0.450_786, 0.102_242),
    ],
    // Muted heritage red, vintage ochre gold, olive-roots green and warm parchment.
    layers: [
        // `#D05B48` — Low / Drums, muted heritage red.
        lin(0.630_757, 0.104_616, 0.064_803),
        // `#D2A04A` — Mid / Bass, vintage ochre gold.
        lin(0.644_480, 0.351_533, 0.068_478),
        // `#8FA85C` — High / Vocals, olive-roots green.
        lin(0.274_677, 0.391_572, 0.107_023),
        // `#DCC9A6` — Aux / Other, warm parchment.
        lin(0.715_694, 0.584_078, 0.381_326),
    ],
    // `#2A241E`
    surface_menu: lin(0.023_153, 0.017_642, 0.012_983),
    // `#1D1914`
    surface_tooltip: lin(0.012_286, 0.009_721, 0.006_995),
    // `#4C4236`
    border_tooltip: lin(0.072_272, 0.054_480, 0.036_889),
    // `#F7DF9C`
    focus_ring: lin(0.930_111, 0.737_910, 0.332_452),
    // `#6FBF5E`
    status_ok: lin(0.158_961, 0.520_996, 0.111_932),
    // `#E8AE38`
    status_warn: lin(0.806_952, 0.423_268, 0.039_546),
    // `#EA5C44`
    status_error: lin(0.822_786, 0.107_023, 0.057_805),
    // `#FF8A5C`
    status_conflict: lin(1.000_000, 0.254_152, 0.107_023),
    // `#110E0B`
    dvs_meter_well: lin(0.005_605, 0.004_391, 0.003_347),
    // `#2C261F`
    dvs_meter_unlit: lin(0.025_187, 0.019_382, 0.013_702),
};

/// Returns the active hardware palette.
pub fn palette(theme: ThemeId) -> &'static Palette {
    match theme {
        ThemeId::Matte => &MATTE,
        ThemeId::Reggae => &REGGAE,
        ThemeId::Preamp => &PREAMP,
        ThemeId::Roots => &ROOTS,
    }
}

pub fn label(value: &str, size: f32, weight: f32, color: Color) -> El {
    text(value.to_owned())
        .font(TextStyle::new(size, weight))
        .color(color)
}

pub fn mono(value: String, size: f32, weight: f32, color: Color) -> El {
    text(value)
        .font(TextStyle::new(size, weight).mono().features("'tnum' 1"))
        .color(color)
}

/// A flat sub-panel: sharp corners, a single hairline border and no shadow.
pub fn panel_col(p: &Palette) -> El {
    col()
        .fill(p.panel)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .padding(14.0)
}

/// A single-pixel silkscreen rule.
pub fn divider(p: &Palette) -> El {
    el().h(1.0).w_full().fill(p.line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color, b: Color) -> f32 {
        let (la, lb) = (a.luminance(), b.luminance());
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn hue_degrees(c: Color) -> f32 {
        let [_, a, b, _] = c.to_oklab();
        b.atan2(a).to_degrees().rem_euclid(360.0)
    }

    fn hue_distance(a: Color, b: Color) -> f32 {
        let delta = (hue_degrees(a) - hue_degrees(b)).abs() % 360.0;
        delta.min(360.0 - delta)
    }

    #[test]
    fn palettes_keep_surface_steps_and_text_contrast() {
        for theme in ThemeId::ALL {
            let p = palette(theme);
            let name = theme.name();

            assert!(
                p.well.luminance() < p.bg.luminance() && p.well.luminance() < p.panel.luminance(),
                "{name}: well must stay darker than bg and panel"
            );
            assert!(
                p.bg.luminance().max(p.panel.luminance()) < p.panel_hi.luminance()
                    && p.panel_hi.luminance() < p.control_hover.luminance(),
                "{name}: expected bg/panel < panel_hi < control_hover"
            );
            assert!(
                p.line.luminance() < p.control_hover_line.luminance(),
                "{name}: control_hover_line must brighten from line"
            );
            assert!(
                p.dim.luminance() < p.muted.luminance() && p.muted.luminance() < p.ink.luminance(),
                "{name}: expected dim < muted < ink"
            );

            assert!(
                contrast(p.panel_hi, p.panel) >= 1.08,
                "{name}: panel_hi step over panel is {:.3}",
                contrast(p.panel_hi, p.panel)
            );
            assert!(
                contrast(p.panel_hi, p.bg) >= 1.06,
                "{name}: panel_hi step over bg is {:.3}",
                contrast(p.panel_hi, p.bg)
            );
            assert!(
                contrast(p.control_hover, p.panel_hi) >= 1.10,
                "{name}: hover lift is {:.3}",
                contrast(p.control_hover, p.panel_hi)
            );
            assert!(
                contrast(p.control_hover_line, p.line) >= 1.20,
                "{name}: hover line lift is {:.3}",
                contrast(p.control_hover_line, p.line)
            );
            assert!(
                contrast(p.dim, p.panel_hi) >= 4.5,
                "{name}: dim contrast on panel_hi is {:.3}",
                contrast(p.dim, p.panel_hi)
            );
            assert!(
                contrast(p.muted, p.panel_hi) >= 4.5,
                "{name}: muted contrast on panel_hi is {:.3}",
                contrast(p.muted, p.panel_hi)
            );
            assert!(
                contrast(p.ink, p.panel_hi) >= 4.5,
                "{name}: ink contrast on panel_hi is {:.3}",
                contrast(p.ink, p.panel_hi)
            );

            for (zone, led) in [
                ("green", p.green),
                ("amber", p.amber),
                ("red", p.red),
                ("learn", p.learn),
            ] {
                assert!(
                    contrast(led, p.panel_hi) >= 4.0,
                    "{name}: {zone} LED contrast on panel_hi is {:.3}",
                    contrast(led, p.panel_hi)
                );
            }
            for (a_name, a, b_name, b) in [
                ("green", p.green, "amber", p.amber),
                ("amber", p.amber, "red", p.red),
                ("green", p.green, "red", p.red),
            ] {
                assert!(
                    hue_distance(a, b) >= 25.0,
                    "{name}: {a_name}/{b_name} hues are only {:.1} deg apart",
                    hue_distance(a, b)
                );
            }
            for (layer, color) in p.layers.iter().enumerate() {
                assert!(
                    contrast(*color, p.well) >= 4.5,
                    "{name}: waveform layer {layer} contrast on well is {:.3}",
                    contrast(*color, p.well)
                );
            }
        }
    }
}
