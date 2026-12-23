//! `slktr-cli`: controls a running SLKTR and edits its library from scripts and terminals.
//!
//! Output contract:
//! - Success: the result on stdout, exit code 0. With `--json` it is exactly one JSON document.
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
mod report;

use clap::builder::{OsStringValueParser, TypedValueParser};
use clap::error::ErrorKind;
use clap::parser::ValueSource;
use clap::{ArgMatches, CommandFactory, FromArgMatches};
use cli::{Cli, Command};
use commands::{Context, library, live};
use error::{CliError, CliResult, EXIT_ERROR, EXIT_USAGE};
use output::Output;
use slktr_ipc::{ENDPOINT_ENV, Endpoint, IpcTarget, TCP_ENV, TOKEN_ENV, TcpConfig};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    // Before anything can be printed, including parse errors that quote arguments.
    output::protect(secrets(&args, std::env::var_os(TOKEN_ENV)));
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
            out.error(&error);
            ExitCode::from(error.exit_code())
        }
    }
}

fn run(cli: Cli, matches: &ArgMatches, out: Output) -> CliResult {
    let Cli { global, command } = cli;
    let needs_app = matches!(
        command,
        Command::Ping | Command::Status | Command::Reload | Command::Deck(_)
    );
    let flag = |name: &str, value: &Option<String>| {
        value
            .clone()
            .filter(|_| matches.value_source(name) == Some(ValueSource::CommandLine))
    };
    let settings = Settings {
        tcp_flag: flag("tcp", &global.tcp),
        endpoint_flag: flag("endpoint", &global.endpoint),
        token_flag: flag("token", &global.token),
        tcp_env: std::env::var_os(TCP_ENV),
        endpoint_env: std::env::var_os(ENDPOINT_ENV),
        token_env: std::env::var_os(TOKEN_ENV),
    };
    let target = match resolve(settings) {
        Ok(target) => Ok(target),
        // A broken environment must not stop work that does not need the app.
        Err(Unresolved::Environment(problem)) if !needs_app => Err(problem.message()),
        Err(Unresolved::Environment(error) | Unresolved::Arguments(error)) => return Err(error),
    };
    let ctx = Context {
        global,
        target,
        out,
    };
    match &command {
        Command::Ping => live::ping(&ctx),
        Command::Status => live::status(&ctx),
        Command::Reload => live::reload(&ctx),
        Command::Deck(command) => live::deck(&ctx, command),
        Command::Library(command) => library::library(&ctx, command),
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

/// Every value given as the token, found without relying on a successful parse.
fn secrets(args: &[OsString], environment: Option<OsString>) -> Vec<String> {
    // A forgotten value must not make the next flag's name secret.
    const FLAGS: [&str; 7] = [
        "--json",
        "--db",
        "--endpoint",
        "--tcp",
        "--token",
        "--no-reload",
        "--help",
    ];
    let mut secrets: Vec<String> = environment
        .map(|value| value.to_string_lossy().into_owned())
        .into_iter()
        .collect();
    let mut follows_flag = false;
    for arg in args {
        let arg = arg.to_string_lossy();
        if follows_flag && !FLAGS.contains(&arg.as_ref()) {
            secrets.push(arg.clone().into_owned());
        }
        follows_flag = arg == "--token";
        // Also the mistyped `--tokenSECRET`.
        if let Some(rest) = arg.strip_prefix("--token") {
            secrets.push(rest.strip_prefix('=').unwrap_or(rest).to_owned());
        }
    }
    secrets
}

// ── Target ────────────────────────────────────────────────────────────────────────────────

/// Where the connection settings can come from. Flags are only set when typed.
#[derive(Default)]
struct Settings {
    tcp_flag: Option<String>,
    endpoint_flag: Option<String>,
    token_flag: Option<String>,
    tcp_env: Option<OsString>,
    endpoint_env: Option<OsString>,
    token_env: Option<OsString>,
}

#[derive(Debug)]
enum Unresolved {
    Arguments(CliError),
    Environment(CliError),
}

fn set(value: &str) -> bool {
    !value.trim().is_empty()
}

fn variable(name: &str, value: Option<OsString>) -> Result<Option<String>, Unresolved> {
    match value.map(OsString::into_string) {
        Some(Ok(value)) => Ok(Some(value).filter(|value| set(value))),
        Some(Err(_)) => Err(Unresolved::Environment(CliError::Usage(format!(
            "{name} is not valid Unicode"
        )))),
        None => Ok(None),
    }
}

/// `--tcp`, `--endpoint`, `SLKTR_IPC_TCP`, `SLKTR_IPC_ENDPOINT`, then the default endpoint.
fn resolve(settings: Settings) -> Result<IpcTarget, Unresolved> {
    use Unresolved::{Arguments, Environment};
    let tcp_flag = settings.tcp_flag.filter(|value| set(value));
    let endpoint_flag = settings.endpoint_flag.filter(|value| set(value));
    let token_flag = settings.token_flag.filter(|value| set(value));
    if tcp_flag.is_some() && endpoint_flag.is_some() {
        return Err(Arguments(CliError::Usage(
            "--tcp and --endpoint cannot be used together".into(),
        )));
    }

    // (value, the name to blame, whether it was typed)
    let mut tcp = tcp_flag.map(|value| (value, "--tcp", true));
    let mut endpoint = endpoint_flag.map(|value| (value, "--endpoint", true));
    if tcp.is_none() && endpoint.is_none() {
        tcp = variable(TCP_ENV, settings.tcp_env)?.map(|value| (value, TCP_ENV, false));
        if tcp.is_none() {
            endpoint = variable(ENDPOINT_ENV, settings.endpoint_env)?
                .map(|value| (value, ENDPOINT_ENV, false));
        }
    }
    if tcp.is_none() && token_flag.is_some() {
        return Err(Arguments(CliError::Usage(format!(
            "--token only applies to TCP; give --tcp or set {TCP_ENV}"
        ))));
    }
    let blame = |typed: bool, message: String| {
        let error = CliError::Usage(message);
        if typed {
            Arguments(error)
        } else {
            Environment(error)
        }
    };

    if let Some((address, name, typed)) = tcp {
        let address = address.trim().parse().map_err(|_| {
            // Never quotes the value: it may be a misplaced token.
            blame(
                typed,
                format!(
                    "{name} must be ip:port such as 127.0.0.1:9876 or [::1]:9876; \
                     host names are not supported"
                ),
            )
        })?;
        let token = match token_flag {
            Some(token) => Some(token),
            None => variable(TOKEN_ENV, settings.token_env)?,
        };
        return Ok(IpcTarget::Tcp(TcpConfig::new(address, token.as_deref())));
    }
    match endpoint {
        Some((address, name, typed)) => Endpoint::new(&address)
            .map(IpcTarget::Local)
            .map_err(|error| blame(typed, format!("{name}: {error}"))),
        None => Endpoint::resolve()
            .map(IpcTarget::Local)
            .map_err(|error| Environment(error.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_priority() {
        let settings = |tcp_flag: &str, endpoint_flag: &str, tcp_env: &str| Settings {
            tcp_flag: Some(tcp_flag.into()),
            endpoint_flag: Some(endpoint_flag.into()),
            tcp_env: Some(tcp_env.into()),
            endpoint_env: Some("from-env".into()),
            token_env: Some("s".into()),
            ..Settings::default()
        };
        let tcp =
            |port: u16| IpcTarget::Tcp(TcpConfig::new(([127, 0, 0, 1], port).into(), Some("s")));
        let local = |name: &str| IpcTarget::Local(Endpoint::new(name).unwrap());
        for (given, expected) in [
            (settings("127.0.0.1:1", "", "127.0.0.1:2"), tcp(1)),
            (settings(" ", "typed", "127.0.0.1:2"), local("typed")),
            (settings("", "", "127.0.0.1:2"), tcp(2)),
            (settings("", "", " "), local("from-env")),
        ] {
            assert_eq!(resolve(given).unwrap(), expected);
        }
        assert!(matches!(
            resolve(settings("127.0.0.1:1", "typed", "")),
            Err(Unresolved::Arguments(_))
        ));
        assert!(matches!(
            resolve(settings("", "", "localhost:1")),
            Err(Unresolved::Environment(_))
        ));
    }
}
