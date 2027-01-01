//! USB export. Works directly on `library.db`, with or without the app running.

use super::Context;
use super::library::db_path;
use crate::cli::{UsbCommand, UsbExportArgs};
use crate::error::{CliError, CliResult};
use crate::output::Drives;
use slktr_core::ops::transfer::Session;
use slktr_core::ops::usb::{self, UsbExportArgs as ExportArgs};
use slktr_core::usb_export::UsbList;

pub fn usb(ctx: &Context, command: &UsbCommand) -> CliResult {
    match command {
        UsbCommand::Export(args) => export(ctx, args),
    }
}

fn export(ctx: &Context, args: &UsbExportArgs) -> CliResult {
    if args.list_drives {
        let report = usb::drives()?;
        return ctx.out.emit(&Drives {
            drives: report.drives,
        });
    }
    let Some(drive) = &args.drive else {
        return Err(CliError::Usage(
            "give the drive, such as E:\\, or --list-drives".into(),
        ));
    };
    let mut lists = Vec::new();
    if args.rekordbox {
        lists.push(UsbList::Rekordbox);
    }
    if args.serato {
        lists.push(UsbList::Serato);
    }
    if args.engine_dj {
        lists.push(UsbList::EngineDj);
    }
    let session = Session {
        cancelled: &|| false,
        // Nothing in the library changes, so SLKTR does not have to be closed.
        app_open: false,
        note: &mut |line| ctx.out.note(line),
    };
    let report = usb::export(
        &db_path(ctx),
        &ExportArgs {
            drive: drive.clone(),
            crates: args.crates.clone(),
            lists,
            apply: args.apply,
            replace_lists: args.replace_lists,
            replace_tracks: args.replace_tracks,
        },
        session,
    )?;
    let failed = report.failed.len();
    let stopped = report.stopped.as_ref().map(|stop| stop.message.clone());
    ctx.out.emit(&report)?;
    if let Some(message) = stopped {
        return Err(CliError::Failed(format!(
            "the export did not finish: {message}"
        )));
    }
    if failed > 0 {
        return Err(CliError::Failed(format!(
            "{failed} tracks could not be copied"
        )));
    }
    Ok(())
}
