//! Wire types. Everything here is plain data shared by the server and every client.
//!
//! Adding optional result fields or methods is backward compatible; clients must ignore unknown
//! result fields. Params reject unknown fields so typos surface as `-32602`.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::time::Duration;

pub const JSONRPC_VERSION: &str = "2.0";

pub const PARSE_ERROR: i32 = -32700;
/// Also used for batches (unsupported) and oversized frames.
pub const INVALID_REQUEST: i32 = -32600;
pub const METHOD_NOT_FOUND: i32 = -32601;
pub const INVALID_PARAMS: i32 = -32602;
pub const INTERNAL_ERROR: i32 = -32603;
/// The app understood the command but its current state does not allow it, e.g. loading onto a
/// playing deck. `message` is suitable for showing to the user.
pub const REJECTED: i32 = -32000;
/// The app did not process the command in time. It was dropped and will not run later.
pub const APP_TIMEOUT: i32 = -32001;
/// Too many open connections.
pub const SERVER_BUSY: i32 = -32002;
/// The TCP connection has not authenticated with [`AuthHello`], or the token was wrong.
pub const UNAUTHORIZED: i32 = -32003;
/// The app is shutting down and is no longer accepting commands.
pub const APP_CLOSING: i32 = -32004;

// ── Envelopes ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Number(i64),
    Text(String),
}

/// A client request. Requests without an ID are notifications: they run but get no response.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub jsonrpc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<RequestId>,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// Exactly one of `result` and `error` is set. `id` is `null` when the request was unreadable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub jsonrpc: String,
    pub id: Option<RequestId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub fn rejected(message: impl Into<String>) -> Self {
        Self::new(REJECTED, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(INTERNAL_ERROR, message)
    }
}

// ── Methods ───────────────────────────────────────────────────────────────────────────────

/// Ties a method name to its types for [`crate::IpcClient::call`].
pub trait Method {
    const NAME: &'static str;
    /// How long the app may take. Clients wait slightly longer so the app's own answer wins.
    const TIMEOUT: Duration = Duration::from_secs(3);
    type Params: Serialize + DeserializeOwned;
    type Output: Serialize + DeserializeOwned;
}

macro_rules! methods {
    ($($(#[$doc:meta])* $variant:ident = $name:literal ($params:ty) -> $output:ty
        $(, timeout $timeout:expr)?;)*) => {
        $($(#[$doc])* #[derive(Clone, Copy, Debug)] pub struct $variant;
        impl Method for $variant {
            const NAME: &'static str = $name;
            $(const TIMEOUT: Duration = $timeout;)?
            type Params = $params;
            type Output = $output;
        })*

        /// A validated request, as handed to [`crate::RequestHandler`].
        #[derive(Clone, Debug, PartialEq)]
        pub enum Command {
            $($(#[$doc])* $variant($params),)*
        }

        impl Command {
            /// Every method name, for discovery and documentation.
            pub const METHODS: &'static [&'static str] = &[$($name),*];

            /// Decodes a method call. Missing params are treated as `{}`.
            pub fn parse(method: &str, params: Option<Value>) -> Result<Self, RpcError> {
                let params = params.unwrap_or_else(|| Value::Object(Default::default()));
                match method {
                    $($name => serde_json::from_value(params)
                        .map(Self::$variant)
                        .map_err(|error| RpcError::new(
                            INVALID_PARAMS,
                            format!("invalid params for {method}: {error}"),
                        )),)*
                    _ => Err(RpcError::new(
                        METHOD_NOT_FOUND,
                        format!("unknown method {method:?}"),
                    )),
                }
            }

            pub fn method(&self) -> &'static str {
                match self { $(Self::$variant(_) => $name,)* }
            }

            pub fn timeout(&self) -> Duration {
                match self { $(Self::$variant(_) => $variant::TIMEOUT,)* }
            }
        }
    };
}

methods! {
    /// Answered without involving the UI thread, so it works while the app is busy.
    AppPing = "app.ping" (NoParams) -> PingResult;
    AppStatus = "app.status" (NoParams) -> AppStatusResult;
    /// Reads the app's tooltip mode, locale and isolator mode.
    AppSettings = "app.settings" (NoParams) -> AppSettingsResult;
    /// Updates the tooltip mode, locale or isolator mode and returns the resulting settings.
    AppSet = "app.set" (AppSetParams) -> AppSettingsResult;
    /// Reads the last known result of the update check.
    UpdateStatus = "update.status" (NoParams) -> UpdateStatusResult;
    /// Starts an update check and returns at once; follow it with `update.status`.
    UpdateCheck = "update.check" (NoParams) -> UpdateStatusResult;
    DeckStatus = "deck.status" (DeckParams) -> DeckStatusResult;
    /// Loads a track paused and waits for decoding to finish. Returns once the track is on the
    /// deck, or rejects with the decode error if decoding fails. Rejected while the deck is
    /// playing or LIVE.
    DeckLoad = "deck.load" (DeckLoadParams) -> Ack, timeout Duration::from_secs(30);
    DeckPlay = "deck.play" (DeckParams) -> Ack;
    DeckPause = "deck.pause" (DeckParams) -> Ack;
    DeckTogglePlay = "deck.toggle_play" (DeckParams) -> Ack;
    /// Jumps to the stored cue point, like the CUE button.
    DeckCue = "deck.cue" (DeckParams) -> Ack;
    DeckBeatJump = "deck.beat_jump" (BeatJumpParams) -> Ack;
    DeckInstantDouble = "deck.instant_double" (InstantDoubleParams) -> Ack;
    /// Re-reads `library.db` after another process wrote to it. Returns when the app shows the
    /// new state. Unsaved edits in the app are written first and are never lost.
    LibraryReload = "library.reload" (NoParams) -> ReloadResult, timeout Duration::from_secs(20);
    /// Reads the Mic Channel state, capture status, talkover ducking, and live level meters.
    MicStatus = "mic.status" (NoParams) -> MicStatusResult;
    /// Updates one or more Mic Channel settings and returns the resulting Mic state.
    MicSet = "mic.set" (MicSetParams) -> MicStatusResult;
    /// Reads the Sound System FX Rack state and per-source sends.
    FxStatus = "fx.status" (NoParams) -> FxStatusResult;
    /// Updates one or more Sound System FX Rack settings and returns the resulting FX state.
    FxSet = "fx.set" (FxSetParams) -> FxStatusResult;
    /// Lists the host's audio devices and what they support.
    AudioDevices = "audio.devices" (AudioDevicesParams) -> AudioDevicesResult,
        timeout Duration::from_secs(10);
    /// Reads the active audio streams, channel routing and hot-plug state.
    AudioStatus = "audio.status" (AudioStatusParams) -> AudioStatusResult;
    /// Updates one or more audio routing settings and returns the resulting state.
    AudioSet = "audio.set" (AudioSetParams) -> AudioStatusResult, timeout Duration::from_secs(15);
    /// Reads the DVS (timecode vinyl) settings and lock state of both decks.
    DvsStatus = "dvs.status" (NoParams) -> DvsStatusResult;
    /// Updates one or more DVS settings of a deck and returns the deck's resulting state.
    DvsSet = "dvs.set" (DvsSetParams) -> DvsDeckStatus;
    /// Starts, cancels or resets calibration and returns at once.
    DvsCalibrate = "dvs.calibrate" (DvsCalibrateParams) -> DvsCalibrateResult;
    /// Reads a deck's live timecode signal, optionally with scope points.
    DvsTelemetry = "dvs.telemetry" (DvsTelemetryParams) -> DvsTelemetryResult;
    /// Lists the MIDI input and output ports of the host.
    MidiPorts = "midi.ports" (MidiPortsParams) -> MidiPortsResult;
    /// Reads the MIDI connection, feedback and mapping state.
    MidiStatus = "midi.status" (NoParams) -> MidiStatusResult;
    /// Updates one or more MIDI settings and returns the resulting state.
    MidiSet = "midi.set" (MidiSetParams) -> MidiStatusResult;
    /// Waits for the next control the user moves and maps it to the target. Returns at once;
    /// follow the progress with `midi.learn_status`.
    MidiLearnStart = "midi.learn_start" (MidiLearnStartParams) -> MidiLearnStatusResult;
    MidiLearnCancel = "midi.learn_cancel" (NoParams) -> MidiLearnStatusResult;
    /// Maps a control to a target without waiting for it to move.
    MidiLearnBind = "midi.learn_bind" (MidiLearnBindParams) -> MidiLearnStatusResult;
    MidiLearnStatus = "midi.learn_status" (NoParams) -> MidiLearnStatusResult;
    MidiPresetList = "midi.preset_list" (NoParams) -> MidiPresetListResult;
    /// Replaces the active mapping with a preset.
    MidiPresetLoad = "midi.preset_load" (MidiPresetLoadParams) -> MidiStatusResult;
    /// Saves the active mapping as a preset.
    MidiPresetSave = "midi.preset_save" (MidiPresetSaveParams) -> MidiPresetSaveResult;
    /// Reads recent MIDI messages, what they moved and whether pickup still holds them back. The
    /// app records only for ten seconds after each call, so the first call starts the recording.
    MidiMonitor = "midi.monitor" (MidiMonitorParams) -> MidiMonitorResult;
    /// Lists what the active mapping can move, one entry per binding.
    MidiTargets = "midi.targets" (NoParams) -> MidiTargetsResult;
    /// Starts a recording and returns the resulting state. No `record.*` command deletes a
    /// recording, saves one or records over one that waits.
    RecordStart = "record.start" (NoParams) -> RecordStatusResult;
    /// Stops the recording and returns the resulting state. The recording then waits in SLKTR for
    /// the user to export or delete it.
    RecordStop = "record.stop" (NoParams) -> RecordStatusResult;
    /// Reads what the recorder is doing.
    RecordStatus = "record.status" (NoParams) -> RecordStatusResult;
    /// Marks the current position of the running recording.
    RecordMarker = "record.marker" (RecordMarkerParams) -> RecordMarkerResult;
}

/// Authenticates one TCP connection. The server answers it itself, so it is not a [`Command`]
/// and never reaches the [`crate::RequestHandler`]. Connections that need no token (local
/// sockets, TCP without a configured token) always succeed, so clients may send it anywhere.
#[derive(Clone, Copy, Debug)]
pub struct AuthHello;

impl Method for AuthHello {
    const NAME: &'static str = "auth.hello";
    type Params = AuthParams;
    type Output = AuthResult;
}

// ── Params ────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeckId {
    A,
    B,
}

impl DeckId {
    pub fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoParams {}

/// Partial update of the app's tooltip mode, locale and isolator mode. Give at least one field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSetParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip_mode: Option<TooltipMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<Locale>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolator_mode: Option<IsolatorMode>,
}

impl AppSetParams {
    pub fn is_empty(&self) -> bool {
        self.tooltip_mode.is_none() && self.locale.is_none() && self.isolator_mode.is_none()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthParams {
    pub token: String,
}

impl std::fmt::Debug for AuthParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AuthParams { token: <redacted> }")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckParams {
    pub deck: DeckId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckLoadParams {
    pub deck: DeckId,
    /// A library `path_key`, or the absolute path of a supported audio file.
    pub path_key_or_path: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeatJumpParams {
    pub deck: DeckId,
    /// Negative jumps backwards. The target is clamped to the track.
    pub beats: i32,
}

/// `{ "from_deck": "a", "to_deck": "b" }` or `{ "target_deck": "b" }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawInstantDouble")]
pub struct InstantDoubleParams {
    from_deck: DeckId,
    to_deck: DeckId,
}

impl InstantDoubleParams {
    pub fn onto(target: DeckId) -> Self {
        Self {
            from_deck: target.other(),
            to_deck: target,
        }
    }

    pub fn source(self) -> DeckId {
        self.from_deck
    }

    pub fn target(self) -> DeckId {
        self.to_deck
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInstantDouble {
    from_deck: Option<DeckId>,
    to_deck: Option<DeckId>,
    target_deck: Option<DeckId>,
}

impl TryFrom<RawInstantDouble> for InstantDoubleParams {
    type Error = &'static str;

    fn try_from(raw: RawInstantDouble) -> Result<Self, Self::Error> {
        match (raw.from_deck, raw.to_deck, raw.target_deck) {
            (None, None, Some(target)) => Ok(Self::onto(target)),
            (Some(from), Some(to), None) if from != to => Ok(Self::onto(to)),
            (Some(_), Some(_), None) => Err("from_deck and to_deck must differ"),
            _ => Err("expected either from_deck and to_deck, or target_deck"),
        }
    }
}

/// Tape delay tempo-sync beat division.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EchoDivision {
    #[serde(rename = "1/4")]
    Quarter,
    #[serde(rename = "1/8d")]
    DottedEighth,
    #[serde(rename = "1/8")]
    Eighth,
}

/// How Tape Echo handles a change of delay time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EchoTimeMode {
    /// The pitch glides, like a tape machine changing speed.
    #[default]
    Tape,
    /// The old and new delay times crossfade without a pitch change.
    Clean,
}

/// Reverb character model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReverbKind {
    Spring,
    Room,
}

/// Partial update for `mic.set`. At least one field must be set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MicSetParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Input device name, or `""` / `"default"` to use the system default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain_db: Option<f32>,
    /// `0.0` disables the HPF; active values are `20.0..=300.0` Hz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hpf_hz: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq_low_db: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq_high_db: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub talkover_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub talkover_depth_db: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub talkover_threshold_db: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_send: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb_send: Option<f32>,
    /// Pitch shift in semitones, `-12.0..=12.0`; `0.0` leaves the voice unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_st: Option<f32>,
    /// Megaphone voice filter amount, `0.0..=1.0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_filter: Option<f32>,
}

impl MicSetParams {
    pub fn is_empty(&self) -> bool {
        self.enabled.is_none()
            && self.device.is_none()
            && self.gain_db.is_none()
            && self.hpf_hz.is_none()
            && self.eq_low_db.is_none()
            && self.eq_high_db.is_none()
            && self.mute.is_none()
            && self.talkover_enabled.is_none()
            && self.talkover_depth_db.is_none()
            && self.talkover_threshold_db.is_none()
            && self.echo_send.is_none()
            && self.reverb_send.is_none()
            && self.pitch_st.is_none()
            && self.voice_filter.is_none()
    }
}

/// Partial update for `fx.set`. At least one field must be set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxSetParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_time_ms: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_sync: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_division: Option<EchoDivision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_feedback: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_tone: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_filter_hz: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_saturation: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_ping_pong: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_to_reverb_send: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_return_level: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub echo_time_mode: Option<EchoTimeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb_kind: Option<ReverbKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb_decay: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb_damping: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb_tone: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb_pre_delay_ms: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb_return_level: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_level: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_hpf_hz: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_kill: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_a_echo_send: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_a_reverb_send: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_b_echo_send: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_b_reverb_send: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic_echo_send: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic_reverb_send: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siren_echo_send: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siren_reverb_send: Option<f32>,
}

impl FxSetParams {
    pub fn is_empty(&self) -> bool {
        self.echo_enabled.is_none()
            && self.echo_time_ms.is_none()
            && self.echo_sync.is_none()
            && self.echo_division.is_none()
            && self.echo_feedback.is_none()
            && self.echo_tone.is_none()
            && self.echo_filter_hz.is_none()
            && self.echo_saturation.is_none()
            && self.echo_ping_pong.is_none()
            && self.echo_to_reverb_send.is_none()
            && self.echo_return_level.is_none()
            && self.echo_time_mode.is_none()
            && self.reverb_enabled.is_none()
            && self.reverb_kind.is_none()
            && self.reverb_decay.is_none()
            && self.reverb_damping.is_none()
            && self.reverb_tone.is_none()
            && self.reverb_pre_delay_ms.is_none()
            && self.reverb_return_level.is_none()
            && self.return_level.is_none()
            && self.return_hpf_hz.is_none()
            && self.return_kill.is_none()
            && self.deck_a_echo_send.is_none()
            && self.deck_a_reverb_send.is_none()
            && self.deck_b_echo_send.is_none()
            && self.deck_b_reverb_send.is_none()
            && self.mic_echo_send.is_none()
            && self.mic_reverb_send.is_none()
            && self.siren_echo_send.is_none()
            && self.siren_reverb_send.is_none()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioDevicesParams {
    /// Scan the hardware again instead of returning the cached list.
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioStatusParams {}

/// Partial update for `audio.set`. At least one field besides `force` must be set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioSetParams {
    /// Device ID or name, or `""` / `"default"` for the system default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_device: Option<String>,
    /// Output sample rate in Hz: `44100` or `48000`. Changing it restarts the audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_frames: Option<u32>,
    /// Channel pairs are `"1/2"`, `"3/4"`, and so on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_pair: Option<String>,
    /// A channel pair, or `"off"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue_pair: Option<String>,
    /// Device ID or name, or `""` / `"default"` to share the main output device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue_device: Option<String>,
    /// A channel pair, or `"off"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub booth_pair: Option<String>,
    /// Device ID or name, or `""` / `"default"` to share the main output device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub booth_device: Option<String>,
    /// `-60.0..=6.0`; `-60.0` is silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub booth_gain_db: Option<f32>,
    /// Device ID or name, or `""` / `"default"` for the system default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_a_input_device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_a_input_pair: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_b_input_device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_b_input_pair: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic_input_device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic_input_pair: Option<String>,
    /// Allows changes that interrupt a playing deck. Not a setting, so it does not count towards
    /// [`Self::is_empty`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
}

impl AudioSetParams {
    /// True when no setting would change. `force` alone changes nothing.
    pub fn is_empty(&self) -> bool {
        self.output_device.is_none()
            && self.sample_rate.is_none()
            && self.buffer_frames.is_none()
            && self.master_pair.is_none()
            && self.cue_pair.is_none()
            && self.cue_device.is_none()
            && self.booth_pair.is_none()
            && self.booth_device.is_none()
            && self.booth_gain_db.is_none()
            && self.deck_a_input_device.is_none()
            && self.deck_a_input_pair.is_none()
            && self.deck_b_input_device.is_none()
            && self.deck_b_input_pair.is_none()
            && self.mic_input_device.is_none()
            && self.mic_input_pair.is_none()
    }
}

/// What drives a deck: the app, or a timecode record or CD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DvsMode {
    /// Internal playback; timecode is ignored.
    Int,
    /// Follows the needle's position and speed.
    Abs,
    /// Follows the needle's speed only.
    Rel,
    /// Plays the input itself, like a normal record.
    Thru,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DvsTimecodeFormat {
    SeratoVinylA,
    SeratoVinylB,
    SeratoCd,
    TraktorVinylA,
    TraktorVinylB,
    TraktorMk2,
    MixvibesVinyl,
}

/// What a moving deck does once the timecode signal has been gone for `hold_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DvsSignalLossPolicy {
    /// Keep playing at the pitch fader's speed.
    FallbackInt,
    /// Stop the playhead until the signal returns.
    Hold,
    /// Pause the deck.
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DvsLockState {
    Unlocked,
    Acquiring,
    Locked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DvsCalibrateAction {
    #[default]
    Start,
    Cancel,
    /// Discard the last result.
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DvsCalibrationState {
    Idle,
    Measuring,
    Complete,
    Failed,
}

/// Partial update of one deck for `dvs.set`. At least one field besides `deck` must be set.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DvsSetParams {
    pub deck: DeckId,
    /// Turns DVS on or off for the whole app, not only `deck`. Applied before the other fields.
    /// `false` returns both decks to `int`. While DVS is off, any other `mode` is rejected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dvs_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<DvsMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<DvsTimecodeFormat>,
    /// Phono equalization in software, for a turntable on a line input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub riaa: Option<bool>,
    /// `-24.0..=48.0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_gain_db: Option<f32>,
    /// Quieter input counts as no signal; `-72.0..=-12.0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_db: Option<f32>,
    /// Timecode position that plays the start of the track; `0.0..=120.0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_in_seconds: Option<f32>,
    /// Sticker Lock: raw absolute timecode position that plays the start of the track;
    /// `0.0..=3600.0`, clamped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_in_offset_secs: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap_channels: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_signal_loss: Option<DvsSignalLossPolicy>,
    /// `0..=2000`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_ms: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_relock: Option<bool>,
}

impl DvsSetParams {
    /// An update that changes nothing yet.
    pub fn new(deck: DeckId) -> Self {
        Self {
            deck,
            dvs_enabled: None,
            mode: None,
            format: None,
            riaa: None,
            input_gain_db: None,
            threshold_db: None,
            lead_in_seconds: None,
            lead_in_offset_secs: None,
            swap_channels: None,
            on_signal_loss: None,
            hold_ms: None,
            auto_relock: None,
        }
    }

    /// True when no setting would change. `deck` is not a setting.
    pub fn is_empty(&self) -> bool {
        *self == Self::new(self.deck)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DvsCalibrateParams {
    pub deck: DeckId,
    #[serde(default)]
    pub action: DvsCalibrateAction,
}

/// Most points one `dvs.telemetry` call can return.
pub const MAX_DVS_SCOPE_POINTS: u16 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DvsTelemetryParams {
    pub deck: DeckId,
    /// `0..=`[`MAX_DVS_SCOPE_POINTS`], checked while decoding; 0 leaves the scope out.
    #[serde(default, deserialize_with = "scope_points")]
    pub scope_points: u16,
}

fn scope_points<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    let points = u16::deserialize(deserializer)?;
    if points > MAX_DVS_SCOPE_POINTS {
        return Err(serde::de::Error::custom(format_args!(
            "scope_points must be between 0 and {MAX_DVS_SCOPE_POINTS}"
        )));
    }
    Ok(points)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiPortsParams {
    /// Scan again instead of using the app's list.
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiMonitorParams {
    /// Return only messages with a higher number. Leave it out to start: that returns no messages,
    /// only the latest number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
}

/// Partial update for `midi.set`. At least one field must be set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiSetParams {
    /// Port name, or `""` / `"auto"` to detect it automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_port: Option<String>,
    /// Port name, or `""` / `"auto"` to detect it automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_port: Option<String>,
    /// Sends the app's state to the controller's LEDs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_enabled: Option<bool>,
    /// Ignores a fader or knob until it reaches the value it controls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_takeover: Option<bool>,
}

impl MidiSetParams {
    /// True when no setting would change.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Targets are `param:<key>` or `action:<name>[:deck[:slot]]`, e.g. `action:dvs_mode:a:rel`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiLearnStartParams {
    pub target: String,
    /// The app picks a default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// How an endless encoder reports the direction and size of a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiRelativeEncoding {
    TwosComplement,
    BinaryOffset,
    SignMagnitude,
}

/// The control is exactly one of `cc`, `note` and `pitch_bend: true`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiLearnBindParams {
    /// See [`MidiLearnStartParams`].
    pub target: String,
    /// `1..=16`; absent matches every channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<u8>,
    /// `0..=127`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cc: Option<u8>,
    /// `0..=127`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_bend: Option<bool>,
    /// `cc` is the coarse half of a 14-bit pair whose fine half is `cc + 32`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fourteen_bit: Option<bool>,
    /// Set for an endless encoder; absent means absolute values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<MidiRelativeEncoding>,
    /// Finite and above 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invert: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiPresetLoadParams {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MidiPresetSaveParams {
    /// At most 64 letters, digits, spaces, `_` and `-`. Never a path.
    pub name: String,
    /// Allows replacing an existing preset.
    #[serde(default)]
    pub overwrite: bool,
}

// ── Results ───────────────────────────────────────────────────────────────────────────────

/// The command was accepted. The audio engine applies it at its next block, so an immediate
/// `deck.status` may still show the previous transport state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ack {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthResult {
    /// Always true; a wrong token is an [`UNAUTHORIZED`] error.
    pub authenticated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingResult {
    pub version: String,
    pub pid: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TooltipMode {
    #[default]
    Detailed,
    Simple,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Locale {
    #[default]
    En,
    Es,
}

/// Isolator of both decks: four bands up to +12 dB, four bands up to +6 dB, or three bands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolatorMode {
    #[default]
    SoundSystem,
    Club,
    Standard,
}

/// The app's tooltip mode, locale and isolator mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettingsResult {
    pub tooltip_mode: TooltipMode,
    pub locale: Locale,
    /// Apps before 0.2.2 do not send it. They only have the Sound System isolator.
    #[serde(default)]
    pub isolator_mode: IsolatorMode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppStatusResult {
    pub version: String,
    /// Process ID, to tell which SLKTR answered.
    pub pid: u32,
    pub mode: AppMode,
    /// How much tooltip text the app shows.
    #[serde(default)]
    pub tooltip_mode: TooltipMode,
    /// Language of tooltip text.
    #[serde(default)]
    pub locale: Locale,
    /// True while an output stream is rendering audio.
    pub audio_running: bool,
    /// The deck driving the clock, if any.
    pub master_deck: Option<DeckId>,
    /// `-1.0` is fully Deck A, `1.0` fully Deck B.
    pub crossfader: f32,
    pub deck_a: DeckStatusResult,
    pub deck_b: DeckStatusResult,
    /// Mic Channel summary, when reported by the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic: Option<MicSummary>,
    /// Sound System FX Rack summary, when reported by the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx: Option<FxSummary>,
    /// Audio device and routing state, when reported by the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioStatusResult>,
    /// Cached update availability, when reported by the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateStatusResult>,
    /// When this app file was built, UTC, e.g. `2026-12-28 19:12`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built: Option<String>,
    /// A take is being recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<bool>,
    /// AutoDJ is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_dj: Option<bool>,
    /// The deck that `Enter` and a controller's load button use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enter_deck: Option<DeckId>,
    /// Headphone SPLIT is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue_split: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MicCaptureKind {
    Off,
    Open,
    NoDevice,
    Failed,
    Lost,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MicSummary {
    pub enabled: bool,
    pub mute: bool,
    pub ptt_active: bool,
    pub capture_state: MicCaptureKind,
    pub talkover_enabled: bool,
    pub talkover_active: bool,
    pub talkover_duck_db: f32,
    pub peak_level: f32,
    pub rms_level: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FxSummary {
    pub echo_enabled: bool,
    pub echo_sync: bool,
    pub echo_ping_pong: bool,
    pub reverb_enabled: bool,
    pub reverb_kind: ReverbKind,
    pub return_level: f32,
    pub return_hpf_hz: f32,
    pub return_kill: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MicStatusResult {
    pub enabled: bool,
    /// Configured input device name, or `None` for the system default.
    pub device: Option<String>,
    /// Active capture device name when the stream is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_device: Option<String>,
    pub capture_state: MicCaptureKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_error: Option<String>,
    pub gain_db: f32,
    /// `0.0` means OFF; active range is `20.0..=300.0` Hz.
    pub hpf_hz: f32,
    pub eq_low_db: f32,
    pub eq_high_db: f32,
    pub mute: bool,
    pub ptt_active: bool,
    pub talkover_enabled: bool,
    pub talkover_depth_db: f32,
    pub talkover_threshold_db: f32,
    pub talkover_duck_db: f32,
    pub talkover_active: bool,
    pub echo_send: f32,
    pub reverb_send: f32,
    #[serde(default)]
    pub pitch_st: f32,
    #[serde(default)]
    pub voice_filter: f32,
    pub peak_level: f32,
    pub rms_level: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EchoStatus {
    pub enabled: bool,
    pub time_ms: f32,
    pub sync: bool,
    pub division: EchoDivision,
    pub feedback: f32,
    pub tone: f32,
    pub filter_hz: f32,
    pub saturation: f32,
    pub ping_pong: bool,
    pub to_reverb_send: f32,
    pub return_level: f32,
    #[serde(default)]
    pub echo_time_mode: EchoTimeMode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReverbStatus {
    pub enabled: bool,
    pub kind: ReverbKind,
    pub decay: f32,
    pub damping: f32,
    pub tone: f32,
    pub pre_delay_ms: f32,
    pub return_level: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FxReturnStatus {
    pub level: f32,
    pub hpf_hz: f32,
    pub kill: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FxSendPair {
    pub echo: f32,
    pub reverb: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FxSendsStatus {
    pub deck_a: FxSendPair,
    pub deck_b: FxSendPair,
    pub mic: FxSendPair,
    pub siren: FxSendPair,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FxStatusResult {
    pub echo: EchoStatus,
    pub reverb: ReverbStatus,
    pub master_return: FxReturnStatus,
    pub sends: FxSendsStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDevicesResult {
    /// Changes whenever the device list changes.
    pub generation: u64,
    pub devices: Vec<AudioDevice>,
}

/// One host audio device. A channel count of 0 means it has no input or no output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDevice {
    /// Stable ID. Prefer it over `name`, which two identical interfaces can share.
    pub id: String,
    pub name: String,
    pub host: String,
    pub input_channels: u16,
    pub output_channels: u16,
    pub default_input: bool,
    pub default_output: bool,
    pub sample_rates: Vec<u32>,
    pub buffer_frames_min: Option<u32>,
    pub buffer_frames_max: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotplugState {
    Ready,
    /// Playing through a substitute because the wanted device is missing.
    Fallback,
    Lost,
    Recovering,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputRoute {
    /// `master`, `cue` or `booth`.
    pub bus: String,
    pub device: Option<String>,
    pub device_id: Option<String>,
    /// `"1/2"`, `"3/4"`, and so on, or `"off"`.
    pub pair: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputRoute {
    /// `deck_a`, `deck_b` or `mic`.
    pub slot: String,
    pub device: Option<String>,
    pub device_id: Option<String>,
    pub pair: String,
    /// `live`, `thru` or `dvs`.
    pub mode: String,
    /// Native capture rate while the stream is open.
    pub sample_rate: Option<u32>,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioStatusResult {
    pub running: bool,
    /// Main output device name.
    pub output: Option<String>,
    pub output_id: Option<String>,
    /// The DJ left the main output on System Default. `None` from apps before 0.2.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_default: Option<bool>,
    /// Rate the engine renders at now. It can differ from the chosen rate when the output device
    /// does not support that one.
    pub engine_sample_rate: u32,
    /// Rate of the active output device's stream.
    pub device_sample_rate: u32,
    pub buffer_frames: Option<u32>,
    pub output_latency_ms: Option<f32>,
    pub full_duplex: bool,
    pub booth_gain_db: f32,
    pub routes: Vec<OutputRoute>,
    pub inputs: Vec<InputRoute>,
    pub hotplug: HotplugState,
    /// Matches [`AudioDevicesResult::generation`]. A new value means the list is out of date.
    pub device_generation: u64,
    pub xruns: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// DVS settings and live state of one deck.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DvsDeckStatus {
    pub deck: DeckId,
    /// The mode the user chose.
    pub mode: DvsMode,
    /// The mode in force. It differs from `mode` while waiting for a lock, after a cue or jump
    /// in ABS, and after signal loss.
    pub effective_mode: DvsMode,
    pub format: DvsTimecodeFormat,
    pub riaa: bool,
    pub input_gain_db: f32,
    pub threshold_db: f32,
    pub lead_in_seconds: f32,
    /// Sticker Lock offset in seconds (`0.0..=3600.0`).
    #[serde(default)]
    pub lead_in_offset_secs: f32,
    pub swap_channels: bool,
    pub on_signal_loss: DvsSignalLossPolicy,
    pub hold_ms: u16,
    pub auto_relock: bool,
    pub lock: DvsLockState,
    /// `0.0..=1.0`.
    pub signal_quality: f32,
    pub calibration: DvsCalibrationState,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DvsStatusResult {
    /// Whether DVS is turned on in the app. While it is off, both decks stay in `int`.
    pub dvs_enabled: bool,
    pub deck_a: DvsDeckStatus,
    pub deck_b: DvsDeckStatus,
}

/// The answer comes at once; follow a running calibration with `dvs.status`. Measurements are
/// `None` until there are any.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DvsCalibrateResult {
    pub deck: DeckId,
    pub state: DvsCalibrationState,
    pub recommended_gain_db: Option<f32>,
    pub recommended_threshold_db: Option<f32>,
    pub phase_error_deg: Option<f32>,
    pub signal_quality: Option<f32>,
}

/// One consistent snapshot of a deck's decoder. All numbers must be finite.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DvsTelemetryResult {
    pub deck: DeckId,
    /// Changes with every new snapshot.
    pub sequence: u64,
    pub effective_mode: DvsMode,
    pub lock: DvsLockState,
    /// `0.0..=1.0`.
    pub signal_quality: f32,
    pub level_left_db: f32,
    pub level_right_db: f32,
    /// Negative while the record turns backwards.
    pub rpm: f64,
    /// Signed; `1.0` is nominal speed forwards.
    pub rate: f64,
    pub pitch_percent: f64,
    /// Effective absolute position after lead-in and Sticker Lock offsets.
    /// `None` without an absolute position.
    pub timecode_seconds: Option<f64>,
    /// Raw absolute record position before offsets. `None` without an absolute position.
    #[serde(default)]
    pub raw_timecode_seconds: Option<f64>,
    pub phase_radians: f32,
    pub phase_error: f32,
    pub dropped_frames: u64,
    pub relocks: u64,
    /// `[left, right]` samples, at most as many as were asked for.
    pub scope: Vec<[f32; 2]>,
}

/// Short form of [`DvsDeckStatus`] for [`DeckStatusResult`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DvsDeckSummary {
    pub mode: DvsMode,
    pub effective_mode: DvsMode,
    pub lock: DvsLockState,
    pub riaa: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiPortsResult {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiStatusResult {
    /// The port in use, if any.
    pub input_port: Option<String>,
    /// The port the user chose; `None` means automatic.
    pub wanted_input_port: Option<String>,
    pub input_status: String,
    /// The port in use, if any.
    pub output_port: Option<String>,
    /// The port the user chose; `None` means automatic.
    pub wanted_output_port: Option<String>,
    pub output_status: String,
    pub feedback_enabled: bool,
    pub soft_takeover: bool,
    pub active_preset: String,
    pub binding_count: usize,
    pub led_rule_count: usize,
    /// Messages lost because a queue was full.
    pub dropped_in: u64,
    pub dropped_out: u64,
    pub learn_active: bool,
}

/// Answers every `midi.learn_*` method.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiLearnStatusResult {
    /// Waiting for the user to move a control.
    pub active: bool,
    pub armed_target: Option<String>,
    pub last_mapped_target: Option<String>,
    pub last_mapped_source: Option<String>,
    /// Whether the last mapping was written to disk; `None` before there is one.
    pub saved: Option<bool>,
    pub timeout_remaining_ms: Option<u64>,
}

/// One MIDI message, after the app handled it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MidiMonitorEvent {
    pub number: u64,
    /// The control, e.g. `ch1:cc19`.
    pub source: String,
    /// `0..=127`, or `0..=16383` for 14-bit controls and pitch bend.
    pub value: u16,
    /// What the control is mapped to, e.g. `param:deck_a_fader`. `None` when it is not mapped.
    pub target: Option<String>,
    /// The mapped setting before and after the message, in its own unit. A band gain is the gain
    /// that plays. `None` for actions.
    pub before: Option<f32>,
    pub after: Option<f32>,
    /// Pickup held the message back: the control has not reached the value on screen yet.
    pub waiting: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MidiMonitorResult {
    /// Number of the newest message. Pass it as `after` in the next call.
    pub latest: u64,
    /// Messages that were dropped because the list was full.
    pub missed: u64,
    /// Oldest first.
    pub events: Vec<MidiMonitorEvent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiTarget {
    /// The control, e.g. `ch1:cc19`. `any` replaces the channel when every channel counts.
    pub source: String,
    /// e.g. `param:deck_a_fader`.
    pub target: String,
    /// An endless encoder.
    pub relative: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiTargetsResult {
    pub targets: Vec<MidiTarget>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiPresetInfo {
    pub name: String,
    /// Ships with the app.
    pub builtin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub binding_count: usize,
    pub led_rule_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiPresetListResult {
    pub active: String,
    pub presets: Vec<MidiPresetInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiPresetSaveResult {
    pub name: String,
    pub binding_count: usize,
    pub led_rule_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppMode {
    pub console: ConsoleKind,
    pub layout: LayoutKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsoleKind {
    Selector,
    Dj,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutKind {
    SingleDeck,
    DualDeck,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeckSource {
    File,
    Live,
}

/// All numbers are finite. Track fields are `None` for an empty or LIVE deck.
///
/// A built-in track such as the demo has a `title` but no `path_key`, so test both before
/// treating a deck as empty.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeckStatusResult {
    pub deck: DeckId,
    pub source: DeckSource,
    /// A track is being decoded; the other fields still describe the previous one.
    pub loading: bool,
    pub is_playing: bool,
    pub playhead_samples: u64,
    pub playhead_seconds: f64,
    /// Rate of `playhead_samples`: the loaded track's own rate in Hz.
    pub sample_rate: u32,
    /// `0.0` without a track.
    pub duration_seconds: f64,
    /// `1.0` is original speed.
    pub playback_rate: f32,
    /// Track tempo at original speed, after the user's half/double correction. Multiply by
    /// `playback_rate` for the tempo being heard.
    pub bpm: Option<f64>,
    /// Standard notation, e.g. `Am`.
    pub key: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub path_key: Option<String>,
    pub loop_active: bool,
    /// Loop length in beats when a loop is active and the tempo is known.
    pub loop_beats: Option<f64>,
    pub sync: bool,
    pub master: bool,
    pub quantize: bool,
    /// Error from the most recent failed load on this deck, cleared when a later load succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_error: Option<String>,
    /// DVS summary, when reported by the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dvs: Option<DvsDeckSummary>,
    /// The deck's mixer channel, when reported by the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mixer: Option<DeckMixerStatus>,
}

/// One deck's channel in the mixer, as the DJ sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeckMixerStatus {
    /// GAIN, `-12.0..=12.0`.
    pub gain_db: f32,
    /// A VOL or B VOL, `-60.0..=0.0`. `-60.0` is silent.
    pub volume_db: f32,
    /// Lowest first. Standard has three bands, the other modes four.
    pub bands: Vec<BandStatus>,
    /// The deck plays in the headphones.
    pub headphone_cue: bool,
    /// The quick settings of a LIVE deck. They keep their values while the deck plays files.
    pub live: LiveInputStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BandStatus {
    /// As on screen, e.g. `SUB` or `LO-MID`.
    pub name: String,
    /// The stored gain. It can be above what the isolator mode allows.
    pub stored_db: f32,
    /// The gain that plays. `-60.0` is silent.
    pub playing_db: f32,
    /// KILL or HOLD cuts the band.
    pub killed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveInputStatus {
    pub riaa: bool,
    /// `0.0` is off.
    pub hpf_hz: f32,
    pub width_percent: f32,
    pub buffer_ms: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadResult {
    pub tracks: usize,
    pub crates: usize,
    pub smart_crates: usize,
}

/// The longest title of a recording marker, in characters.
pub const MAX_MARKER_TITLE_CHARS: usize = 200;

/// Parameters of `record.marker`. Reading them trims the title and drops an empty one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawRecordMarker")]
pub struct RecordMarkerParams {
    /// At most [`MAX_MARKER_TITLE_CHARS`] characters and no control characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRecordMarker {
    title: Option<String>,
}

impl TryFrom<RawRecordMarker> for RecordMarkerParams {
    type Error = String;

    fn try_from(raw: RawRecordMarker) -> Result<Self, String> {
        let title = raw.title.as_deref().map(str::trim).unwrap_or_default();
        if title.chars().count() > MAX_MARKER_TITLE_CHARS {
            return Err(format!(
                "title must be at most {MAX_MARKER_TITLE_CHARS} characters"
            ));
        }
        if title.chars().any(char::is_control) {
            return Err("title must not contain control characters".into());
        }
        Ok(Self {
            title: (!title.is_empty()).then(|| title.to_owned()),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordState {
    Idle,
    Recording,
    /// Stopped, but not all of the audio is on disk yet.
    Finishing,
    /// A finished recording waits in SLKTR to be exported or deleted by the user.
    Waiting,
    /// SLKTR is writing the files that the user asked for.
    Saving,
}

/// What the recorder is doing. All numbers are finite.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordStatusResult {
    pub state: RecordState,
    /// Length of the running or waiting recording.
    pub seconds: f64,
    pub bytes: u64,
    pub multitrack: bool,
    /// Tracks in the tracklist of the recording.
    pub tracks: u32,
    pub markers: u32,
    /// Audio that could not be written and is silent in the recording.
    pub lost_seconds: f64,
    /// Free space on the recording drive, when known.
    pub free_bytes: Option<u64>,
    /// Recording time that fits in the free space, when known.
    pub minutes_left: Option<u64>,
}

/// The marker that `record.marker` set.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecordMarkerResult {
    /// Counts from 1 in each recording.
    pub number: u32,
    /// Position in the recording.
    pub seconds: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatusResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub update_available: bool,
    pub checking: bool,
    /// Unix time of the last successful check.
    pub last_checked_unix: Option<u64>,
    /// Whether SLKTR checks once a day by itself.
    pub check_for_updates: bool,
}

/// A successful [`Command`] result. Each command must be answered with its own variant.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Ack(Ack),
    Ping(PingResult),
    AppStatus(Box<AppStatusResult>),
    /// Answers `app.settings` and `app.set`.
    AppSettings(AppSettingsResult),
    /// Answers `update.status` and `update.check`.
    Update(UpdateStatusResult),
    DeckStatus(Box<DeckStatusResult>),
    MicStatus(Box<MicStatusResult>),
    FxStatus(Box<FxStatusResult>),
    AudioDevices(AudioDevicesResult),
    AudioStatus(Box<AudioStatusResult>),
    DvsStatus(Box<DvsStatusResult>),
    /// Answers `dvs.set`.
    DvsDeck(Box<DvsDeckStatus>),
    DvsCalibrate(DvsCalibrateResult),
    DvsTelemetry(Box<DvsTelemetryResult>),
    MidiPorts(MidiPortsResult),
    /// Answers `midi.status`, `midi.set` and `midi.preset_load`.
    MidiStatus(Box<MidiStatusResult>),
    /// Answers every `midi.learn_*` method.
    MidiLearnStatus(Box<MidiLearnStatusResult>),
    MidiPresetList(MidiPresetListResult),
    MidiPresetSave(MidiPresetSaveResult),
    MidiMonitor(MidiMonitorResult),
    MidiTargets(MidiTargetsResult),
    /// Answers `record.start`, `record.stop` and `record.status`.
    RecordStatus(RecordStatusResult),
    RecordMarker(RecordMarkerResult),
    Reload(ReloadResult),
}

impl Reply {
    pub const ACK: Self = Self::Ack(Ack {});
}
