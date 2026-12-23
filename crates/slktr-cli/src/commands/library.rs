//! Commands that work directly on `library.db`, with or without the app running.

mod analyze;
mod catalog;
mod crates;
mod scan;
mod search;
mod tag;

use super::{Context, live};
use crate::cli::{CratesCommand, LibraryCommand, SmartCratesCommand};
use crate::error::{CliError, CliResult};
use crate::report::Reload;
use slktr_core::db::{LibraryDb, LibrarySnapshot};
use std::path::PathBuf;

pub fn library(ctx: &Context, command: &LibraryCommand) -> CliResult {
    match command {
        LibraryCommand::Scan { paths } => ctx.out.emit(&scan::run(ctx, paths)?),
        LibraryCommand::Analyze(args) => analyze::run(ctx, args),
        LibraryCommand::Search(args) => ctx.out.emit(&search::run(ctx, args)?),
        LibraryCommand::Tag(args) => ctx.out.emit(&tag::run(ctx, args)?),
    }
}

pub fn crates(ctx: &Context, command: &CratesCommand) -> CliResult {
    let (_, snapshot) = load(ctx)?;
    match command {
        CratesCommand::List => ctx.out.emit(&crates::list(&snapshot)),
        CratesCommand::Show { name } => ctx.out.emit(&crates::show(&snapshot, name)?),
    }
}

pub fn smart_crates(ctx: &Context, command: &SmartCratesCommand) -> CliResult {
    let (_, snapshot) = load(ctx)?;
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

/// Opens a database that must already exist, so a mistyped path never creates an empty one.
fn load(ctx: &Context) -> CliResult<(LibraryDb, LibrarySnapshot)> {
    let path = db_path(ctx);
    if !path.is_file() {
        return Err(CliError::Failed(format!(
            "no library database at {}; `slktr-cli library scan <folder>` creates one",
            path.display()
        )));
    }
    let db = LibraryDb::open(&path)?;
    let snapshot = db.load()?;
    Ok((db, snapshot))
}

fn reload_if(ctx: &Context, changed: bool) -> Reload {
    if changed {
        live::auto_reload(ctx)
    } else {
        Reload::default()
    }
}
