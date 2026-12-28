//! `midi`: ports, settings, mappings and presets of the running app.

use super::Context;
use crate::cli::{MidiBindArgs, MidiCommand, MidiLearnCommand, MidiPresetCommand, MidiSetArgs};
use crate::error::CliResult;
use crate::output::Render;
use serde::Serialize;
use slktr_core::audio::dvs::DvsMode;
use slktr_core::midi::mapping::{LearnTarget, MidiAction};
use slktr_core::params::ParamId;
use slktr_ipc::protocol::{
    MidiLearnBind, MidiLearnBindParams, MidiLearnCancel, MidiLearnStart, MidiLearnStartParams,
    MidiLearnStatus, MidiLearnStatusResult, MidiMonitor, MidiMonitorEvent, MidiMonitorParams,
    MidiPorts, MidiPortsParams, MidiPortsResult, MidiPresetList, MidiPresetListResult,
    MidiPresetLoad, MidiPresetLoadParams, MidiPresetSave, MidiPresetSaveParams,
    MidiPresetSaveResult, MidiSet, MidiSetParams, MidiStatus, MidiStatusResult, NoParams,
};
use std::io::{self, Write};
use std::thread;
use std::time::{Duration, Instant};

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
        MidiCommand::Monitor { seconds } => monitor(ctx, *seconds),
    }
}

/// Time between two polls of the MIDI monitor.
const MONITOR_INTERVAL: Duration = Duration::from_millis(200);

/// Prints one line per incoming message until the time is up, Ctrl+C, a closed pipe or an error.
fn monitor(ctx: &Context, seconds: Option<u64>) -> CliResult {
    let mut client = ctx.connect()?;
    let deadline = seconds.map(|seconds| Instant::now() + Duration::from_secs(seconds));
    let mut after = None;
    loop {
        let started = Instant::now();
        let result = client.call::<MidiMonitor>(&MidiMonitorParams { after })?;
        after = Some(result.latest);
        for event in &result.events {
            if !ctx.out.stream(&MonitorLine(event))? {
                return Ok(());
            }
        }
        let now = Instant::now();
        let wait = if let Some(deadline) = deadline {
            if now >= deadline {
                break;
            }
            MONITOR_INTERVAL
                .saturating_sub(started.elapsed())
                .min(deadline.saturating_duration_since(now))
        } else {
            MONITOR_INTERVAL.saturating_sub(started.elapsed())
        };
        thread::sleep(wait);
    }
    Ok(())
}

/// One MIDI message as `midi monitor` prints it; with `--json`, the same event object.
#[derive(Serialize)]
#[serde(transparent)]
pub struct MonitorLine<'a>(pub &'a MidiMonitorEvent);

impl Render for MonitorLine<'_> {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let event = self.0;
        let plain = target_words(event.target.as_deref());
        let new_value = match (&event.target, event.after) {
            (Some(target), Some(after)) => format!("new {}", format_target_value(target, after)),
            (Some(_), None) | (None, _) => "new -".into(),
        };
        let waiting = if event.waiting {
            "  waiting for pickup"
        } else {
            ""
        };
        writeln!(
            out,
            "{}  value {}  {}  {}{}",
            clean(&event.source),
            event.value,
            plain,
            new_value,
            waiting
        )
    }
}

fn target_words(target: Option<&str>) -> String {
    let Some(target) = target.map(str::trim).filter(|target| !target.is_empty()) else {
        return "not mapped".into();
    };
    match LearnTarget::parse_canonical(target) {
        Ok(LearnTarget::Param(id)) => param_words(id),
        Ok(LearnTarget::Action(action)) => action_words(action),
        Err(_) => clean(target),
    }
}

fn param_words(id: ParamId) -> String {
    let deck = |deck: usize| if deck == 0 { "Deck A" } else { "Deck B" };
    if id == ParamId::DECK_A_FADER {
        return "Deck A volume".into();
    }
    if id == ParamId::DECK_B_FADER {
        return "Deck B volume".into();
    }
    if let Some((deck_index, band)) = id.band_gain_slot() {
        let band_name = ["sub", "bass", "mids", "tops"].get(band).unwrap_or(&"band");
        return format!("{} {band_name}", deck(deck_index));
    }
    id.name().to_lowercase()
}

fn action_words(action: MidiAction) -> String {
    let deck = |deck: usize| if deck == 0 { "Deck A" } else { "Deck B" };
    match action {
        MidiAction::PlayPause => "play and pause".into(),
        MidiAction::DeckPlayPause(d) => format!("{} play and pause", deck(d)),
        MidiAction::DeckCue(d) => format!("{} cue", deck(d)),
        MidiAction::DeckARewind => "Deck A rewind".into(),
        MidiAction::DeckBRewind => "Deck B rewind".into(),
        MidiAction::ToggleRecord => "recording".into(),
        MidiAction::TapTempo => "tap tempo".into(),
        MidiAction::TriggerPad(pad) => format!("pad {} trigger", pad + 1),
        MidiAction::CycleFilterMode => "filter mode".into(),
        MidiAction::CratePrev => "previous crate".into(),
        MidiAction::CrateNext => "next crate".into(),
        MidiAction::CrateLoadSelected => "load the selected track".into(),
        MidiAction::CrateToggle => "show or hide crates".into(),
        MidiAction::GlobalStop => "stop everything".into(),
        MidiAction::DeckFxHold(d) => format!("{} FX hold", deck(d)),
        MidiAction::MicPtt => "mic push to talk".into(),
        MidiAction::HotCue { deck: d, slot } => format!("{} hot cue {}", deck(d), slot + 1),
        MidiAction::DeckDvsMode { deck: d, mode } => {
            let mode = match mode {
                DvsMode::Int => "INT",
                DvsMode::Abs => "ABS",
                DvsMode::Rel => "REL",
                DvsMode::Thru => "THRU",
            };
            format!("{} {mode}", deck(d))
        }
    }
}

fn format_target_value(target: &str, value: f32) -> String {
    if let Ok(LearnTarget::Param(id)) = LearnTarget::parse_canonical(target) {
        id.spec().format(value)
    } else {
        format!("{value:.2}")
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

    fn monitor_event() -> MidiMonitorEvent {
        MidiMonitorEvent {
            number: 7,
            source: "ch1:cc19".into(),
            value: 42,
            target: Some("param:deck_a_fader".into()),
            before: Some(0.0),
            after: Some(-6.5),
            waiting: true,
        }
    }

    #[test]
    fn monitor_line_shows_control_value_plain_target_new_value_and_pickup() {
        let event = monitor_event();
        let mut out = Vec::new();
        MonitorLine(&event).render(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.contains("ch1:cc19"), "{text}");
        assert!(text.contains("42"), "{text}");
        assert!(text.contains("Deck A volume"), "{text}");
        assert!(text.contains("-6.5 dB"), "{text}");
        assert!(text.contains("waiting for pickup"), "{text}");

        // JSON is one document per line, the same event as the IPC result.
        let json = serde_json::to_string(&MonitorLine(&event)).unwrap();
        assert_eq!(json, serde_json::to_string(&event).unwrap());
        assert!(!json.contains('\n'));
    }

    #[test]
    fn monitor_line_handles_actions_and_unmapped_controls() {
        let action = MidiMonitorEvent {
            number: 8,
            source: "ch1:note25".into(),
            value: 127,
            target: Some("action:deck_play_pause:a".into()),
            before: None,
            after: None,
            waiting: false,
        };
        let mut out = Vec::new();
        MonitorLine(&action).render(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("Deck A play and pause"), "{text}");
        assert!(!text.contains("waiting for pickup"), "{text}");

        let unmapped = MidiMonitorEvent {
            number: 9,
            source: "ch2:cc7".into(),
            value: 0,
            target: None,
            before: None,
            after: None,
            waiting: false,
        };
        let mut out = Vec::new();
        MonitorLine(&unmapped).render(&mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("not mapped"), "{text}");
        assert!(!text.contains("not mapped  not mapped"), "{text}");
        assert!(text.contains("new -"), "{text}");
    }

    #[test]
    fn monitor_grammar_takes_optional_positive_seconds() {
        assert!(matches!(
            parse("monitor").unwrap(),
            MidiCommand::Monitor { seconds: None }
        ));
        assert!(matches!(
            parse("monitor --seconds 5").unwrap(),
            MidiCommand::Monitor { seconds: Some(5) }
        ));
        assert!(parse("monitor --seconds 0").is_err());
    }
}
