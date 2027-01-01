//! Care, import and export of the library, through [`slktr_core::ops`].
//!
//! Nothing is written without `apply`. What removes, replaces or changes music files needs a
//! further field on top, with the number from the dry run where there is one.

use super::library::written;
use super::{Effect, ToolError, args, live, object, to_value, tool};
use crate::context::Context;
use crate::protocol::ToolDefinition;
use serde::Deserialize;
use serde_json::{Value, json};
use slktr_core::art_cache::ArtCache;
use slktr_core::exchange::ExchangeFormat;
use slktr_core::ops::care;
use slktr_core::ops::transfer::{self, EXPORT_FORMATS, Session};
use slktr_core::ops::usb::{self, RealEngine, USB_LISTS, UsbEngine};
use slktr_core::usb_export::UsbList;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The call blocks the whole server, and clients give up on slow tools.
const BUDGET: Duration = Duration::from_secs(40);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BackupArgs {
    folder: String,
    #[serde(default)]
    zip: bool,
    #[serde(default)]
    apply: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BackupsArgs {
    #[serde(default)]
    folders: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreArgs {
    backup: String,
    #[serde(default)]
    apply: bool,
    #[serde(default)]
    replace_library: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportArgs {
    source: String,
    #[serde(default)]
    mirror: bool,
    #[serde(default)]
    open_network: Vec<String>,
    #[serde(default)]
    apply: bool,
    accept_removals: Option<usize>,
    #[serde(default)]
    accept_large_removal: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportArgs {
    format: String,
    path: String,
    #[serde(default)]
    crates: Vec<String>,
    #[serde(default)]
    relative: bool,
    #[serde(default)]
    apply: bool,
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    write_cues: bool,
    accept_file_changes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UsbExportArgs {
    drive: String,
    #[serde(default)]
    crates: Vec<String>,
    #[serde(default)]
    lists: Vec<UsbListArg>,
    #[serde(default)]
    apply: bool,
    #[serde(default)]
    replace_lists: bool,
    #[serde(default)]
    replace_tracks: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum UsbListArg {
    Rekordbox,
    Serato,
    EngineDj,
}

impl UsbListArg {
    fn list(self) -> UsbList {
        match self {
            Self::Rekordbox => UsbList::Rekordbox,
            Self::Serato => UsbList::Serato,
            Self::EngineDj => UsbList::EngineDj,
        }
    }
}

/// The server has a working directory of its own, which the client does not know.
fn absolute(name: &str, path: String) -> Result<PathBuf, ToolError> {
    if Path::new(&path).is_absolute() {
        return Ok(path.into());
    }
    Err(ToolError::InvalidParams(format!(
        "`{name}` must be absolute; \"{path}\" is not"
    )))
}

fn import(ctx: &Context, args: ImportArgs) -> Result<Value, ToolError> {
    let started = Instant::now();
    let args = transfer::ImportArgs {
        source: absolute("source", args.source)?,
        mirror: args.mirror,
        open_network: args.open_network,
        apply: args.apply,
        accept_removals: args.accept_removals,
        accept_large_removal: args.accept_large_removal,
    };
    let session = Session {
        cancelled: &|| started.elapsed() > BUDGET,
        app_open: args.apply && args.mirror && live::app_open(ctx),
        note: &mut |_| {},
    };
    let report = transfer::import(&ctx.db, &args, session)
        .map_err(|error| too_slow(started, error.into()))?;
    let applied = report.applied;
    written(ctx, report, applied)
}

fn export(ctx: &Context, args: ExportArgs) -> Result<Value, ToolError> {
    let started = Instant::now();
    let args = transfer::ExportArgs {
        format: args.format,
        target: absolute("path", args.path)?,
        crates: args.crates,
        relative: args.relative,
        apply: args.apply,
        replace: args.replace,
        write_cues: args.write_cues,
        accept_file_changes: args.accept_file_changes,
    };
    let session = Session {
        cancelled: &|| started.elapsed() > BUDGET,
        app_open: args.apply && args.write_cues && live::app_open(ctx),
        note: &mut |_| {},
    };
    let report = transfer::export(&ctx.db, &args, session)
        .map_err(|error| too_slow(started, error.into()))?;
    let changed = report.changed;
    written(ctx, report, changed)
}

fn usb_export(ctx: &Context, args: UsbExportArgs) -> Result<Value, ToolError> {
    let started = Instant::now();
    usb_export_with(ctx, args, &RealEngine, &|| started.elapsed() > BUDGET)
        .map_err(|error| too_slow(started, error))
}

/// [`usb_export`] with the engine given by the caller, so tests put a made-up drive in place.
pub(super) fn usb_export_with(
    ctx: &Context,
    args: UsbExportArgs,
    engine: &dyn UsbEngine,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value, ToolError> {
    let args = usb::UsbExportArgs {
        drive: absolute("drive", args.drive)?,
        crates: args.crates,
        lists: args.lists.into_iter().map(UsbListArg::list).collect(),
        apply: args.apply,
        replace_lists: args.replace_lists,
        replace_tracks: args.replace_tracks,
    };
    let session = Session {
        cancelled,
        // Only the drive is written, so SLKTR does not have to be closed.
        app_open: false,
        note: &mut |_| {},
    };
    let report = usb::export_with(&ctx.db, &args, session, engine)?;
    to_value(&report)
}

/// A stopped read says "cancelled", but nobody here cancelled anything.
fn too_slow(started: Instant, error: ToolError) -> ToolError {
    match error {
        ToolError::Failed(_) if started.elapsed() > BUDGET => ToolError::failed(
            "this library is too large for one call, and nothing was changed; use `slktr-cli \
             library` or the SLKTR window",
        ),
        error => error,
    }
}

pub(super) fn call(ctx: &Context, name: &str, arguments: Value) -> Result<Value, ToolError> {
    match name {
        "slktr_library_health" => {
            args::decode::<NoArgs>(arguments)?;
            let started = Instant::now();
            let art = ArtCache::new(false);
            let cancelled = || started.elapsed() > BUDGET;
            let report = care::health(&ctx.db, art.root(), &cancelled)
                .map_err(|error| too_slow(started, error.into()))?;
            to_value(&report)
        }
        "slktr_library_backup" => {
            let args: BackupArgs = args::decode(arguments)?;
            let folder = absolute("folder", args.folder)?;
            to_value(&care::backup(&ctx.db, &folder, args.zip, args.apply)?)
        }
        "slktr_library_backups" => {
            let args: BackupsArgs = args::decode(arguments)?;
            let folders = args
                .folders
                .into_iter()
                .map(|folder| absolute("folders", folder))
                .collect::<Result<Vec<_>, _>>()?;
            to_value(&care::backups(&ctx.db, &folders, 20)?)
        }
        "slktr_library_restore" => {
            let args: RestoreArgs = args::decode(arguments)?;
            let backup = absolute("backup", args.backup)?;
            to_value(&care::restore(
                &ctx.db,
                &backup,
                args.apply,
                args.replace_library,
                args.apply && live::app_open(ctx),
            )?)
        }
        "slktr_library_import" => import(ctx, args::decode(arguments)?),
        "slktr_library_export" => export(ctx, args::decode(arguments)?),
        "slktr_usb_export" => usb_export(ctx, args::decode(arguments)?),
        _ => Err(ToolError::UnknownTool),
    }
}

pub(super) fn definitions() -> Vec<ToolDefinition> {
    let text = |description: &str| json!({"type": "string", "description": description});
    let texts = |description: &str| json!({"type": "array", "items": {"type": "string"}, "description": description});
    let flag = |description: &str| json!({"type": "boolean", "default": false, "description": description});
    let number =
        |description: &str| json!({"type": "integer", "minimum": 0, "description": description});
    let apply = || flag("Do it. Without this the call only tells what would happen.");
    let formats: Vec<&str> = EXPORT_FORMATS.iter().map(|(name, _)| *name).collect();
    let list_names: Vec<&str> = USB_LISTS.iter().map(|(name, _)| *name).collect();
    vec![
        tool(
            "slktr_library_health",
            "Check the library",
            Effect::Read,
            true,
            "Looks for missing, empty and unreadable files, broken entries, damaged artwork and \
             groups of duplicates. Returns the counts and the first 50 paths of each. Changes \
             nothing.",
            object(json!({}), &[]),
        ),
        tool(
            "slktr_library_backup",
            "Back up the library",
            Effect::Change,
            false,
            "Saves the library and the settings into a folder, as a new folder or ZIP. Returns \
             `applied`, `path` and `tracks`.",
            object(
                json!({
                    "folder": text("Absolute path of the folder for the backup."),
                    "zip": flag("Make one ZIP file."),
                    "apply": apply(),
                }),
                &["folder"],
            ),
        ),
        tool(
            "slktr_library_backups",
            "List backups",
            Effect::Read,
            true,
            "The newest 20 backups beside the library and in the given folders, with path, local \
             time and size.",
            object(
                json!({"folders": texts("Absolute paths of more folders to look in.")}),
                &[],
            ),
        ),
        tool(
            "slktr_library_restore",
            "Restore a backup",
            Effect::Overwrite,
            false,
            "Replaces the whole library, and the settings if the backup has them. SLKTR must be \
             closed. First call it without `apply` and show the user what the backup holds. Set \
             `apply` and `replace_library` only after the user agreed to replace the library. \
             Saves a backup of the present library first and returns its path.",
            object(
                json!({
                    "backup": text("Absolute path of the backup folder or ZIP."),
                    "apply": apply(),
                    "replace_library": flag("The user agreed that the whole library is replaced."),
                }),
                &["backup"],
            ),
        ),
        tool(
            "slktr_library_import",
            "Import from another DJ program",
            Effect::Overwrite,
            false,
            "Reads the library of another DJ program, and adds and updates tracks and playlists. \
             `source` lists what it takes. Saves a backup first. Call it without `apply` first and show \
             the user the counts and `notes`. `mirror` also removes what this source brought \
             earlier and no longer has; it needs SLKTR closed, and `accept_removals` with the \
             exact `removals` that the user agreed to. If `large_removal` is true, ask the user a \
             second time before you set `accept_large_removal`.",
            object(
                json!({
                    "source": text(&format!(
                        "Absolute path of the library file or folder. One of: {}.",
                        ExchangeFormat::accepted_inputs()
                    )),
                    "mirror": flag("Also remove what the source no longer has. Only when the user asks. Does not protect tracks that were only played: SLKTR forgets that when it closes."),
                    "open_network": texts("Computers from `network` whose music files the user allows to open."),
                    "apply": apply(),
                    "accept_removals": number("`removals` of the call without `apply`, after the user agreed."),
                    "accept_large_removal": flag("The user agreed a second time to a large removal."),
                }),
                &["source"],
            ),
        ),
        tool(
            "slktr_library_export",
            "Export for another DJ program",
            Effect::Overwrite,
            false,
            "Writes the library, or some crates, for Rekordbox (XML), Serato (crates), Traktor \
             (NML) or as M3U8 playlists. Call it without `apply` first and show the user \
             `left_out` and `replaces`. Set `replace` only after the user agreed to replace \
             those; Serato crates are copied to `copies` first. `write_cues` (Serato only) \
             changes the user's music files and has no undo: use it only when the user asks for \
             it, with SLKTR closed, and with `accept_file_changes` set to the exact `cues.files` \
             the user agreed to. If `cues.remaining` is not 0, make the same call again.",
            object(
                json!({
                    "format": {"type": "string", "enum": formats, "description": "The program to export for."},
                    "path": text("Absolute path of the new XML or NML file, the `_Serato_` folder, or a folder for the M3U8 files."),
                    "crates": texts("Names of crates and imported libraries. Without this, everything."),
                    "relative": flag("m3u8: write paths that start at the folder of the playlist."),
                    "apply": apply(),
                    "replace": flag("The user agreed to replace what `replaces` lists."),
                    "write_cues": flag("serato: also write hot cues and loops into the music files."),
                    "accept_file_changes": number("`cues.files` of the call without `apply`, after the user agreed."),
                }),
                &["format", "path"],
            ),
        ),
        tool(
            "slktr_usb_export",
            "Copy crates to a USB drive",
            Effect::Overwrite,
            false,
            "Copies the library, or some crates, with their music to a USB drive, with M3U8 \
             playlists and optionally lists for Rekordbox, Serato or Engine DJ. Engine DJ is \
             experimental. Show the user its warning when they request it. Only reads the \
             library, and SLKTR deletes nothing on the drive. Call it without `apply` first and \
             show the user `counts`, `changed_lists` and `left_out`. `changed_lists` exist with \
             contents SLKTR did not write: they stay as they are unless `replace_lists` is set, \
             and copies of replaced lists are saved on the computer first (`copies`). Tracks \
             that another program changed on the drive stay unless `replace_tracks` is set, \
             which loses what that program wrote into them. Set `apply`, `replace_lists` or \
             `replace_tracks` only after the user agreed. If `stopped` is set, the export did not finish; another call goes on from \
             there.",
            object(
                json!({
                    "drive": text("Absolute path of the drive root, such as E:/ or /media/name/USB, or a folder on it. Must be one of the USB drives the system lists."),
                    "crates": texts("Names of crates and imported libraries. Without this, everything."),
                    "lists": {
                        "type": "array",
                        "items": {"type": "string", "enum": list_names},
                        "description": "More lists beside M3U8, which is always written. Choose engine_dj only when the user asks to try experimental Engine DJ export.",
                    },
                    "apply": apply(),
                    "replace_lists": flag("The user agreed to replace the lists in `changed_lists`; copies are saved on the computer first."),
                    "replace_tracks": flag("The user agreed to replace copies on the drive that another program changed; what it wrote into them is lost."),
                }),
                &["drive"],
            ),
        ),
    ]
}
