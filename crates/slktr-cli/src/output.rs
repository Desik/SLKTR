//! The only place that writes to stdout and stderr.

use crate::error::{CliError, CliResult};
use crate::report::{
    AnalyzeReport, CrateList, CrateReport, Reload, ScanReport, SearchReport, SmartCrateList,
    SmartCrateReport, TagReport, TrackInfo,
};
use serde::Serialize;
use slktr_core::smart_crate::{MatchMode, SmartCrateRule, TextMatchOp};
use slktr_core::track_meta::MusicalKey;
use slktr_ipc::protocol::{
    AppStatusResult, ConsoleKind, DeckId, DeckSource, DeckStatusResult, LayoutKind, PingResult,
    ReloadResult,
};
use std::fmt::Write as _;
use std::io::{self, Write};
use std::sync::OnceLock;

const TITLE_WIDTH: usize = 40;
const NAME_WIDTH: usize = 24;
const TAG_WIDTH: usize = 16;

/// Human-readable form of a result.
pub trait Render {
    fn render(&self, out: &mut dyn Write) -> io::Result<()>;
}

/// The answer to a command the app only acknowledges.
#[derive(Debug, Serialize)]
pub struct Accepted {
    pub ok: bool,
    #[serde(skip)]
    pub message: String,
}

#[derive(Clone, Copy, Debug)]
pub struct Output {
    pub json: bool,
}

impl Output {
    /// Prints a command's result to stdout. A closed pipe (`| head`) is not an error.
    pub fn emit<T: Serialize + Render>(&self, result: &T) -> CliResult {
        let mut bytes = Vec::new();
        let rendered = if self.json {
            serde_json::to_string(result)
                .map_err(io::Error::from)
                .and_then(|json| writeln!(bytes, "{}", escape_c1(&json)))
        } else {
            result.render(&mut bytes)
        };
        rendered
            .and_then(|()| write_stdout(&bytes))
            .map_err(|error| CliError::Failed(format!("cannot write the result: {error}")))
    }

    /// A progress line or warning on stderr; silent with `--json`.
    pub fn note(&self, message: &str) {
        if !self.json {
            write_stderr(&printable(&redact(message)));
        }
    }

    pub fn error(&self, error: &CliError) {
        let message = printable(&redact(&error.message()));
        if !self.json {
            write_stderr(&format!("error: {message}"));
            return;
        }
        #[derive(Serialize)]
        struct Body<'a> {
            kind: &'a str,
            message: &'a str,
            exit_code: u8,
            #[serde(skip_serializing_if = "Option::is_none")]
            rpc_code: Option<i32>,
        }
        #[derive(Serialize)]
        struct Envelope<'a> {
            error: Body<'a>,
        }
        let envelope = Envelope {
            error: Body {
                kind: error.kind(),
                message: &message,
                exit_code: error.exit_code(),
                rpc_code: error.rpc_code(),
            },
        };
        // Strings and integers only: encoding cannot fail.
        if let Ok(json) = serde_json::to_string(&envelope) {
            write_stderr(&escape_c1(&json));
        }
    }
}

// ── Raw streams ───────────────────────────────────────────────────────────────────────────

/// `--help` and `--version` text.
pub fn help(text: &str) -> io::Result<()> {
    write_stdout(printable(&redact(text)).as_bytes())
}

/// Text that already says what it is, such as clap's usage errors.
pub fn diagnostic(text: &str) {
    write_stderr(printable(&redact(text)).trim_end());
}

fn write_stdout(bytes: &[u8]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    match stdout.write_all(bytes).and_then(|()| stdout.flush()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        outcome => outcome,
    }
}

/// There is nowhere left to report a failure to.
fn write_stderr(line: &str) {
    let _ = io::stderr()
        .lock()
        .write_all(format!("{line}\n").as_bytes());
}

// ── Secrets and hostile text ──────────────────────────────────────────────────────────────

static SECRETS: OnceLock<Vec<String>> = OnceLock::new();

/// Registers the values that must never be printed. Call once, before anything is written.
pub fn protect(secrets: Vec<String>) {
    let _ = SECRETS.set(needles(secrets));
}

pub fn redact(text: &str) -> String {
    redact_all(text, SECRETS.get().map_or(&[], Vec::as_slice))
}

/// Every form a secret can take in a message, longest first.
fn needles(secrets: Vec<String>) -> Vec<String> {
    let mut needles = Vec::new();
    for secret in secrets {
        for form in [secret.as_str(), secret.trim()] {
            if form.trim().is_empty() {
                continue;
            }
            // Errors that quote with `{:?}` escape the value.
            let quoted = format!("{form:?}");
            needles.push(quoted[1..quoted.len() - 1].to_owned());
            needles.push(form.to_owned());
            // clap quotes only the part before `=` of something that looks like a flag.
            if let Some((name, _)) = form.split_once('=')
                && name.starts_with('-')
                && name.len() > 2
            {
                needles.push(name.to_owned());
            }
        }
    }
    needles.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    needles.dedup();
    needles
}

/// One pass, so a short secret cannot match inside the replacement.
fn redact_all(text: &str, needles: &[String]) -> String {
    let mut redacted = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(next) = rest.chars().next() {
        match needles.iter().find(|n| rest.starts_with(n.as_str())) {
            Some(needle) => {
                redacted.push_str("<redacted>");
                rest = &rest[needle.len()..];
            }
            None => {
                redacted.push(next);
                rest = &rest[next.len_utf8()..];
            }
        }
    }
    redacted
}

/// Characters that drive a terminal or reorder the text around them.
fn hostile(c: char) -> bool {
    c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// A single line that is safe to print.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => ' ',
            c if hostile(c) => '\u{FFFD}',
            c => c,
        })
        .collect()
}

/// Like [`clean`] for messages, which keep their line breaks.
fn printable(text: &str) -> String {
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| clean(line.trim_end_matches('\r')))
        .collect();
    lines.join("\n")
}

/// serde escapes C0 controls; DEL and C1 (such as the one-byte CSI) only occur inside strings.
fn escape_c1(json: &str) -> String {
    let mut escaped = String::with_capacity(json.len());
    for c in json.chars() {
        if matches!(c, '\u{7F}'..='\u{9F}') {
            let _ = write!(escaped, "\\u{:04x}", u32::from(c));
        } else {
            escaped.push(c);
        }
    }
    escaped
}

// ── Layout ────────────────────────────────────────────────────────────────────────────────

/// Terminal columns, approximately: enough for CJK, emoji and combining marks.
fn char_width(c: char) -> usize {
    match u32::from(c) {
        0x0300..=0x036F
        | 0x1AB0..=0x1AFF
        | 0x1DC0..=0x1DFF
        | 0x200B..=0x200F
        | 0x20D0..=0x20FF
        | 0x3099..=0x309A
        | 0xFE00..=0xFE0F
        | 0xFE20..=0xFE2F => 0,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x3098
        | 0x309B..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

fn width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

fn truncate(text: String, max: usize) -> String {
    if width(&text) <= max {
        return text;
    }
    let mut used = 1;
    let mut short: String = text
        .chars()
        .take_while(|&c| {
            used += char_width(c);
            used <= max
        })
        .collect();
    short.push('…');
    short
}

#[derive(Clone, Copy)]
struct Column {
    header: &'static str,
    /// `None` is never truncated, for values users copy into other commands.
    max: Option<usize>,
    right: bool,
}

const fn left(header: &'static str, max: usize) -> Column {
    Column {
        header,
        max: Some(max),
        right: false,
    }
}

const fn right(header: &'static str) -> Column {
    Column {
        header,
        max: None,
        right: true,
    }
}

const fn whole(header: &'static str) -> Column {
    Column {
        header,
        max: None,
        right: false,
    }
}

/// A header and one line per row; nothing at all without rows.
fn table(out: &mut dyn Write, columns: &[Column], rows: Vec<Vec<String>>) -> io::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let header = columns.iter().map(|c| c.header.to_owned()).collect();
    let rows: Vec<Vec<String>> = std::iter::once(header)
        .chain(rows.into_iter().map(|row| {
            row.into_iter()
                .zip(columns)
                .map(|(cell, column)| match column.max {
                    Some(max) => truncate(clean(&cell), max),
                    None => clean(&cell),
                })
                .collect()
        }))
        .collect();
    let widths: Vec<usize> = (0..columns.len())
        .map(|i| rows.iter().map(|row| width(&row[i])).max().unwrap_or(0))
        .collect();
    for row in &rows {
        let mut line = String::new();
        for ((cell, column), wide) in row.iter().zip(columns).zip(&widths) {
            let pad = " ".repeat(wide.saturating_sub(width(cell)));
            if !line.is_empty() {
                line.push_str("  ");
            }
            if column.right {
                line.push_str(&pad);
                line.push_str(cell);
            } else {
                line.push_str(cell);
                line.push_str(&pad);
            }
        }
        writeln!(out, "{}", line.trim_end())?;
    }
    Ok(())
}

/// `label  value` lines.
fn record(out: &mut dyn Write, indent: &str, fields: &[(&str, String)]) -> io::Result<()> {
    let labels = fields
        .iter()
        .map(|(label, _)| label.len())
        .max()
        .unwrap_or(0);
    for (label, value) in fields {
        writeln!(out, "{indent}{label:labels$}  {}", clean(value))?;
    }
    Ok(())
}

fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

fn shown(shown: usize, total: usize) -> String {
    if shown < total {
        format!("showing {shown} of {}", count(total, "track"))
    } else {
        count(total, "track")
    }
}

// ── Values ────────────────────────────────────────────────────────────────────────────────

fn or_dash(value: Option<&str>) -> String {
    value
        .filter(|value| !value.trim().is_empty())
        .unwrap_or("-")
        .to_owned()
}

/// `m:ss`, or `h:mm:ss` from an hour on; `tenths` adds `.d`.
fn time(seconds: f64, tenths: bool) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "-".into();
    }
    // Rounded once, so 59.96 becomes 1:00.0 and never 0:60.0.
    let scale: u64 = if tenths { 10 } else { 1 };
    let units = (seconds * scale as f64).round() as u64;
    let whole = units / scale;
    let (hours, minutes, secs) = (whole / 3600, whole / 60 % 60, whole % 60);
    let mut text = if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    };
    if tenths {
        let _ = write!(text, ".{}", units % scale);
    }
    text
}

fn duration(seconds: Option<f64>) -> String {
    seconds.map_or_else(|| "-".into(), |seconds| time(seconds, false))
}

fn tempo(bpm: Option<f64>) -> String {
    bpm.filter(|bpm| bpm.is_finite())
        .map_or_else(|| "-".into(), |bpm| format!("{bpm:.1}"))
}

fn key_label(key: Option<&str>, camelot: Option<&str>) -> String {
    match (key, camelot) {
        (Some(key), Some(camelot)) => format!("{key} ({camelot})"),
        (Some(key), None) => match MusicalKey::parse(key) {
            Some(parsed) => format!("{key} ({})", parsed.camelot()),
            None => key.to_owned(),
        },
        (None, camelot) => or_dash(camelot),
    }
}

fn deck_name(deck: DeckId) -> &'static str {
    match deck {
        DeckId::A => "A",
        DeckId::B => "B",
    }
}

fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.into()
}

// ── Library reports ───────────────────────────────────────────────────────────────────────

/// Genre, riddim and tags appear only when some track has them.
fn tracks(out: &mut dyn Write, tracks: &[TrackInfo]) -> io::Result<()> {
    let genre = tracks.iter().any(|t| t.genre.is_some());
    let riddim = tracks.iter().any(|t| t.riddim.is_some());
    let tags = tracks.iter().any(|t| !t.tags.is_empty());
    let mut columns = vec![
        left("TITLE", TITLE_WIDTH),
        left("ARTIST", NAME_WIDTH),
        right("BPM"),
        whole("KEY"),
        right("TIME"),
    ];
    for (present, header) in [(genre, "GENRE"), (riddim, "RIDDIM"), (tags, "TAGS")] {
        if present {
            columns.push(left(header, TAG_WIDTH));
        }
    }
    columns.push(whole("PATH KEY"));
    let rows = tracks
        .iter()
        .map(|t| {
            let mut row = vec![
                t.title.clone(),
                or_dash(t.artist.as_deref()),
                tempo(t.bpm),
                key_label(t.key.as_deref(), t.camelot.as_deref()),
                duration(t.duration_seconds),
            ];
            if genre {
                row.push(or_dash(t.genre.as_deref()));
            }
            if riddim {
                row.push(or_dash(t.riddim.as_deref()));
            }
            if tags {
                row.push(or_dash(Some(&t.tags.join(", "))));
            }
            row.push(t.path_key.clone());
            row
        })
        .collect();
    table(out, &columns, rows)
}

/// Failures are already on stderr, so only success is worth a line.
fn reload_line(out: &mut dyn Write, reload: &Reload) -> io::Result<()> {
    if reload.reloaded {
        writeln!(out, "SLKTR reloaded its library")?;
    }
    Ok(())
}

impl Render for ScanReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        record(
            out,
            "",
            &[
                ("found", self.found.to_string()),
                ("added", self.added.to_string()),
                ("skipped", self.skipped.to_string()),
            ],
        )?;
        if self.truncated {
            writeln!(
                out,
                "incomplete: a folder was too large or deep to scan fully"
            )?;
        }
        reload_line(out, &self.reload)
    }
}

impl Render for AnalyzeReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        tracks(out, &self.analyzed)?;
        let failed = self
            .failed
            .iter()
            .map(|f| vec![f.error.clone(), f.path.clone()])
            .collect();
        table(out, &[whole("FAILED"), whole("PATH")], failed)?;
        write!(out, "{} analyzed", self.analyzed.len())?;
        if !self.failed.is_empty() {
            write!(out, ", {} failed", self.failed.len())?;
        }
        if self.remaining > 0 {
            write!(out, ", {} left out by --limit", self.remaining)?;
        }
        writeln!(out)?;
        reload_line(out, &self.reload)
    }
}

impl Render for SearchReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        tracks(out, &self.tracks)?;
        writeln!(out, "{}", shown(self.tracks.len(), self.total))
    }
}

impl Render for TagReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let t = &self.track;
        record(
            out,
            "",
            &[
                ("title", truncate(clean(&t.title), 100)),
                ("artist", or_dash(t.artist.as_deref())),
                ("genre", or_dash(t.genre.as_deref())),
                ("riddim", or_dash(t.riddim.as_deref())),
                ("tags", or_dash(Some(&t.tags.join(", ")))),
                ("bpm", tempo(t.bpm)),
                ("key", key_label(t.key.as_deref(), t.camelot.as_deref())),
                ("time", duration(t.duration_seconds)),
                ("path key", t.path_key.clone()),
                ("changed", if self.changed { "yes" } else { "no" }.into()),
            ],
        )?;
        reload_line(out, &self.reload)
    }
}

impl Render for CrateList {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let rows = self
            .crates
            .iter()
            .map(|c| vec![c.number.to_string(), c.name.clone(), c.tracks.to_string()])
            .collect();
        table(
            out,
            &[right("#"), left("NAME", TITLE_WIDTH), right("TRACKS")],
            rows,
        )?;
        writeln!(out, "{}", count(self.crates.len(), "crate"))
    }
}

impl Render for CrateReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        record(out, "", &[("crate", self.name.clone())])?;
        tracks(out, &self.tracks)?;
        writeln!(out, "{}", count(self.tracks.len(), "track"))
    }
}

fn rule(rule: &SmartCrateRule) -> String {
    let op = |op: &TextMatchOp| match op {
        TextMatchOp::Contains => "contains",
        TextMatchOp::Equals => "is",
        TextMatchOp::NotContains => "does not contain",
        TextMatchOp::NotEquals => "is not",
    };
    match rule {
        SmartCrateRule::Bpm {
            min,
            max,
            half_double,
        } => {
            let range = match (min, max) {
                (Some(min), Some(max)) => format!("bpm {min}-{max}"),
                (Some(min), None) => format!("bpm >= {min}"),
                (None, Some(max)) => format!("bpm <= {max}"),
                (None, None) => "any bpm".into(),
            };
            if *half_double {
                range + " (or half/double)"
            } else {
                range
            }
        }
        SmartCrateRule::Key { key, harmonic } => {
            let mixes = if *harmonic { " (or mixable)" } else { "" };
            format!("key {key}{mixes}")
        }
        SmartCrateRule::Genre { op: o, value } => format!("genre {} {value}", op(o)),
        SmartCrateRule::RiddimTag { op: o, value } => format!("riddim/tag {} {value}", op(o)),
    }
}

impl Render for SmartCrateList {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let rows = self
            .smart_crates
            .iter()
            .map(|c| {
                let joiner = match c.match_mode {
                    MatchMode::All => " and ",
                    MatchMode::Any => " or ",
                };
                let rules: Vec<String> = c.rules.iter().map(rule).collect();
                vec![
                    c.name.clone(),
                    c.tracks.to_string(),
                    or_dash(Some(&rules.join(joiner))),
                    c.id.clone(),
                ]
            })
            .collect();
        table(
            out,
            &[
                left("NAME", TITLE_WIDTH),
                right("TRACKS"),
                left("RULES", 60),
                whole("ID"),
            ],
            rows,
        )?;
        writeln!(out, "{}", count(self.smart_crates.len(), "smart crate"))
    }
}

impl Render for SmartCrateReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        record(
            out,
            "",
            &[("smart crate", self.name.clone()), ("id", self.id.clone())],
        )?;
        tracks(out, &self.tracks)?;
        writeln!(out, "{}", shown(self.tracks.len(), self.total))
    }
}

// ── Live results ──────────────────────────────────────────────────────────────────────────

impl Render for Accepted {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "{}", clean(&self.message))
    }
}

impl Render for PingResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        record(
            out,
            "",
            &[
                ("version", self.version.clone()),
                ("pid", self.pid.to_string()),
            ],
        )
    }
}

impl Render for ReloadResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "SLKTR reloaded its library")?;
        record(
            out,
            "",
            &[
                ("tracks", self.tracks.to_string()),
                ("crates", self.crates.to_string()),
                ("smart crates", self.smart_crates.to_string()),
            ],
        )
    }
}

fn deck_fields(deck: &DeckStatusResult) -> Vec<(&'static str, String)> {
    let empty = deck.path_key.is_none() && deck.title.is_none();
    let state = if deck.loading {
        "loading (details are of the previous track)"
    } else if deck.source == DeckSource::Live {
        "live input"
    } else if deck.is_playing {
        "playing"
    } else if empty {
        "empty"
    } else {
        "paused"
    };
    let position = if deck.duration_seconds > 0.0 {
        format!(
            "{} / {}",
            time(deck.playhead_seconds, true),
            time(deck.duration_seconds, false)
        )
    } else {
        "-".into()
    };
    let rate = f64::from(deck.playback_rate);
    let speed = if rate.is_finite() {
        format!("{:+.1}%", (rate - 1.0) * 100.0)
    } else {
        "-".into()
    };
    let mut bpm = tempo(deck.bpm);
    if let Some(original) = deck.bpm {
        let heard = tempo(Some(original * rate));
        if heard != bpm {
            let _ = write!(bpm, " (playing at {heard})");
        }
    }
    let looping = match (deck.loop_active, deck.loop_beats) {
        (false, _) => "off".into(),
        (true, Some(beats)) => format!("{} beats", (beats * 100.0).round() / 100.0),
        (true, None) => "on".into(),
    };
    let title = truncate(clean(&or_dash(deck.title.as_deref())), 100);
    vec![
        ("state", state.into()),
        ("title", title),
        ("artist", or_dash(deck.artist.as_deref())),
        ("time", position),
        ("bpm", bpm),
        ("speed", speed),
        ("key", key_label(deck.key.as_deref(), None)),
        ("loop", looping),
        ("sync", on_off(deck.sync)),
        ("master", on_off(deck.master)),
        ("quantize", on_off(deck.quantize)),
        ("path key", or_dash(deck.path_key.as_deref())),
    ]
}

impl Render for DeckStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "Deck {}", deck_name(self.deck))?;
        record(out, "  ", &deck_fields(self))
    }
}

impl Render for AppStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let console = match self.mode.console {
            ConsoleKind::Selector => "selector",
            ConsoleKind::Dj => "DJ",
        };
        let layout = match self.mode.layout {
            LayoutKind::SingleDeck => "single deck",
            LayoutKind::DualDeck => "dual deck",
        };
        let audio = if self.audio_running {
            "running"
        } else {
            "stopped"
        };
        // -1 is fully A, +1 fully B.
        let fader = (self.crossfader * 100.0).round();
        let crossfader = if fader == 0.0 {
            "center".into()
        } else {
            let side = if fader < 0.0 { "A" } else { "B" };
            format!("{}% toward {side}", fader.abs())
        };
        record(
            out,
            "",
            &[
                ("version", self.version.clone()),
                ("pid", self.pid.to_string()),
                ("mode", format!("{console}, {layout}")),
                ("audio", audio.into()),
                (
                    "master deck",
                    self.master_deck.map_or("-", deck_name).into(),
                ),
                ("crossfader", crossfader),
            ],
        )?;
        for deck in [&self.deck_a, &self.deck_b] {
            writeln!(out)?;
            deck.render(out)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_and_control_characters_are_removed() {
        let secrets = needles(vec![r" se\cret ".into(), "--a=b".into()]);
        let message = r#"'se\cret' "se\\cret" unexpected '--a' --a=b"#;
        assert_eq!(
            redact_all(message, &secrets),
            r#"'<redacted>' "<redacted>" unexpected '<redacted>' <redacted>"#
        );
        assert_eq!(redact_all("a b", &needles(vec![" ".into()])), "a b");

        assert_eq!(
            clean("a\u{1b}[2J\u{9b}\u{202e}\r\nb"),
            "a\u{fffd}[2J\u{fffd}\u{fffd}  b"
        );
        assert_eq!(escape_c1("\"\u{9b}é\""), r#""\u009bé""#);
    }
}
