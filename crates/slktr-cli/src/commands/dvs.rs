//! `dvs`: timecode vinyl control of the running app.

use super::Context;
use crate::cli::{DvsCommand, DvsSetArgs};
use crate::error::CliResult;
use crate::output::{Render, TelemetryLine};
use serde::Serialize;
use slktr_ipc::protocol::{
    DvsCalibrate, DvsCalibrateParams, DvsSet, DvsSetParams, DvsStatus, DvsStatusResult,
    DvsTelemetry, DvsTelemetryParams, NoParams,
};
use std::io::{self, Write};
use std::thread;
use std::time::{Duration, Instant};

/// Time between two `telemetry --watch` lines.
const WATCH_INTERVAL: Duration = Duration::from_millis(100);

/// `dvs status`: says whether DVS is on, then shows both decks. The JSON is unchanged.
#[derive(Serialize)]
#[serde(transparent)]
struct StatusReport(DvsStatusResult);

impl Render for StatusReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        if self.0.dvs_enabled {
            writeln!(out, "DVS is on")?;
        } else {
            writeln!(out, "DVS is off: both decks stay in INT")?;
        }
        writeln!(out)?;
        self.0.render(out)
    }
}

pub fn dvs(ctx: &Context, command: &DvsCommand) -> CliResult {
    match command {
        DvsCommand::Status => ctx
            .out
            .emit(&StatusReport(ctx.call::<DvsStatus>(&NoParams {})?)),
        DvsCommand::Mode { deck, mode } => {
            let params = DvsSetParams {
                mode: Some((*mode).into()),
                ..DvsSetParams::new((*deck).into())
            };
            ctx.out.emit(&ctx.call::<DvsSet>(&params)?)
        }
        DvsCommand::Set(args) => ctx.out.emit(&ctx.call::<DvsSet>(&set_params(args))?),
        DvsCommand::Calibrate { deck, action } => {
            let params = DvsCalibrateParams {
                deck: (*deck).into(),
                action: (*action).into(),
            };
            ctx.out.emit(&ctx.call::<DvsCalibrate>(&params)?)
        }
        DvsCommand::Telemetry { deck, scope, watch } => {
            let params = DvsTelemetryParams {
                deck: (*deck).into(),
                scope_points: *scope,
            };
            if *watch {
                self::watch(ctx, &params)
            } else {
                ctx.out.emit(&ctx.call::<DvsTelemetry>(&params)?)
            }
        }
    }
}

fn set_params(args: &DvsSetArgs) -> DvsSetParams {
    DvsSetParams {
        deck: args.deck.into(),
        dvs_enabled: args.dvs_enabled,
        mode: args.mode.map(Into::into),
        format: args.format.map(Into::into),
        riaa: args.riaa,
        input_gain_db: args.input_gain_db,
        threshold_db: args.threshold_db,
        lead_in_seconds: args.lead_in_seconds,
        lead_in_offset_secs: args.lead_in_offset_secs,
        swap_channels: args.swap_channels,
        on_signal_loss: args.on_signal_loss.map(Into::into),
        hold_ms: args.hold_ms,
        auto_relock: args.auto_relock,
    }
}

/// Ends when the user interrupts it, nobody reads the output any more, or the app stops
/// answering, which is an error. One connection serves every poll.
fn watch(ctx: &Context, params: &DvsTelemetryParams) -> CliResult {
    let mut client = ctx.connect()?;
    loop {
        let started = Instant::now();
        let line = TelemetryLine(client.call::<DvsTelemetry>(params)?);
        if !ctx.out.stream(&line)? {
            return Ok(());
        }
        thread::sleep(WATCH_INTERVAL.saturating_sub(started.elapsed()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Command, Deck, DvsCalibrateArg, DvsModeArg};
    use clap::Parser;
    use serde_json::json;

    fn parse(line: &str) -> Result<DvsCommand, clap::Error> {
        let args = ["slktr-cli", "dvs"].into_iter().chain(line.split(' '));
        match Cli::try_parse_from(args)?.command {
            Command::Dvs(command) => Ok(command),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_set_option_reaches_its_own_field() {
        let line = "set B --dvs-enabled true --mode abs --format serato_vinyl_b --riaa true --input-gain-db -3.5 \
                    --threshold-db -48 --lead-in-seconds 2.5 --lead-in-offset 12.5 --swap-channels false \
                    --on-signal-loss fallback_int --hold-ms 250 --auto-relock true";
        let DvsCommand::Set(args) = parse(line).unwrap() else {
            panic!("not set");
        };
        assert_eq!(
            serde_json::to_value(set_params(&args)).unwrap(),
            json!({
                "deck": "b", "dvs_enabled": true, "mode": "abs", "format": "serato_vinyl_b", "riaa": true,
                "input_gain_db": -3.5, "threshold_db": -48.0, "lead_in_seconds": 2.5,
                "lead_in_offset_secs": 12.5,
                "swap_channels": false, "on_signal_loss": "fallback_int", "hold_ms": 250,
                "auto_relock": true,
            })
        );
    }

    #[test]
    fn defaults_and_limits() {
        assert!(matches!(
            parse("calibrate a").unwrap(),
            DvsCommand::Calibrate {
                deck: Deck::A,
                action: DvsCalibrateArg::Start
            }
        ));
        assert!(matches!(
            parse("mode b REL").unwrap(),
            DvsCommand::Mode {
                deck: Deck::B,
                mode: DvsModeArg::Rel
            }
        ));
        assert!(matches!(
            parse("telemetry a --scope 512 --watch").unwrap(),
            DvsCommand::Telemetry {
                scope: 512,
                watch: true,
                ..
            }
        ));
        for bad in [
            "set a",
            "set --riaa true",
            "set a --hold-ms 2001",
            "mode a",
            "mode a auto",
            "calibrate a stop",
            "telemetry a --scope 513",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
