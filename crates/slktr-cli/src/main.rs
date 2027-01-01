//! `slktr-cli`: controls a running SLKTR and edits its library from scripts and terminals.
//!
//! Output contract:
//! - Success: the result on stdout, exit code 0. With `--json` it is exactly one JSON document.
//!   Only `dvs telemetry --watch` and `midi monitor` print more: one document per line, until
//!   they are stopped or fail.
//! - The guided `test` and `test run` are interactive terminal programs. They print only plain
//!   ASCII text of at most 78 columns on stdout and do not accept `--json`: that is a usage error
//!   that names `test start`. If SLKTR is not open, `test` prints one friendly line on stdout and
//!   exits with code 3. `test list --markdown` prints only the Markdown catalog, with LF endings.
//! - Failure: nothing on stdout, a message on stderr, and an exit code from [`error`]. With
//!   `--json` stderr is exactly one JSON object: `{"error":{"kind","message","exit_code"}}` plus
//!   `rpc_code` when the app answered with one. This includes usage errors.
//! - Partial failure (some tracks could not be analyzed): both of the above, exit code 1.
//! - Progress and warnings go to stderr, and only without `--json`.
#![forbid(unsafe_code)]

mod cli;
mod commands;
mod error;
mod output;

use clap::builder::{OsStringValueParser, TypedValueParser};
use clap::error::ErrorKind;
use clap::parser::ValueSource;
use clap::{ArgMatches, CommandFactory, FromArgMatches};
use cli::{Cli, Command};
use commands::{Context, audio, dvs, library, live, midi, settings, test, usb};
use error::{CliError, CliResult, EXIT_ERROR, EXIT_USAGE};
use output::Output;
use slktr_ipc::{ENDPOINT_ENV, Redactor, TCP_ENV, TOKEN_ENV, TargetError, TargetSettings};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    // Before anything can be printed, including parse errors that quote arguments.
    output::protect(Redactor::new(&args, std::env::var_os(TOKEN_ENV)));
    let (cli, matches) = match parse(&args) {
        Ok(parsed) => parsed,
        Err(error) => return rejected(&error, &args),
    };
    let out = Output {
        json: cli.global.json,
    };
    match run(cli, &matches, out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if error.friendly() {
                let _ = output::friendly(&format!("{}\n", error.message()));
            } else {
                out.error(&error);
            }
            ExitCode::from(error.exit_code())
        }
    }
}

fn run(cli: Cli, matches: &ArgMatches, out: Output) -> CliResult {
    let Cli { global, command } = cli;
    let needs_app = matches!(
        command,
        Command::Ping
            | Command::Status
            | Command::Settings(_)
            | Command::Update { .. }
            | Command::Reload
            | Command::Deck(_)
            | Command::Mic(_)
            | Command::Fx(_)
            | Command::Audio(_)
            | Command::Dvs(_)
            | Command::Midi(_)
            | Command::Record(_)
    );
    // `test list`, `test report` and `test view` work without the app, and `test list --markdown`
    // must work even when the IPC environment is broken.
    let flag = |name: &str, value: &Option<String>| {
        value
            .clone()
            .filter(|_| matches.value_source(name) == Some(ValueSource::CommandLine))
    };
    let settings = TargetSettings::with_env(
        flag("tcp", &global.tcp),
        flag("endpoint", &global.endpoint),
        flag("token", &global.token),
    );
    let target = match settings.resolve() {
        Ok(target) => Ok(target),
        // A broken environment must not stop work that does not need the app.
        Err(TargetError::Environment(problem)) if !needs_app => Err(problem),
        Err(TargetError::Environment(error) | TargetError::Arguments(error)) => {
            return Err(CliError::Usage(error));
        }
    };
    let ctx = Context {
        global,
        target,
        out,
    };
    match &command {
        Command::Ping => live::ping(&ctx),
        Command::Status => live::status(&ctx),
        Command::Settings(command) => settings::settings(&ctx, command),
        Command::Update { check } => live::update(&ctx, *check),
        Command::Reload => live::reload(&ctx),
        Command::Deck(command) => live::deck(&ctx, command),
        Command::Mic(command) => live::mic(&ctx, command),
        Command::Fx(command) => live::fx(&ctx, command),
        Command::Audio(command) => audio::audio(&ctx, command),
        Command::Dvs(command) => dvs::dvs(&ctx, command),
        Command::Midi(command) => midi::midi(&ctx, command),
        Command::Record(command) => live::record(&ctx, command),
        Command::Test(args) => test::test(&ctx, args),
        Command::Library(command) => library::library(&ctx, command),
        Command::Usb(command) => usb::usb(&ctx, command),
        Command::Crates(command) => library::crates(&ctx, command),
        Command::SmartCrates(command) => library::smart_crates(&ctx, command),
    }
}

// ── Parsing ───────────────────────────────────────────────────────────────────────────────

/// [`Cli`]'s grammar, made to treat blank values as unset.
fn parse(args: &[OsString]) -> Result<(Cli, ArgMatches), clap::Error> {
    // The default path parser rejects an empty value, even one from the environment.
    let mut command = Cli::command().mut_arg("db", |arg| {
        arg.value_parser(OsStringValueParser::new().map(PathBuf::from))
    });
    // clap rejects a non-Unicode variable even for commands that never use it; `resolve` reads
    // these itself and reports them only when they matter.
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

/// Help, version and usage errors.
fn rejected(error: &clap::Error, args: &[OsString]) -> ExitCode {
    // Without ANSI codes.
    let text = error.render().to_string();
    if matches!(
        error.kind(),
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
    ) {
        return match output::help(&text) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::from(EXIT_ERROR),
        };
    }
    let json = args
        .iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--json");
    if json {
        let message = if error.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand {
            "a subcommand is required; see --help"
        } else {
            summary(&text)
        };
        Output { json }.error(&CliError::Usage(message.to_owned()));
    } else {
        output::diagnostic(&text);
    }
    ExitCode::from(EXIT_USAGE)
}

/// clap's message without its prefix, usage line and pointer to `--help`.
fn summary(text: &str) -> &str {
    let end = ["\n\nUsage:", "\n\nFor more information"]
        .iter()
        .filter_map(|footer| text.find(footer))
        .min()
        .unwrap_or(text.len());
    let message = text[..end].trim();
    message.strip_prefix("error: ").unwrap_or(message)
}
