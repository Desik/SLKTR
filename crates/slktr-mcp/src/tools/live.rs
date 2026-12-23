//! Tools answered by the running app.

use super::{Effect, ToolError, args, object, to_value, tool};
use crate::context::Context;
use crate::protocol::ToolDefinition;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slktr_core::ops::catalog::absolute;
use slktr_ipc::protocol::{
    AppStatus, AppStatusResult, BeatJumpParams, DeckBeatJump, DeckCue, DeckId, DeckInstantDouble,
    DeckLoad, DeckLoadParams, DeckParams, DeckPause, DeckPlay, DeckStatus, DeckTogglePlay,
    InstantDoubleParams, LibraryReload, Method, NoParams,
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
        _ => Err(ToolError::UnknownTool),
    }
}

pub(super) fn definitions() -> Vec<ToolDefinition> {
    let deck = |description: &str| json!({"type": "string", "enum": ["a", "b"], "description": description});
    let which = || deck("Deck A or B.");
    vec![
        tool(
            "slktr_status",
            "SLKTR status",
            Effect::Read,
            true,
            "State of the running SLKTR DJ app: version, pid (process ID), mode, whether audio is \
             running, master deck, crossfader (-1 is Deck A, 1 is Deck B) and both decks. Fails with kind \
             not_running when SLKTR is closed or still starting (right after launch, retry for a few \
             seconds); the library tools still work then.",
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
             app refuses while the deck is playing or in LIVE mode. Returns when the load is \
             accepted, not finished: poll slktr_deck_status until `loading` is false.",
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
    ]
}
