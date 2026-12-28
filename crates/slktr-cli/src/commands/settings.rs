//! `settings`: the running app's tooltip mode, locale and isolator mode.

use super::Context;
use crate::cli::{SettingsCommand, SettingsSetArgs};
use crate::error::CliResult;
use slktr_ipc::protocol::{AppSet, AppSetParams, AppSettings, NoParams};

pub fn settings(ctx: &Context, command: &SettingsCommand) -> CliResult {
    match command {
        SettingsCommand::Status => ctx.out.emit(&ctx.call::<AppSettings>(&NoParams {})?),
        SettingsCommand::Set(args) => ctx.out.emit(&ctx.call::<AppSet>(&set_params(args))?),
    }
}

fn set_params(args: &SettingsSetArgs) -> AppSetParams {
    AppSetParams {
        tooltip_mode: args.tooltip_mode.map(Into::into),
        locale: args.locale.map(Into::into),
        isolator_mode: args.isolator_mode.map(Into::into),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Command};
    use clap::Parser;
    use serde_json::json;

    fn parse(line: &str) -> Result<SettingsCommand, clap::Error> {
        let args = ["slktr-cli", "settings"].into_iter().chain(line.split(' '));
        match Cli::try_parse_from(args)?.command {
            Command::Settings(command) => Ok(command),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_set_option_reaches_its_own_field() {
        let SettingsCommand::Set(args) =
            parse("set --tooltip-mode simple --locale es --isolator-mode sound_system").unwrap()
        else {
            panic!("not set");
        };
        assert_eq!(
            serde_json::to_value(set_params(&args)).unwrap(),
            json!({"tooltip_mode": "simple", "locale": "es", "isolator_mode": "sound_system"})
        );
        assert!(matches!(parse("status").unwrap(), SettingsCommand::Status));
        for bad in [
            "set",
            "set --tooltip-mode loud",
            "set --locale fr",
            "set --isolator-mode loud",
            "status --locale es",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
