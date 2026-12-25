//! Tools answered by the running app.

use super::{Effect, ToolError, args, object, to_value, tool};
use crate::context::Context;
use crate::protocol::ToolDefinition;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slktr_core::ops::catalog::absolute;
use slktr_ipc::protocol::{
    AppStatus, AppStatusResult, BeatJumpParams, DeckBeatJump, DeckCue, DeckId, DeckInstantDouble,
    DeckLoad, DeckLoadParams, DeckParams, DeckPause, DeckPlay, DeckStatus, DeckTogglePlay, FxSet,
    FxSetParams, FxStatus, InstantDoubleParams, LibraryReload, Method, MicSet, MicSetParams,
    MicStatus, NoParams,
};
use slktr_ipc::{IpcClient, IpcError};
use std::path::Path;

/// Whether the running app picked up a library change.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Reload {
    /// False when SLKTR is not running, `--no-reload` was given, nothing changed or it failed.
    pub reloaded: bool,
    /// Only for failures other than SLKTR not running. The library change itself is saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reload_error: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeckArgs {
    deck: DeckId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoadArgs {
    deck: DeckId,
    path_key_or_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Play,
    Pause,
    Toggle,
    Cue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TransportArgs {
    deck: DeckId,
    action: Action,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JumpArgs {
    deck: DeckId,
    beats: i32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DoubleArgs {
    from_deck: DeckId,
    to_deck: Option<DeckId>,
}

fn request<M: Method>(ctx: &Context, params: &M::Params) -> Result<M::Output, ToolError> {
    let target = ctx.target.as_ref().map_err(|message| {
        ToolError::Failed(super::Failure {
            kind: "config",
            message: message.clone(),
            rpc_code: None,
        })
    })?;
    Ok(IpcClient::connect_target(target)?.call::<M>(params)?)
}

/// `slktr_status`, also used by the status resource.
pub fn status(ctx: &Context) -> Result<AppStatusResult, ToolError> {
    request::<AppStatus>(ctx, &NoParams {})
}

/// Status for the `slktr://status` resource. Returns `Ok(None)` when SLKTR is not running or
/// is shutting down (including when a connection closes mid-shutdown).
pub fn status_for_resource(ctx: &Context) -> Result<Option<AppStatusResult>, ToolError> {
    let target = ctx.target.as_ref().map_err(|message| {
        ToolError::Failed(super::Failure {
            kind: "config",
            message: message.clone(),
            rpc_code: None,
        })
    })?;
    let probe = || IpcClient::connect_target(target)?.call::<AppStatus>(&NoParams {});
    match probe() {
        Ok(status) => Ok(Some(status)),
        Err(error) if error.kind() == "not_running" => Ok(None),
        Err(IpcError::Disconnected) => match probe() {
            Ok(status) => Ok(Some(status)),
            Err(error)
                if error.kind() == "not_running" || matches!(error, IpcError::Disconnected) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        },
        Err(error) => Err(error.into()),
    }
}

/// Tells the app that `library.db` changed. Never fails: the change is already saved.
pub fn reload(ctx: &Context) -> Reload {
    if ctx.no_reload {
        return Reload::default();
    }
    let problem = match &ctx.target {
        Err(message) => message.clone(),
        Ok(target) => match IpcClient::connect_target(target)
            .and_then(|mut client| client.call::<LibraryReload>(&NoParams {}))
        {
            Ok(_) => {
                return Reload {
                    reloaded: true,
                    reload_error: None,
                };
            }
            Err(IpcError::NotRunning) => return Reload::default(),
            Err(error) => error.to_string(),
        },
    };
    Reload {
        reloaded: false,
        reload_error: Some(problem),
    }
}

/// An existing local file is sent as an absolute path, since the app has its own working
/// directory. Anything else is a library key, or a path on the app's machine.
fn track_argument(track: String) -> Result<String, ToolError> {
    let path = Path::new(&track);
    if !path.is_file() {
        return Ok(track);
    }
    absolute(path)
        .map_err(|error| ToolError::failed(format!("cannot resolve {track}: {error}")))?
        .into_os_string()
        .into_string()
        .map_err(|_| ToolError::failed("the track's absolute path is not valid Unicode"))
}

/// The app only promises to apply the command soon, so no resulting state is reported.
fn accepted(deck: DeckId, extra: Value) -> Value {
    let mut result = json!({ "accepted": true, "deck": deck });
    if let (Some(result), Value::Object(extra)) = (result.as_object_mut(), extra) {
        result.extend(extra);
    }
    result
}

pub(super) fn call(ctx: &Context, name: &str, arguments: Value) -> Result<Value, ToolError> {
    match name {
        "slktr_status" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&status(ctx)?)
        }
        "slktr_deck_status" => {
            let DeckArgs { deck } = args::decode(arguments)?;
            to_value(&request::<DeckStatus>(ctx, &DeckParams { deck })?)
        }
        "slktr_deck_load" => {
            let LoadArgs {
                deck,
                path_key_or_path,
            } = args::decode(arguments)?;
            if path_key_or_path.trim().is_empty() {
                return Err(ToolError::InvalidParams(
                    "`path_key_or_path` must not be blank".into(),
                ));
            }
            let load = DeckLoadParams {
                deck,
                path_key_or_path: track_argument(path_key_or_path)?,
            };
            request::<DeckLoad>(ctx, &load)?;
            Ok(accepted(
                deck,
                json!({ "path_key_or_path": load.path_key_or_path }),
            ))
        }
        "slktr_deck_transport" => {
            let TransportArgs { deck, action } = args::decode(arguments)?;
            let params = DeckParams { deck };
            let action = match action {
                Action::Play => request::<DeckPlay>(ctx, &params).map(|_| "play"),
                Action::Pause => request::<DeckPause>(ctx, &params).map(|_| "pause"),
                Action::Toggle => request::<DeckTogglePlay>(ctx, &params).map(|_| "toggle"),
                Action::Cue => request::<DeckCue>(ctx, &params).map(|_| "cue"),
            }?;
            Ok(accepted(deck, json!({ "action": action })))
        }
        "slktr_deck_beat_jump" => {
            let JumpArgs { deck, beats } = args::decode(arguments)?;
            if beats == 0 {
                return Err(ToolError::InvalidParams(
                    "`beats` must not be 0; positive jumps forward, negative backwards".into(),
                ));
            }
            request::<DeckBeatJump>(ctx, &BeatJumpParams { deck, beats })?;
            Ok(accepted(deck, json!({ "beats": beats })))
        }
        "slktr_deck_instant_double" => {
            let DoubleArgs { from_deck, to_deck } = args::decode(arguments)?;
            let to = to_deck.unwrap_or(from_deck.other());
            if to == from_deck {
                return Err(ToolError::InvalidParams(
                    "`to_deck` must differ from `from_deck`; omit it to use the other deck".into(),
                ));
            }
            request::<DeckInstantDouble>(ctx, &InstantDoubleParams::onto(to))?;
            Ok(accepted(to, json!({ "from_deck": from_deck })))
        }
        "slktr_mic_status" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<MicStatus>(ctx, &NoParams {})?)
        }
        "slktr_mic_set" => {
            let params: MicSetParams = args::decode(arguments)?;
            if params.is_empty() {
                return Err(ToolError::InvalidParams(
                    "at least one mic setting must be provided".into(),
                ));
            }
            if let Some(hpf) = params.hpf_hz
                && hpf > 0.0
                && hpf < 20.0
            {
                return Err(ToolError::InvalidParams(
                    "`hpf_hz` must be 0 (off) or between 20 and 300".into(),
                ));
            }
            to_value(&request::<MicSet>(ctx, &params)?)
        }
        "slktr_fx_status" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<FxStatus>(ctx, &NoParams {})?)
        }
        "slktr_fx_set" => {
            let params: FxSetParams = args::decode(arguments)?;
            if params.is_empty() {
                return Err(ToolError::InvalidParams(
                    "at least one FX setting must be provided".into(),
                ));
            }
            to_value(&request::<FxSet>(ctx, &params)?)
        }
        _ => Err(ToolError::UnknownTool),
    }
}

pub(super) fn definitions() -> Vec<ToolDefinition> {
    let deck = |description: &str| json!({"type": "string", "enum": ["a", "b"], "description": description});
    let which = || deck("Deck A or B.");
    let num = |min: f64, max: f64, description: &str| json!({"type": "number", "minimum": min, "maximum": max, "description": description});
    let flag = |description: &str| json!({"type": "boolean", "description": description});
    vec![
        tool(
            "slktr_status",
            "SLKTR status",
            Effect::Read,
            true,
            "State of the running SLKTR DJ app: version, pid (process ID), mode, whether audio is \
             running, master deck, crossfader (-1 is Deck A, 1 is Deck B), both decks, and Mic \
             Channel and Sound System FX Rack summaries. Fails with kind not_running when SLKTR is \
             closed or still starting (right after launch, retry for a few seconds); the library \
             tools still work then.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_deck_status",
            "Deck status",
            Effect::Read,
            true,
            "One deck of the running app: loaded track, loading and playing flags, position, \
             duration, playback rate, BPM, key, loop, sync and quantize. A built-in track such as the \
             demo has a title but no path_key.",
            object(json!({ "deck": which() }), &["deck"]),
        ),
        tool(
            "slktr_deck_load",
            "Load a track onto a deck",
            Effect::Change,
            true,
            "Loads a track, paused, onto a deck of the running app, replacing what is there. The \
             app refuses while the deck is playing or in LIVE mode. Waits for decoding to finish \
             and returns an error if decoding fails, leaving the previous track intact.",
            object(
                json!({
                    "deck": which(),
                    "path_key_or_path": {"type": "string", "description": "A track's path_key from the library, or the absolute path of an audio file."},
                }),
                &["deck", "path_key_or_path"],
            ),
        ),
        tool(
            "slktr_deck_transport",
            "Play, pause or cue",
            Effect::Change,
            false,
            "Changes playback on a deck and so what the audience hears, immediately. `toggle` \
             flips play and pause; `cue` acts like the CUE button. Returns when accepted; use \
             slktr_deck_status to see the result.",
            object(
                json!({
                    "deck": which(),
                    "action": {"type": "string", "enum": ["play", "pause", "toggle", "cue"], "description": "What to do."},
                }),
                &["deck", "action"],
            ),
        ),
        tool(
            "slktr_deck_beat_jump",
            "Beat jump",
            Effect::Change,
            false,
            "Jumps a deck's position by a number of beats, audibly if it is playing. The target \
             is clamped to the track. Returns when accepted.",
            object(
                json!({
                    "deck": which(),
                    "beats": {"type": "integer", "minimum": i32::MIN, "maximum": i32::MAX, "description": "Beats to jump, not 0; negative jumps backwards."},
                }),
                &["deck", "beats"],
            ),
        ),
        tool(
            "slktr_deck_instant_double",
            "Instant double",
            Effect::Change,
            false,
            "Copies one deck's track and position onto the other deck, which can change what is \
             heard. Returns when accepted; check with slktr_deck_status.",
            object(
                json!({
                    "from_deck": deck("Deck to copy."),
                    "to_deck": deck("Deck to copy onto; defaults to the other deck."),
                }),
                &["from_deck"],
            ),
        ),
        tool(
            "slktr_mic_status",
            "Mic channel status",
            Effect::Read,
            true,
            "Reads the Mic Channel state: enable flag, configured and active input device, capture \
             status, preamp gain, HPF, 2-band EQ, mute, PTT, talkover ducking state, FX sends, and \
             live peak/RMS levels.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_mic_set",
            "Update mic channel settings",
            Effect::Change,
            true,
            "Updates one or more Mic Channel settings on the running app (enable, device, gain, \
             HPF, 2-band EQ, mute, talkover enable/depth/threshold, echo/reverb sends) and returns \
             the resulting Mic Channel status. Takes effect immediately in audio output.",
            object(
                json!({
                    "enabled": flag("Enable or disable the mic channel."),
                    "device": {"type": "string", "description": "Mic input device name, or empty string / `default` for the system default."},
                    "gain_db": num(-60.0, 12.0, "Preamp gain in dB (-60 to 12)."),
                    "hpf_hz": num(0.0, 300.0, "High-pass filter cutoff in Hz: 0 disables HPF; active range is 20 to 300."),
                    "eq_low_db": num(-12.0, 12.0, "Low-shelf EQ gain in dB (-12 to 12)."),
                    "eq_high_db": num(-12.0, 12.0, "High-shelf EQ gain in dB (-12 to 12)."),
                    "mute": flag("Mute or unmute the mic channel."),
                    "talkover_enabled": flag("Enable or disable automatic music ducking while speaking."),
                    "talkover_depth_db": num(-24.0, 0.0, "Talkover ducking depth in dB (-24 to 0)."),
                    "talkover_threshold_db": num(-48.0, -6.0, "Talkover trigger threshold in dB (-48 to -6)."),
                    "echo_send": num(0.0, 1.0, "Mic send level to Tape Echo (0 to 1)."),
                    "reverb_send": num(0.0, 1.0, "Mic send level to Reverb (0 to 1)."),
                }),
                &[],
            ),
        ),
        tool(
            "slktr_fx_status",
            "Sound System FX Rack status",
            Effect::Read,
            true,
            "Reads the Sound System FX Rack state: Tape Echo, Spring/Room Reverb, master FX return \
             level/HPF/kill, and per-source sends for Deck A, Deck B, Mic, and Dub Siren.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_fx_set",
            "Update Sound System FX Rack settings",
            Effect::Change,
            true,
            "Updates one or more Sound System FX Rack settings (Tape Echo, Spring/Room Reverb, \
             master FX return bus, and per-source sends) and returns the resulting FX Rack status. \
             Takes effect immediately in audio output.",
            object(
                json!({
                    "echo_enabled": flag("Enable or bypass Tape Echo."),
                    "echo_time_ms": num(20.0, 2000.0, "Tape Echo delay time in ms (20 to 2000)."),
                    "echo_sync": flag("Sync Tape Echo delay time to tempo."),
                    "echo_division": {"type": "string", "enum": ["1/4", "1/8d", "1/8"], "description": "Tempo-sync beat division for Tape Echo."},
                    "echo_feedback": num(0.0, 1.05, "Tape Echo feedback amount (0 to 1.05)."),
                    "echo_tone": num(0.0, 1.0, "Tape Echo dark/bright tone filter (0 to 1)."),
                    "echo_filter_hz": num(20.0, 20000.0, "Tape Echo send bandpass frequency in Hz (20 to 20000)."),
                    "echo_saturation": num(0.0, 1.0, "Tape Echo saturation drive (0 to 1)."),
                    "echo_ping_pong": flag("Enable stereo ping-pong delay."),
                    "echo_to_reverb_send": num(0.0, 1.0, "Send amount from Tape Echo output into Reverb (0 to 1)."),
                    "echo_return_level": num(0.0, 1.5, "Tape Echo return level (0 to 1.5)."),
                    "reverb_enabled": flag("Enable or bypass Reverb."),
                    "reverb_kind": {"type": "string", "enum": ["spring", "room"], "description": "Reverb tank model."},
                    "reverb_decay": num(0.0, 1.0, "Reverb decay amount (0 to 1)."),
                    "reverb_damping": num(0.0, 1.0, "Reverb high-frequency damping (0 to 1)."),
                    "reverb_tone": num(0.0, 1.0, "Reverb tone filter (0 to 1)."),
                    "reverb_pre_delay_ms": num(0.0, 120.0, "Reverb pre-delay in ms (0 to 120)."),
                    "reverb_return_level": num(0.0, 1.5, "Reverb return level (0 to 1.5)."),
                    "return_level": num(0.0, 1.0, "Master FX return bus level (0 to 1)."),
                    "return_hpf_hz": num(20.0, 600.0, "Master FX return high-pass filter cutoff in Hz (20 to 600)."),
                    "return_kill": flag("Kill/mute the master FX return bus."),
                    "deck_a_echo_send": num(0.0, 1.0, "Deck A send to Tape Echo (0 to 1)."),
                    "deck_a_reverb_send": num(0.0, 1.0, "Deck A send to Reverb (0 to 1)."),
                    "deck_b_echo_send": num(0.0, 1.0, "Deck B send to Tape Echo (0 to 1)."),
                    "deck_b_reverb_send": num(0.0, 1.0, "Deck B send to Reverb (0 to 1)."),
                    "mic_echo_send": num(0.0, 1.0, "Mic Channel send to Tape Echo (0 to 1)."),
                    "mic_reverb_send": num(0.0, 1.0, "Mic Channel send to Reverb (0 to 1)."),
                    "siren_echo_send": num(0.0, 1.0, "Dub Siren send to Tape Echo (0 to 1)."),
                    "siren_reverb_send": num(0.0, 1.0, "Dub Siren send to Reverb (0 to 1)."),
                }),
                &[],
            ),
        ),
    ]
}
