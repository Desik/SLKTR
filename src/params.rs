//! Shared parameter model for the UI, MIDI, presets, and audio graph.
//!
//! `ParamStore` is the single source of truth for every automatable value. The UI and MIDI
//! layers only read and write this store; the audio thread reads a block snapshot from it.
//!
//! Parameters are appended in phase order. Never renumber an existing ID: presets, MIDI mappings
//! and tests address them by number.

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
                if self.unit == "Hz" && value >= 1_000.0 {
                    format!("{:.1} kHz", value / 1_000.0)
                } else if self.unit == "ms" {
                    format!("{value:.0} ms")
                } else if self.unit == "dB" {
                    if value <= self.min + 0.05 {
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
                } else if self.unit == "%" {
                    format!("{value:+.1}%")
                } else if self.unit == "s" {
                    format!("{value:.2} s")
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
const SIREN_WAVEFORMS: &[&str] = &["Sine", "Square", "Sawtooth"];
const ECHO_DIVISIONS: &[&str] = &["1/4", "1/8D", "1/8"];
const REVERB_TYPES: &[&str] = &["Spring", "Room"];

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
    linear("Limiter ceiling", "dBFS", -12.0, 0.0, -0.3),
    // 55 — tempo.
    linear("Tempo", "BPM", 40.0, 240.0, 140.0),
    // 56..58 - deck/transport.
    linear("Deck gain", "dB", -60.0, 12.0, 0.0),
    linear("Deck pitch", "%", -12.0, 12.0, 0.0),
    boolean("Deck loop", true),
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
];

impl ParamId {
    pub const COUNT: usize = 94;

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

    pub const SAMPLE_GAIN: [Self; 8] = [
        Self(68),
        Self(69),
        Self(70),
        Self(71),
        Self(72),
        Self(73),
        Self(74),
        Self(75),
    ];
    pub const SAMPLE_ECHO_SEND: [Self; 8] = [
        Self(76),
        Self(77),
        Self(78),
        Self(79),
        Self(80),
        Self(81),
        Self(82),
        Self(83),
    ];
    pub const SAMPLE_REVERB_SEND: [Self; 8] = [
        Self(84),
        Self(85),
        Self(86),
        Self(87),
        Self(88),
        Self(89),
        Self(90),
        Self(91),
    ];
    pub const SIREN_DRY: Self = Self(92);
    pub const SIREN_LATCH: Self = Self(93);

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
        Self::all().find(|id| id.key() == key)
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
            .map(|index| AtomicU32::new(SPECS[index].default.to_bits()))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let store = Self { values };
        for id in ParamId::all() {
            store.set(id, id.spec().default);
        }
        store
    }

    pub fn get(&self, id: ParamId) -> f32 {
        f32::from_bits(self.values[id.index()].load(ORDER))
    }

    pub fn set(&self, id: ParamId, value: f32) {
        let value = id.spec().clamp(value);
        self.values[id.index()].store(value.to_bits(), ORDER);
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
    fn table_and_ids_are_aligned() {
        assert_eq!(SPECS.len(), ParamId::COUNT);
        for index in 0..ParamId::COUNT {
            let id = ParamId::from_index(index);
            assert_eq!(id.index(), index);
        }
    }

    #[test]
    fn defaults_are_in_range_and_match_phase_zero_behavior() {
        let store = ParamStore::new();
        for id in ParamId::all() {
            let spec = id.spec();
            let value = store.get(id);
            assert!(value >= spec.min && value <= spec.max, "{}", id.name());
        }
        assert_eq!(store.get(ParamId::BAND_GAIN[0]), 0.0);
        assert_eq!(store.get(ParamId::ECHO_TIME_MS), 321.0);
        assert_eq!(store.get(ParamId::MASTER_GAIN), 0.0);
        assert_eq!(store.get(ParamId::LIMITER_CEILING), -0.3);
        assert_eq!(store.get(ParamId::CROSSOVER_SUB_HZ), 90.0);
        assert_eq!(store.get(ParamId::CROSSOVER_BASS_HZ), 300.0);
        assert_eq!(store.get(ParamId::CROSSOVER_MID_HZ), 3_000.0);
        assert_eq!(store.get_choice(ParamId::DUB_FILTER_ROUTING), 0);
        assert!(!store.get_bool(ParamId::ECHO_PUNCH));
        assert!(!store.get_bool(ParamId::REVERB_PUNCH));
        assert!(!store.get_bool(ParamId::SAMPLER_THROUGH_KILLS));
        assert!(store.get_bool(ParamId::DECK_LOOP));
        assert!(!store.get_bool(ParamId::INPUT_ENABLED));
        assert_eq!(store.get(ParamId::DECK_PITCH), 0.0);
        assert_eq!(store.get(ParamId::INPUT_GAIN), 0.0);
        assert!(!store.get_bool(ParamId::ECHO_SYNC));
        assert_eq!(store.get_choice(ParamId::ECHO_DIVISION), 1);
        assert_eq!(store.get_choice(ParamId::REVERB_TYPE), 0);
        assert_eq!(store.get(ParamId::SAMPLE_GAIN[0]), 0.75);
        assert_eq!(store.get(ParamId::SAMPLE_ECHO_SEND[0]), 0.25);
        assert_eq!(store.get(ParamId::SAMPLE_REVERB_SEND[0]), 0.0);
        assert_eq!(store.get(ParamId::SIREN_DRY), 1.0);
        assert!(!store.get_bool(ParamId::SIREN_LATCH));
    }

    #[test]
    fn values_clamp_reject_nan_and_round_choices() {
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
    }

    #[test]
    fn stable_keys_round_trip_and_are_unique() {
        for id in ParamId::all() {
            let key = id.key();
            assert!(!key.is_empty(), "empty key for {}", id.name());
            assert_eq!(ParamId::from_key(&key), Some(id));
        }
        assert_eq!(ParamId::BAND_GAIN[0].key(), "sub_gain");
        assert_eq!(ParamId::SAMPLE_GAIN[0].key(), "pad_1_gain");
    }

    #[test]
    fn apply_values_clamps_and_ignores_short_inputs() {
        let store = ParamStore::new();
        let mut values = ParamStore::default_values();
        values[ParamId::MASTER_GAIN.index()] = 99.0;
        store.apply_values(&values[..10]);
        assert_eq!(store.get(ParamId::MASTER_GAIN), 0.0);
        store.apply_values(&values);
        assert_eq!(store.get(ParamId::MASTER_GAIN), 12.0);
    }

    #[test]
    fn log_normalization_round_trips() {
        let spec = ParamId::FILTER_CUTOFF_HZ.spec();
        for normalized in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let value = spec.denormalize(normalized);
            let round_trip = spec.normalize(value);
            assert!((round_trip - normalized).abs() < 1.0e-4);
        }
    }

    #[test]
    fn gain_fader_has_unity_near_three_quarters_and_mutes_at_bottom() {
        assert!((gain_db_to_fader(0.0) - 0.72).abs() < 1.0e-6);
        assert!((gain_db_from_fader(0.72) - 0.0).abs() < 1.0e-6);
        assert_eq!(gain_db_to_fader(-60.0), 0.0);
        assert_eq!(gain_db_from_fader(0.0), -60.0);
        assert!((gain_db_to_fader(12.0) - 1.0).abs() < 1.0e-6);
        assert!((gain_db_from_fader(1.0) - 12.0).abs() < 1.0e-6);
        assert_eq!(format_gain_db(-60.0), "−∞ dB");
        assert_eq!(format_gain_db(0.0), "+0.0 dB");
    }
}
