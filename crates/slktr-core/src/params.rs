//! Shared parameter model for the UI, MIDI, presets, and audio graph.
//!
//! `ParamStore` is the single source of truth for every automatable value. The UI and MIDI
//! layers only read and write this store; the audio thread reads a block snapshot from it.
//!
//! Parameters are appended in phase order. Never renumber an existing ID: presets, MIDI mappings
//! and tests address them by number.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering};

const ORDER: Ordering = Ordering::Relaxed;

/// Stable identifier for an automatable parameter. The numeric index is the index into
/// `ParamStore`; keep the associated constants in sync with `SPECS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParamId(u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamCurve {
    Linear,
    Logarithmic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    Continuous,
    Boolean,
    Choice,
}

#[derive(Clone, Copy, Debug)]
pub struct ParamSpec {
    pub name: &'static str,
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub curve: ParamCurve,
    pub kind: ParamKind,
    pub variants: &'static [&'static str],
}

impl ParamSpec {
    pub fn clamp(self, value: f32) -> f32 {
        if !value.is_finite() {
            return self.default;
        }
        let clamped = value.clamp(self.min, self.max);
        match self.kind {
            ParamKind::Boolean => {
                if clamped >= 0.5 {
                    1.0
                } else {
                    0.0
                }
            }
            ParamKind::Choice => clamped.round(),
            ParamKind::Continuous => clamped,
        }
    }

    /// Maps a physical value to 0..1 for a UI control.
    pub fn normalize(self, value: f32) -> f32 {
        let value = self.clamp(value);
        if (self.max - self.min).abs() < f32::EPSILON {
            return 0.0;
        }
        match self.curve {
            ParamCurve::Linear => (value - self.min) / (self.max - self.min),
            ParamCurve::Logarithmic => {
                let min = self.min.max(1.0e-6);
                (value.max(min) / min).ln() / (self.max.max(min) / min).ln()
            }
        }
        .clamp(0.0, 1.0)
    }

    /// Maps a 0..1 UI control value back to the parameter's physical unit.
    pub fn denormalize(self, normalized: f32) -> f32 {
        let normalized = normalized.clamp(0.0, 1.0);
        let value = match self.curve {
            ParamCurve::Linear => self.min + normalized * (self.max - self.min),
            ParamCurve::Logarithmic => {
                let min = self.min.max(1.0e-6);
                min * (self.max.max(min) / min).powf(normalized)
            }
        };
        self.clamp(value)
    }

    pub fn format(self, value: f32) -> String {
        let value = self.clamp(value);
        match self.kind {
            ParamKind::Boolean => (if value >= 0.5 { "ON" } else { "OFF" }).to_owned(),
            ParamKind::Choice => self
                .variants
                .get(value.round() as usize)
                .copied()
                .unwrap_or("—")
                .to_owned(),
            ParamKind::Continuous => {
                if self.unit == "Hz" && self.min == 0.0 && value < 20.0 {
                    "OFF".to_owned()
                } else if self.unit == "Hz" && value >= 1_000.0 {
                    format!("{:.1} kHz", value / 1_000.0)
                } else if self.unit == "ms" {
                    format!("{value:.0} ms")
                } else if self.unit == "dB" {
                    // Only a range that reaches the fader floor ends in silence. Trim and tone do not.
                    if self.min <= GAIN_MIN_DB && value <= self.min + 0.05 {
                        "−∞ dB".to_owned()
                    } else {
                        format!("{value:+.1} dB")
                    }
                } else if self.unit == "dBFS" {
                    format!("{value:+.1} dBFS")
                } else if self.unit == "gain" {
                    format!("{:.0}%", value * 100.0)
                } else if self.unit == "semitones" {
                    format!("{value:+.1} st")
                } else if self.unit == "sweep" {
                    if value.abs() < 0.005 {
                        "CENTER".to_owned()
                    } else if value < 0.0 {
                        format!("LP {:.0}%", value * 100.0)
                    } else {
                        format!("HP +{:.0}%", value * 100.0)
                    }
                } else if self.unit == "%" {
                    format!("{value:+.1}%")
                } else if self.unit == "s" {
                    format!("{value:.2} s")
                } else if self.unit.is_empty() {
                    format!("{value:+.2}")
                } else {
                    format!("{value:.2} {}", self.unit)
                }
            }
        }
    }
}

pub const GAIN_UNITY_FADER: f32 = 0.72;
pub const GAIN_MIN_DB: f32 = -60.0;
pub const GAIN_MAX_DB: f32 = 12.0;

/// Maps a band gain in dB to the physical fader position.
///
/// The lower 72% of travel spans −60 dB to 0 dB; the upper 28% spans 0 dB to +12 dB. The very
/// bottom is the hard-mute position.
pub fn gain_db_to_fader(db: f32) -> f32 {
    let db = db.clamp(GAIN_MIN_DB, GAIN_MAX_DB);
    if db >= 0.0 {
        GAIN_UNITY_FADER + (db / GAIN_MAX_DB) * (1.0 - GAIN_UNITY_FADER)
    } else {
        ((db - GAIN_MIN_DB) / -GAIN_MIN_DB) * GAIN_UNITY_FADER
    }
}

/// Maps a physical fader position back to a band gain in dB.
pub fn gain_db_from_fader(position: f32) -> f32 {
    let position = position.clamp(0.0, 1.0);
    if position >= GAIN_UNITY_FADER {
        ((position - GAIN_UNITY_FADER) / (1.0 - GAIN_UNITY_FADER)) * GAIN_MAX_DB
    } else {
        GAIN_MIN_DB + (position / GAIN_UNITY_FADER) * -GAIN_MIN_DB
    }
}

/// Position of a vertical isolator fader. As [`gain_db_to_fader`], with the top at `cap_db`.
pub fn band_fader_from_db(db: f32, cap_db: f32) -> f32 {
    if db > 0.0 {
        GAIN_UNITY_FADER + (db.min(cap_db) / cap_db) * (1.0 - GAIN_UNITY_FADER)
    } else {
        gain_db_to_fader(db)
    }
}

/// Inverse of [`band_fader_from_db`].
pub fn band_fader_to_db(position: f32, cap_db: f32) -> f32 {
    if position > GAIN_UNITY_FADER {
        ((position.min(1.0) - GAIN_UNITY_FADER) / (1.0 - GAIN_UNITY_FADER)) * cap_db
    } else {
        gain_db_from_fader(position)
    }
}

/// Slope of the isolator knob just below 12 o'clock, in dB per half turn. It matches the upper
/// half in Sound System mode, so 0 dB sits in the middle of a gentle stretch.
const KNOB_BLEND_DB: f32 = 12.0;
const KNOB_DROP_DB: f32 = -GAIN_MIN_DB - KNOB_BLEND_DB;

/// Position of a rotary isolator knob: 0 is a full kill, 0.5 is exactly 0 dB and 1 is `cap_db`.
/// The lower half is the same for every cap, so a cut stays put when the mode changes.
pub fn band_knob_from_db(db: f32, cap_db: f32) -> f32 {
    let db = db.clamp(GAIN_MIN_DB, cap_db);
    if db >= 0.0 {
        0.5 + db / (2.0 * cap_db)
    } else {
        let cut = -db;
        let root = (KNOB_BLEND_DB * KNOB_BLEND_DB + 4.0 * KNOB_DROP_DB * cut).sqrt();
        (0.5 * (1.0 - 2.0 * cut / (KNOB_BLEND_DB + root))).clamp(0.0, 0.5)
    }
}

/// Inverse of [`band_knob_from_db`].
pub fn band_knob_to_db(position: f32, cap_db: f32) -> f32 {
    let position = position.clamp(0.0, 1.0);
    if position >= 0.5 {
        cap_db * (2.0 * position - 1.0)
    } else {
        let turn = 1.0 - 2.0 * position;
        -(KNOB_BLEND_DB * turn + KNOB_DROP_DB * turn * turn)
    }
}

/// Position of a channel fader: 1 is 0 dB, 0.5 is about -12 dB and -60 dB or less is a mute at 0.
pub fn channel_fader_from_db(db: f32) -> f32 {
    if db <= GAIN_MIN_DB {
        0.0
    } else {
        10.0_f32.powf(db.min(0.0) / 40.0)
    }
}

/// Inverse of [`channel_fader_from_db`].
pub fn channel_fader_to_db(position: f32) -> f32 {
    if position <= 0.0 {
        GAIN_MIN_DB
    } else {
        (40.0 * position.min(1.0).log10()).max(GAIN_MIN_DB)
    }
}

/// How the four isolator bands are split, named and limited. One mode covers both decks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolatorMode {
    #[default]
    SoundSystem,
    Club,
    /// Three bands: LOW joins bands 0 and 1.
    Standard,
}

impl IsolatorMode {
    pub const ALL: [Self; 3] = [Self::SoundSystem, Self::Club, Self::Standard];

    pub fn from_choice(choice: usize) -> Self {
        Self::ALL.get(choice).copied().unwrap_or_default()
    }

    pub fn label(self) -> &'static str {
        ISOLATOR_MODES[self as usize]
    }

    /// The highest gain a band can reach.
    pub fn cap_db(self) -> f32 {
        match self {
            Self::SoundSystem => 12.0,
            Self::Club | Self::Standard => 6.0,
        }
    }

    /// Split frequencies in Hz. Standard keeps the split inside LOW, so meters and the sampler's
    /// THRU KILLS still see four bands.
    pub fn crossovers_hz(self) -> [f32; 3] {
        match self {
            Self::SoundSystem | Self::Standard => [90.0, 300.0, 3_000.0],
            Self::Club => [250.0, 1_000.0, 3_500.0],
        }
    }

    /// Name of band 0 (lowest) to 3 (highest). In Standard, bands 0 and 1 are both LOW.
    pub fn band_label(self, band: usize) -> &'static str {
        let names = match self {
            Self::SoundSystem => ["SUB", "BASS", "MIDS", "TOPS"],
            Self::Club => ["LOW", "LO-MID", "HI-MID", "HIGH"],
            Self::Standard => ["LOW", "LOW", "MID", "HIGH"],
        };
        names[band]
    }

    /// The bands that have a control of their own, lowest first. LOW in Standard is band 1.
    pub fn control_bands(self) -> &'static [usize] {
        match self {
            Self::SoundSystem | Self::Club => &[0, 1, 2, 3],
            Self::Standard => &[1, 2, 3],
        }
    }

    /// The bands that act together with `band`.
    pub fn linked_bands(self, band: usize) -> &'static [usize] {
        match (self, band) {
            (Self::Standard, 0 | 1) => &[0, 1],
            (_, 0) => &[0],
            (_, 1) => &[1],
            (_, 2) => &[2],
            _ => &[3],
        }
    }
}

pub fn format_gain_db(db: f32) -> String {
    if db <= GAIN_MIN_DB + 0.05 {
        "−∞ dB".to_owned()
    } else {
        format!("{db:+.1} dB")
    }
}

const fn linear(
    name: &'static str,
    unit: &'static str,
    min: f32,
    max: f32,
    default: f32,
) -> ParamSpec {
    ParamSpec {
        name,
        unit,
        min,
        max,
        default,
        curve: ParamCurve::Linear,
        kind: ParamKind::Continuous,
        variants: &[],
    }
}

const fn log(
    name: &'static str,
    unit: &'static str,
    min: f32,
    max: f32,
    default: f32,
) -> ParamSpec {
    ParamSpec {
        name,
        unit,
        min,
        max,
        default,
        curve: ParamCurve::Logarithmic,
        kind: ParamKind::Continuous,
        variants: &[],
    }
}

const fn boolean(name: &'static str, default: bool) -> ParamSpec {
    ParamSpec {
        name,
        unit: "",
        min: 0.0,
        max: 1.0,
        default: if default { 1.0 } else { 0.0 },
        curve: ParamCurve::Linear,
        kind: ParamKind::Boolean,
        variants: &[],
    }
}

const fn choice(name: &'static str, variants: &'static [&'static str], default: f32) -> ParamSpec {
    ParamSpec {
        name,
        unit: "",
        min: 0.0,
        max: (variants.len() as f32) - 1.0,
        default,
        curve: ParamCurve::Linear,
        kind: ParamKind::Choice,
        variants,
    }
}

const DUB_FILTER_ROUTING: &[&str] = &["Music only", "Master"];
const FILTER_MODES: &[&str] = &["LP", "HP", "BP"];
const FILTER_LFO_WAVES: &[&str] = &["SINE", "TRI", "SAW", "SQR"];
const SIREN_WAVEFORMS: &[&str] = &["Sine", "Square", "Sawtooth", "Triangle", "Reed"];
const SIREN_LFO_SHAPES: &[&str] = &["Sine", "Square", "Ramp Down", "Ramp Up", "Chopper", "Clash"];
const ECHO_DIVISIONS: &[&str] = &["1/4", "1/8D", "1/8"];
const ECHO_TIME_MODES: &[&str] = &["TAPE", "CLEAN"];
const REVERB_TYPES: &[&str] = &["Spring", "Room"];
const CROSSFADER_CURVES: &[&str] = &["Blend", "Cut", "Linear"];
const INPUT_ROUTINGS: &[&str] = &["Thru", "Deck A", "Deck B"];
const DECK_SOURCES: &[&str] = &["File", "Live"];
const ISOLATOR_MODES: &[&str] = &["Sound System", "Club", "Standard"];
const PAD_PLAY_MODES: &[&str] = &["OneShot", "Loop"];

/// The maximum momentary pitch bend in percentage points.
pub const NUDGE_PERCENT: f32 = 3.5;

// Keep this table in the same order as the associated `ParamId` constants below.
const SPECS: [ParamSpec; ParamId::COUNT] = [
    // 0..3 — band gains in dB (bottom of fader is hard mute; 0 dB is unity).
    linear("Sub gain", "dB", -60.0, 12.0, 0.0),
    linear("Bass gain", "dB", -60.0, 12.0, 0.0),
    linear("Mids gain", "dB", -60.0, 12.0, 0.0),
    linear("Tops gain", "dB", -60.0, 12.0, 0.0),
    // 4..7 — latching kills.
    boolean("Sub kill", false),
    boolean("Bass kill", false),
    boolean("Mids kill", false),
    boolean("Tops kill", false),
    // 8..11 — momentary kills.
    boolean("Sub kill momentary", false),
    boolean("Bass kill momentary", false),
    boolean("Mids kill momentary", false),
    boolean("Tops kill momentary", false),
    // 12..15 — per-band echo sends.
    linear("Sub echo send", "gain", 0.0, 1.0, 0.10),
    linear("Bass echo send", "gain", 0.0, 1.0, 0.22),
    linear("Mids echo send", "gain", 0.0, 1.0, 0.30),
    linear("Tops echo send", "gain", 0.0, 1.0, 0.36),
    // 16..19 — per-band reverb sends.
    linear("Sub reverb send", "gain", 0.0, 1.0, 0.02),
    linear("Bass reverb send", "gain", 0.0, 1.0, 0.06),
    linear("Mids reverb send", "gain", 0.0, 1.0, 0.14),
    linear("Tops reverb send", "gain", 0.0, 1.0, 0.20),
    // 20..22 — crossover frequencies.
    log("Sub / bass crossover", "Hz", 40.0, 1_000.0, 90.0),
    log("Bass / mids crossover", "Hz", 100.0, 5_000.0, 300.0),
    log("Mids / tops crossover", "Hz", 500.0, 12_000.0, 3_000.0),
    // 23 — dub-filter routing.
    choice("Dub filter routing", DUB_FILTER_ROUTING, 0.0),
    // 24..32 — echo.
    linear("Echo time", "ms", 20.0, 2_000.0, 321.0),
    linear("Echo feedback", "gain", 0.0, 1.05, 0.55),
    linear("Echo tone", "gain", 0.0, 1.0, 0.55),
    linear("Echo modulation", "gain", 0.0, 1.0, 0.18),
    linear("Echo return", "gain", 0.0, 1.5, 0.70),
    linear("Echo send", "gain", 0.0, 1.0, 1.0),
    log("Echo send bandpass", "Hz", 20.0, 20_000.0, 20_000.0),
    linear("Echo send bandpass Q", "Q", 0.2, 12.0, 0.707),
    boolean("Echo punch", false),
    // 33..40 — reverb.
    linear("Reverb decay", "gain", 0.0, 1.0, 0.62),
    linear("Reverb damping", "gain", 0.0, 1.0, 0.42),
    linear("Reverb tone", "gain", 0.0, 1.0, 0.50),
    linear("Reverb return", "gain", 0.0, 1.5, 0.55),
    linear("Reverb send", "gain", 0.0, 1.0, 1.0),
    log("Reverb send bandpass", "Hz", 20.0, 20_000.0, 20_000.0),
    linear("Reverb send bandpass Q", "Q", 0.2, 12.0, 0.707),
    boolean("Reverb punch", false),
    // 41..44 — dub filter.
    log("Filter cutoff", "Hz", 40.0, 20_000.0, 18_000.0),
    linear("Filter resonance", "Q", 0.2, 12.0, 0.7),
    choice("Filter mode", FILTER_MODES, 0.0),
    boolean("Filter enabled", false),
    // 45..51 — siren.
    choice("Siren waveform", SIREN_WAVEFORMS, 0.0),
    log("Siren pitch", "Hz", 60.0, 1_200.0, 330.0),
    linear("Siren rate", "Hz", 0.08, 20.0, 0.55),
    linear("Siren depth", "gain", 0.0, 1.0, 0.45),
    boolean("Siren trigger", false),
    linear("Siren echo send", "gain", 0.0, 1.0, 0.30),
    linear("Siren reverb send", "gain", 0.0, 1.0, 0.0),
    // 52 — sampler routing.
    boolean("Sampler through kills", false),
    // 53..54 - master.
    linear("Master gain", "dB", -60.0, 12.0, 0.0),
    linear("Limiter ceiling", "dBFS", -12.0, 0.0, -1.0),
    // 55 — tempo.
    linear("Tempo", "BPM", 40.0, 240.0, 140.0),
    // 56..58 - deck/transport.
    linear("Deck gain", "dB", -12.0, 12.0, 0.0),
    linear("Deck pitch", "%", -12.0, 12.0, 0.0),
    boolean("Deck loop", false),
    // 59 - live input.
    linear("Input gain", "dB", -60.0, 12.0, 0.0),
    // 60..64 - Phase 3 transport and input.
    linear("Cue point", "s", 0.0, 3_600.0, 0.0),
    linear("Loop A", "s", 0.0, 3_600.0, 0.0),
    linear("Loop B", "s", 0.0, 3_600.0, 0.0),
    boolean("A/B loop", false),
    boolean("Input enabled", false),
    // 65..67 - Phase 4 echo sync and reverb character.
    boolean("Echo sync", false),
    choice("Echo division", ECHO_DIVISIONS, 1.0),
    choice("Reverb type", REVERB_TYPES, 0.0),
    // 68..75 - sampler pad gains.
    linear("Pad 1 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 2 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 3 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 4 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 5 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 6 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 7 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 8 gain", "gain", 0.0, 1.5, 0.75),
    // 76..83 - sampler echo sends.
    linear("Pad 1 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 2 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 3 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 4 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 5 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 6 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 7 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 8 echo send", "gain", 0.0, 1.0, 0.25),
    // 84..91 - sampler reverb sends.
    linear("Pad 1 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 2 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 3 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 4 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 5 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 6 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 7 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 8 reverb send", "gain", 0.0, 1.0, 0.0),
    // 92..93 - Phase 5 siren level and hold.
    linear("Siren dry level", "gain", 0.0, 1.0, 1.0),
    boolean("Siren latch", false),
    // 94..100 - SLKTR 0.1.0 Deck B. Existing DECK_* parameters remain Deck A.
    linear("Deck B gain", "dB", -12.0, 12.0, 0.0),
    linear("Deck B pitch", "%", -12.0, 12.0, 0.0),
    boolean("Deck B loop", false),
    linear("Deck B cue point", "s", 0.0, 3_600.0, 0.0),
    linear("Deck B loop A", "s", 0.0, 3_600.0, 0.0),
    linear("Deck B loop B", "s", 0.0, 3_600.0, 0.0),
    boolean("Deck B A/B loop", false),
    // 101..102 - momentary pitch nudge, applied on top of the varispeed pitch.
    linear("Deck A nudge", "%", -NUDGE_PERCENT, NUDGE_PERCENT, 0.0),
    linear("Deck B nudge", "%", -NUDGE_PERCENT, NUDGE_PERCENT, 0.0),
    // 103..104 - crossfader position and curve.
    linear("Crossfader", "", -1.0, 1.0, 0.0),
    choice("Crossfader curve", CROSSFADER_CURVES, 0.0),
    // 105..108 - headphone cue bus and split-mono monitoring.
    boolean("Deck A cue", false),
    boolean("Deck B cue", false),
    linear("Cue mix", "gain", 0.0, 1.0, 0.0),
    boolean("Cue split mono", false),
    // 109..120 — Deck B isolator bands, latching kills and momentary kills.
    linear("Deck B sub gain", "dB", -60.0, 12.0, 0.0),
    linear("Deck B bass gain", "dB", -60.0, 12.0, 0.0),
    linear("Deck B mids gain", "dB", -60.0, 12.0, 0.0),
    linear("Deck B tops gain", "dB", -60.0, 12.0, 0.0),
    boolean("Deck B sub kill", false),
    boolean("Deck B bass kill", false),
    boolean("Deck B mids kill", false),
    boolean("Deck B tops kill", false),
    boolean("Deck B sub kill momentary", false),
    boolean("Deck B bass kill momentary", false),
    boolean("Deck B mids kill momentary", false),
    boolean("Deck B tops kill momentary", false),
    // 121..124 — post-isolator per-deck FX sends.
    linear("Deck A echo send", "gain", 0.0, 1.0, 0.25),
    linear("Deck A reverb send", "gain", 0.0, 1.0, 0.10),
    linear("Deck B echo send", "gain", 0.0, 1.0, 0.25),
    linear("Deck B reverb send", "gain", 0.0, 1.0, 0.10),
    // 125..126 — layout-aware crossfader override and live input routing.
    boolean("Single deck mode", false),
    choice("Input routing", INPUT_ROUTINGS, 0.0),
    // 127..128 — Phase 1.5 per-deck source selection: File or Live capture.
    choice("Deck A source", DECK_SOURCES, 0.0),
    choice("Deck B source", DECK_SOURCES, 0.0),
    // 129..138 — rack bypasses and master insert effects.
    boolean("Echo enabled", true),
    boolean("Reverb enabled", true),
    boolean("Aux punch enabled", true),
    boolean("Siren enabled", true),
    boolean("Dub drive enabled", false),
    linear("Dub drive amount", "dB", 0.0, 24.0, 12.0),
    linear("Dub drive mix", "gain", 0.0, 1.0, 0.55),
    boolean("Tremolo enabled", false),
    log("Tremolo rate", "Hz", 0.1, 18.0, 4.0),
    linear("Tremolo depth", "gain", 0.0, 1.0, 0.65),
    // 139..141 — DJM-style master colour filter. The sweep is bipolar: centre is neutral,
    // negative sweeps a resonant low-pass towards 80 Hz, positive a resonant high-pass towards
    // 4 kHz. The legacy Tremolo slots above remain addressable for old presets.
    boolean("Color filter enabled", false),
    linear("Color filter sweep", "sweep", -1.0, 1.0, 0.0),
    linear("Color filter resonance", "Q", 0.2, 12.0, 2.0),
    // 142..144 — master bus glue compressor and parallel blend.
    boolean("Bus glue enabled", false),
    linear("Bus glue threshold", "dB", -48.0, 0.0, -18.0),
    linear("Bus glue mix", "gain", 0.0, 1.0, 0.5),
    // 145..146 — per-deck universal FX enable. Off feeds a clean dry bypass around the
    // inserts/FX path while the module tails ring out naturally.
    boolean("Deck A FX enabled", true),
    boolean("Deck B FX enabled", true),
    // 147 — headphone output trim for the cue monitor.
    linear("Phones level", "gain", 0.0, 1.0, 0.8),
    // 148 — Phase 4 Dub Siren LFO shape. Legacy presets default to Sine, which is the historical
    // free-running sine sweep.
    choice("Siren LFO shape", SIREN_LFO_SHAPES, 0.0),
    // Append the second row without renumbering saved parameters or MIDI bindings.
    linear("Pad 9 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 10 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 11 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 12 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 13 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 14 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 15 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 16 gain", "gain", 0.0, 1.5, 0.75),
    linear("Pad 9 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 10 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 11 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 12 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 13 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 14 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 15 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 16 echo send", "gain", 0.0, 1.0, 0.25),
    linear("Pad 9 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 10 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 11 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 12 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 13 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 14 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 15 reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Pad 16 reverb send", "gain", 0.0, 1.0, 0.0),
    // 173..188 — per-pad playback mode. OneShot is the historical trigger behaviour.
    choice("Pad 1 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 2 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 3 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 4 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 5 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 6 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 7 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 8 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 9 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 10 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 11 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 12 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 13 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 14 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 15 play mode", PAD_PLAY_MODES, 0.0),
    choice("Pad 16 play mode", PAD_PLAY_MODES, 0.0),
    // 189..204 — per-pad start position as a normalized ratio. The UI renders the time readout.
    linear("Pad 1 start", "", 0.0, 1.0, 0.0),
    linear("Pad 2 start", "", 0.0, 1.0, 0.0),
    linear("Pad 3 start", "", 0.0, 1.0, 0.0),
    linear("Pad 4 start", "", 0.0, 1.0, 0.0),
    linear("Pad 5 start", "", 0.0, 1.0, 0.0),
    linear("Pad 6 start", "", 0.0, 1.0, 0.0),
    linear("Pad 7 start", "", 0.0, 1.0, 0.0),
    linear("Pad 8 start", "", 0.0, 1.0, 0.0),
    linear("Pad 9 start", "", 0.0, 1.0, 0.0),
    linear("Pad 10 start", "", 0.0, 1.0, 0.0),
    linear("Pad 11 start", "", 0.0, 1.0, 0.0),
    linear("Pad 12 start", "", 0.0, 1.0, 0.0),
    linear("Pad 13 start", "", 0.0, 1.0, 0.0),
    linear("Pad 14 start", "", 0.0, 1.0, 0.0),
    linear("Pad 15 start", "", 0.0, 1.0, 0.0),
    linear("Pad 16 start", "", 0.0, 1.0, 0.0),
    // 205..211 — Phase 2 master clock, sync, key-lock and echo clock. Append-only.
    boolean("Deck A sync", false),
    boolean("Deck B sync", false),
    boolean("Deck A master", false),
    boolean("Deck B master", false),
    boolean("Deck A key lock", false),
    boolean("Deck B key lock", false),
    boolean("Echo clock sync", false),
    log("Deck A filter cutoff", "Hz", 40.0, 20_000.0, 20_000.0),
    log("Deck B filter cutoff", "Hz", 40.0, 20_000.0, 20_000.0),
    linear("Deck A filter resonance", "Q", 0.2, 12.0, 0.7),
    linear("Deck B filter resonance", "Q", 0.2, 12.0, 0.7),
    // 216..226 — v0.1.9 Phase 1 Mic Channel. Append-only.
    boolean("Mic enabled", false),
    linear("Mic gain", "dB", -60.0, 12.0, 0.0),
    linear("Mic HPF", "Hz", 0.0, 300.0, 90.0),
    linear("Mic EQ low", "dB", -12.0, 12.0, 0.0),
    linear("Mic EQ high", "dB", -12.0, 12.0, 0.0),
    boolean("Mic mute", false),
    boolean("Mic talkover enabled", false),
    linear("Mic talkover depth", "dB", -24.0, 0.0, -12.0),
    linear("Mic talkover threshold", "dB", -48.0, -6.0, -28.0),
    linear("Mic echo send", "gain", 0.0, 1.0, 0.0),
    linear("Mic reverb send", "gain", 0.0, 1.0, 0.0),
    // 227..233 — v0.1.9 Phase 2 Sound System FX Rack. Append-only.
    boolean("Echo ping pong", false),
    linear("Echo saturation", "gain", 0.0, 1.0, 0.25),
    linear("Echo to reverb send", "gain", 0.0, 1.0, 0.0),
    linear("Reverb pre delay", "ms", 0.0, 120.0, 12.0),
    log("FX return HPF", "Hz", 20.0, 600.0, 80.0),
    linear("FX return level", "gain", 0.0, 1.0, 1.0),
    boolean("FX return kill", false),
    // 234..236 — v0.2.2 channel faders and isolator mode. Append-only.
    linear("Deck A fader", "dB", -60.0, 0.0, 0.0),
    linear("Deck B fader", "dB", -60.0, 0.0, 0.0),
    choice("Isolator mode", ISOLATOR_MODES, 0.0),
    // 237..239 — v0.2.3 deck and mixer feel. Append-only.
    linear("Crossfader cut in", "%", 0.0, 25.0, 1.0),
    linear("Vinyl start", "ms", 0.0, 2_000.0, 10.0),
    linear("Vinyl brake", "ms", 20.0, 2_000.0, 80.0),
    // 240..245 — v0.2.3 Dub Filter drive, sweep and mix. Append-only; the defaults leave the
    // filter as it sounded before.
    linear("Filter drive", "gain", 0.0, 1.0, 0.0),
    log("Filter LFO rate", "Hz", 0.05, 12.0, 0.5),
    linear("Filter LFO depth", "gain", 0.0, 1.0, 0.0),
    linear("Filter mix", "gain", 0.0, 1.0, 1.0),
    boolean("Filter LFO sync", false),
    choice("Filter LFO wave", FILTER_LFO_WAVES, 0.0),
    // 246 — v0.2.4 echo time changes: tape pitch glide or clean crossfade. Append-only.
    choice("Echo time mode", ECHO_TIME_MODES, 0.0),
    // 247..248 — v0.2.4 Mic voice FX. Append-only; the defaults leave the Mic untouched.
    linear("Mic pitch", "st", -12.0, 12.0, 0.0),
    linear("Mic voice filter", "gain", 0.0, 1.0, 0.0),
];

impl ParamId {
    pub const COUNT: usize = 249;

    /// Channel faders: after the isolator and the headphone cue, next to the crossfader.
    pub const DECK_A_FADER: Self = Self(234);
    pub const DECK_B_FADER: Self = Self(235);
    pub const DECK_FADERS: [Self; 2] = [Self::DECK_A_FADER, Self::DECK_B_FADER];
    /// Copied from the saved settings by [`ParamStore::apply_isolator_mode`].
    pub const ISOLATOR_MODE: Self = Self(236);

    /// Deck and mixer feel, copied from the saved settings.
    pub const CROSSFADER_CUT_IN_PCT: Self = Self(237);
    pub const VINYL_START_MS: Self = Self(238);
    pub const VINYL_BRAKE_MS: Self = Self(239);

    pub const FILTER_DRIVE: Self = Self(240);
    pub const FILTER_LFO_RATE_HZ: Self = Self(241);
    pub const FILTER_LFO_DEPTH: Self = Self(242);
    pub const FILTER_MIX: Self = Self(243);
    pub const FILTER_LFO_SYNC: Self = Self(244);
    pub const FILTER_LFO_WAVE: Self = Self(245);

    /// Echo time changes: `0` = TAPE (pitch glide), `1` = CLEAN (crossfade).
    pub const ECHO_TIME_MODE: Self = Self(246);

    /// Mic pitch shift in semitones; `0` is an exact dry bypass.
    pub const MIC_PITCH_ST: Self = Self(247);
    /// Mic megaphone voice filter amount: `0` = dry, `1` = fully filtered.
    pub const MIC_VOICE_FILTER: Self = Self(248);

    pub const DECK_FILTERS: [Self; 2] = [Self(212), Self(213)];
    pub const DECK_RESONANCES: [Self; 2] = [Self(214), Self(215)];

    // v0.1.9 Phase 1 append-only Mic Channel controls.
    pub const MIC_ENABLED: Self = Self(216);
    pub const MIC_GAIN_DB: Self = Self(217);
    pub const MIC_HPF_HZ: Self = Self(218);
    pub const MIC_EQ_LOW_DB: Self = Self(219);
    pub const MIC_EQ_HIGH_DB: Self = Self(220);
    pub const MIC_MUTE: Self = Self(221);
    pub const MIC_TALKOVER_ENABLED: Self = Self(222);
    pub const MIC_TALKOVER_DEPTH_DB: Self = Self(223);
    pub const MIC_TALKOVER_THRESHOLD_DB: Self = Self(224);
    pub const MIC_ECHO_SEND: Self = Self(225);
    pub const MIC_REVERB_SEND: Self = Self(226);

    // v0.1.9 Phase 2 append-only Sound System FX Rack controls.
    pub const ECHO_PING_PONG: Self = Self(227);
    pub const ECHO_SATURATION: Self = Self(228);
    pub const ECHO_TO_REVERB_SEND: Self = Self(229);
    pub const REVERB_PRE_DELAY_MS: Self = Self(230);
    pub const FX_RETURN_HPF_HZ: Self = Self(231);
    pub const FX_RETURN_LEVEL: Self = Self(232);
    pub const FX_RETURN_KILL: Self = Self(233);

    pub const BAND_GAIN: [Self; 4] = [Self(0), Self(1), Self(2), Self(3)];
    pub const BAND_KILL: [Self; 4] = [Self(4), Self(5), Self(6), Self(7)];
    pub const BAND_KILL_MOMENTARY: [Self; 4] = [Self(8), Self(9), Self(10), Self(11)];
    pub const BAND_ECHO_SEND: [Self; 4] = [Self(12), Self(13), Self(14), Self(15)];
    pub const BAND_REVERB_SEND: [Self; 4] = [Self(16), Self(17), Self(18), Self(19)];

    pub const CROSSOVER_SUB_HZ: Self = Self(20);
    pub const CROSSOVER_BASS_HZ: Self = Self(21);
    pub const CROSSOVER_MID_HZ: Self = Self(22);
    pub const DUB_FILTER_ROUTING: Self = Self(23);

    pub const ECHO_TIME_MS: Self = Self(24);
    pub const ECHO_FEEDBACK: Self = Self(25);
    pub const ECHO_TONE: Self = Self(26);
    pub const ECHO_MODULATION: Self = Self(27);
    pub const ECHO_RETURN: Self = Self(28);
    pub const ECHO_SEND: Self = Self(29);
    pub const ECHO_SEND_BANDPASS_HZ: Self = Self(30);
    pub const ECHO_SEND_BANDPASS_Q: Self = Self(31);
    pub const ECHO_PUNCH: Self = Self(32);

    pub const REVERB_DECAY: Self = Self(33);
    pub const REVERB_DAMPING: Self = Self(34);
    pub const REVERB_TONE: Self = Self(35);
    pub const REVERB_RETURN: Self = Self(36);
    pub const REVERB_SEND: Self = Self(37);
    pub const REVERB_SEND_BANDPASS_HZ: Self = Self(38);
    pub const REVERB_SEND_BANDPASS_Q: Self = Self(39);
    pub const REVERB_PUNCH: Self = Self(40);

    pub const FILTER_CUTOFF_HZ: Self = Self(41);
    pub const FILTER_RESONANCE: Self = Self(42);
    pub const FILTER_MODE: Self = Self(43);
    pub const FILTER_ENABLED: Self = Self(44);

    pub const SIREN_WAVEFORM: Self = Self(45);
    pub const SIREN_PITCH_HZ: Self = Self(46);
    pub const SIREN_RATE_HZ: Self = Self(47);
    pub const SIREN_DEPTH: Self = Self(48);
    pub const SIREN_TRIGGER: Self = Self(49);
    pub const SIREN_ECHO_SEND: Self = Self(50);
    pub const SIREN_REVERB_SEND: Self = Self(51);

    pub const SAMPLER_THROUGH_KILLS: Self = Self(52);
    pub const MASTER_GAIN: Self = Self(53);
    pub const LIMITER_CEILING: Self = Self(54);
    pub const TEMPO_BPM: Self = Self(55);

    pub const DECK_GAIN: Self = Self(56);
    pub const DECK_PITCH: Self = Self(57);
    pub const DECK_LOOP: Self = Self(58);
    pub const INPUT_GAIN: Self = Self(59);
    pub const DECK_CUE_SECONDS: Self = Self(60);
    pub const DECK_LOOP_START_SECONDS: Self = Self(61);
    pub const DECK_LOOP_END_SECONDS: Self = Self(62);
    pub const DECK_LOOP_AB: Self = Self(63);
    pub const INPUT_ENABLED: Self = Self(64);
    pub const ECHO_SYNC: Self = Self(65);
    pub const ECHO_DIVISION: Self = Self(66);
    pub const REVERB_TYPE: Self = Self(67);

    pub const SAMPLE_GAIN: [Self; crate::audio::sampler::PAD_COUNT] = [
        Self(68),
        Self(69),
        Self(70),
        Self(71),
        Self(72),
        Self(73),
        Self(74),
        Self(75),
        Self(149),
        Self(150),
        Self(151),
        Self(152),
        Self(153),
        Self(154),
        Self(155),
        Self(156),
    ];
    pub const SAMPLE_ECHO_SEND: [Self; crate::audio::sampler::PAD_COUNT] = [
        Self(76),
        Self(77),
        Self(78),
        Self(79),
        Self(80),
        Self(81),
        Self(82),
        Self(83),
        Self(157),
        Self(158),
        Self(159),
        Self(160),
        Self(161),
        Self(162),
        Self(163),
        Self(164),
    ];
    pub const SAMPLE_REVERB_SEND: [Self; crate::audio::sampler::PAD_COUNT] = [
        Self(84),
        Self(85),
        Self(86),
        Self(87),
        Self(88),
        Self(89),
        Self(90),
        Self(91),
        Self(165),
        Self(166),
        Self(167),
        Self(168),
        Self(169),
        Self(170),
        Self(171),
        Self(172),
    ];
    pub const SIREN_DRY: Self = Self(92);
    pub const SIREN_LATCH: Self = Self(93);

    pub const SAMPLE_PLAY_MODE: [Self; crate::audio::sampler::PAD_COUNT] = [
        Self(173),
        Self(174),
        Self(175),
        Self(176),
        Self(177),
        Self(178),
        Self(179),
        Self(180),
        Self(181),
        Self(182),
        Self(183),
        Self(184),
        Self(185),
        Self(186),
        Self(187),
        Self(188),
    ];
    pub const SAMPLE_START: [Self; crate::audio::sampler::PAD_COUNT] = [
        Self(189),
        Self(190),
        Self(191),
        Self(192),
        Self(193),
        Self(194),
        Self(195),
        Self(196),
        Self(197),
        Self(198),
        Self(199),
        Self(200),
        Self(201),
        Self(202),
        Self(203),
        Self(204),
    ];

    // Phase 2 append-only clock and key-lock controls.
    pub const DECK_A_SYNC: Self = Self(205);
    pub const DECK_B_SYNC: Self = Self(206);
    pub const DECK_A_MASTER: Self = Self(207);
    pub const DECK_B_MASTER: Self = Self(208);
    pub const DECK_A_KEY_LOCK: Self = Self(209);
    pub const DECK_B_KEY_LOCK: Self = Self(210);
    pub const ECHO_CLOCK_SYNC: Self = Self(211);

    /// Deck A aliases. The 0.1.0 `DECK_*` slots keep their original names, keys and indices.
    pub const DECK_A_GAIN: Self = Self::DECK_GAIN;
    pub const DECK_A_PITCH: Self = Self::DECK_PITCH;
    pub const DECK_A_LOOP: Self = Self::DECK_LOOP;
    pub const DECK_A_CUE_SECONDS: Self = Self::DECK_CUE_SECONDS;
    pub const DECK_A_LOOP_START_SECONDS: Self = Self::DECK_LOOP_START_SECONDS;
    pub const DECK_A_LOOP_END_SECONDS: Self = Self::DECK_LOOP_END_SECONDS;
    pub const DECK_A_LOOP_AB: Self = Self::DECK_LOOP_AB;

    pub const DECK_B_GAIN: Self = Self(94);
    pub const DECK_B_PITCH: Self = Self(95);
    pub const DECK_B_LOOP: Self = Self(96);
    pub const DECK_B_CUE_SECONDS: Self = Self(97);
    pub const DECK_B_LOOP_START_SECONDS: Self = Self(98);
    pub const DECK_B_LOOP_END_SECONDS: Self = Self(99);
    pub const DECK_B_LOOP_AB: Self = Self(100);
    pub const DECK_A_NUDGE: Self = Self(101);
    pub const DECK_B_NUDGE: Self = Self(102);
    pub const CROSSFADER: Self = Self(103);
    pub const CROSSFADER_CURVE: Self = Self(104);
    pub const DECK_A_CUE: Self = Self(105);
    pub const DECK_B_CUE: Self = Self(106);
    pub const CUE_MIX: Self = Self(107);
    pub const CUE_SPLIT_MONO: Self = Self(108);

    pub const BAND_GAIN_B: [Self; 4] = [Self(109), Self(110), Self(111), Self(112)];
    pub const BAND_KILL_B: [Self; 4] = [Self(113), Self(114), Self(115), Self(116)];
    pub const BAND_KILL_MOMENTARY_B: [Self; 4] = [Self(117), Self(118), Self(119), Self(120)];
    pub const BAND_GAINS: [[Self; 4]; 2] = [Self::BAND_GAIN, Self::BAND_GAIN_B];
    pub const BAND_KILLS: [[Self; 4]; 2] = [Self::BAND_KILL, Self::BAND_KILL_B];
    pub const BAND_KILL_MOMENTARIES: [[Self; 4]; 2] =
        [Self::BAND_KILL_MOMENTARY, Self::BAND_KILL_MOMENTARY_B];
    pub const DECK_A_ECHO_SEND: Self = Self(121);
    pub const DECK_A_REVERB_SEND: Self = Self(122);
    pub const DECK_B_ECHO_SEND: Self = Self(123);
    pub const DECK_B_REVERB_SEND: Self = Self(124);
    pub const DECK_ECHO_SENDS: [Self; 2] = [Self::DECK_A_ECHO_SEND, Self::DECK_B_ECHO_SEND];
    pub const DECK_REVERB_SENDS: [Self; 2] = [Self::DECK_A_REVERB_SEND, Self::DECK_B_REVERB_SEND];
    pub const SINGLE_DECK_MODE: Self = Self(125);
    pub const INPUT_ROUTING: Self = Self(126);
    pub const DECK_A_SOURCE: Self = Self(127);
    pub const DECK_B_SOURCE: Self = Self(128);
    pub const ECHO_ENABLED: Self = Self(129);
    pub const REVERB_ENABLED: Self = Self(130);
    pub const AUX_PUNCH_ENABLED: Self = Self(131);
    pub const SIREN_ENABLED: Self = Self(132);
    pub const DUB_DRIVE_ENABLED: Self = Self(133);
    pub const DUB_DRIVE_AMOUNT: Self = Self(134);
    pub const DUB_DRIVE_MIX: Self = Self(135);
    pub const TREMOLO_ENABLED: Self = Self(136);
    pub const TREMOLO_RATE_HZ: Self = Self(137);
    pub const TREMOLO_DEPTH: Self = Self(138);
    pub const COLOR_FILTER_ENABLED: Self = Self(139);
    pub const COLOR_FILTER_SWEEP: Self = Self(140);
    pub const COLOR_FILTER_RESONANCE: Self = Self(141);
    pub const BUS_GLUE_ENABLED: Self = Self(142);
    pub const BUS_GLUE_THRESHOLD_DB: Self = Self(143);
    pub const BUS_GLUE_MIX: Self = Self(144);
    pub const DECK_A_FX_ENABLED: Self = Self(145);
    pub const DECK_B_FX_ENABLED: Self = Self(146);
    pub const PHONES_LEVEL: Self = Self(147);
    pub const SIREN_LFO_SHAPE: Self = Self(148);

    /// Deck-indexed universal FX enable, aligned with every other `DECK_*` parameter group.
    pub const DECK_FX_ENABLED: [Self; 2] = [Self::DECK_A_FX_ENABLED, Self::DECK_B_FX_ENABLED];
    /// Phase 2 per-deck sync and key-lock groups.
    pub const DECK_SYNCS: [Self; 2] = [Self::DECK_A_SYNC, Self::DECK_B_SYNC];
    pub const DECK_MASTERS: [Self; 2] = [Self::DECK_A_MASTER, Self::DECK_B_MASTER];
    pub const DECK_KEY_LOCKS: [Self; 2] = [Self::DECK_A_KEY_LOCK, Self::DECK_B_KEY_LOCK];

    /// Deck-indexed parameter groups used by the dual-deck engine and UI.
    /// Input trims: before the isolator and the headphone cue.
    pub const DECK_GAINS: [Self; 2] = [Self::DECK_A_GAIN, Self::DECK_B_GAIN];
    pub const DECK_PITCHES: [Self; 2] = [Self::DECK_A_PITCH, Self::DECK_B_PITCH];
    pub const DECK_LOOPS: [Self; 2] = [Self::DECK_A_LOOP, Self::DECK_B_LOOP];
    pub const DECK_CUE_POINTS: [Self; 2] = [Self::DECK_A_CUE_SECONDS, Self::DECK_B_CUE_SECONDS];
    pub const DECK_LOOP_STARTS: [Self; 2] = [
        Self::DECK_A_LOOP_START_SECONDS,
        Self::DECK_B_LOOP_START_SECONDS,
    ];
    pub const DECK_LOOP_ENDS: [Self; 2] =
        [Self::DECK_A_LOOP_END_SECONDS, Self::DECK_B_LOOP_END_SECONDS];
    pub const DECK_LOOP_ABS: [Self; 2] = [Self::DECK_A_LOOP_AB, Self::DECK_B_LOOP_AB];
    pub const DECK_NUDGES: [Self; 2] = [Self::DECK_A_NUDGE, Self::DECK_B_NUDGE];
    pub const DECK_MONITOR_CUES: [Self; 2] = [Self::DECK_A_CUE, Self::DECK_B_CUE];
    pub const DECK_SOURCES: [Self; 2] = [Self::DECK_A_SOURCE, Self::DECK_B_SOURCE];

    pub fn index(self) -> usize {
        usize::from(self.0)
    }

    /// Constructs an ID from a store index. Intended for iteration and tests.
    pub fn from_index(index: usize) -> Self {
        assert!(index < Self::COUNT, "parameter index out of range");
        Self(index as u16)
    }

    pub fn all() -> impl Iterator<Item = Self> {
        (0..Self::COUNT).map(Self::from_index)
    }

    pub fn spec(self) -> ParamSpec {
        SPECS[self.index()]
    }

    pub fn name(self) -> &'static str {
        self.spec().name
    }

    /// Stable human-readable key used by presets and mapping profiles.
    pub fn key(self) -> String {
        slug(self.spec().name)
    }

    pub fn from_key(key: &str) -> Option<Self> {
        static KEY_MAP: std::sync::OnceLock<std::collections::HashMap<String, ParamId>> =
            std::sync::OnceLock::new();
        KEY_MAP
            .get_or_init(|| Self::all().map(|id| (id.key(), id)).collect())
            .get(key)
            .copied()
    }

    /// Legacy master-insert slots kept addressable for old presets and mapping profiles.
    ///
    /// `DUB_DRIVE_*` (133–135) and `TREMOLO_*` (136–138) no longer have DSP behind them:
    /// Colour Filter and Bus Glue replaced that rack. They stay in the table so a v1 preset
    /// or mapping still deserializes, but they are not offered as active MIDI Learn targets.
    pub fn is_inert_legacy(self) -> bool {
        matches!(self.0, 133..=138)
    }

    /// Whether a parameter belongs in the active MIDI Learn surface.
    ///
    /// The isolator mode and the feel values belong to the settings; a MIDI change would be lost
    /// at the next launch.
    pub fn is_midi_learnable(self) -> bool {
        !self.is_inert_legacy()
            && !matches!(
                self,
                Self::ISOLATOR_MODE
                    | Self::CROSSFADER_CUT_IN_PCT
                    | Self::VINYL_START_MS
                    | Self::VINYL_BRAKE_MS
            )
    }

    /// `(deck, band)` when this is an isolator band gain.
    pub fn band_gain_slot(self) -> Option<(usize, usize)> {
        Self::BAND_GAINS.iter().enumerate().find_map(|(deck, ids)| {
            ids.iter()
                .position(|&id| id == self)
                .map(|band| (deck, band))
        })
    }
}

fn slug(name: &str) -> String {
    let mut key = String::with_capacity(name.len());
    let mut separator = false;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            if separator && !key.is_empty() {
                key.push('_');
            }
            key.push(character.to_ascii_lowercase());
            separator = false;
        } else {
            separator = true;
        }
    }
    key
}

/// Lock-free atomic parameter storage shared by UI, MIDI, presets, and the audio graph.
pub struct ParamStore {
    values: Box<[AtomicU32]>,
}

impl Default for ParamStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ParamStore {
    pub fn new() -> Self {
        let values = (0..ParamId::COUNT)
            .map(|index| AtomicU32::new(SPECS[index].clamp(SPECS[index].default).to_bits()))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self { values }
    }

    pub fn get(&self, id: ParamId) -> f32 {
        f32::from_bits(self.values[id.index()].load(ORDER))
    }

    pub fn set(&self, id: ParamId, value: f32) {
        let value = id.spec().clamp(value);
        // `CLK` selects the clock BPM source; without tempo sync it has no effect. Keep the
        // invariant `ECHO_CLOCK_SYNC => ECHO_SYNC` at the store so UI, MIDI and presets cannot
        // leave a lit CLK silently doing nothing. Turning CLK off leaves ECHO_SYNC untouched;
        // turning tempo sync off clears CLK.
        if id == ParamId::ECHO_CLOCK_SYNC && value >= 0.5 {
            self.values[ParamId::ECHO_SYNC.index()].store(1.0_f32.to_bits(), ORDER);
        }
        self.values[id.index()].store(value.to_bits(), ORDER);
        if id == ParamId::ECHO_SYNC && value < 0.5 {
            self.values[ParamId::ECHO_CLOCK_SYNC.index()].store(0.0_f32.to_bits(), ORDER);
        }
    }

    pub fn get_bool(&self, id: ParamId) -> bool {
        self.get(id) >= 0.5
    }

    pub fn set_bool(&self, id: ParamId, value: bool) {
        self.set(id, if value { 1.0 } else { 0.0 });
    }

    pub fn get_choice(&self, id: ParamId) -> usize {
        self.get(id).round().max(0.0) as usize
    }

    pub fn isolator_mode(&self) -> IsolatorMode {
        IsolatorMode::from_choice(self.get_choice(ParamId::ISOLATOR_MODE))
    }

    /// Sets the mode and its split frequencies. Stored band gains and kills stay as they are.
    pub fn apply_isolator_mode(&self, mode: IsolatorMode) {
        self.apply_isolator_mode_with_overrides(mode, None);
    }

    /// As [`Self::apply_isolator_mode`], with the user's split frequencies in place of the mode's
    /// when given.
    pub fn apply_isolator_mode_with_overrides(
        &self,
        mode: IsolatorMode,
        custom_crossovers: Option<crate::preset::CustomCrossoversHz>,
    ) {
        self.set(ParamId::ISOLATOR_MODE, mode as usize as f32);
        let [sub, bass, mid] = custom_crossovers.map_or_else(
            || mode.crossovers_hz(),
            |custom| {
                let custom = custom.clamped();
                [custom.sub_hz, custom.bass_hz, custom.mid_hz]
            },
        );
        self.set(ParamId::CROSSOVER_SUB_HZ, sub);
        self.set(ParamId::CROSSOVER_BASS_HZ, bass);
        self.set(ParamId::CROSSOVER_MID_HZ, mid);
    }

    /// The gain a band plays at in the current mode. The engine, the screen and MIDI must all use
    /// this instead of the stored value, which may be above the mode's cap.
    pub fn effective_band_db(&self, deck: usize, band: usize) -> f32 {
        let mode = self.isolator_mode();
        let source = if mode == IsolatorMode::Standard && band == 0 {
            1
        } else {
            band
        };
        self.get(ParamId::BAND_GAINS[deck][source])
            .min(mode.cap_db())
    }

    /// Whether a KILL or HOLD cuts this band in the current mode. In Standard, one on either low
    /// band cuts all of LOW.
    pub fn effective_band_killed(&self, deck: usize, band: usize) -> bool {
        self.isolator_mode().linked_bands(band).iter().any(|&band| {
            self.get_bool(ParamId::BAND_KILLS[deck][band])
                || self.get_bool(ParamId::BAND_KILL_MOMENTARIES[deck][band])
        })
    }

    /// Flips a latched KILL. In Standard, LOW joins two bands: turning it off clears both latches,
    /// or a hidden one would keep LOW silent. Screen, keyboard and MIDI all use this.
    pub fn toggle_band_kill(&self, deck: usize, band: usize) {
        let linked = self.isolator_mode().linked_bands(band);
        let ids = ParamId::BAND_KILLS[deck];
        if linked.iter().any(|&band| self.get_bool(ids[band])) {
            for &band in linked {
                self.set_bool(ids[band], false);
            }
        } else {
            self.set_bool(ids[band], true);
        }
    }

    pub fn reset(&self) {
        for id in ParamId::all() {
            self.set(id, id.spec().default);
        }
    }

    /// Returns a full snapshot in stable `ParamId` order. Preset serialization builds on this.
    pub fn snapshot(&self) -> Vec<(ParamId, f32)> {
        ParamId::all().map(|id| (id, self.get(id))).collect()
    }

    pub fn default_values() -> Vec<f32> {
        ParamId::all().map(|id| id.spec().default).collect()
    }

    /// Applies a full value vector in one UI-side batch, writing only parameters that differ.
    pub fn apply_values(&self, values: &[f32]) {
        for id in ParamId::all() {
            if let Some(value) = values.get(id.index()) {
                let value = id.spec().clamp(*value);
                if self.get(id).to_bits() != value.to_bits() {
                    self.set(id, value);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_ids_and_keys_are_aligned_and_frozen() {
        {
            // Every parameter has an aligned id a unique key and a default in range.
            assert_eq!(SPECS.len(), ParamId::COUNT);
            let store = ParamStore::new();
            for index in 0..ParamId::COUNT {
                let id = ParamId::from_index(index);
                assert_eq!(id.index(), index);
                let key = id.key();
                assert!(!key.is_empty(), "empty key for {}", id.name());
                // A duplicate key would resolve to the first parameter that uses it.
                assert_eq!(ParamId::from_key(&key), Some(id));
                let (spec, value) = (id.spec(), store.get(id));
                assert!(
                    (spec.min..=spec.max).contains(&value),
                    "default for {} ({value}) is outside {}..={}",
                    id.name(),
                    spec.min,
                    spec.max
                );
            }
            assert_eq!(ParamId::BAND_GAIN[0].key(), "sub_gain");
            assert_eq!(ParamId::SAMPLE_GAIN[0].key(), "pad_1_gain");
        }
        {
            // Zero one parameter indices and keys are frozen.
            // These are the 0.1.0 deck/transport slots. Never renumber them.
            assert_eq!(ParamId::DECK_GAIN.index(), 56);
            assert_eq!(ParamId::DECK_PITCH.index(), 57);
            assert_eq!(ParamId::DECK_LOOP.index(), 58);
            assert_eq!(ParamId::DECK_CUE_SECONDS.index(), 60);
            assert_eq!(ParamId::DECK_LOOP_START_SECONDS.index(), 61);
            assert_eq!(ParamId::DECK_LOOP_END_SECONDS.index(), 62);
            assert_eq!(ParamId::DECK_LOOP_AB.index(), 63);
            assert_eq!(ParamId::DECK_GAIN.key(), "deck_gain");
            assert_eq!(ParamId::DECK_PITCH.key(), "deck_pitch");
            assert_eq!(ParamId::DECK_LOOP.key(), "deck_loop");
            assert_eq!(ParamId::DECK_CUE_SECONDS.key(), "cue_point");
            assert_eq!(ParamId::DECK_LOOP_START_SECONDS.key(), "loop_a");
            assert_eq!(ParamId::DECK_LOOP_END_SECONDS.key(), "loop_b");
            assert_eq!(ParamId::DECK_LOOP_AB.key(), "a_b_loop");
            assert_eq!(ParamId::DECK_A_GAIN, ParamId::DECK_GAIN);
            assert_eq!(ParamId::DECK_B_GAIN.index(), 94);
            assert_eq!(ParamId::CROSSFADER.index(), 103);
            assert_eq!(ParamId::CROSSFADER.key(), "crossfader");
            assert_eq!(ParamId::CROSSFADER_CURVE.key(), "crossfader_curve");
            assert_eq!(ParamId::DECK_A_CUE.key(), "deck_a_cue");
            assert_eq!(ParamId::DECK_B_CUE.key(), "deck_b_cue");
            assert_eq!(ParamId::CUE_MIX.key(), "cue_mix");
            assert_eq!(ParamId::CUE_SPLIT_MONO.key(), "cue_split_mono");
            assert_eq!(ParamId::BAND_GAIN_B[0].index(), 109);
            assert_eq!(ParamId::BAND_GAIN_B[3].index(), 112);
            assert_eq!(ParamId::BAND_KILL_B[0].index(), 113);
            assert_eq!(ParamId::BAND_KILL_MOMENTARY_B[3].index(), 120);
            assert_eq!(ParamId::DECK_A_ECHO_SEND.index(), 121);
            assert_eq!(ParamId::DECK_B_REVERB_SEND.index(), 124);
            assert_eq!(ParamId::SINGLE_DECK_MODE.index(), 125);
            assert_eq!(ParamId::INPUT_ROUTING.index(), 126);
            assert_eq!(ParamId::DECK_A_SOURCE.index(), 127);
            assert_eq!(ParamId::DECK_B_SOURCE.index(), 128);
            assert_eq!(ParamId::BAND_GAIN_B[0].key(), "deck_b_sub_gain");
            assert_eq!(ParamId::BAND_KILL_B[1].key(), "deck_b_bass_kill");
            assert_eq!(
                ParamId::BAND_KILL_MOMENTARY_B[2].key(),
                "deck_b_mids_kill_momentary"
            );
            assert_eq!(ParamId::DECK_A_ECHO_SEND.key(), "deck_a_echo_send");
            assert_eq!(ParamId::DECK_B_REVERB_SEND.key(), "deck_b_reverb_send");
            assert_eq!(ParamId::SINGLE_DECK_MODE.key(), "single_deck_mode");
            assert_eq!(ParamId::INPUT_ROUTING.key(), "input_routing");
            assert_eq!(ParamId::DECK_A_SOURCE.key(), "deck_a_source");
            assert_eq!(ParamId::DECK_B_SOURCE.key(), "deck_b_source");
            assert_eq!(ParamId::DECK_A_SOURCE.spec().variants, &["File", "Live"]);
            assert_eq!(ParamId::COLOR_FILTER_ENABLED.index(), 139);
            assert_eq!(ParamId::COLOR_FILTER_SWEEP.index(), 140);
            assert_eq!(ParamId::COLOR_FILTER_RESONANCE.index(), 141);
            assert_eq!(ParamId::BUS_GLUE_ENABLED.index(), 142);
            assert_eq!(ParamId::BUS_GLUE_THRESHOLD_DB.index(), 143);
            assert_eq!(ParamId::BUS_GLUE_MIX.index(), 144);
            assert_eq!(ParamId::DECK_A_FX_ENABLED.index(), 145);
            assert_eq!(ParamId::DECK_B_FX_ENABLED.index(), 146);
            assert_eq!(ParamId::PHONES_LEVEL.index(), 147);
            assert_eq!(ParamId::SIREN_LFO_SHAPE.index(), 148);
            assert_eq!(ParamId::SAMPLE_GAIN[0].index(), 68);
            assert_eq!(ParamId::SAMPLE_GAIN[15].index(), 156);
            assert_eq!(ParamId::SAMPLE_ECHO_SEND[0].index(), 76);
            assert_eq!(ParamId::SAMPLE_ECHO_SEND[15].index(), 164);
            assert_eq!(ParamId::SAMPLE_REVERB_SEND[0].index(), 84);
            assert_eq!(ParamId::SAMPLE_REVERB_SEND[15].index(), 172);
            assert_eq!(ParamId::SAMPLE_PLAY_MODE[0].index(), 173);
            assert_eq!(ParamId::SAMPLE_PLAY_MODE[15].index(), 188);
            assert_eq!(ParamId::SAMPLE_START[0].index(), 189);
            assert_eq!(ParamId::SAMPLE_START[15].index(), 204);
            assert_eq!(ParamId::DECK_A_SYNC.index(), 205);
            assert_eq!(ParamId::DECK_B_SYNC.index(), 206);
            assert_eq!(ParamId::DECK_A_MASTER.index(), 207);
            assert_eq!(ParamId::DECK_B_MASTER.index(), 208);
            assert_eq!(ParamId::DECK_A_KEY_LOCK.index(), 209);
            assert_eq!(ParamId::DECK_B_KEY_LOCK.index(), 210);
            assert_eq!(ParamId::ECHO_CLOCK_SYNC.index(), 211);
            assert_eq!(
                ParamId::DECK_SYNCS,
                [ParamId::DECK_A_SYNC, ParamId::DECK_B_SYNC]
            );
            assert_eq!(
                ParamId::DECK_MASTERS,
                [ParamId::DECK_A_MASTER, ParamId::DECK_B_MASTER]
            );
            assert_eq!(
                ParamId::DECK_KEY_LOCKS,
                [ParamId::DECK_A_KEY_LOCK, ParamId::DECK_B_KEY_LOCK]
            );
            assert_eq!(ParamId::MIC_ENABLED.index(), 216);
            assert_eq!(ParamId::MIC_GAIN_DB.index(), 217);
            assert_eq!(ParamId::MIC_HPF_HZ.index(), 218);
            assert_eq!(ParamId::MIC_EQ_LOW_DB.index(), 219);
            assert_eq!(ParamId::MIC_EQ_HIGH_DB.index(), 220);
            assert_eq!(ParamId::MIC_MUTE.index(), 221);
            assert_eq!(ParamId::MIC_TALKOVER_ENABLED.index(), 222);
            assert_eq!(ParamId::MIC_TALKOVER_DEPTH_DB.index(), 223);
            assert_eq!(ParamId::MIC_TALKOVER_THRESHOLD_DB.index(), 224);
            assert_eq!(ParamId::MIC_ECHO_SEND.index(), 225);
            assert_eq!(ParamId::MIC_REVERB_SEND.index(), 226);
            assert_eq!(ParamId::MIC_ENABLED.key(), "mic_enabled");
            assert_eq!(ParamId::MIC_GAIN_DB.key(), "mic_gain");
            assert_eq!(ParamId::MIC_HPF_HZ.key(), "mic_hpf");
            assert_eq!(ParamId::MIC_EQ_LOW_DB.key(), "mic_eq_low");
            assert_eq!(ParamId::MIC_EQ_HIGH_DB.key(), "mic_eq_high");
            assert_eq!(ParamId::MIC_MUTE.key(), "mic_mute");
            assert_eq!(ParamId::MIC_TALKOVER_ENABLED.key(), "mic_talkover_enabled");
            assert_eq!(ParamId::MIC_TALKOVER_DEPTH_DB.key(), "mic_talkover_depth");
            assert_eq!(
                ParamId::MIC_TALKOVER_THRESHOLD_DB.key(),
                "mic_talkover_threshold"
            );
            assert_eq!(ParamId::MIC_ECHO_SEND.key(), "mic_echo_send");
            assert_eq!(ParamId::MIC_REVERB_SEND.key(), "mic_reverb_send");
            assert_eq!(ParamId::MIC_HPF_HZ.spec().format(0.0), "OFF");
            assert_eq!(ParamId::ECHO_PING_PONG.index(), 227);
            assert_eq!(ParamId::ECHO_SATURATION.index(), 228);
            assert_eq!(ParamId::ECHO_TO_REVERB_SEND.index(), 229);
            assert_eq!(ParamId::REVERB_PRE_DELAY_MS.index(), 230);
            assert_eq!(ParamId::FX_RETURN_HPF_HZ.index(), 231);
            assert_eq!(ParamId::FX_RETURN_LEVEL.index(), 232);
            assert_eq!(ParamId::FX_RETURN_KILL.index(), 233);
            assert_eq!(ParamId::ECHO_PING_PONG.key(), "echo_ping_pong");
            assert_eq!(ParamId::ECHO_SATURATION.key(), "echo_saturation");
            assert_eq!(ParamId::ECHO_TO_REVERB_SEND.key(), "echo_to_reverb_send");
            assert_eq!(ParamId::REVERB_PRE_DELAY_MS.key(), "reverb_pre_delay");
            assert_eq!(ParamId::FX_RETURN_HPF_HZ.key(), "fx_return_hpf");
            assert_eq!(ParamId::FX_RETURN_LEVEL.key(), "fx_return_level");
            assert_eq!(ParamId::FX_RETURN_KILL.key(), "fx_return_kill");
            assert_eq!(ParamId::DECK_A_FADER.index(), 234);
            assert_eq!(ParamId::DECK_B_FADER.index(), 235);
            assert_eq!(ParamId::ISOLATOR_MODE.index(), 236);
            assert_eq!(ParamId::DECK_A_FADER.key(), "deck_a_fader");
            assert_eq!(ParamId::DECK_B_FADER.key(), "deck_b_fader");
            assert_eq!(ParamId::ISOLATOR_MODE.key(), "isolator_mode");
            assert_eq!(ParamId::CROSSFADER_CUT_IN_PCT.index(), 237);
            assert_eq!(ParamId::VINYL_START_MS.index(), 238);
            assert_eq!(ParamId::VINYL_BRAKE_MS.index(), 239);
            assert_eq!(ParamId::CROSSFADER_CUT_IN_PCT.key(), "crossfader_cut_in");
            assert_eq!(ParamId::VINYL_START_MS.key(), "vinyl_start");
            assert_eq!(ParamId::VINYL_BRAKE_MS.key(), "vinyl_brake");
            assert_eq!(ParamId::FILTER_DRIVE.index(), 240);
            assert_eq!(ParamId::FILTER_LFO_WAVE.index(), 245);
            assert_eq!(ParamId::FILTER_LFO_RATE_HZ.key(), "filter_lfo_rate");
            assert_eq!(ParamId::COUNT, 249);
            assert_eq!(ParamId::MIC_PITCH_ST.index(), 247);
            assert_eq!(ParamId::MIC_VOICE_FILTER.index(), 248);
            assert_eq!(ParamId::MIC_PITCH_ST.key(), "mic_pitch");
            assert_eq!(ParamId::MIC_VOICE_FILTER.key(), "mic_voice_filter");
            assert_eq!(ParamId::ECHO_TIME_MODE.index(), 246);
            assert_eq!(ParamId::ECHO_TIME_MODE.key(), "echo_time_mode");
            let mode = ParamId::ECHO_TIME_MODE.spec();
            assert_eq!(mode.default, 0.0);
            assert_eq!(mode.format(0.0), "TAPE");
            assert_eq!(mode.format(1.0), "CLEAN");
            assert_eq!(mode.clamp(-3.0), 0.0);
            assert_eq!(mode.clamp(7.0), 1.0);
            assert_eq!(mode.clamp(f32::NAN), 0.0);
            assert_eq!(ParamId::SAMPLE_PLAY_MODE[0].key(), "pad_1_play_mode");
            assert_eq!(ParamId::SAMPLE_PLAY_MODE[15].key(), "pad_16_play_mode");
            assert_eq!(ParamId::SAMPLE_START[0].key(), "pad_1_start");
            assert_eq!(ParamId::SAMPLE_START[15].key(), "pad_16_start");
            assert_eq!(
                ParamId::SAMPLE_PLAY_MODE[0].spec().variants,
                &["OneShot", "Loop"]
            );
            assert_eq!(ParamId::SIREN_LFO_SHAPE.key(), "siren_lfo_shape");
            assert_eq!(
                ParamId::SIREN_LFO_SHAPE.spec().variants,
                &["Sine", "Square", "Ramp Down", "Ramp Up", "Chopper", "Clash"]
            );
            assert_eq!(
                ParamId::DECK_FX_ENABLED,
                [ParamId::DECK_A_FX_ENABLED, ParamId::DECK_B_FX_ENABLED]
            );
            assert_eq!(ParamId::COLOR_FILTER_SWEEP.key(), "color_filter_sweep");
            assert_eq!(ParamId::BUS_GLUE_THRESHOLD_DB.key(), "bus_glue_threshold");
            assert_eq!(ParamId::DECK_A_FX_ENABLED.key(), "deck_a_fx_enabled");
            assert_eq!(ParamId::DECK_A_SYNC.key(), "deck_a_sync");
            assert_eq!(ParamId::DECK_B_SYNC.key(), "deck_b_sync");
            assert_eq!(ParamId::DECK_A_MASTER.key(), "deck_a_master");
            assert_eq!(ParamId::DECK_B_MASTER.key(), "deck_b_master");
            assert_eq!(ParamId::DECK_A_KEY_LOCK.key(), "deck_a_key_lock");
            assert_eq!(ParamId::DECK_B_KEY_LOCK.key(), "deck_b_key_lock");
            assert_eq!(ParamId::ECHO_CLOCK_SYNC.key(), "echo_clock_sync");
            assert_eq!(ParamId::PHONES_LEVEL.key(), "phones_level");
        }
        {
            // Legacy insert slots are addressable but not active learn targets.
            let legacy = [
                ParamId::DUB_DRIVE_ENABLED,
                ParamId::DUB_DRIVE_AMOUNT,
                ParamId::DUB_DRIVE_MIX,
                ParamId::TREMOLO_ENABLED,
                ParamId::TREMOLO_RATE_HZ,
                ParamId::TREMOLO_DEPTH,
            ];
            for id in legacy {
                assert!(id.is_inert_legacy(), "{} should be inert", id.name());
                assert!(
                    !id.is_midi_learnable(),
                    "{} should not be an active learn target",
                    id.name()
                );
                // Old mapping files still address these by stable key.
                assert_eq!(ParamId::from_key(&id.key()), Some(id));
            }

            let active = [
                ParamId::COLOR_FILTER_ENABLED,
                ParamId::COLOR_FILTER_SWEEP,
                ParamId::COLOR_FILTER_RESONANCE,
                ParamId::BUS_GLUE_ENABLED,
                ParamId::BUS_GLUE_THRESHOLD_DB,
                ParamId::BUS_GLUE_MIX,
                ParamId::DECK_A_FX_ENABLED,
                ParamId::DECK_B_FX_ENABLED,
                ParamId::PHONES_LEVEL,
                ParamId::SIREN_LFO_SHAPE,
            ];
            for id in active {
                assert!(!id.is_inert_legacy(), "{} is not legacy", id.name());
                assert!(id.is_midi_learnable(), "{} must be learnable", id.name());
                assert_eq!(ParamId::from_key(&id.key()), Some(id));
            }
        }
    }

    #[test]
    fn values_clamp_and_echo_sync_stays_consistent() {
        {
            // Values clamp reject nan and round choices one by one or in bulk.
            let store = ParamStore::new();
            store.set(ParamId::MASTER_GAIN, 99.0);
            assert_eq!(store.get(ParamId::MASTER_GAIN), 12.0);
            store.set(ParamId::MASTER_GAIN, -99.0);
            assert_eq!(store.get(ParamId::MASTER_GAIN), -60.0);
            store.set(ParamId::MASTER_GAIN, f32::NAN);
            assert_eq!(store.get(ParamId::MASTER_GAIN), 0.0);
            store.set(ParamId::FILTER_MODE, 1.6);
            assert_eq!(store.get_choice(ParamId::FILTER_MODE), 2);
            store.set_bool(ParamId::BAND_KILL[1], true);
            assert!(store.get_bool(ParamId::BAND_KILL[1]));

            // Bulk values clamp the same way. A short list leaves later parameters alone.
            let mut values = ParamStore::default_values();
            values[ParamId::MASTER_GAIN.index()] = 99.0;
            store.apply_values(&values[..10]);
            assert_eq!(store.get(ParamId::MASTER_GAIN), 0.0);
            store.apply_values(&values);
            assert_eq!(store.get(ParamId::MASTER_GAIN), 12.0);
        }
        {
            // Echo clock sync requires tempo sync and never clears it when turned off.
            let store = ParamStore::new();
            assert!(!store.get_bool(ParamId::ECHO_SYNC));
            assert!(!store.get_bool(ParamId::ECHO_CLOCK_SYNC));

            // Turning CLK on enables tempo sync first, so the audio thread cannot see CLK alone.
            store.set_bool(ParamId::ECHO_CLOCK_SYNC, true);
            assert!(store.get_bool(ParamId::ECHO_CLOCK_SYNC));
            assert!(store.get_bool(ParamId::ECHO_SYNC));

            // Turning CLK off leaves tempo sync alone.
            store.set_bool(ParamId::ECHO_CLOCK_SYNC, false);
            assert!(!store.get_bool(ParamId::ECHO_CLOCK_SYNC));
            assert!(store.get_bool(ParamId::ECHO_SYNC));

            // Turning tempo sync off clears CLK so it cannot stay lit as a no-op.
            store.set_bool(ParamId::ECHO_CLOCK_SYNC, true);
            store.set_bool(ParamId::ECHO_SYNC, false);
            assert!(!store.get_bool(ParamId::ECHO_SYNC));
            assert!(!store.get_bool(ParamId::ECHO_CLOCK_SYNC));

            // A preset applying SYNC=false before CLK=true still ends with both on.
            let mut values = ParamStore::default_values();
            values[ParamId::ECHO_SYNC.index()] = 0.0;
            values[ParamId::ECHO_CLOCK_SYNC.index()] = 1.0;
            store.apply_values(&values);
            assert!(store.get_bool(ParamId::ECHO_CLOCK_SYNC));
            assert!(store.get_bool(ParamId::ECHO_SYNC));

            store.reset();
            assert!(!store.get_bool(ParamId::ECHO_SYNC));
            assert!(!store.get_bool(ParamId::ECHO_CLOCK_SYNC));
        }
    }

    #[test]
    fn laws_and_isolator_modes_round_trip() {
        {
            // Log and fader laws round trip with unity near three quarters.
            let spec = ParamId::FILTER_CUTOFF_HZ.spec();
            for normalized in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let round_trip = spec.normalize(spec.denormalize(normalized));
                assert!((round_trip - normalized).abs() < 1.0e-4);
            }
            for (db, position) in [(-60.0, 0.0), (0.0, 0.72), (12.0, 1.0)] {
                assert!((gain_db_to_fader(db) - position).abs() < 1.0e-6, "{db} dB");
                assert!(
                    (gain_db_from_fader(position) - db).abs() < 1.0e-6,
                    "{db} dB"
                );
            }
            assert_eq!(format_gain_db(-60.0), "−∞ dB");
            assert_eq!(format_gain_db(0.0), "+0.0 dB");
        }
        {
            // Isolator and channel laws hit their marks and round trip.
            for mode in IsolatorMode::ALL {
                let cap = mode.cap_db();
                assert_eq!(band_knob_to_db(0.5, cap), 0.0);
                assert_eq!(band_knob_from_db(0.0, cap), 0.5);
                assert_eq!(band_knob_to_db(0.0, cap), GAIN_MIN_DB);
                assert_eq!(band_knob_from_db(GAIN_MIN_DB, cap), 0.0);
                assert_eq!(band_fader_from_db(0.0, cap), GAIN_UNITY_FADER);
                assert_eq!(band_fader_to_db(GAIN_UNITY_FADER, cap), 0.0);
                for (to_db, from_db) in [
                    (
                        band_knob_to_db as fn(f32, f32) -> f32,
                        band_knob_from_db as fn(f32, f32) -> f32,
                    ),
                    (band_fader_to_db, band_fader_from_db),
                ] {
                    assert_eq!(to_db(1.0, cap), cap);
                    // A stored boost above the cap parks the control at the top.
                    assert_eq!(from_db(12.0, cap), 1.0);
                    let mut last = f32::NEG_INFINITY;
                    for step in 0..=1_000 {
                        let position = step as f32 / 1_000.0;
                        let db = to_db(position, cap);
                        assert!(db > last, "{mode:?} stops rising at {position}");
                        assert!((from_db(db, cap) - position).abs() < 1.0e-4);
                        last = db;
                    }
                }
            }
            assert_eq!(channel_fader_to_db(1.0), 0.0);
            assert_eq!(channel_fader_from_db(0.0), 1.0);
            assert!((channel_fader_to_db(0.5) + 12.04).abs() < 0.01);
            for muted in [0.0, 0.01, 0.0316] {
                assert_eq!(channel_fader_to_db(muted), GAIN_MIN_DB);
            }
            assert_eq!(channel_fader_from_db(GAIN_MIN_DB), 0.0);
            for position in [0.05, 0.25, 0.72, 0.99] {
                let back = channel_fader_from_db(channel_fader_to_db(position));
                assert!((back - position).abs() < 1.0e-4);
            }
        }
        {
            // Isolator modes limit and join bands without losing stored values.
            let store = ParamStore::new();
            store.set(ParamId::BAND_GAINS[0][0], -20.0);
            store.set(ParamId::BAND_GAINS[0][1], 10.0);
            store.set_bool(ParamId::BAND_KILLS[0][0], true);
            store.apply_isolator_mode(IsolatorMode::Standard);
            assert_eq!(store.effective_band_db(0, 0), 6.0);
            assert_eq!(store.effective_band_db(0, 1), 6.0);
            assert!(store.effective_band_killed(0, 1), "SUB kill cuts LOW");
            assert!(!store.effective_band_killed(0, 2) && !store.effective_band_killed(1, 1));
            store.toggle_band_kill(0, 1);
            assert!(
                !store.effective_band_killed(0, 1),
                "a hidden latch is cleared"
            );
            store.toggle_band_kill(0, 0);
            assert!(store.effective_band_killed(0, 1));
            store.apply_isolator_mode(IsolatorMode::Club);
            assert_eq!(store.get(ParamId::CROSSOVER_BASS_HZ), 1_000.0);
            assert!(!store.effective_band_killed(0, 1));
            store.apply_isolator_mode(IsolatorMode::SoundSystem);
            assert_eq!(store.effective_band_db(0, 0), -20.0);
            assert_eq!(store.effective_band_db(0, 1), 10.0);
        }
        {
            // Custom crossovers survive isolator mode changes until a plain reset.
            let store = ParamStore::new();
            let splits = |store: &ParamStore| {
                [
                    store.get(ParamId::CROSSOVER_SUB_HZ),
                    store.get(ParamId::CROSSOVER_BASS_HZ),
                    store.get(ParamId::CROSSOVER_MID_HZ),
                ]
            };
            let custom = crate::preset::CustomCrossoversHz {
                sub_hz: 120.0,
                bass_hz: 50.0,
                mid_hz: 4_000.0,
            };
            store.apply_isolator_mode_with_overrides(IsolatorMode::Club, Some(custom));
            assert_eq!(store.isolator_mode(), IsolatorMode::Club);
            assert_eq!(splits(&store), [120.0, 144.0, 4_000.0]);
            store.apply_isolator_mode(IsolatorMode::Club);
            assert_eq!(splits(&store), IsolatorMode::Club.crossovers_hz());
        }
    }
}
