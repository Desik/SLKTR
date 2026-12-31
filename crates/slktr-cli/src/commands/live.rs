//! Commands answered by the running app.

use super::Context;
use crate::cli::{Deck, DeckCommand, FxCommand, MicCommand, RecordCommand};
use crate::error::{CliError, CliResult};
use crate::output::{Accepted, Reload, redact};
use slktr_ipc::protocol::{
    AppPing, AppStatus, BeatJumpParams, DeckBeatJump, DeckCue, DeckId, DeckInstantDouble, DeckLoad,
    DeckLoadParams, DeckParams, DeckPause, DeckPlay, DeckStatus, DeckTogglePlay, FxSet,
    FxSetParams, FxStatus, InstantDoubleParams, LibraryReload, Method, MicSet, MicSetParams,
    MicStatus, NoParams, RecordMarker, RecordMarkerParams, RecordStart, RecordStatus, RecordStop,
    UpdateCheck, UpdateStatus,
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

/// Whether SLKTR runs. Also true when that cannot be found out.
pub fn app_open(ctx: &Context) -> bool {
    !matches!(
        call::<AppPing>(ctx, &NoParams {}),
        Err(CliError::Ipc(IpcError::NotRunning))
    )
}

/// With `check`, waits for the app to finish; its download gives up after 4 seconds.
pub fn update(ctx: &Context, check: bool) -> CliResult {
    let mut status = if check {
        call::<UpdateCheck>(ctx, &NoParams {})?
    } else {
        call::<UpdateStatus>(ctx, &NoParams {})?
    };
    for _ in 0..30 {
        if !(check && status.checking) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        status = call::<UpdateStatus>(ctx, &NoParams {})?;
    }
    ctx.out.emit(&status)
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

pub fn record(ctx: &Context, command: &RecordCommand) -> CliResult {
    match command {
        RecordCommand::Start => ctx.out.emit(&call::<RecordStart>(ctx, &NoParams {})?),
        RecordCommand::Stop => ctx.out.emit(&call::<RecordStop>(ctx, &NoParams {})?),
        RecordCommand::Status => ctx.out.emit(&call::<RecordStatus>(ctx, &NoParams {})?),
        RecordCommand::Marker { title } => {
            let params = RecordMarkerParams {
                title: title.clone(),
            };
            ctx.out.emit(&call::<RecordMarker>(ctx, &params)?)
        }
    }
}

pub fn mic(ctx: &Context, command: &MicCommand) -> CliResult {
    match command {
        MicCommand::Status => ctx.out.emit(&call::<MicStatus>(ctx, &NoParams {})?),
        MicCommand::Set(args) => {
            let params = MicSetParams {
                enabled: args.enabled,
                device: args.device.clone(),
                gain_db: args.gain_db,
                hpf_hz: args.hpf_hz,
                eq_low_db: args.eq_low_db,
                eq_high_db: args.eq_high_db,
                mute: args.mute,
                talkover_enabled: args.talkover_enabled,
                talkover_depth_db: args.talkover_depth_db,
                talkover_threshold_db: args.talkover_threshold_db,
                echo_send: args.echo_send,
                reverb_send: args.reverb_send,
                pitch_st: args.pitch_st,
                voice_filter: args.voice_filter,
            };
            ctx.out.emit(&call::<MicSet>(ctx, &params)?)
        }
    }
}

pub fn fx(ctx: &Context, command: &FxCommand) -> CliResult {
    match command {
        FxCommand::Status => ctx.out.emit(&call::<FxStatus>(ctx, &NoParams {})?),
        FxCommand::Set(args) => {
            let params = FxSetParams {
                echo_enabled: args.echo_enabled,
                echo_time_ms: args.echo_time_ms,
                echo_sync: args.echo_sync,
                echo_division: args.echo_division.map(Into::into),
                echo_feedback: args.echo_feedback,
                echo_tone: args.echo_tone,
                echo_filter_hz: args.echo_filter_hz,
                echo_saturation: args.echo_saturation,
                echo_ping_pong: args.echo_ping_pong,
                echo_to_reverb_send: args.echo_to_reverb_send,
                echo_return_level: args.echo_return_level,
                echo_time_mode: args.echo_time_mode.map(Into::into),
                reverb_enabled: args.reverb_enabled,
                reverb_kind: args.reverb_kind.map(Into::into),
                reverb_decay: args.reverb_decay,
                reverb_damping: args.reverb_damping,
                reverb_tone: args.reverb_tone,
                reverb_pre_delay_ms: args.reverb_pre_delay_ms,
                reverb_return_level: args.reverb_return_level,
                return_level: args.return_level,
                return_hpf_hz: args.return_hpf_hz,
                return_kill: args.return_kill,
                deck_a_echo_send: args.deck_a_echo_send,
                deck_a_reverb_send: args.deck_a_reverb_send,
                deck_b_echo_send: args.deck_b_echo_send,
                deck_b_reverb_send: args.deck_b_reverb_send,
                mic_echo_send: args.mic_echo_send,
                mic_reverb_send: args.mic_reverb_send,
                siren_echo_send: args.siren_echo_send,
                siren_reverb_send: args.siren_reverb_send,
            };
            ctx.out.emit(&call::<FxSet>(ctx, &params)?)
        }
    }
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
