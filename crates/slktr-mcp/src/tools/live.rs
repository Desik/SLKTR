//! Tools answered by the running app.

use super::{Effect, ToolError, args, object, to_value, tool};
use crate::context::Context;
use crate::protocol::ToolDefinition;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slktr_core::ops::catalog::absolute;
use slktr_ipc::protocol::{
    AppSet, AppSetParams, AppSettings, AppStatus, AppStatusResult, AudioDevices,
    AudioDevicesParams, AudioSet, AudioSetParams, AudioStatus, AudioStatusParams, BeatJumpParams,
    DeckBeatJump, DeckCue, DeckId, DeckInstantDouble, DeckLoad, DeckLoadParams, DeckParams,
    DeckPause, DeckPlay, DeckStatus, DeckTogglePlay, DvsCalibrate, DvsCalibrateParams, DvsSet,
    DvsSetParams, DvsStatus, DvsTelemetry, DvsTelemetryParams, FxSet, FxSetParams, FxStatus,
    InstantDoubleParams, LibraryReload, MAX_DVS_SCOPE_POINTS, Method, MicSet, MicSetParams,
    MicStatus, MidiLearnBind, MidiLearnBindParams, MidiLearnCancel, MidiLearnStart,
    MidiLearnStartParams, MidiLearnStatus, MidiMonitor, MidiMonitorParams, MidiPorts,
    MidiPortsParams, MidiPresetList, MidiPresetLoad, MidiPresetLoadParams, MidiPresetSave,
    MidiPresetSaveParams, MidiSet, MidiSetParams, MidiStatus, NoParams, RecordMarker,
    RecordMarkerParams, RecordStart, RecordStatus, RecordStop, UpdateCheck, UpdateStatus,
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
/// Whether SLKTR runs. Also true when that cannot be found out.
pub fn app_open(ctx: &Context) -> bool {
    let Ok(target) = &ctx.target else {
        return true;
    };
    !matches!(IpcClient::connect_target(target), Err(IpcError::NotRunning))
}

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

fn not_blank(name: &str, value: &str) -> Result<(), ToolError> {
    if value.trim().is_empty() {
        return Err(ToolError::InvalidParams(format!(
            "`{name}` must not be blank"
        )));
    }
    Ok(())
}

/// Rejects contradictions. The app reports a missing control or an unknown target.
fn check_midi_bind(params: &MidiLearnBindParams) -> Result<(), ToolError> {
    not_blank("target", &params.target)?;
    let pitch_bend = params.pitch_bend == Some(true);
    let controls = [params.cc.is_some(), params.note.is_some(), pitch_bend];
    if controls.into_iter().filter(|given| *given).count() > 1 {
        return Err(ToolError::InvalidParams(
            "give only one of `cc`, `note` and `pitch_bend`".into(),
        ));
    }
    if (params.note.is_some() || pitch_bend)
        && (params.fourteen_bit == Some(true) || params.relative.is_some())
    {
        return Err(ToolError::InvalidParams(
            "`fourteen_bit` and `relative` only apply to `cc`".into(),
        ));
    }
    Ok(())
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
        "slktr_app_settings" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<AppSettings>(ctx, &NoParams {})?)
        }
        "slktr_app_set" => {
            let params: AppSetParams = args::decode(arguments)?;
            if params.is_empty() {
                return Err(ToolError::InvalidParams(
                    "at least one of `tooltip_mode`, `locale` and `isolator_mode` must be provided"
                        .into(),
                ));
            }
            to_value(&request::<AppSet>(ctx, &params)?)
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
        "slktr_audio_devices" => {
            let params: AudioDevicesParams = args::decode(arguments)?;
            to_value(&request::<AudioDevices>(ctx, &params)?)
        }
        "slktr_audio_status" => {
            let params: AudioStatusParams = args::decode(arguments)?;
            to_value(&request::<AudioStatus>(ctx, &params)?)
        }
        "slktr_audio_set" => {
            let params: AudioSetParams = args::decode(arguments)?;
            if params.is_empty() {
                return Err(ToolError::InvalidParams(
                    "at least one audio setting besides `force` must be provided".into(),
                ));
            }
            to_value(&request::<AudioSet>(ctx, &params)?)
        }
        "slktr_dvs_status" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<DvsStatus>(ctx, &NoParams {})?)
        }
        "slktr_dvs_set" => {
            let params: DvsSetParams = args::decode(arguments)?;
            if params.is_empty() {
                return Err(ToolError::InvalidParams(
                    "at least one DVS setting besides `deck` must be provided".into(),
                ));
            }
            to_value(&request::<DvsSet>(ctx, &params)?)
        }
        "slktr_dvs_calibrate" => {
            let params: DvsCalibrateParams = args::decode(arguments)?;
            to_value(&request::<DvsCalibrate>(ctx, &params)?)
        }
        "slktr_dvs_telemetry" => {
            let params: DvsTelemetryParams = args::decode(arguments)?;
            to_value(&request::<DvsTelemetry>(ctx, &params)?)
        }
        "slktr_midi_ports" => {
            let params: MidiPortsParams = args::decode(arguments)?;
            to_value(&request::<MidiPorts>(ctx, &params)?)
        }
        "slktr_update_status" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<UpdateStatus>(ctx, &NoParams {})?)
        }
        "slktr_update_check" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<UpdateCheck>(ctx, &NoParams {})?)
        }
        "slktr_midi_status" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<MidiStatus>(ctx, &NoParams {})?)
        }
        "slktr_midi_monitor" => {
            let params: MidiMonitorParams = args::decode(arguments)?;
            to_value(&request::<MidiMonitor>(ctx, &params)?)
        }
        "slktr_midi_set" => {
            let params: MidiSetParams = args::decode(arguments)?;
            if params.is_empty() {
                return Err(ToolError::InvalidParams(
                    "at least one MIDI setting must be provided".into(),
                ));
            }
            to_value(&request::<MidiSet>(ctx, &params)?)
        }
        "slktr_midi_learn_start" => {
            let params: MidiLearnStartParams = args::decode(arguments)?;
            not_blank("target", &params.target)?;
            to_value(&request::<MidiLearnStart>(ctx, &params)?)
        }
        "slktr_midi_learn_cancel" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<MidiLearnCancel>(ctx, &NoParams {})?)
        }
        "slktr_midi_learn_bind" => {
            let params: MidiLearnBindParams = args::decode(arguments)?;
            check_midi_bind(&params)?;
            to_value(&request::<MidiLearnBind>(ctx, &params)?)
        }
        "slktr_midi_learn_status" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<MidiLearnStatus>(ctx, &NoParams {})?)
        }
        "slktr_midi_preset_list" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<MidiPresetList>(ctx, &NoParams {})?)
        }
        "slktr_midi_preset_load" => {
            let params: MidiPresetLoadParams = args::decode(arguments)?;
            not_blank("name", &params.name)?;
            to_value(&request::<MidiPresetLoad>(ctx, &params)?)
        }
        "slktr_midi_preset_save" => {
            let params: MidiPresetSaveParams = args::decode(arguments)?;
            not_blank("name", &params.name)?;
            to_value(&request::<MidiPresetSave>(ctx, &params)?)
        }
        "slktr_record_start" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<RecordStart>(ctx, &NoParams {})?)
        }
        "slktr_record_stop" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<RecordStop>(ctx, &NoParams {})?)
        }
        "slktr_record_status" => {
            args::decode::<NoArgs>(arguments)?;
            to_value(&request::<RecordStatus>(ctx, &NoParams {})?)
        }
        "slktr_record_marker" => {
            let params: RecordMarkerParams = args::decode(arguments)?;
            to_value(&request::<RecordMarker>(ctx, &params)?)
        }
        _ => Err(ToolError::UnknownTool),
    }
}

const MIDI_TARGET: &str = "What the control does: `param:<key>` or `action:<name>[:deck[:slot]]`, \
                           such as `action:dvs_mode:a:rel`.";

pub(super) fn definitions() -> Vec<ToolDefinition> {
    let deck = |description: &str| json!({"type": "string", "enum": ["a", "b"], "description": description});
    let which = || deck("Deck A or B.");
    let num = |min: f64, max: f64, description: &str| json!({"type": "number", "minimum": min, "maximum": max, "description": description});
    let flag = |description: &str| json!({"type": "boolean", "description": description});
    let text = |description: &str| json!({"type": "string", "description": description});
    let count = |min: u32, max: u32, description: &str| json!({"type": "integer", "minimum": min, "maximum": max, "description": description});
    vec![
        tool(
            "slktr_update_status",
            "Update status",
            Effect::Read,
            true,
            "Shows the last known result of SLKTR's update check.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_update_check",
            "Check for updates",
            Effect::Change,
            true,
            "Asks the running app to look for a newer release and returns at once. Call \
             slktr_update_status until `checking` is false to read the result.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_status",
            "SLKTR status",
            Effect::Read,
            true,
            "State of the running SLKTR DJ app: version and build time, pid (process ID), mode, \
             tooltip mode (detailed, simple or off), language (en or es), whether audio is \
             running, master deck, crossfader (-1 is Deck A, 1 is Deck B), AutoDJ, whether a take \
             is recording, the ENTER deck, headphone SPLIT, both decks with their mixer channel \
             (GAIN, volume, bands, kills, headphone cue, LIVE settings including RIAA) and DVS \
             summary, and audio, Mic Channel, Sound System FX Rack and update summaries. Fails \
             with kind not_running when SLKTR is closed or still starting (right after launch, \
             retry for a few seconds); the library tools still work then.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_app_settings",
            "App tooltip settings",
            Effect::Read,
            true,
            "Reads the running app's tooltip mode (detailed, simple or off), tooltip language \
             (en or es) and isolator mode (sound_system, club or standard).",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_app_set",
            "Update app settings",
            Effect::Change,
            true,
            "Updates the running app's tooltip mode, language or isolator mode and returns the \
             resulting settings. Give at least one field; the change is saved and takes \
             effect at once. Changing the isolator mode changes the sound of both decks.",
            object(
                json!({
                    "tooltip_mode": {"type": "string", "enum": ["detailed", "simple", "off"], "description": "How much tooltip text the app shows: detailed (title, text and shortcut), simple (title and shortcut only), or off."},
                    "locale": {"type": "string", "enum": ["en", "es"], "description": "Language of tooltip text: English or Spanish."},
                    "isolator_mode": {"type": "string", "enum": ["sound_system", "club", "standard"], "description": "Isolator of both decks: sound_system (4 bands, up to +12 dB), club (4 bands, up to +6 dB) or standard (3 bands, up to +6 dB)."},
                }),
                &[],
            ),
        ),
        tool(
            "slktr_deck_status",
            "Deck status",
            Effect::Read,
            true,
            "One deck of the running app: loaded track, loading and playing flags, position, \
             duration, playback rate, BPM, key, loop, sync, quantize, load_error, DVS summary, \
             and the mixer channel (GAIN, volume, band gains stored and playing, band kills, \
             headphone cue, LIVE settings including RIAA). A built-in track such as the demo has \
             a title but no path_key.",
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
             status, preamp gain, HPF, 2-band EQ, mute, PTT, talkover ducking state, FX sends, \
             voice pitch and filter, and live peak/RMS levels.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_mic_set",
            "Update mic channel settings",
            Effect::Change,
            true,
            "Updates one or more Mic Channel settings on the running app (enable, device, gain, \
             HPF, 2-band EQ, mute, talkover enable/depth/threshold, echo/reverb sends, voice pitch \
             and filter) and returns the resulting Mic Channel status. Takes effect immediately in audio output.",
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
                    "pitch_st": num(-12.0, 12.0, "Voice pitch shift in semitones (-12 to 12; 0 is off)."),
                    "voice_filter": num(0.0, 1.0, "Megaphone voice filter amount (0 to 1)."),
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
                    "echo_time_mode": {"type": "string", "enum": ["tape", "clean"], "description": "What a Tape Echo delay time change sounds like: `tape` glides in pitch, `clean` crossfades."},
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
        tool(
            "slktr_audio_devices",
            "List audio devices",
            Effect::Read,
            true,
            "Lists the audio devices of the computer SLKTR runs on: id, name, host, input and output \
             channel counts, defaults, sample rates and buffer sizes. Use the id with \
             slktr_audio_set, since two devices can share a name.",
            object(
                json!({
                    "refresh": flag("Scan the hardware again instead of using the app's list."),
                }),
                &[],
            ),
        ),
        tool(
            "slktr_audio_status",
            "Audio status",
            Effect::Read,
            true,
            "Reads the running app's audio state: output device, sample rates, buffer size, latency, \
             dropouts (xruns), device connection state (hotplug), the channel pair of the master, cue \
             and booth outputs, and the inputs of both decks and the mic.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_audio_set",
            "Update audio devices and routing",
            Effect::Change,
            true,
            "Updates one or more audio device and channel routing settings on the running app and \
             returns the resulting audio status. Can interrupt the sound the audience hears for a \
             moment; the app may refuse while a deck is playing unless `force` is true. Set `force` \
             only when the user agrees.",
            object(
                json!({
                    "output_device": text("Main output device ID or name; empty string or `default` for the system default."),
                    "sample_rate": count(1, u32::MAX, "Sample rate in Hz: 44100 or 48000. SLKTR keeps the choice; if the device lacks it, SLKTR runs at the other rate."),
                    "buffer_frames": count(1, u32::MAX, "Buffer size in frames. Smaller has less delay but may crackle."),
                    "master_pair": text("Output channel pair of the main mix, such as `1/2`."),
                    "cue_pair": text("Output channel pair of the headphones, such as `3/4`, or `off`."),
                    "cue_device": text("Headphone device ID or name; empty string or `default` to share the main output device."),
                    "booth_pair": text("Output channel pair of the booth, such as `5/6`, or `off`."),
                    "booth_device": text("Booth device ID or name; empty string or `default` to share the main output device."),
                    "booth_gain_db": num(-60.0, 6.0, "Booth level in dB (-60 to 6); -60 is silent."),
                    "deck_a_input_device": text("Deck A input device ID or name; empty string or `default` for the system default."),
                    "deck_a_input_pair": text("Deck A input channel pair, such as `1/2`."),
                    "deck_b_input_device": text("Deck B input device ID or name; empty string or `default` for the system default."),
                    "deck_b_input_pair": text("Deck B input channel pair, such as `3/4`."),
                    "mic_input_device": text("Mic input device ID or name; empty string or `default` for the system default."),
                    "mic_input_pair": text("Mic input channel pair, such as `1/2`."),
                    "force": flag("Apply the change even if it interrupts a playing deck. Not a setting by itself."),
                }),
                &[],
            ),
        ),
        tool(
            "slktr_dvs_status",
            "DVS status",
            Effect::Read,
            true,
            "Reads whether DVS (timecode vinyl) is on, and the state of both decks: chosen and effective mode, timecode \
             format, input settings including the Sticker Lock offset (lead_in_offset_secs), signal-loss behavior, \
             lock state, signal quality (0 to 1) and calibration state.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_dvs_set",
            "Update DVS settings",
            Effect::Change,
            true,
            "Updates one or more DVS (timecode vinyl) settings of a deck on the running app and \
             returns the deck's DVS status. DVS is off by default: a mode other than int is \
             rejected until dvs_enabled is true, which can be sent in the same call. Changing the mode of a playing deck can change what the \
             audience hears, immediately.",
            object(
                json!({
                    "deck": which(),
                    "dvs_enabled": flag("Turn DVS on or off for the whole app, not only this deck. Applied before the other settings; false returns both decks to int."),
                    "mode": {"type": "string", "enum": ["int", "abs", "rel", "thru"], "description": "int: internal playback; abs: follow needle position and speed; rel: follow speed only; thru: play the input itself."},
                    "format": {"type": "string", "enum": ["serato_vinyl_a", "serato_vinyl_b", "serato_cd", "traktor_vinyl_a", "traktor_vinyl_b", "traktor_mk2", "mixvibes_vinyl"], "description": "Timecode record or CD in use."},
                    "riaa": flag("Apply phono equalization in software, for a turntable on a line input."),
                    "input_gain_db": num(-24.0, 48.0, "Input gain in dB (-24 to 48)."),
                    "threshold_db": num(-72.0, -12.0, "Quieter input counts as no signal, in dB (-72 to -12)."),
                    "lead_in_seconds": num(0.0, 120.0, "Timecode position that plays the start of the track, in seconds (0 to 120)."),
                    "lead_in_offset_secs": num(0.0, 3600.0, "Sticker Lock: raw absolute timecode position that plays the start of the track in ABS mode, in seconds (0 to 3600), clamped."),
                    "swap_channels": flag("Swap the left and right input."),
                    "on_signal_loss": {"type": "string", "enum": ["fallback_int", "hold", "stop"], "description": "What a moving deck does when the signal is lost for longer than hold_ms. fallback_int: keep playing at the pitch fader speed; hold: stop until the signal returns; stop: pause the deck."},
                    "hold_ms": count(0, 2000, "How long a lost signal is bridged first, in ms (0 to 2000)."),
                    "auto_relock": flag("Lock again when the signal returns."),
                }),
                &["deck"],
            ),
        ),
        tool(
            "slktr_dvs_calibrate",
            "Calibrate DVS input",
            Effect::Change,
            false,
            "Starts, cancels or resets DVS calibration of a deck, which measures the timecode signal \
             and recommends an input gain and threshold. The record must be playing. Returns at once; \
             follow the progress with slktr_dvs_status.",
            object(
                json!({
                    "deck": which(),
                    "action": {"type": "string", "enum": ["start", "cancel", "reset"], "description": "What to do; defaults to start. `reset` discards the last result."},
                }),
                &["deck"],
            ),
        ),
        tool(
            "slktr_dvs_telemetry",
            "DVS telemetry",
            Effect::Read,
            true,
            "Reads one snapshot of a deck's live timecode signal: lock, quality, input levels, RPM, \
             rate, pitch, effective and raw timecode positions, phase, dropped frames and relocks, \
             and optionally scope points as [left, right] pairs.",
            object(
                json!({
                    "deck": which(),
                    "scope_points": count(0, u32::from(MAX_DVS_SCOPE_POINTS), "Scope points to include (0 to 512); defaults to 0."),
                }),
                &["deck"],
            ),
        ),
        tool(
            "slktr_midi_ports",
            "List MIDI ports",
            Effect::Read,
            true,
            "Lists the names of the MIDI input and output ports of the computer SLKTR runs on, for \
             use with slktr_midi_set.",
            object(
                json!({
                    "refresh": flag("Scan again instead of using the app's list."),
                }),
                &[],
            ),
        ),
        tool(
            "slktr_midi_status",
            "MIDI status",
            Effect::Read,
            true,
            "Reads the running app's MIDI state: input and output port in use and chosen (null means \
             automatic), connection status, LED feedback, soft takeover, active mapping preset, \
             number of bindings and LED rules, dropped messages, and whether MIDI learn is waiting.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_midi_monitor",
            "MIDI monitor",
            Effect::Read,
            true,
            "Reads recent MIDI messages: each control, its value, the target it moves, the setting \
             before and after, and whether soft takeover still holds it back. Omit `after` to \
             start recording and return the newest message number; pass that number as `after` to \
             get only newer messages. The app records only for 10 seconds after each call.",
            object(
                json!({
                    "after": {"type": "integer", "minimum": 0, "description": "Newest message number from the previous call; omit to start recording."},
                }),
                &[],
            ),
        ),
        tool(
            "slktr_midi_set",
            "Update MIDI settings",
            Effect::Change,
            true,
            "Updates one or more MIDI settings on the running app and returns the resulting MIDI \
             status. Changing the input port disconnects the controller in use.",
            object(
                json!({
                    "input_port": text("Input port name from slktr_midi_ports; empty string or `auto` to detect it."),
                    "output_port": text("Output port name from slktr_midi_ports; empty string or `auto` to detect it."),
                    "feedback_enabled": flag("Light the controller's LEDs from the app's state."),
                    "soft_takeover": flag("Ignore a fader or knob until it reaches the value it controls, which prevents jumps."),
                }),
                &[],
            ),
        ),
        tool(
            "slktr_midi_learn_start",
            "Start MIDI learn",
            Effect::Change,
            false,
            "Maps the next control the user moves on their MIDI controller to a target. Returns at \
             once; ask the user to move the control, then follow the progress with \
             slktr_midi_learn_status.",
            object(
                json!({
                    "target": text(MIDI_TARGET),
                    "timeout_ms": count(1, 600_000, "Give up after this many ms (1 to 600000); the app picks a default when absent."),
                }),
                &["target"],
            ),
        ),
        tool(
            "slktr_midi_learn_cancel",
            "Cancel MIDI learn",
            Effect::Change,
            true,
            "Stops waiting for a control and returns the MIDI learn status. Existing mappings stay.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_midi_learn_bind",
            "Map a MIDI control",
            Effect::Change,
            true,
            "Maps a MIDI control to a target without the user moving it, and returns the MIDI learn \
             status. Give exactly one of `cc`, `note` and `pitch_bend`.",
            object(
                json!({
                    "target": text(MIDI_TARGET),
                    "channel": count(1, 16, "MIDI channel (1 to 16); any channel when absent."),
                    "cc": count(0, 127, "Control change number (0 to 127)."),
                    "note": count(0, 127, "Note number (0 to 127)."),
                    "pitch_bend": flag("Use the pitch bend control."),
                    "fourteen_bit": flag("High resolution, only with `cc`: `cc` is the coarse half, and the fine half is that number plus 32."),
                    "relative": {"type": "string", "enum": ["twos_complement", "binary_offset", "sign_magnitude"], "description": "Only with `cc`, for an endless encoder: how it reports a turn. Absolute values when absent."},
                    "sensitivity": num(0.01, 10.0, "Scale each movement (0.01 to 10)."),
                    "invert": flag("Reverse the direction."),
                }),
                &["target"],
            ),
        ),
        tool(
            "slktr_midi_learn_status",
            "MIDI learn status",
            Effect::Read,
            true,
            "Reads whether MIDI learn is waiting for a control, for which target and how much longer, \
             and the last mapping and whether it was saved.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_midi_preset_list",
            "List MIDI presets",
            Effect::Read,
            true,
            "Lists the built-in and saved MIDI mapping presets with their number of bindings and LED \
             rules, and names the active one.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_midi_preset_load",
            "Load a MIDI preset",
            Effect::Overwrite,
            true,
            "Replaces the active MIDI mapping with a preset and returns the MIDI status. Save the \
             user's own mapping first with slktr_midi_preset_save if they want to keep it.",
            object(
                json!({
                    "name": text("Preset name from slktr_midi_preset_list."),
                }),
                &["name"],
            ),
        ),
        tool(
            "slktr_midi_preset_save",
            "Save a MIDI preset",
            Effect::Overwrite,
            true,
            "Saves the active MIDI mapping as a preset. Set `overwrite` only when the user agrees to \
             replace an existing preset.",
            object(
                json!({
                    "name": text("Preset name: at most 64 letters, digits, spaces, `_` and `-`."),
                    "overwrite": flag("Replace an existing preset of that name; defaults to false."),
                }),
                &["name"],
            ),
        ),
        tool(
            "slktr_record_start",
            "Start recording",
            Effect::Change,
            false,
            "Starts a recording in the running app and returns the recording status. Refused when \
             a finished recording waits to be exported or deleted: only the user can do that, in \
             SLKTR. The record tools never delete a recording, save one or record over one that \
             waits.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_record_stop",
            "Stop recording",
            Effect::Change,
            false,
            "Stops the running recording and returns the recording status. It cannot be continued. \
             It then waits in SLKTR, where the user must export or delete it.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_record_status",
            "Recording status",
            Effect::Read,
            true,
            "Reads the recorder: state (idle, recording, finishing, waiting or saving), length, \
             size, multitrack, number of tracklist tracks and markers, lost audio, free space and \
             recording time left. `waiting` means a finished recording waits in SLKTR for the \
             user to export or delete it.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_record_marker",
            "Mark the recording",
            Effect::Change,
            false,
            "Marks this moment of the running recording and returns the marker's number and \
             position in seconds.",
            object(
                json!({
                    "title": text("Name of the marker: at most 200 characters, no control characters."),
                }),
                &[],
            ),
        ),
    ]
}
