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
