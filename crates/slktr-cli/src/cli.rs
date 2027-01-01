//! The command line grammar.

use clap::builder::BoolishValueParser;
use clap::{Args, Parser, Subcommand, ValueEnum};
use slktr_ipc::protocol::{
    DeckId, DvsCalibrateAction, DvsMode, DvsSignalLossPolicy, DvsTimecodeFormat, EchoDivision,
    EchoTimeMode, IsolatorMode, Locale, MAX_DVS_SCOPE_POINTS, MidiRelativeEncoding, ReverbKind,
    TooltipMode,
};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "slktr-cli",
    version,
    about = "Control SLKTR and its music library from the command line",
    after_help = "Exit codes: 0 success, 1 error, 2 usage, 3 SLKTR is not running \
                  (or is still starting), 4 SLKTR refused the command or timed out."
)]
pub struct Cli {
    #[command(flatten)]
    pub global: Global,
    #[command(subcommand)]
    pub command: Command,
}

/// Blank values count as unset, as they do in the app.
#[derive(Args)]
pub struct Global {
    /// Print one JSON document instead of text
    #[arg(long, global = true)]
    pub json: bool,
    /// Library database [default: the app's library.db]
    #[arg(long, global = true, value_name = "PATH", env = "SLKTR_DB_PATH")]
    pub db: Option<PathBuf>,
    /// Local socket of the running app
    #[arg(
        long,
        global = true,
        value_name = "NAME_OR_PATH",
        env = "SLKTR_IPC_ENDPOINT"
    )]
    pub endpoint: Option<String>,
    /// Connect over TCP instead of the local socket
    #[arg(long, global = true, value_name = "IP:PORT", env = "SLKTR_IPC_TCP")]
    pub tcp: Option<String>,
    /// Shared secret for TCP; prefer the environment variable, arguments are visible to others
    #[arg(
        long,
        global = true,
        value_name = "SECRET",
        env = "SLKTR_IPC_TOKEN",
        hide_env_values = true
    )]
    pub token: Option<String>,
    /// Do not tell the running app about library changes
    #[arg(long, global = true)]
    pub no_reload: bool,
}

impl std::fmt::Debug for Global {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Global")
            .field("json", &self.json)
            .field("db", &self.db)
            .field("endpoint", &self.endpoint)
            .field("tcp", &self.tcp)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("no_reload", &self.no_reload)
            .finish()
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Check that SLKTR is running
    Ping,
    /// Show the app and both decks
    Status,
    /// Read or change the tooltip mode and language of the running app
    #[command(subcommand)]
    Settings(SettingsCommand),
    /// Show whether a newer SLKTR release exists
    Update {
        /// Ask GitHub now instead of showing the last known result
        #[arg(long)]
        check: bool,
    },
    /// Make the app re-read its library
    Reload,
    /// Control one deck of the running app
    #[command(subcommand)]
    Deck(DeckCommand),
    /// Read or control the Mic Channel of the running app
    #[command(subcommand)]
    Mic(MicCommand),
    /// Read or control the Sound System FX Rack of the running app
    #[command(subcommand)]
    Fx(FxCommand),
    /// Read or change the audio devices and channel routing of the running app
    #[command(subcommand)]
    Audio(AudioCommand),
    /// Read or control timecode vinyl (DVS) on the running app
    #[command(subcommand)]
    Dvs(DvsCommand),
    /// Read or change MIDI ports, mappings and presets of the running app
    #[command(subcommand)]
    Midi(MidiCommand),
    /// Start, stop, mark or check a recording in the running app
    #[command(subcommand)]
    Record(RecordCommand),
    /// Check SLKTR with your own equipment, guided one step at a time
    Test(TestArgs),
    /// Scan, analyze, search and tag the library; works without the app
    #[command(subcommand)]
    Library(LibraryCommand),
    /// Copy crates and their music to a USB drive; works without the app
    #[command(subcommand)]
    Usb(UsbCommand),
    /// Show static crates
    #[command(subcommand)]
    Crates(CratesCommand),
    /// Show rule-based crates and what they match
    #[command(subcommand)]
    SmartCrates(SmartCratesCommand),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum TooltipModeArg {
    Detailed,
    Simple,
    Off,
}

impl From<TooltipModeArg> for TooltipMode {
    fn from(value: TooltipModeArg) -> Self {
        match value {
            TooltipModeArg::Detailed => Self::Detailed,
            TooltipModeArg::Simple => Self::Simple,
            TooltipModeArg::Off => Self::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum LocaleArg {
    En,
    Es,
}

impl From<LocaleArg> for Locale {
    fn from(value: LocaleArg) -> Self {
        match value {
            LocaleArg::En => Self::En,
            LocaleArg::Es => Self::Es,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum IsolatorModeArg {
    /// Four bands, up to +12 dB
    SoundSystem,
    /// Four bands, up to +6 dB
    Club,
    /// Three bands, up to +6 dB
    Standard,
}

impl From<IsolatorModeArg> for IsolatorMode {
    fn from(value: IsolatorModeArg) -> Self {
        match value {
            IsolatorModeArg::SoundSystem => Self::SoundSystem,
            IsolatorModeArg::Club => Self::Club,
            IsolatorModeArg::Standard => Self::Standard,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum SettingsCommand {
    /// Show the tooltip mode, language and isolator mode
    Status,
    /// Update the tooltip mode, language or isolator mode
    Set(SettingsSetArgs),
}

#[derive(Args, Debug)]
#[command(group = clap::ArgGroup::new("settings_edit").required(true).multiple(true).args([
    "tooltip_mode",
    "locale",
    "isolator_mode",
]))]
pub struct SettingsSetArgs {
    /// How much tooltip text the app shows
    #[arg(long = "tooltip-mode", ignore_case = true)]
    pub tooltip_mode: Option<TooltipModeArg>,
    /// Language of tooltip text
    #[arg(long, ignore_case = true)]
    pub locale: Option<LocaleArg>,
    /// Isolator bands of both decks
    #[arg(long = "isolator-mode", ignore_case = true)]
    pub isolator_mode: Option<IsolatorModeArg>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Deck {
    A,
    B,
}

impl From<Deck> for DeckId {
    fn from(deck: Deck) -> Self {
        match deck {
            Deck::A => Self::A,
            Deck::B => Self::B,
        }
    }
}

#[derive(Args, Clone, Copy, Debug)]
pub struct DeckArg {
    #[arg(ignore_case = true)]
    pub deck: Deck,
}

#[derive(Debug, Subcommand)]
pub enum DeckCommand {
    /// Show one deck
    Status(DeckArg),
    /// Load a track, paused
    Load {
        #[arg(ignore_case = true)]
        deck: Deck,
        /// Audio file or library path key
        track: String,
    },
    Play(DeckArg),
    Pause(DeckArg),
    /// Play if paused, pause if playing
    Toggle(DeckArg),
    /// Jump to the stored cue point
    Cue(DeckArg),
    /// Jump by beats; negative goes back
    Jump {
        #[arg(ignore_case = true)]
        deck: Deck,
        #[arg(allow_negative_numbers = true, value_parser = nonzero_beats)]
        beats: i32,
    },
    /// Copy a deck's track, position and play state onto the other deck
    Double {
        #[arg(ignore_case = true)]
        from: Deck,
        /// [default: the other deck]
        #[arg(ignore_case = true)]
        to: Option<Deck>,
    },
}

fn nonzero_beats(text: &str) -> Result<i32, String> {
    match text.parse::<i32>() {
        Ok(0) => Err("beats must not be 0".into()),
        Ok(beats) => Ok(beats),
        Err(error) => Err(error.to_string()),
    }
}

/// None of these deletes or saves a recording, or records over one that waits.
#[derive(Debug, Subcommand)]
pub enum RecordCommand {
    /// Start a recording
    Start,
    /// Stop the recording; export or delete it in SLKTR
    Stop,
    /// Show what the recorder is doing
    Status,
    /// Mark this moment of the running recording
    Marker {
        /// At most 200 characters
        title: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum MicCommand {
    /// Show Mic Channel state, capture status, talkover and live levels
    Status,
    /// Update one or more Mic Channel settings
    Set(Box<MicSetArgs>),
}

#[derive(Args, Debug)]
#[command(group = clap::ArgGroup::new("mic_edit").required(true).multiple(true).args([
    "enabled",
    "device",
    "gain_db",
    "hpf_hz",
    "eq_low_db",
    "eq_high_db",
    "mute",
    "talkover_enabled",
    "talkover_depth_db",
    "talkover_threshold_db",
    "echo_send",
    "reverb_send",
    "pitch_st",
    "voice_filter",
]))]
pub struct MicSetArgs {
    /// Enable or disable the mic channel (`true` or `false`)
    #[arg(long, value_name = "BOOL")]
    pub enabled: Option<bool>,
    /// Input device name, or `default` / empty string for system default
    #[arg(long, value_name = "NAME")]
    pub device: Option<String>,
    /// Preamp gain in dB (-60..=12)
    #[arg(long = "gain", value_name = "DB", allow_negative_numbers = true)]
    pub gain_db: Option<f32>,
    /// High-pass filter cutoff in Hz (0 for off, or 20..=300)
    #[arg(long = "hpf", value_name = "HZ")]
    pub hpf_hz: Option<f32>,
    /// Low shelf EQ in dB (-12..=12)
    #[arg(long = "eq-low", value_name = "DB", allow_negative_numbers = true)]
    pub eq_low_db: Option<f32>,
    /// High shelf EQ in dB (-12..=12)
    #[arg(long = "eq-high", value_name = "DB", allow_negative_numbers = true)]
    pub eq_high_db: Option<f32>,
    /// Mute or unmute the mic channel (`true` or `false`)
    #[arg(long, value_name = "BOOL")]
    pub mute: Option<bool>,
    /// Enable or disable talkover ducking (`true` or `false`)
    #[arg(long = "talkover", value_name = "BOOL")]
    pub talkover_enabled: Option<bool>,
    /// Talkover ducking depth in dB (-24..=0)
    #[arg(
        long = "talkover-depth",
        value_name = "DB",
        allow_negative_numbers = true
    )]
    pub talkover_depth_db: Option<f32>,
    /// Talkover trigger threshold in dB (-48..=-6)
    #[arg(
        long = "talkover-threshold",
        value_name = "DB",
        allow_negative_numbers = true
    )]
    pub talkover_threshold_db: Option<f32>,
    /// Mic send to Tape Echo (0..=1)
    #[arg(long = "echo-send", value_name = "GAIN")]
    pub echo_send: Option<f32>,
    /// Mic send to Reverb (0..=1)
    #[arg(long = "reverb-send", value_name = "GAIN")]
    pub reverb_send: Option<f32>,
    /// Voice pitch shift in semitones (-12..=12; 0 for off)
    #[arg(long = "pitch-st", value_name = "ST", allow_negative_numbers = true)]
    pub pitch_st: Option<f32>,
    /// Megaphone voice filter amount (0..=1)
    #[arg(long = "voice-filter", value_name = "GAIN")]
    pub voice_filter: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum EchoDivisionArg {
    #[value(name = "1/4")]
    Quarter,
    #[value(name = "1/8d")]
    DottedEighth,
    #[value(name = "1/8")]
    Eighth,
}

impl From<EchoDivisionArg> for EchoDivision {
    fn from(value: EchoDivisionArg) -> Self {
        match value {
            EchoDivisionArg::Quarter => Self::Quarter,
            EchoDivisionArg::DottedEighth => Self::DottedEighth,
            EchoDivisionArg::Eighth => Self::Eighth,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum EchoTimeModeArg {
    Tape,
    Clean,
}

impl From<EchoTimeModeArg> for EchoTimeMode {
    fn from(value: EchoTimeModeArg) -> Self {
        match value {
            EchoTimeModeArg::Tape => Self::Tape,
            EchoTimeModeArg::Clean => Self::Clean,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ReverbKindArg {
    Spring,
    Room,
}

impl From<ReverbKindArg> for ReverbKind {
    fn from(value: ReverbKindArg) -> Self {
        match value {
            ReverbKindArg::Spring => Self::Spring,
            ReverbKindArg::Room => Self::Room,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum FxCommand {
    /// Show Sound System FX Rack state and per-source sends
    Status,
    /// Update one or more Sound System FX Rack settings
    Set(Box<FxSetArgs>),
}

#[derive(Args, Debug)]
#[command(group = clap::ArgGroup::new("fx_edit").required(true).multiple(true).args([
    "echo_enabled",
    "echo_time_ms",
    "echo_sync",
    "echo_division",
    "echo_feedback",
    "echo_tone",
    "echo_filter_hz",
    "echo_saturation",
    "echo_ping_pong",
    "echo_to_reverb_send",
    "echo_return_level",
    "echo_time_mode",
    "reverb_enabled",
    "reverb_kind",
    "reverb_decay",
    "reverb_damping",
    "reverb_tone",
    "reverb_pre_delay_ms",
    "reverb_return_level",
    "return_level",
    "return_hpf_hz",
    "return_kill",
    "deck_a_echo_send",
    "deck_a_reverb_send",
    "deck_b_echo_send",
    "deck_b_reverb_send",
    "mic_echo_send",
    "mic_reverb_send",
    "siren_echo_send",
    "siren_reverb_send",
]))]
pub struct FxSetArgs {
    #[arg(long = "echo-enabled", value_name = "BOOL")]
    pub echo_enabled: Option<bool>,
    #[arg(long = "echo-time", value_name = "MS")]
    pub echo_time_ms: Option<f32>,
    #[arg(long = "echo-sync", value_name = "BOOL")]
    pub echo_sync: Option<bool>,
    #[arg(long = "echo-division", ignore_case = true)]
    pub echo_division: Option<EchoDivisionArg>,
    #[arg(long = "echo-feedback", value_name = "GAIN")]
    pub echo_feedback: Option<f32>,
    #[arg(long = "echo-tone", value_name = "GAIN")]
    pub echo_tone: Option<f32>,
    #[arg(long = "echo-filter", value_name = "HZ")]
    pub echo_filter_hz: Option<f32>,
    #[arg(long = "echo-saturation", value_name = "GAIN")]
    pub echo_saturation: Option<f32>,
    #[arg(long = "echo-ping-pong", value_name = "BOOL")]
    pub echo_ping_pong: Option<bool>,
    #[arg(long = "echo-to-reverb", value_name = "GAIN")]
    pub echo_to_reverb_send: Option<f32>,
    #[arg(long = "echo-return", value_name = "GAIN")]
    pub echo_return_level: Option<f32>,
    /// What a delay time change sounds like: `tape` glides in pitch, `clean` crossfades
    #[arg(long = "echo-time-mode", ignore_case = true)]
    pub echo_time_mode: Option<EchoTimeModeArg>,
    #[arg(long = "reverb-enabled", value_name = "BOOL")]
    pub reverb_enabled: Option<bool>,
    #[arg(long = "reverb-kind", ignore_case = true)]
    pub reverb_kind: Option<ReverbKindArg>,
    #[arg(long = "reverb-decay", value_name = "GAIN")]
    pub reverb_decay: Option<f32>,
    #[arg(long = "reverb-damping", value_name = "GAIN")]
    pub reverb_damping: Option<f32>,
    #[arg(long = "reverb-tone", value_name = "GAIN")]
    pub reverb_tone: Option<f32>,
    #[arg(long = "reverb-pre-delay", value_name = "MS")]
    pub reverb_pre_delay_ms: Option<f32>,
    #[arg(long = "reverb-return", value_name = "GAIN")]
    pub reverb_return_level: Option<f32>,
    #[arg(long = "return-level", value_name = "GAIN")]
    pub return_level: Option<f32>,
    #[arg(long = "return-hpf", value_name = "HZ")]
    pub return_hpf_hz: Option<f32>,
    #[arg(long = "return-kill", value_name = "BOOL")]
    pub return_kill: Option<bool>,
    #[arg(long = "deck-a-echo", value_name = "GAIN")]
    pub deck_a_echo_send: Option<f32>,
    #[arg(long = "deck-a-reverb", value_name = "GAIN")]
    pub deck_a_reverb_send: Option<f32>,
    #[arg(long = "deck-b-echo", value_name = "GAIN")]
    pub deck_b_echo_send: Option<f32>,
    #[arg(long = "deck-b-reverb", value_name = "GAIN")]
    pub deck_b_reverb_send: Option<f32>,
    #[arg(long = "mic-echo", value_name = "GAIN")]
    pub mic_echo_send: Option<f32>,
    #[arg(long = "mic-reverb", value_name = "GAIN")]
    pub mic_reverb_send: Option<f32>,
    #[arg(long = "siren-echo", value_name = "GAIN")]
    pub siren_echo_send: Option<f32>,
    #[arg(long = "siren-reverb", value_name = "GAIN")]
    pub siren_reverb_send: Option<f32>,
}

#[derive(Debug, Subcommand)]
pub enum AudioCommand {
    /// List audio devices and what they support
    Devices {
        /// Scan the hardware again instead of using the app's list
        #[arg(long)]
        refresh: bool,
    },
    /// Show the active streams, channel routing and connection state
    Status,
    /// Update one or more audio device and routing settings
    ///
    /// Devices are IDs or names from `audio devices`. Channel pairs are 1/2, 3/4 and so on.
    Set(Box<AudioSetArgs>),
}

#[derive(Args, Debug)]
#[command(group = clap::ArgGroup::new("audio_edit").required(true).multiple(true).args([
    "output_device",
    "sample_rate",
    "buffer_frames",
    "master_pair",
    "cue_pair",
    "cue_device",
    "booth_pair",
    "booth_device",
    "booth_gain_db",
    "deck_a_input_device",
    "deck_a_input_pair",
    "deck_b_input_device",
    "deck_b_input_pair",
    "mic_input_device",
    "mic_input_pair",
]))]
pub struct AudioSetArgs {
    /// Main output device, or `default` for the system default
    #[arg(long = "output", value_name = "DEV")]
    pub output_device: Option<String>,
    /// Sample rate: 44100 or 48000
    #[arg(long = "rate", value_name = "HZ", value_parser = clap::value_parser!(u32).range(1..))]
    pub sample_rate: Option<u32>,
    /// Buffer size; smaller has less delay but may crackle
    #[arg(long = "buffer", value_name = "FRAMES", value_parser = clap::value_parser!(u32).range(1..))]
    pub buffer_frames: Option<u32>,
    /// Output pair for the main mix
    #[arg(long = "master", value_name = "PAIR")]
    pub master_pair: Option<String>,
    /// Output pair for the headphones, or `off`
    #[arg(long = "cue", value_name = "PAIR")]
    pub cue_pair: Option<String>,
    /// Headphone device, or `default` to share the main output
    #[arg(long = "cue-device", value_name = "DEV")]
    pub cue_device: Option<String>,
    /// Output pair for the booth, or `off`
    #[arg(long = "booth", value_name = "PAIR")]
    pub booth_pair: Option<String>,
    /// Booth device, or `default` to share the main output
    #[arg(long = "booth-device", value_name = "DEV")]
    pub booth_device: Option<String>,
    /// Booth level in dB (-60..=6)
    #[arg(long, value_name = "DB", allow_negative_numbers = true)]
    pub booth_gain_db: Option<f32>,
    /// Deck A input device, or `default` for the system default
    #[arg(long = "deck-a-in-device", value_name = "DEV")]
    pub deck_a_input_device: Option<String>,
    /// Deck A input pair
    #[arg(long = "deck-a-in", value_name = "PAIR")]
    pub deck_a_input_pair: Option<String>,
    /// Deck B input device, or `default` for the system default
    #[arg(long = "deck-b-in-device", value_name = "DEV")]
    pub deck_b_input_device: Option<String>,
    /// Deck B input pair
    #[arg(long = "deck-b-in", value_name = "PAIR")]
    pub deck_b_input_pair: Option<String>,
    /// Mic input device, or `default` for the system default
    #[arg(long = "mic-in-device", value_name = "DEV")]
    pub mic_input_device: Option<String>,
    /// Mic input pair
    #[arg(long = "mic-in", value_name = "PAIR")]
    pub mic_input_pair: Option<String>,
    /// Apply the change even if it interrupts a playing deck
    #[arg(long)]
    pub force: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum DvsModeArg {
    Int,
    Abs,
    Rel,
    Thru,
}

impl From<DvsModeArg> for DvsMode {
    fn from(value: DvsModeArg) -> Self {
        match value {
            DvsModeArg::Int => Self::Int,
            DvsModeArg::Abs => Self::Abs,
            DvsModeArg::Rel => Self::Rel,
            DvsModeArg::Thru => Self::Thru,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum DvsFormatArg {
    SeratoVinylA,
    SeratoVinylB,
    SeratoCd,
    TraktorVinylA,
    TraktorVinylB,
    TraktorMk2,
    MixvibesVinyl,
}

impl From<DvsFormatArg> for DvsTimecodeFormat {
    fn from(value: DvsFormatArg) -> Self {
        match value {
            DvsFormatArg::SeratoVinylA => Self::SeratoVinylA,
            DvsFormatArg::SeratoVinylB => Self::SeratoVinylB,
            DvsFormatArg::SeratoCd => Self::SeratoCd,
            DvsFormatArg::TraktorVinylA => Self::TraktorVinylA,
            DvsFormatArg::TraktorVinylB => Self::TraktorVinylB,
            DvsFormatArg::TraktorMk2 => Self::TraktorMk2,
            DvsFormatArg::MixvibesVinyl => Self::MixvibesVinyl,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum DvsSignalLossArg {
    FallbackInt,
    Hold,
    Stop,
}

impl From<DvsSignalLossArg> for DvsSignalLossPolicy {
    fn from(value: DvsSignalLossArg) -> Self {
        match value {
            DvsSignalLossArg::FallbackInt => Self::FallbackInt,
            DvsSignalLossArg::Hold => Self::Hold,
            DvsSignalLossArg::Stop => Self::Stop,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum DvsCalibrateArg {
    Start,
    Cancel,
    Reset,
}

impl From<DvsCalibrateArg> for DvsCalibrateAction {
    fn from(value: DvsCalibrateArg) -> Self {
        match value {
            DvsCalibrateArg::Start => Self::Start,
            DvsCalibrateArg::Cancel => Self::Cancel,
            DvsCalibrateArg::Reset => Self::Reset,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum DvsCommand {
    /// Show DVS settings and lock state of both decks
    Status,
    /// Switch a deck between internal playback, timecode and a normal record
    Mode {
        #[arg(ignore_case = true)]
        deck: Deck,
        /// int: internal; abs: needle position and speed; rel: speed only; thru: play the input
        #[arg(ignore_case = true)]
        mode: DvsModeArg,
    },
    /// Update one or more DVS settings of a deck
    Set(Box<DvsSetArgs>),
    /// Measure the input and recommend a gain and threshold; `dvs status` shows the progress
    Calibrate {
        #[arg(ignore_case = true)]
        deck: Deck,
        #[arg(ignore_case = true, default_value = "start")]
        action: DvsCalibrateArg,
    },
    /// Show a deck's live timecode signal
    Telemetry {
        #[arg(ignore_case = true)]
        deck: Deck,
        /// Scope points to include (0..=512); only --json prints them
        #[arg(
            long,
            value_name = "N",
            default_value_t = 0,
            value_parser = clap::value_parser!(u16).range(0..=i64::from(MAX_DVS_SCOPE_POINTS))
        )]
        scope: u16,
        /// Print a line about ten times a second until interrupted
        #[arg(long)]
        watch: bool,
    },
}

#[derive(Args, Debug)]
#[command(group = clap::ArgGroup::new("dvs_edit").required(true).multiple(true).args([
    "dvs_enabled",
    "mode",
    "format",
    "riaa",
    "input_gain_db",
    "threshold_db",
    "lead_in_seconds",
    "lead_in_offset_secs",
    "swap_channels",
    "on_signal_loss",
    "hold_ms",
    "auto_relock",
]))]
pub struct DvsSetArgs {
    #[arg(ignore_case = true)]
    pub deck: Deck,
    /// Enable or disable DVS timecode vinyl across the app (`true` or `false`)
    #[arg(long = "dvs-enabled", value_name = "BOOL")]
    pub dvs_enabled: Option<bool>,
    /// Internal playback, absolute or relative timecode, or the input itself
    #[arg(long, ignore_case = true)]
    pub mode: Option<DvsModeArg>,
    /// Timecode record or CD in use
    #[arg(long, ignore_case = true)]
    pub format: Option<DvsFormatArg>,
    /// Phono equalization in software, for a turntable on a line input (`true` or `false`)
    #[arg(long, value_name = "BOOL")]
    pub riaa: Option<bool>,
    /// Input gain in dB (-24..=48)
    #[arg(long, value_name = "DB", allow_negative_numbers = true)]
    pub input_gain_db: Option<f32>,
    /// Quieter input counts as no signal, in dB (-72..=-12)
    #[arg(long, value_name = "DB", allow_negative_numbers = true)]
    pub threshold_db: Option<f32>,
    /// Timecode position that plays the start of the track (0..=120)
    #[arg(long, value_name = "SECONDS")]
    pub lead_in_seconds: Option<f32>,
    /// Sticker Lock: raw timecode position that plays the start of the track (0..=3600), clamped
    #[arg(
        long = "lead-in-offset",
        value_name = "SECS",
        allow_negative_numbers = true
    )]
    pub lead_in_offset_secs: Option<f32>,
    /// Swap the left and right input (`true` or `false`)
    #[arg(long, value_name = "BOOL")]
    pub swap_channels: Option<bool>,
    /// When the signal is lost: play on at the pitch fader speed, wait for it, or pause
    #[arg(long, ignore_case = true)]
    pub on_signal_loss: Option<DvsSignalLossArg>,
    /// How long a lost signal is bridged first, in ms (0..=2000)
    #[arg(long, value_name = "MS", value_parser = clap::value_parser!(u16).range(0..=2000))]
    pub hold_ms: Option<u16>,
    /// Lock again when the signal returns (`true` or `false`)
    #[arg(long, value_name = "BOOL")]
    pub auto_relock: Option<bool>,
}

#[derive(Debug, Subcommand)]
pub enum MidiCommand {
    /// List MIDI input and output ports
    Ports {
        /// Scan again instead of using the app's list
        #[arg(long)]
        refresh: bool,
    },
    /// Show the connected ports, settings and active preset
    Status,
    /// Update one or more MIDI settings
    Set(MidiSetArgs),
    /// Map a controller's knobs, faders and buttons
    #[command(subcommand)]
    Learn(MidiLearnCommand),
    /// List, load and save mapping presets
    #[command(subcommand)]
    Preset(MidiPresetCommand),
    /// Show incoming MIDI messages, what they move and whether pickup is waiting
    Monitor {
        /// Stop after this many seconds
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..))]
        seconds: Option<u64>,
    },
}

#[derive(Args, Debug)]
#[command(group = clap::ArgGroup::new("midi_edit").required(true).multiple(true).args([
    "input_port",
    "output_port",
    "feedback_enabled",
    "soft_takeover",
]))]
pub struct MidiSetArgs {
    /// Input port from `midi ports`, or `auto` to detect it
    #[arg(long = "input", value_name = "PORT")]
    pub input_port: Option<String>,
    /// Output port from `midi ports`, or `auto` to detect it
    #[arg(long = "output", value_name = "PORT")]
    pub output_port: Option<String>,
    /// Light the controller's LEDs from the app's state
    #[arg(long = "feedback", value_name = "on|off", value_parser = BoolishValueParser::new())]
    pub feedback_enabled: Option<bool>,
    /// Ignore a fader or knob until it reaches the value it controls
    #[arg(long, value_name = "on|off", value_parser = BoolishValueParser::new())]
    pub soft_takeover: Option<bool>,
}

/// Targets are `param:<key>` or `action:<name>[:deck[:slot]]`, such as `action:dvs_mode:a:rel`.
#[derive(Debug, Subcommand)]
pub enum MidiLearnCommand {
    /// Map the next control you move; `midi learn status` shows the result
    Start {
        /// `param:<key>` or `action:<name>[:deck[:slot]]`
        target: String,
        /// Give up after this many ms (1..=600000)
        #[arg(long, value_name = "MS", value_parser = clap::value_parser!(u64).range(1..=600_000))]
        timeout: Option<u64>,
    },
    /// Stop waiting for a control
    Cancel,
    /// Map a control by its number, without moving it
    Bind(MidiBindArgs),
    /// Show whether the app is waiting for a control, and the last mapping
    Status,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum MidiRelativeArg {
    TwosComplement,
    BinaryOffset,
    SignMagnitude,
}

impl From<MidiRelativeArg> for MidiRelativeEncoding {
    fn from(value: MidiRelativeArg) -> Self {
        match value {
            MidiRelativeArg::TwosComplement => Self::TwosComplement,
            MidiRelativeArg::BinaryOffset => Self::BinaryOffset,
            MidiRelativeArg::SignMagnitude => Self::SignMagnitude,
        }
    }
}

#[derive(Args, Debug)]
#[command(group = clap::ArgGroup::new("midi_source").required(true)
    .args(["cc", "note", "pitch_bend"]))]
pub struct MidiBindArgs {
    /// `param:<key>` or `action:<name>[:deck[:slot]]`
    pub target: String,
    /// Control change number (0..=127)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(0..=127))]
    pub cc: Option<u8>,
    /// Note number (0..=127)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(0..=127))]
    pub note: Option<u8>,
    /// Use the pitch bend control
    #[arg(long)]
    pub pitch_bend: bool,
    /// MIDI channel (1..=16) [default: any]
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(1..=16))]
    pub channel: Option<u8>,
    /// High resolution: --cc is the coarse half, and the fine half is that number plus 32
    #[arg(long = "14bit", conflicts_with_all = ["note", "pitch_bend"])]
    pub fourteen_bit: bool,
    /// Endless encoder, and how it reports a turn
    #[arg(long, value_name = "ENCODING", ignore_case = true, conflicts_with_all = ["note", "pitch_bend"])]
    pub relative: Option<MidiRelativeArg>,
    /// Scale each movement (0.01..=10)
    #[arg(long, value_name = "FACTOR", value_parser = sensitivity)]
    pub sensitivity: Option<f32>,
    /// Reverse the direction
    #[arg(long)]
    pub invert: bool,
}

/// NaN would reach the app as an absent value, so the range is checked here.
fn sensitivity(text: &str) -> Result<f32, String> {
    match text.parse::<f32>() {
        Ok(factor) if (0.01..=10.0).contains(&factor) => Ok(factor),
        Ok(_) => Err("sensitivity must be between 0.01 and 10".into()),
        Err(error) => Err(error.to_string()),
    }
}

#[derive(Debug, Subcommand)]
pub enum MidiPresetCommand {
    /// List built-in and saved presets
    List,
    /// Replace the active mapping with a preset
    Load { name: String },
    /// Save the active mapping as a preset
    Save {
        /// At most 64 letters, digits, spaces, `_` and `-`
        name: String,
        /// Replace an existing preset
        #[arg(long)]
        overwrite: bool,
    },
}

#[derive(Args, Debug)]
pub struct TestArgs {
    #[command(subcommand)]
    pub command: Option<TestCommand>,
}

#[derive(Debug, Subcommand)]
pub enum TestCommand {
    /// Start the guided test with a choice of tests, without the menu
    Run(TestSelectArgs),
    /// Show every test for this computer, its last result and what is missing
    List {
        /// Print the tests and steps as Markdown
        #[arg(long)]
        markdown: bool,
    },
    /// Print the report of the latest results
    Report {
        /// Also write the report to this file
        #[arg(long, value_name = "FILE")]
        save: Option<PathBuf>,
    },
    /// Put back changes from an earlier test that are still pending
    Restore,
    /// Start a test session for scripts and assistants; prints one view
    Start(TestSelectArgs),
    /// Show the current step of the test session; prints one view
    View,
    /// Answer the current step; prints one view
    Answer(TestAnswerArgs),
    /// Wait until a measurement finishes or the time is up; prints one view
    Wait {
        /// Longest time to wait in seconds (1..=20)
        #[arg(
            long,
            value_name = "SECONDS",
            default_value_t = 20,
            value_parser = clap::value_parser!(u64).range(1..=20)
        )]
        seconds: u64,
    },
}

#[derive(Args, Debug, Default, Clone)]
pub struct TestSelectArgs {
    /// Test IDs (`v2`), group names (`audio`, `midi`, `vinyl`, `library`) or `all`
    #[arg(value_name = "WHAT")]
    pub what: Vec<String>,
    /// Only tests whose last result is failed
    #[arg(long)]
    pub failed: bool,
    /// Only tests that have no result yet
    #[arg(long)]
    pub untested: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "kebab-case")]
pub enum TestAnswerArg {
    Next,
    Yes,
    No,
    NotSure,
    Again,
    Back,
    Skip,
    StopWaiting,
    Note,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lowercase")]
pub enum TestFromArg {
    Person,
    Assistant,
}

#[derive(Args, Debug)]
pub struct TestAnswerArgs {
    #[arg(value_enum)]
    pub input: TestAnswerArg,
    /// Note text for `note`
    #[arg(long, value_name = "TEXT")]
    pub text: Option<String>,
    /// Who gave the answer; only `--from person` counts for an ear or eye question
    #[arg(long, value_enum)]
    pub from: Option<TestFromArg>,
}

#[derive(Debug, Subcommand)]
pub enum LibraryCommand {
    /// Add folders and audio files to the library
    Scan {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Detect tempo, key and beat grid
    ///
    /// Without tracks, only those that were never analyzed or whose file changed are done.
    Analyze(AnalyzeArgs),
    /// Find tracks; all conditions must match
    Search(SearchArgs),
    /// Edit genre, riddim and tags; an empty value clears a field
    Tag(TagArgs),
    /// Look for missing, empty and unreadable files, broken entries and duplicates
    ///
    /// Changes nothing.
    Health,
    /// Save the library and the settings into a folder
    Backup {
        folder: PathBuf,
        /// Make one ZIP file
        #[arg(long)]
        zip: bool,
        /// Only check that it is possible
        #[arg(long)]
        dry_run: bool,
    },
    /// List backups beside the library and in the given folders, newest first
    Backups {
        folders: Vec<PathBuf>,
        #[arg(long, value_name = "N", default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..))]
        limit: u32,
    },
    /// Replace the library with a backup; SLKTR must be closed
    ///
    /// Saves a backup of the present library first.
    Restore {
        backup: PathBuf,
        /// Only show what is in the backup
        #[arg(long)]
        dry_run: bool,
        /// Confirm that the whole library is replaced
        #[arg(long)]
        replace_library: bool,
    },
    /// Import the library of another DJ program
    #[command(long_about = import_about())]
    Import(ImportArgs),
    /// Export the library, or some crates, for another DJ program
    Export(ExportArgs),
}

fn import_about() -> String {
    format!(
        "Import the library of another DJ program\n\nTakes one of: {}. Saves a backup first. Adds \
         and updates, and removes nothing without --mirror.",
        slktr_core::exchange::ExchangeFormat::accepted_inputs()
    )
}

#[derive(Debug, Subcommand)]
pub enum UsbCommand {
    /// Copy the library, or some crates, to a USB drive
    ///
    /// Only reads the library. SLKTR deletes nothing on the drive. Without --apply it only shows
    /// what would be copied and replaced. Lists that another program changed stay as they are
    /// unless --replace-lists is given; a copy of each replaced list is saved on the computer
    /// first. Copies on the drive that another program changed stay unless --replace-tracks is
    /// given. M3U8 playlists are always written. Engine DJ is untested by a real player.
    Export(Box<UsbExportArgs>),
}

#[derive(Args, Debug)]
pub struct UsbExportArgs {
    /// Root of the drive, such as `E:\`, or a folder on it
    #[arg(value_name = "DRIVE", required_unless_present = "list_drives")]
    pub drive: Option<PathBuf>,
    /// List the USB drives that SLKTR can write to, then stop
    #[arg(long)]
    pub list_drives: bool,
    /// Really copy to the drive; without this nothing is written
    #[arg(long)]
    pub apply: bool,
    /// Only this crate or imported library; can be repeated [default: everything]
    #[arg(long = "crate", value_name = "NAME")]
    pub crates: Vec<String>,
    /// Also write a Rekordbox XML list; only read by Rekordbox on a computer
    #[arg(long)]
    pub rekordbox: bool,
    /// Also write Serato crates
    #[arg(long)]
    pub serato: bool,
    /// Also write an Engine DJ database; untested by a real player
    #[arg(long = "engine-dj")]
    pub engine_dj: bool,
    /// With --apply, replace lists another program changed; copies are saved on the computer first
    #[arg(long)]
    pub replace_lists: bool,
    /// With --apply, replace copies on the drive another program changed; what it wrote is lost
    #[arg(long)]
    pub replace_tracks: bool,
}

#[derive(Args, Debug)]
pub struct ImportArgs {
    pub source: PathBuf,
    /// Only show what would change
    #[arg(long)]
    pub dry_run: bool,
    /// Also remove what this source brought earlier and no longer has; SLKTR must be closed
    ///
    /// Keeps tracks that you edited, or that are in a crate, on a deck or in a library folder.
    /// SLKTR forgets which tracks were played when it closes, so this does not protect them.
    #[arg(long)]
    pub mirror: bool,
    /// Confirm how much --mirror removes: `removals` of the dry run
    #[arg(long, value_name = "N", requires = "mirror")]
    pub accept_removals: Option<usize>,
    /// Confirm that --mirror removes a large part of the library
    #[arg(long, requires = "mirror")]
    pub accept_large_removal: bool,
    /// Open music files on this network computer; can be repeated
    #[arg(long, value_name = "COMPUTER")]
    pub open_network: Vec<String>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ExportFormatArg {
    Rekordbox,
    Serato,
    Traktor,
    M3u8,
}

#[derive(Args, Debug)]
pub struct ExportArgs {
    #[arg(value_enum)]
    pub format: ExportFormatArg,
    /// The new XML or NML file, the `_Serato_` folder, or a folder for the M3U8 files
    pub target: PathBuf,
    /// Only this crate or imported library; can be repeated
    #[arg(long = "crate", value_name = "NAME")]
    pub crates: Vec<String>,
    /// M3U8: write paths that start at the folder of the playlist
    #[arg(long)]
    pub relative: bool,
    /// Only show what would be written
    #[arg(long)]
    pub dry_run: bool,
    /// Replace files or crates of the same name; crates are copied first
    #[arg(long)]
    pub replace: bool,
    /// Serato: also write hot cues and loops into the music files; SLKTR must be closed
    #[arg(long)]
    pub write_cues: bool,
    /// Confirm how many music files --write-cues changes: `files` of the dry run. No undo
    #[arg(long, value_name = "N", requires = "write_cues")]
    pub accept_file_changes: Option<usize>,
}

#[derive(Args, Debug)]
pub struct AnalyzeArgs {
    /// Analyze the whole library again; replaces beat grids corrected by hand
    #[arg(long, conflicts_with_all = ["missing_only", "tracks"])]
    pub all: bool,
    /// Skip tracks that already have a current analysis
    #[arg(long)]
    pub missing_only: bool,
    /// Stop after this many tracks were analyzed; failures do not count
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: Option<u32>,
    /// Audio files or library path keys; these are analyzed again unless --missing-only is given
    pub tracks: Vec<String>,
}

#[derive(Args, Debug)]
pub struct SearchArgs {
    /// Words to find in title, artist, genre, riddim, tags or file name
    pub query: Option<String>,
    #[arg(long, value_name = "BPM")]
    pub bpm_min: Option<f64>,
    #[arg(long, value_name = "BPM")]
    pub bpm_max: Option<f64>,
    /// Am, 8A or 1m
    #[arg(long)]
    pub key: Option<String>,
    /// Also accept keys that mix with --key
    #[arg(long, requires = "key")]
    pub harmonic: bool,
    /// Part of the genre
    #[arg(long)]
    pub genre: Option<String>,
    /// Part of the riddim name
    #[arg(long)]
    pub riddim: Option<String>,
    /// Exact tag; repeat to require several
    #[arg(long = "tag", value_name = "TAG")]
    pub tags: Vec<String>,
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: Option<u32>,
}

#[derive(Args, Debug)]
#[command(group = clap::ArgGroup::new("edit").required(true).multiple(true)
    .args(["genre", "riddim", "add_tags", "remove_tags", "set_tags"]))]
pub struct TagArgs {
    /// Audio file or library path key
    pub track: String,
    #[arg(long)]
    pub genre: Option<String>,
    #[arg(long)]
    pub riddim: Option<String>,
    #[arg(long = "add-tag", value_name = "TAG")]
    pub add_tags: Vec<String>,
    #[arg(long = "remove-tag", value_name = "TAG")]
    pub remove_tags: Vec<String>,
    /// Replace all tags; comma separated
    #[arg(long, value_name = "T1,T2", conflicts_with_all = ["add_tags", "remove_tags"])]
    pub set_tags: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum CratesCommand {
    List,
    Show {
        /// Crate name, or its number in `crates list`
        #[arg(value_name = "NAME_OR_NUMBER")]
        name: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum SmartCratesCommand {
    List,
    /// List the tracks a Smart Crate matches
    Eval {
        #[arg(value_name = "NAME_OR_ID")]
        name: String,
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        limit: Option<u32>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grammar_is_valid_and_matches_the_protocol() {
        // Grammar is valid.
        {
            use clap::CommandFactory;
            Cli::command().debug_assert();
        }
        // The command line and the protocol must spell every value alike.
        // Values match the protocol.
        {
            fn same<A: ValueEnum + Into<W>, W: serde::Serialize>() {
                for value in A::value_variants() {
                    let name = value.to_possible_value().unwrap().get_name().to_owned();
                    let wire: W = value.clone().into();
                    assert_eq!(serde_json::to_value(wire).unwrap(), name);
                }
            }
            same::<EchoDivisionArg, EchoDivision>();
            same::<EchoTimeModeArg, EchoTimeMode>();
            same::<ReverbKindArg, ReverbKind>();
            same::<DvsModeArg, DvsMode>();
            same::<DvsFormatArg, DvsTimecodeFormat>();
            same::<DvsSignalLossArg, DvsSignalLossPolicy>();
            same::<DvsCalibrateArg, DvsCalibrateAction>();
            same::<MidiRelativeArg, MidiRelativeEncoding>();
            same::<TooltipModeArg, TooltipMode>();
            same::<IsolatorModeArg, IsolatorMode>();
            same::<LocaleArg, Locale>();
        }
    }

    #[test]
    fn usb_export_is_a_dry_run_until_apply_and_wires_each_flag() {
        let parse = |args: &[&str]| Cli::try_parse_from(args).map(|cli| cli.command);
        let export = |command: Command| match command {
            Command::Usb(UsbCommand::Export(args)) => *args,
            other => panic!("expected usb export, got {other:?}"),
        };

        let dry = export(parse(&["slktr-cli", "usb", "export", "E:\\"]).unwrap());
        assert_eq!(dry.drive.as_deref(), Some(std::path::Path::new("E:\\")));
        assert!(!dry.apply, "without --apply it is a dry run");
        assert!(!dry.replace_lists && !dry.replace_tracks);
        assert!(!dry.list_drives);
        assert!(dry.crates.is_empty());
        assert!(!dry.rekordbox && !dry.serato && !dry.engine_dj);

        let full = export(
            parse(&[
                "slktr-cli",
                "usb",
                "export",
                "/media/usb",
                "--apply",
                "--crate",
                "Set",
                "--crate",
                "Roots",
                "--rekordbox",
                "--serato",
                "--engine-dj",
                "--replace-lists",
                "--replace-tracks",
            ])
            .unwrap(),
        );
        assert!(full.apply && full.replace_lists && full.replace_tracks);
        assert_eq!(full.crates, ["Set", "Roots"]);
        assert!(full.rekordbox && full.serato && full.engine_dj);

        let listed = export(parse(&["slktr-cli", "usb", "export", "--list-drives"]).unwrap());
        assert!(listed.list_drives && listed.drive.is_none());

        let error = parse(&["slktr-cli", "usb", "export"]).unwrap_err();
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
        let error = parse(&["slktr-cli", "usb", "export", "E:\\", "--dry-run"]).unwrap_err();
        assert_eq!(error.kind(), clap::error::ErrorKind::UnknownArgument);

        use clap::CommandFactory;
        let usb = Cli::command()
            .find_subcommand("usb")
            .expect("usb")
            .find_subcommand("export")
            .expect("usb export")
            .get_long_about()
            .map(|about| about.to_string())
            .unwrap_or_default();
        for part in [
            "Only reads the library",
            "SLKTR deletes nothing on the drive",
            "saved on the computer",
            "Engine DJ is untested by a real player",
        ] {
            assert!(usb.contains(part), "missing {part:?} in {usb:?}");
        }
    }
}
