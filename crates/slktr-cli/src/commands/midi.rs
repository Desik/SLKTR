//! `midi`: ports, settings, mappings and presets of the running app.

use super::Context;
use crate::cli::{MidiBindArgs, MidiCommand, MidiLearnCommand, MidiPresetCommand, MidiSetArgs};
use crate::error::CliResult;
use crate::output::Render;
use slktr_ipc::protocol::{
    MidiLearnBind, MidiLearnBindParams, MidiLearnCancel, MidiLearnStart, MidiLearnStartParams,
    MidiLearnStatus, MidiLearnStatusResult, MidiPorts, MidiPortsParams, MidiPortsResult,
    MidiPresetList, MidiPresetListResult, MidiPresetLoad, MidiPresetLoadParams, MidiPresetSave,
    MidiPresetSaveParams, MidiPresetSaveResult, MidiSet, MidiSetParams, MidiStatus,
    MidiStatusResult, NoParams,
};
use std::io::{self, Write};

pub fn midi(ctx: &Context, command: &MidiCommand) -> CliResult {
    match command {
        MidiCommand::Ports { refresh } => {
            let params = MidiPortsParams { refresh: *refresh };
            ctx.out.emit(&ctx.call::<MidiPorts>(&params)?)
        }
        MidiCommand::Status => ctx.out.emit(&ctx.call::<MidiStatus>(&NoParams {})?),
        MidiCommand::Set(args) => ctx.out.emit(&ctx.call::<MidiSet>(&set_params(args))?),
        MidiCommand::Learn(command) => learn(ctx, command),
        MidiCommand::Preset(command) => preset(ctx, command),
    }
}

fn learn(ctx: &Context, command: &MidiLearnCommand) -> CliResult {
    let status = match command {
        MidiLearnCommand::Start { target, timeout } => {
            ctx.call::<MidiLearnStart>(&MidiLearnStartParams {
                target: target.clone(),
                timeout_ms: *timeout,
            })
        }
        MidiLearnCommand::Cancel => ctx.call::<MidiLearnCancel>(&NoParams {}),
        MidiLearnCommand::Bind(args) => ctx.call::<MidiLearnBind>(&bind_params(args)),
        MidiLearnCommand::Status => ctx.call::<MidiLearnStatus>(&NoParams {}),
    }?;
    ctx.out.emit(&status)
}

fn preset(ctx: &Context, command: &MidiPresetCommand) -> CliResult {
    match command {
        MidiPresetCommand::List => ctx.out.emit(&ctx.call::<MidiPresetList>(&NoParams {})?),
        MidiPresetCommand::Load { name } => {
            let params = MidiPresetLoadParams { name: name.clone() };
            ctx.out.emit(&ctx.call::<MidiPresetLoad>(&params)?)
        }
        MidiPresetCommand::Save { name, overwrite } => {
            let params = MidiPresetSaveParams {
                name: name.clone(),
                overwrite: *overwrite,
            };
            ctx.out.emit(&ctx.call::<MidiPresetSave>(&params)?)
        }
    }
}

fn set_params(args: &MidiSetArgs) -> MidiSetParams {
    MidiSetParams {
        input_port: args.input_port.clone(),
        output_port: args.output_port.clone(),
        feedback_enabled: args.feedback_enabled,
        soft_takeover: args.soft_takeover,
    }
}

fn bind_params(args: &MidiBindArgs) -> MidiLearnBindParams {
    MidiLearnBindParams {
        target: args.target.clone(),
        channel: args.channel,
        cc: args.cc,
        note: args.note,
        pitch_bend: args.pitch_bend.then_some(true),
        fourteen_bit: args.fourteen_bit.then_some(true),
        relative: args.relative.map(Into::into),
        sensitivity: args.sensitivity,
        invert: args.invert.then_some(true),
    }
}

// ── Text output ───────────────────────────────────────────────────────────────────────────

/// Port and preset names come from devices and files, so they must not drive the terminal or
/// reorder the text around them.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => ' ',
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => '\u{FFFD}',
            c if c.is_control() => '\u{FFFD}',
            c => c,
        })
        .collect()
}

fn or_dash(value: Option<&str>) -> String {
    value
        .filter(|text| !text.trim().is_empty())
        .map_or_else(|| "-".into(), clean)
}

fn fields(out: &mut dyn Write, fields: &[(&str, String)]) -> io::Result<()> {
    let width = fields.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
    for (name, value) in fields {
        writeln!(out, "{name:width$}  {value}")?;
    }
    Ok(())
}

fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.into()
}

fn port(active: Option<&str>, wanted: Option<&str>, status: &str) -> String {
    let mut text = format!("{} ({})", or_dash(active), or_dash(Some(status)));
    match wanted {
        None => text.push_str(", chosen automatically"),
        Some(wanted) if active != Some(wanted) => {
            text.push_str(&format!(", wanted: {}", clean(wanted)));
        }
        Some(_) => {}
    }
    text
}

fn mapping_size(bindings: usize, led_rules: usize) -> String {
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    format!(
        "{bindings} binding{}, {led_rules} LED rule{}",
        plural(bindings),
        plural(led_rules)
    )
}

impl Render for MidiPortsResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        for (title, ports) in [("Inputs", &self.inputs), ("Outputs", &self.outputs)] {
            writeln!(out, "{title}")?;
            if ports.is_empty() {
                writeln!(out, "  none")?;
            }
            for port in ports {
                writeln!(out, "  {}", clean(port))?;
            }
        }
        Ok(())
    }
}

impl Render for MidiStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        fields(
            out,
            &[
                (
                    "input",
                    port(
                        self.input_port.as_deref(),
                        self.wanted_input_port.as_deref(),
                        &self.input_status,
                    ),
                ),
                (
                    "output",
                    port(
                        self.output_port.as_deref(),
                        self.wanted_output_port.as_deref(),
                        &self.output_status,
                    ),
                ),
                ("feedback", on_off(self.feedback_enabled)),
                ("soft takeover", on_off(self.soft_takeover)),
                ("preset", or_dash(Some(&self.active_preset))),
                (
                    "mapping",
                    mapping_size(self.binding_count, self.led_rule_count),
                ),
                (
                    "dropped",
                    format!("{} in, {} out", self.dropped_in, self.dropped_out),
                ),
                ("learning", on_off(self.learn_active)),
            ],
        )
    }
}

impl Render for MidiLearnStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let mut rows = vec![("learning", on_off(self.active))];
        if let Some(target) = &self.armed_target {
            rows.push(("target", clean(target)));
        }
        if let Some(ms) = self.timeout_remaining_ms {
            rows.push(("time left", format!("{}.{} s", ms / 1000, ms % 1000 / 100)));
        }
        if self.last_mapped_target.is_some() || self.last_mapped_source.is_some() {
            rows.push((
                "last mapped",
                format!(
                    "{} to {}",
                    or_dash(self.last_mapped_source.as_deref()),
                    or_dash(self.last_mapped_target.as_deref())
                ),
            ));
        }
        if let Some(saved) = self.saved {
            rows.push(("saved", if saved { "yes" } else { "no" }.into()));
        }
        fields(out, &rows)
    }
}

impl Render for MidiPresetListResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        for preset in &self.presets {
            let mark = if preset.name == self.active { '*' } else { ' ' };
            let kind = if preset.builtin { "built-in" } else { "saved" };
            let size = mapping_size(preset.binding_count, preset.led_rule_count);
            writeln!(out, "{mark} {} ({kind}): {size}", clean(&preset.name))?;
            if let Some(description) = &preset.description {
                writeln!(out, "    {}", clean(description))?;
            }
        }
        let plural = if self.presets.len() == 1 { "" } else { "s" };
        writeln!(
            out,
            "{} preset{plural}; active: {}",
            self.presets.len(),
            or_dash(Some(&self.active))
        )
    }
}

impl Render for MidiPresetSaveResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Saved preset {}: {}",
            clean(&self.name),
            mapping_size(self.binding_count, self.led_rule_count)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Command};
    use clap::Parser;
    use serde_json::json;

    fn parse(line: &str) -> Result<MidiCommand, clap::Error> {
        let args = ["slktr-cli", "midi"].into_iter().chain(line.split(' '));
        match Cli::try_parse_from(args)?.command {
            Command::Midi(command) => Ok(command),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_bind_option_reaches_its_own_field() {
        let bind = |line: &str| match parse(line).unwrap() {
            MidiCommand::Learn(MidiLearnCommand::Bind(args)) => {
                serde_json::to_value(bind_params(&args)).unwrap()
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(
            bind(
                "learn bind param:x --cc 19 --channel 16 --14bit --relative sign_magnitude \
                 --sensitivity 0.5 --invert"
            ),
            json!({
                "target": "param:x", "cc": 19, "channel": 16, "fourteen_bit": true,
                "relative": "sign_magnitude", "sensitivity": 0.5, "invert": true,
            })
        );
        assert_eq!(
            bind("learn bind action:play:a --note 0"),
            json!({"target": "action:play:a", "note": 0})
        );
        assert_eq!(
            bind("learn bind param:x --pitch-bend"),
            json!({"target": "param:x", "pitch_bend": true})
        );
    }

    #[test]
    fn limits() {
        for bad in [
            "set",
            "set --feedback maybe",
            "learn start",
            "learn start param:x --timeout 0",
            "learn bind param:x",
            "learn bind --cc 1",
            "learn bind param:x --cc 1 --note 1",
            "learn bind param:x --cc 1 --pitch-bend",
            "learn bind param:x --cc 128",
            "learn bind param:x --cc 1 --channel 0",
            "learn bind param:x --cc 1 --channel 17",
            "learn bind param:x --note 1 --14bit",
            "learn bind param:x --pitch-bend --relative binary_offset",
            "learn bind param:x --cc 1 --sensitivity 0",
            "learn bind param:x --cc 1 --sensitivity nan",
            "preset save",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn names_cannot_drive_the_terminal() {
        let ports = MidiPortsResult {
            inputs: vec!["A\u{1b}[2J\u{202e}B\nC".into()],
            outputs: vec![],
        };
        let mut out = Vec::new();
        ports.render(&mut out).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Inputs\n  A\u{fffd}[2J\u{fffd}B C\nOutputs\n  none\n"
        );
    }
}
