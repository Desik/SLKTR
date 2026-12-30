//! Plain mock display props for the MODULES and MORPH / GRID tabs.
//!
//! Nothing here talks to audio, MIDI, settings or files. The gallery edits these structs
//! in memory so knobs, faders and toggles can react to the mouse without an app state.

use slktr_ui::fader::UNITY_FADER_FRACTION;

pub const ECHO_DIVISIONS: [&str; 3] = ["1/4", "1/8D", "1/8"];
pub const FILTER_MODES: [&str; 3] = ["LP", "HP", "BP"];
pub const SIREN_WAVES: [&str; 5] = ["SINE", "SQR", "SAW", "TRI", "REED"];
pub const SIREN_LFOS: [&str; 6] = ["SINE", "SQR", "DOWN", "UP", "CHOP", "CLASH"];
pub const LOOP_BEATS: [usize; 6] = [1, 2, 4, 8, 16, 32];

pub const ECHO_PRESETS: [&str; 4] = ["Classic Dub", "Club 3/4", "Space Slap", "Tight Roll"];
pub const ECHO_FAVORITES: [usize; 2] = [0, 2];
pub const FILTER_PRESETS: [&str; 4] = ["Sub Sweep", "Radio Skank", "Club Wobble", "LFO Build"];
pub const FILTER_FAVORITES: [usize; 2] = [1, 3];
pub const SIREN_PRESETS: [&str; 4] = ["Slow Wail", "Chopper", "Sweep Riser", "Laser Drop"];
pub const SIREN_FAVORITES: [usize; 2] = [0, 2];

/// Platter artwork chosen in the mock deck props.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatterMode {
    Classic,
    Dvs,
    SonarAccent,
    SonarAmber,
}

impl PlatterMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Classic => Self::Dvs,
            Self::Dvs => Self::SonarAccent,
            Self::SonarAccent => Self::SonarAmber,
            Self::SonarAmber => Self::Classic,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Classic => "CLASSIC PLATTER",
            Self::Dvs => "DVS PLATTER",
            Self::SonarAccent => "SONAR · ACCENT",
            Self::SonarAmber => "SONAR · AMBER",
        }
    }
}

/// What the deck's shared knob edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnobMode {
    Gain,
    Vol,
}

/// The seven hardware modules shown in the MODULES and MORPH / GRID tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModuleId {
    Echo,
    Filter,
    Siren,
    Isolator,
    Isolator3,
    Mixer,
    Deck,
}

impl ModuleId {
    pub const ALL: [ModuleId; 7] = [
        ModuleId::Echo,
        ModuleId::Filter,
        ModuleId::Siren,
        ModuleId::Isolator,
        ModuleId::Isolator3,
        ModuleId::Mixer,
        ModuleId::Deck,
    ];

    /// Environment value for `SLKTR_GALLERY_MODULE`.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Echo => "echo",
            Self::Filter => "filter",
            Self::Siren => "siren",
            Self::Isolator => "isolator",
            Self::Isolator3 => "isolator3",
            Self::Mixer => "mixer",
            Self::Deck => "deck",
        }
    }

    /// Picker label on the MORPH / GRID tab.
    pub const fn button_label(self) -> &'static str {
        match self {
            Self::Echo => "ECHO",
            Self::Filter => "FILTER",
            Self::Siren => "SIREN",
            Self::Isolator => "ISOLATOR",
            Self::Isolator3 => "ISO 3-BAND",
            Self::Mixer => "MIXER",
            Self::Deck => "DECK",
        }
    }

    /// Full module title used in stage headings.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Echo => "TAPE ECHO",
            Self::Filter => "DUB FILTER",
            Self::Siren => "DUB SIREN",
            Self::Isolator => "ISOLATOR BAY",
            Self::Isolator3 => "ISOLATOR BAY · STANDARD",
            Self::Mixer => "MIXER CENTRE",
            Self::Deck => "DECK HEADER",
        }
    }

    pub fn from_slug(value: &str) -> Option<Self> {
        match value {
            "echo" => Some(Self::Echo),
            "filter" => Some(Self::Filter),
            "siren" => Some(Self::Siren),
            "isolator" => Some(Self::Isolator),
            "isolator3" | "isolator-3" | "iso3" => Some(Self::Isolator3),
            "mixer" => Some(Self::Mixer),
            "deck" => Some(Self::Deck),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EchoProps {
    pub enabled: bool,
    pub clock_sync: bool,
    pub time: f32,
    pub feedback: f32,
    pub tone: f32,
    pub saturation: f32,
    pub modulation: f32,
    pub to_reverb: f32,
    pub return_level: f32,
    pub return_meter: f32,
    pub sync: bool,
    pub division: usize,
    pub ping_pong: bool,
    pub tapping: bool,
    pub preset: usize,
    pub edited: bool,
    pub open: bool,
}

impl Default for EchoProps {
    fn default() -> Self {
        Self {
            enabled: true,
            clock_sync: true,
            time: 0.34,
            feedback: 0.46,
            tone: 0.58,
            saturation: 0.32,
            modulation: 0.22,
            to_reverb: 0.18,
            return_level: 0.72,
            return_meter: 0.62,
            sync: true,
            division: 1,
            ping_pong: true,
            tapping: false,
            preset: 0,
            edited: false,
            open: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterProps {
    pub enabled: bool,
    pub cutoff: f32,
    pub resonance: f32,
    pub mode: usize,
    pub master: bool,
    pub output: f32,
    pub preset: usize,
    pub edited: bool,
    pub open: bool,
}

impl Default for FilterProps {
    fn default() -> Self {
        Self {
            enabled: true,
            cutoff: 0.46,
            resonance: 0.38,
            mode: 0,
            master: false,
            output: 0.58,
            preset: 1,
            edited: true,
            open: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SirenProps {
    pub enabled: bool,
    pub pitch: f32,
    pub rate: f32,
    pub depth: f32,
    pub dry: f32,
    pub echo: f32,
    pub reverb: f32,
    pub waveform: usize,
    pub lfo: usize,
    pub latch: bool,
    pub firing: bool,
    pub level: f32,
    pub preset: usize,
    pub edited: bool,
    pub open: bool,
}

impl Default for SirenProps {
    fn default() -> Self {
        Self {
            enabled: true,
            pitch: 0.42,
            rate: 0.28,
            depth: 0.64,
            dry: 0.55,
            echo: 0.35,
            reverb: 0.25,
            waveform: 0,
            lfo: 2,
            latch: false,
            firing: false,
            level: 0.62,
            preset: 0,
            edited: false,
            open: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IsolatorBand {
    pub label: &'static str,
    /// Index into the palette's four `band_colors`.
    pub color_index: usize,
    /// Fader position `0.0..=1.0`, unity at `UNITY_FADER_FRACTION`.
    pub gain: f32,
    pub kill: bool,
    pub hold: bool,
    /// Static meter level `0.0..=1.0`.
    pub level: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IsolatorProps {
    pub title: &'static str,
    pub tag: &'static str,
    /// Highest gain the band faders can reach: +12 dB four-way, +6 dB Standard.
    pub cap_db: f32,
    pub count: usize,
    pub bands: [IsolatorBand; 4],
}

impl IsolatorProps {
    pub fn four_band() -> Self {
        let band = |label, color_index, gain, level| IsolatorBand {
            label,
            color_index,
            gain,
            kill: false,
            hold: false,
            level,
        };
        Self {
            title: "DECK A ISOLATOR",
            tag: "4-BAND",
            cap_db: 12.0,
            count: 4,
            bands: [
                band("SUB", 0, 0.72, 0.62),
                band("BASS", 1, 0.68, 0.56),
                band("MIDS", 2, 0.74, 0.50),
                band("TOPS", 3, 0.63, 0.42),
            ],
        }
    }

    pub fn three_band() -> Self {
        let band = |label, color_index, gain, level| IsolatorBand {
            label,
            color_index,
            gain,
            kill: false,
            hold: false,
            level,
        };
        Self {
            title: "THREE-WAY ISOLATOR",
            tag: "STANDARD",
            cap_db: 6.0,
            count: 3,
            bands: [
                band("LOW", 1, 0.72, 0.60),
                band("MID", 2, 0.70, 0.50),
                band("HIGH", 3, 0.64, 0.42),
                band("HIGH", 3, 0.72, 0.0),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixerProps {
    pub master: f32,
    pub mic: f32,
    pub phones: f32,
    pub cue_mix: f32,
    pub cue_a: bool,
    pub cue_b: bool,
    pub split: bool,
    /// Gain reduction shown by the MASTER GR readout and bar, in dB.
    pub gr_db: f32,
    pub meter_l: f32,
    pub meter_r: f32,
    /// Crossfader position, `-1.0` Deck A to `+1.0` Deck B.
    pub crossfader: f32,
    pub hidden_fader_a: bool,
    pub hidden_fader_b: bool,
    pub fx_hold_a: bool,
    pub fx_hold_b: bool,
}

impl Default for MixerProps {
    fn default() -> Self {
        Self {
            master: 0.66,
            mic: 0.42,
            phones: 0.58,
            cue_mix: 0.50,
            cue_a: true,
            cue_b: false,
            split: false,
            gr_db: 1.8,
            meter_l: 0.64,
            meter_r: 0.60,
            crossfader: -0.18,
            hidden_fader_a: false,
            hidden_fader_b: false,
            fx_hold_a: false,
            fx_hold_b: false,
        }
    }
}

/// One fake track in the deck header's prev / next ring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MockTrack {
    pub title: &'static str,
    pub artist: &'static str,
    pub bpm: f32,
    pub key: &'static str,
}

pub const MOCK_TRACKS: [MockTrack; 3] = [
    MockTrack {
        title: "Rockers Uptown Dub",
        artist: "Augustus Pablo",
        bpm: 142.0,
        key: "8A",
    },
    MockTrack {
        title: "King Tubby's Dub",
        artist: "The Aggrovators",
        bpm: 136.5,
        key: "6A",
    },
    MockTrack {
        title: "Super Ape Dub",
        artist: "Lee Perry",
        bpm: 148.0,
        key: "11B",
    },
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckProps {
    pub deck: &'static str,
    pub track_index: usize,
    pub title: &'static str,
    pub artist: &'static str,
    pub bpm: f32,
    pub key: &'static str,
    pub loaded: bool,
    pub playing: bool,
    pub quantize: bool,
    pub sync: bool,
    pub master: bool,
    /// Index into [`LOOP_BEATS`].
    pub loop_index: usize,
    pub loop_on: bool,
    pub cue_held: bool,
    pub platter: PlatterMode,
    pub knob_mode: KnobMode,
    /// `0.5` is 0 dB trim, `0.0` is -12 dB and `1.0` is +12 dB.
    pub knob_gain: f32,
    /// Channel fader position, `0.0` muted to `1.0` at 0 dB.
    pub knob_vol: f32,
    /// VOL is warning-yellow while the hidden channel fader sits below 0 dB.
    pub hidden_fader_low: bool,
    /// Five-bar signal meter level `0.0..=1.0`.
    pub signal_quality: f32,
    pub beat_phase: f32,
    pub beat_locked: bool,
}

impl DeckProps {
    /// Loads one of [`MOCK_TRACKS`] into the mock deck.
    pub fn set_track(&mut self, index: usize) {
        let count = MOCK_TRACKS.len();
        let index = index % count;
        let track = MOCK_TRACKS[index];
        self.track_index = index;
        self.title = track.title;
        self.artist = track.artist;
        self.bpm = track.bpm;
        self.key = track.key;
    }
}

impl Default for DeckProps {
    fn default() -> Self {
        let mut deck = Self {
            deck: "A",
            track_index: 0,
            title: MOCK_TRACKS[0].title,
            artist: MOCK_TRACKS[0].artist,
            bpm: MOCK_TRACKS[0].bpm,
            key: MOCK_TRACKS[0].key,
            loaded: true,
            playing: true,
            quantize: true,
            sync: true,
            master: true,
            loop_index: 2,
            loop_on: false,
            cue_held: false,
            platter: PlatterMode::Classic,
            knob_mode: KnobMode::Gain,
            knob_gain: 0.50,
            knob_vol: 0.90,
            hidden_fader_low: false,
            signal_quality: 0.72,
            beat_phase: 0.42,
            beat_locked: false,
        };
        deck.set_track(0);
        deck
    }
}

/// Every mock module's display props, edited in memory by the gallery controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MockState {
    pub echo: EchoProps,
    pub filter: FilterProps,
    pub siren: SirenProps,
    pub isolator4: IsolatorProps,
    pub isolator3: IsolatorProps,
    pub mixer: MixerProps,
    pub deck: DeckProps,
}

impl Default for MockState {
    fn default() -> Self {
        Self::new()
    }
}

impl MockState {
    pub fn new() -> Self {
        Self {
            echo: EchoProps::default(),
            filter: FilterProps::default(),
            siren: SirenProps::default(),
            isolator4: IsolatorProps::four_band(),
            isolator3: IsolatorProps::three_band(),
            mixer: MixerProps::default(),
            deck: DeckProps::default(),
        }
    }
}

/// `0..=1` as a readable readout.
pub fn fraction_text(fraction: f32) -> String {
    format!("{:.2}", fraction.clamp(0.0, 1.0))
}

/// `0..=1` as a percentage readout.
pub fn percent_text(fraction: f32) -> String {
    format!("{:.0}%", fraction.clamp(0.0, 1.0) * 100.0)
}

/// Echo time in milliseconds for a `0..=1` control value (`60..=1000 ms`).
pub fn echo_ms(fraction: f32) -> f32 {
    60.0 + fraction.clamp(0.0, 1.0) * 940.0
}

pub fn time_text(fraction: f32) -> String {
    let ms = echo_ms(fraction);
    if ms >= 1000.0 {
        format!("{:.2} s", ms / 1000.0)
    } else {
        format!("{ms:.0} ms")
    }
}

/// Dub Filter cutoff in Hz for a `0..=1` control value (`30 Hz..=18 kHz`).
pub fn cutoff_hz(fraction: f32) -> f32 {
    30.0 * 600.0_f32.powf(fraction.clamp(0.0, 1.0))
}

pub fn cutoff_text(fraction: f32) -> String {
    let hz = cutoff_hz(fraction);
    if hz >= 1000.0 {
        format!("{:.1} kHz", hz / 1000.0)
    } else {
        format!("{hz:.0} Hz")
    }
}

pub fn resonance_q(fraction: f32) -> f32 {
    0.5 + fraction.clamp(0.0, 1.0) * 9.5
}

pub fn resonance_text(fraction: f32) -> String {
    format!("{:.2} Q", resonance_q(fraction))
}

/// Dub Siren pitch in Hz for a `0..=1` control value (`160..=720 Hz`).
pub fn siren_hz(fraction: f32) -> f32 {
    160.0 * 4.5_f32.powf(fraction.clamp(0.0, 1.0))
}

pub fn siren_pitch_text(fraction: f32) -> String {
    format!("{:.0} Hz", siren_hz(fraction))
}

/// Dub Siren wobble rate in Hz for a `0..=1` control value (`0.2..=12.2 Hz`).
pub fn siren_rate_hz(fraction: f32) -> f32 {
    0.2 + fraction.clamp(0.0, 1.0) * 12.0
}

pub fn siren_rate_text(fraction: f32) -> String {
    format!("{:.1} Hz", siren_rate_hz(fraction))
}

/// Band gain in dB for a fader position. Matches the app's unity mark and cap.
pub fn band_db(fraction: f32, cap_db: f32) -> f32 {
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction >= UNITY_FADER_FRACTION {
        (fraction - UNITY_FADER_FRACTION) / (1.0 - UNITY_FADER_FRACTION) * cap_db
    } else {
        -60.0 + (fraction / UNITY_FADER_FRACTION) * 60.0
    }
}

pub fn band_gain_text(fraction: f32, cap_db: f32) -> String {
    let db = band_db(fraction, cap_db);
    if db <= -59.95 {
        "−∞ dB".to_owned()
    } else {
        format!("{db:+.1} dB")
    }
}

pub fn gr_text(db: f32) -> String {
    format!("{db:.1} dB")
}

pub fn deck_loop_beats(index: usize) -> usize {
    LOOP_BEATS[index.min(LOOP_BEATS.len() - 1)]
}

/// Deck knob trim text for a `0..=1` bipolar gain (`0.5` is 0 dB, ±12 dB ends).
pub fn deck_gain_text(fraction: f32) -> String {
    let db = (fraction.clamp(0.0, 1.0) - 0.5) * 24.0;
    format!("{db:+.1} dB")
}

/// Deck knob channel fader text for a `0..=1` position (`1.0` is 0 dB, `0.0` muted).
pub fn deck_vol_text(fraction: f32) -> String {
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction <= 0.01 {
        "−∞ dB".to_owned()
    } else {
        let db = -60.0 + fraction * 60.0;
        format!("{db:+.1} dB")
    }
}

/// Crossfader split readout: Deck A on the left, Deck B on the right.
pub fn crossfader_text(position: f32) -> String {
    let fraction = ((position.clamp(-1.0, 1.0) + 1.0) * 0.5).clamp(0.0, 1.0);
    format!(
        "A {:.0}% · B {:.0}%",
        (1.0 - fraction) * 100.0,
        fraction * 100.0
    )
}
