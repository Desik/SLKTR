//! Commands that work directly on `library.db`, with or without the app running. The work itself is
//! in [`slktr_core::ops`]; this maps arguments, reports progress and tells the app about changes.

use super::{Context, live};
use crate::cli::{
    AnalyzeArgs, CratesCommand, LibraryCommand, SearchArgs, SmartCratesCommand, TagArgs,
};
use crate::error::{CliError, CliResult};
use crate::output::{Reload, Written};
use slktr_core::db::LibraryDb;
use slktr_core::ops::{self, crates, open_existing};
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
    }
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
fn db_path(ctx: &Context) -> PathBuf {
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
