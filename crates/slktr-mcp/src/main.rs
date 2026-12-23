//! `slktr-mcp`: lets an AI assistant control a running SLKTR and work on its library, speaking the
//! Model Context Protocol over stdio.
//!
//! stdout carries protocol frames and nothing else, not even `--help`; everything meant for people
//! goes to stderr. There is no async runtime: one thread reads a request, runs it and answers.
#![forbid(unsafe_code)]

mod cli;
mod context;
mod protocol;
mod redact;
mod resources;
mod server;
mod tools;

use clap::builder::{OsStringValueParser, TypedValueParser};
use clap::error::ErrorKind;
use clap::parser::ValueSource;
use clap::{ArgMatches, CommandFactory, FromArgMatches};
use cli::Cli;
use context::Context;
use slktr_core::db::LibraryDb;
use slktr_ipc::{ENDPOINT_ENV, Redactor, TCP_ENV, TOKEN_ENV, TargetError, TargetSettings};
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

const EXIT_USAGE: u8 = 2;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    // Before anything can be printed, including parse errors that quote arguments.
    redact::protect(Redactor::new(&args, std::env::var_os(TOKEN_ENV)));
    // Also covers panics the server catches: the default hook would print them unredacted.
    std::panic::set_hook(Box::new(|info| {
        redact::log(&format!("slktr-mcp: internal error: {info}"));
    }));

    let (cli, matches) = match parse(&args) {
        Ok(parsed) => parsed,
        Err(error) => return rejected(&error),
    };
    let ctx = match context(cli, &matches) {
        Ok(ctx) => ctx,
        Err(problem) => {
            redact::log(&format!("slktr-mcp: {problem}"));
            return ExitCode::from(EXIT_USAGE);
        }
    };
    match server::serve(&ctx, &mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        // The client left.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            redact::log(&format!("slktr-mcp: {error}"));
            ExitCode::FAILURE
        }
    }
}

/// An error is a usage error. A broken environment only disables the live tools.
fn context(cli: Cli, matches: &ArgMatches) -> Result<Context, String> {
    let flag = |name: &str, value: Option<String>| {
        value.filter(|_| matches.value_source(name) == Some(ValueSource::CommandLine))
    };
    let settings = TargetSettings::with_env(
        flag("tcp", cli.tcp),
        flag("endpoint", cli.endpoint),
        flag("token", cli.token),
    );
    let target = match settings.resolve() {
        Ok(target) => Ok(target),
        Err(TargetError::Environment(problem)) => {
            redact::log(&format!("slktr-mcp: live tools are unavailable: {problem}"));
            Err(problem)
        }
        Err(TargetError::Arguments(problem)) => return Err(problem),
    };
    let db = cli
        .db
        .filter(|path| !path.to_str().is_some_and(|path| path.trim().is_empty()))
        .unwrap_or_else(LibraryDb::default_path);
    Ok(Context {
        db,
        target,
        no_reload: cli.no_reload,
    })
}

/// [`Cli`]'s grammar, made to treat blank values as unset.
fn parse(args: &[OsString]) -> Result<(Cli, ArgMatches), clap::Error> {
    // The default path parser rejects an empty value, even one from the environment.
    let mut command = Cli::command().mut_arg("db", |arg| {
        arg.value_parser(OsStringValueParser::new().map(PathBuf::from))
    });
    // clap would reject a non-Unicode variable outright; `resolve` reads these itself and only
    // the live tools depend on them.
    for (name, variable) in [
        ("endpoint", ENDPOINT_ENV),
        ("tcp", TCP_ENV),
        ("token", TOKEN_ENV),
    ] {
        if std::env::var_os(variable).is_some_and(|value| value.to_str().is_none()) {
            command = command.mut_arg(name, |arg| arg.env(None::<&str>));
        }
    }
    let matches = command.try_get_matches_from(args)?;
    let cli = Cli::from_arg_matches(&matches)?;
    Ok((cli, matches))
}

/// Help, version and usage errors. All go to stderr: stdout is for the protocol.
fn rejected(error: &clap::Error) -> ExitCode {
    // Rendered without ANSI codes, and redacted whole before it is split into lines.
    let text = redact::text(&error.render().to_string());
    for line in text.trim_end().lines() {
        redact::log(line);
    }
    match error.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => ExitCode::SUCCESS,
        _ => ExitCode::from(EXIT_USAGE),
    }
}
