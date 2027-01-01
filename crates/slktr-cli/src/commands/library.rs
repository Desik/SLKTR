//! Commands that work directly on `library.db`, with or without the app running. The work itself is
//! in [`slktr_core::ops`]; this maps arguments, reports progress and tells the app about changes.

use super::{Context, live};
use crate::cli::{
    AnalyzeArgs, CratesCommand, ExportArgs, ExportFormatArg, ImportArgs, LibraryCommand,
    SearchArgs, SmartCratesCommand, TagArgs,
};
use crate::error::{CliError, CliResult};
use crate::output::{Reload, Written};
use slktr_core::art_cache::ArtCache;
use slktr_core::db::LibraryDb;
use slktr_core::ops::transfer::{self, Session};
use slktr_core::ops::{self, care, crates, open_existing};
use std::path::PathBuf;

pub fn library(ctx: &Context, command: &LibraryCommand) -> CliResult {
    match command {
        LibraryCommand::Scan { paths } => {
            let report = ops::scan::run(&db_path(ctx), paths, &mut |line| ctx.out.note(line))?;
            let reload = reload_if(ctx, report.changed);
            ctx.out.emit(&Written { report, reload })
        }
        LibraryCommand::Analyze(args) => analyze(ctx, args),
        LibraryCommand::Search(args) => search(ctx, args),
        LibraryCommand::Tag(args) => tag(ctx, args),
        LibraryCommand::Health => {
            let art = ArtCache::new(false);
            ctx.out
                .emit(&care::health(&db_path(ctx), art.root(), &|| false)?)
        }
        LibraryCommand::Backup {
            folder,
            zip,
            dry_run,
        } => ctx
            .out
            .emit(&care::backup(&db_path(ctx), folder, *zip, !dry_run)?),
        LibraryCommand::Backups { folders, limit } => {
            ctx.out
                .emit(&care::backups(&db_path(ctx), folders, *limit as usize)?)
        }
        LibraryCommand::Restore {
            backup,
            dry_run,
            replace_library,
        } => ctx.out.emit(&care::restore(
            &db_path(ctx),
            backup,
            !dry_run,
            *replace_library,
            !dry_run && live::app_open(ctx),
        )?),
        LibraryCommand::Import(args) => import(ctx, args),
        LibraryCommand::Export(args) => export(ctx, args),
    }
}

fn import(ctx: &Context, args: &ImportArgs) -> CliResult {
    let session = Session {
        cancelled: &|| false,
        app_open: args.mirror && !args.dry_run && live::app_open(ctx),
        note: &mut |line| ctx.out.note(line),
    };
    let args = transfer::ImportArgs {
        source: args.source.clone(),
        mirror: args.mirror,
        open_network: args.open_network.clone(),
        apply: !args.dry_run,
        accept_removals: args.accept_removals,
        accept_large_removal: args.accept_large_removal,
    };
    let report = transfer::import(&db_path(ctx), &args, session)?;
    let reload = reload_if(ctx, report.applied);
    ctx.out.emit(&Written { report, reload })
}

fn export(ctx: &Context, args: &ExportArgs) -> CliResult {
    let session = Session {
        cancelled: &|| false,
        app_open: args.write_cues && !args.dry_run && live::app_open(ctx),
        note: &mut |line| ctx.out.note(line),
    };
    let format = match args.format {
        ExportFormatArg::Rekordbox => "rekordbox",
        ExportFormatArg::Serato => "serato",
        ExportFormatArg::Traktor => "traktor",
        ExportFormatArg::M3u8 => "m3u8",
    };
    let args = transfer::ExportArgs {
        format: format.to_owned(),
        target: args.target.clone(),
        crates: args.crates.clone(),
        relative: args.relative,
        apply: !args.dry_run,
        replace: args.replace,
        write_cues: args.write_cues,
        accept_file_changes: args.accept_file_changes,
    };
    let report = transfer::export(&db_path(ctx), &args, session)?;
    let failed = report
        .cues
        .as_ref()
        .map_or(0, |cues| cues.not_changed.len());
    let reload = reload_if(ctx, report.changed);
    ctx.out.emit(&Written { report, reload })?;
    if failed > 0 {
        return Err(CliError::Failed(format!(
            "{failed} music files did not get their cues"
        )));
    }
    Ok(())
}

fn analyze(ctx: &Context, args: &AnalyzeArgs) -> CliResult {
    let (mut db, snapshot) = open_existing(&db_path(ctx))?;
    let args = ops::analyze::AnalyzeArgs {
        all: args.all,
        missing_only: args.missing_only,
        limit: args.limit,
        budget: None,
        tracks: args.tracks.clone(),
    };
    let report = ops::analyze::run(&mut db, &snapshot, &args, &mut |line| ctx.out.note(line))?;
    let failed = report.failed.len();
    let total = failed + report.analyzed.len();
    let reload = reload_if(ctx, !report.analyzed.is_empty());
    ctx.out.emit(&Written { report, reload })?;
    if failed > 0 {
        return Err(CliError::Failed(format!(
            "{failed} of {total} tracks could not be analyzed"
        )));
    }
    Ok(())
}

fn search(ctx: &Context, args: &SearchArgs) -> CliResult {
    // A bad condition is a usage error even when there is no database.
    let args = ops::search::SearchArgs {
        query: args.query.clone(),
        bpm_min: args.bpm_min,
        bpm_max: args.bpm_max,
        key: args.key.clone(),
        harmonic: args.harmonic,
        genre: args.genre.clone(),
        riddim: args.riddim.clone(),
        tags: args.tags.clone(),
        limit: args.limit,
    };
    args.check()?;
    let (_, snapshot) = open_existing(&db_path(ctx))?;
    ctx.out.emit(&ops::search::run(&snapshot, &args)?)
}

fn tag(ctx: &Context, args: &TagArgs) -> CliResult {
    let (mut db, snapshot) = open_existing(&db_path(ctx))?;
    let args = ops::tag::TagArgs {
        track: args.track.clone(),
        genre: args.genre.clone(),
        riddim: args.riddim.clone(),
        add_tags: args.add_tags.clone(),
        remove_tags: args.remove_tags.clone(),
        set_tags: args
            .set_tags
            .as_ref()
            .map(|tags| tags.split(',').map(str::to_owned).collect()),
    };
    let report = ops::tag::run(&mut db, &snapshot, &args)?;
    let reload = reload_if(ctx, report.changed);
    ctx.out.emit(&Written { report, reload })
}

pub fn crates(ctx: &Context, command: &CratesCommand) -> CliResult {
    let (_, snapshot) = open_existing(&db_path(ctx))?;
    match command {
        CratesCommand::List => ctx.out.emit(&crates::list(&snapshot)),
        CratesCommand::Show { name } => ctx.out.emit(&crates::show(&snapshot, name)?),
    }
}

pub fn smart_crates(ctx: &Context, command: &SmartCratesCommand) -> CliResult {
    let (_, snapshot) = open_existing(&db_path(ctx))?;
    match command {
        SmartCratesCommand::List => ctx.out.emit(&crates::smart_list(&snapshot)),
        SmartCratesCommand::Eval { name, limit } => {
            ctx.out.emit(&crates::smart_eval(&snapshot, name, *limit)?)
        }
    }
}

/// `--db`, unless blank, otherwise the app's database.
pub(super) fn db_path(ctx: &Context) -> PathBuf {
    ctx.global
        .db
        .clone()
        .filter(|path| !path.to_string_lossy().trim().is_empty())
        .unwrap_or_else(LibraryDb::default_path)
}

fn reload_if(ctx: &Context, changed: bool) -> Reload {
    if changed {
        live::auto_reload(ctx)
    } else {
        Reload::default()
    }
}
