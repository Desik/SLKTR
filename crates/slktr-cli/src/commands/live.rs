//! Commands answered by the running app.

use super::Context;
use crate::cli::{Deck, DeckCommand};
use crate::error::{CliError, CliResult};
use crate::output::{Accepted, redact};
use crate::report::Reload;
use slktr_ipc::protocol::{
    AppPing, AppStatus, BeatJumpParams, DeckBeatJump, DeckCue, DeckId, DeckInstantDouble, DeckLoad,
    DeckLoadParams, DeckParams, DeckPause, DeckPlay, DeckStatus, DeckTogglePlay,
    InstantDoubleParams, LibraryReload, Method, NoParams,
};
use slktr_ipc::{IpcClient, IpcError};
use std::path::Path;

fn call<M: Method>(ctx: &Context, params: &M::Params) -> CliResult<M::Output> {
    let target = ctx
        .target
        .as_ref()
        .map_err(|e| CliError::Usage(e.clone()))?;
    Ok(IpcClient::connect_target(target)?.call::<M>(params)?)
}

pub fn ping(ctx: &Context) -> CliResult {
    ctx.out.emit(&call::<AppPing>(ctx, &NoParams {})?)
}

pub fn status(ctx: &Context) -> CliResult {
    ctx.out.emit(&call::<AppStatus>(ctx, &NoParams {})?)
}

pub fn reload(ctx: &Context) -> CliResult {
    ctx.out.emit(&call::<LibraryReload>(ctx, &NoParams {})?)
}

pub fn deck(ctx: &Context, command: &DeckCommand) -> CliResult {
    let params = |deck: Deck| DeckParams { deck: deck.into() };
    let (deck, done) = match command {
        DeckCommand::Status(arg) => {
            return ctx.out.emit(&call::<DeckStatus>(ctx, &params(arg.deck))?);
        }
        DeckCommand::Load { deck, track } => {
            let load = DeckLoadParams {
                deck: (*deck).into(),
                path_key_or_path: track_argument(track)?,
            };
            call::<DeckLoad>(ctx, &load)?;
            let done = "load accepted, decoding may still be running";
            (*deck, done.into())
        }
        DeckCommand::Play(arg) => {
            call::<DeckPlay>(ctx, &params(arg.deck))?;
            (arg.deck, "play accepted".into())
        }
        DeckCommand::Pause(arg) => {
            call::<DeckPause>(ctx, &params(arg.deck))?;
            (arg.deck, "pause accepted".into())
        }
        DeckCommand::Toggle(arg) => {
            call::<DeckTogglePlay>(ctx, &params(arg.deck))?;
            (arg.deck, "play/pause toggle accepted".into())
        }
        DeckCommand::Cue(arg) => {
            call::<DeckCue>(ctx, &params(arg.deck))?;
            (arg.deck, "cue accepted".into())
        }
        DeckCommand::Jump { deck, beats } => {
            let jump = BeatJumpParams {
                deck: (*deck).into(),
                beats: *beats,
            };
            call::<DeckBeatJump>(ctx, &jump)?;
            (*deck, format!("jump of {beats:+} beats accepted"))
        }
        DeckCommand::Double { from, to } => {
            let to = to.unwrap_or(match from {
                Deck::A => Deck::B,
                Deck::B => Deck::A,
            });
            if *from == to {
                return Err(CliError::Usage(
                    "the source and target decks must differ".into(),
                ));
            }
            let double = InstantDoubleParams::onto(DeckId::from(to));
            call::<DeckInstantDouble>(ctx, &double)?;
            (to, format!("double of Deck {from:?} accepted"))
        }
    };
    ctx.out.emit(&Accepted {
        ok: true,
        message: format!("Deck {deck:?}: {done}"),
    })
}

/// An existing local file is sent as an absolute path, since the app has its own working
/// directory. Anything else is a library key, or a path on the app's machine.
fn track_argument(track: &str) -> CliResult<String> {
    let path = Path::new(track);
    if !path.is_file() {
        return Ok(track.to_owned());
    }
    // Not `canonicalize`: the app does not expect `\\?\` paths.
    std::path::absolute(path)
        .map_err(|error| CliError::Failed(format!("cannot resolve {track}: {error}")))?
        .into_os_string()
        .into_string()
        .map_err(|_| CliError::Failed("the track's absolute path is not valid Unicode".into()))
}

/// Tells the app that `library.db` changed. Never fails: the change is already saved. Does
/// nothing with `--no-reload`. "Not running" is silent; any other problem is noted on stderr and
/// returned in the report.
pub fn auto_reload(ctx: &Context) -> Reload {
    if ctx.global.no_reload {
        return Reload::default();
    }
    let problem = match call::<LibraryReload>(ctx, &NoParams {}) {
        Ok(_) => {
            return Reload {
                reloaded: true,
                reload_error: None,
            };
        }
        Err(CliError::Ipc(IpcError::NotRunning)) => return Reload::default(),
        Err(error) => error.message(),
    };
    // It also goes into the report on stdout.
    let problem = redact(&problem);
    ctx.out.note(&format!(
        "warning: the change is saved, but SLKTR did not reload its library: {problem}"
    ));
    Reload {
        reloaded: false,
        reload_error: Some(problem),
    }
}
