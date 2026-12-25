//! Wire types. Everything here is plain data shared by the server and every client.
//!
//! Adding optional result fields or methods is backward compatible; clients must ignore unknown
//! result fields. Params reject unknown fields so typos surface as `-32602`.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppStatusResult {
    pub version: String,
    /// Process ID, to tell which SLKTR answered.
    pub pid: u32,
    pub mode: AppMode,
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
    /// Rate of `playhead_samples`.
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadResult {
    pub tracks: usize,
    pub crates: usize,
    pub smart_crates: usize,
}

/// A successful [`Command`] result. Each command must be answered with its own variant.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Ack(Ack),
    Ping(PingResult),
    AppStatus(Box<AppStatusResult>),
    DeckStatus(Box<DeckStatusResult>),
    MicStatus(Box<MicStatusResult>),
    FxStatus(Box<FxStatusResult>),
    Reload(ReloadResult),
}

impl Reply {
    pub const ACK: Self = Self::Ack(Ack {});
}
