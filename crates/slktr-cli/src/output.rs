//! The only place that writes to stdout and stderr.

use crate::error::{CliError, CliResult};
use serde::Serialize;
use slktr_core::ops::care::{BackupList, BackupReport, HealthReport, RestoreReport};
use slktr_core::ops::report::{
    AnalyzeReport, CrateList, CrateReport, ScanReport, SearchReport, SmartCrateList,
    SmartCrateReport, TagReport, TrackInfo,
};
use slktr_core::ops::transfer::{ExportReport, ImportReport};
use slktr_core::ops::usb::{DriveInfo, UsbExportReport};
use slktr_core::smart_crate::{MatchMode, SmartCrateRule, TextMatchOp};
use slktr_core::track_meta::MusicalKey;
use slktr_ipc::Redactor;
use slktr_ipc::protocol::{
    AppSettingsResult, AppStatusResult, AudioDevicesResult, AudioStatusResult, ConsoleKind, DeckId,
    DeckSource, DeckStatusResult, DvsCalibrateResult, DvsCalibrationState, DvsDeckStatus,
    DvsLockState, DvsMode, DvsSignalLossPolicy, DvsStatusResult, DvsTelemetryResult,
    DvsTimecodeFormat, EchoDivision, EchoTimeMode, FxStatusResult, HotplugState, IsolatorMode,
    LayoutKind, Locale, MicCaptureKind, MicStatusResult, PingResult, RecordMarkerResult,
    RecordState, RecordStatusResult, ReloadResult, ReverbKind, TooltipMode, UpdateStatusResult,
};
use std::fmt::Write as _;
use std::io::{self, Write};
use std::sync::OnceLock;

/// Whether the running app picked up a library change.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Reload {
    /// False when SLKTR is not running, `--no-reload` was given, nothing changed or it failed.
    pub reloaded: bool,
    /// Only for failures other than SLKTR not running. The library change itself is saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reload_error: Option<String>,
}

/// The report of a command that writes to the library.
#[derive(Debug, Serialize)]
pub struct Written<T> {
    #[serde(flatten)]
    pub report: T,
    #[serde(flatten)]
    pub reload: Reload,
}

impl<T: Render> Render for Written<T> {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        self.report.render(out)?;
        // Failures are already on stderr, so only success is worth a line.
        if self.reload.reloaded {
            writeln!(out, "SLKTR reloaded its library")?;
        }
        Ok(())
    }
}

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
        self.stream(result).map(drop)
    }

    /// Like [`Self::emit`], for one of many results. False once nobody reads stdout any more.
    pub fn stream<T: Serialize + Render>(&self, result: &T) -> CliResult<bool> {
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
    write_stdout(printable(&redact(text)).as_bytes()).map(drop)
}

/// Text that already says what it is, such as clap's usage errors.
pub fn diagnostic(text: &str) {
    write_stderr(printable(&redact(text)).trim_end());
}

/// A plain message from the guided test, printed as it is.
pub fn friendly(message: &str) -> io::Result<()> {
    write_stdout(printable(&redact(message)).as_bytes()).map(drop)
}

/// False when the reader has closed the pipe.
fn write_stdout(bytes: &[u8]) -> io::Result<bool> {
    let mut stdout = io::stdout().lock();
    match stdout.write_all(bytes).and_then(|()| stdout.flush()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        outcome => outcome.map(|()| true),
    }
}

/// There is nowhere left to report a failure to.
fn write_stderr(line: &str) {
    let _ = io::stderr()
        .lock()
        .write_all(format!("{line}\n").as_bytes());
}

// ── Secrets and hostile text ──────────────────────────────────────────────────────────────

static SECRETS: OnceLock<Redactor> = OnceLock::new();

/// Registers what must never be printed. Call once, before anything is written.
pub fn protect(secrets: Redactor) {
    let _ = SECRETS.set(secrets);
}

pub fn redact(text: &str) -> String {
    SECRETS
        .get()
        .map_or_else(|| text.to_owned(), |secrets| secrets.apply(text))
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
        Ok(())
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
        Ok(())
    }
}

fn done(applied: bool) -> String {
    if applied { "yes" } else { "no, dry run" }.into()
}

/// `label  value` lines without the ones that say zero.
fn counts(out: &mut dyn Write, fields: &[(&str, usize)]) -> io::Result<()> {
    let fields: Vec<_> = fields
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(label, count)| (*label, count.to_string()))
        .collect();
    record(out, "", &fields)
}

fn lines(out: &mut dyn Write, title: &str, lines: &[String]) -> io::Result<()> {
    if !lines.is_empty() {
        writeln!(out, "{title}")?;
    }
    for line in lines {
        writeln!(out, "  {}", clean(line))?;
    }
    Ok(())
}

impl Render for HealthReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let problems = [
            ("missing files", &self.missing),
            ("empty files", &self.empty),
            ("unreadable files", &self.unreadable),
        ];
        let mut fields = vec![("checked", self.tracks_checked.to_string())];
        fields.extend(problems.map(|(name, problem)| (name, problem.count.to_string())));
        fields.extend([
            ("broken entries", self.broken_references.to_string()),
            ("damaged artwork", self.damaged_artwork.to_string()),
            ("duplicate groups", self.duplicate_groups.to_string()),
        ]);
        record(out, "", &fields)?;
        for (name, problem) in problems {
            lines(out, name, &problem.paths)?;
        }
        Ok(())
    }
}

impl Render for BackupReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        record(
            out,
            "",
            &[
                ("saved", done(self.applied)),
                ("tracks", self.tracks.to_string()),
                ("path", self.path.clone()),
            ],
        )
    }
}

impl Render for BackupList {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let rows = self
            .backups
            .iter()
            .map(|b| {
                let kind = if b.automatic { "automatic" } else { "yours" };
                vec![b.made_at.clone(), kind.into(), b.path.clone()]
            })
            .collect();
        table(out, &[whole("MADE"), whole("KIND"), whole("PATH")], rows)?;
        writeln!(out, "{}", count(self.backups.len(), "backup"))
    }
}

impl Render for RestoreReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        record(
            out,
            "",
            &[
                ("restored", done(self.applied)),
                ("made", or_dash(self.made_at.as_deref())),
                ("tracks", self.tracks.to_string()),
                ("folders", self.folders.to_string()),
                ("settings", if self.settings { "yes" } else { "no" }.into()),
                ("replaces tracks", self.replaces_tracks.to_string()),
                ("backup before", or_dash(self.backup.as_deref())),
            ],
        )
    }
}

impl Render for ImportReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        record(
            out,
            "",
            &[
                ("imported", done(self.applied)),
                ("source", self.source.clone()),
                ("format", self.format.into()),
                ("mode", self.mode.into()),
                ("new", self.added.to_string()),
                ("updated", self.updated.to_string()),
                ("no changes", self.unchanged.to_string()),
            ],
        )?;
        counts(
            out,
            &[
                ("keep your own edits", self.kept_details),
                ("duplicates", self.duplicates),
                ("missing files", self.missing),
                ("not supported", self.unsupported),
                ("not opened", self.not_opened),
                ("new playlists", self.playlists_added),
                ("changed playlists", self.playlists_changed),
            ],
        )?;
        if self.removals > 0 {
            writeln!(
                out,
                "removes {}, {} playlist entries and {}; confirm with --accept-removals {}{}",
                count(self.removed_tracks, "track"),
                self.removed_entries,
                count(self.removed_playlists, "playlist"),
                self.removals,
                if self.large_removal {
                    " --accept-large-removal"
                } else {
                    ""
                }
            )?;
            lines(out, "tracks to remove", &self.removes)?;
        }
        if let Some(reason) = self.nothing_removed_because {
            writeln!(out, "Mirror is not available: {reason}")?;
        }
        lines(out, "network computers", &self.network)?;
        lines(out, "notes", &self.notes)?;
        if let Some(backup) = &self.backup {
            record(out, "", &[("backup before", backup.clone())])?;
        }
        Ok(())
    }
}

impl Render for ExportReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        record(
            out,
            "",
            &[
                ("exported", done(self.applied)),
                ("format", self.format.into()),
                ("path", self.path.clone()),
                ("tracks", self.tracks.to_string()),
                ("playlists", self.playlists.to_string()),
            ],
        )?;
        let replaces = if self.applied {
            "replaced"
        } else {
            "exist already; replace with --replace"
        };
        lines(out, replaces, &self.replaces)?;
        if let Some(copies) = &self.copies {
            record(out, "", &[("copies of old crates", copies.clone())])?;
        }
        if let Some(cues) = &self.cues {
            if self.applied {
                counts(
                    out,
                    &[
                        ("files with new cues", cues.written),
                        ("already up to date", cues.up_to_date),
                        ("not reached", cues.remaining),
                    ],
                )?;
            } else {
                writeln!(
                    out,
                    "changes {}, no undo; confirm with --accept-file-changes {}",
                    count(cues.files, "music file"),
                    cues.files
                )?;
            }
            let left: Vec<_> = cues
                .unsupported
                .iter()
                .map(|(kind, files)| format!("{files} {kind}"))
                .chain((cues.missing > 0).then(|| format!("{} missing", cues.missing)))
                .collect();
            lines(out, "left alone", &left)?;
            let failed = cues
                .not_changed
                .iter()
                .map(|file| vec![file.reason.clone(), file.path.clone()])
                .collect();
            table(out, &[whole("NOT CHANGED"), whole("PATH")], failed)?;
        }
        lines(out, "left out", &self.left_out)
    }
}

/// The USB drives for `usb export --list-drives`.
#[derive(Debug, Serialize)]
pub struct Drives {
    pub drives: Vec<DriveInfo>,
}

impl Render for Drives {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        if self.drives.is_empty() {
            return writeln!(out, "No USB drives found");
        }
        let rows = self
            .drives
            .iter()
            .map(|drive| {
                vec![
                    drive.root.clone(),
                    if drive.label.is_empty() {
                        "-".into()
                    } else {
                        drive.label.clone()
                    },
                    drive.format.clone(),
                    format!("{} free", size(drive.free)),
                    size(drive.size),
                    if drive.removable {
                        "removable".into()
                    } else {
                        "fixed".into()
                    },
                ]
            })
            .collect();
        table(
            out,
            &[
                whole("DRIVE"),
                left("LABEL", NAME_WIDTH),
                whole("FORMAT"),
                right("FREE"),
                right("SIZE"),
                whole("KIND"),
            ],
            rows,
        )?;
        writeln!(out, "{}", count(self.drives.len(), "drive"))
    }
}

impl Render for UsbExportReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let drive = &self.drive;
        let label = if drive.label.is_empty() {
            String::new()
        } else {
            format!(" ({})", drive.label)
        };
        let exported = if !self.applied {
            "no, dry run".to_owned()
        } else if self.stopped.is_some() {
            "no (stopped before the end)".to_owned()
        } else {
            "yes".to_owned()
        };
        record(
            out,
            "",
            &[
                ("exported", exported),
                (
                    "drive",
                    format!(
                        "{}{label}, {}, {} free of {}",
                        drive.root,
                        drive.format,
                        size(drive.free),
                        size(drive.size)
                    ),
                ),
                (
                    "needed",
                    format!(
                        "{} ({})",
                        size(self.needed),
                        if self.fits {
                            "fits"
                        } else {
                            "not enough free space"
                        }
                    ),
                ),
            ],
        )?;
        if self.has_pioneer {
            writeln!(
                out,
                "The drive has a PIONEER folder; SLKTR does not touch it"
            )?;
        }
        if self.earlier > 0 {
            writeln!(
                out,
                "{} from earlier exports stay on the drive",
                count(self.earlier, "track")
            )?;
        }
        let track_counts = &self.counts;
        counts(
            out,
            &[
                ("new", track_counts.new),
                ("update", track_counts.update),
                ("unchanged", track_counts.unchanged),
                ("changed on drive", track_counts.changed_on_drive),
                ("missing", track_counts.skipped_missing),
                ("too large", track_counts.skipped_too_large),
                ("renamed", track_counts.renamed),
            ],
        )?;
        if !self.changed_lists.is_empty() {
            if self.applied {
                let kept = |path: &String| {
                    let lower = path.to_lowercase();
                    self.kept_lists
                        .iter()
                        .any(|list| list.to_lowercase() == lower)
                };
                if !self.replaced_lists.is_empty() {
                    lines(
                        out,
                        "replaced lists (copies saved on the computer)",
                        &self.replaced_lists,
                    )?;
                }
                let stayed: Vec<String> = self
                    .changed_lists
                    .iter()
                    .filter(|path| kept(path))
                    .cloned()
                    .collect();
                lines(
                    out,
                    "kept lists another program changed (replace with --replace-lists)",
                    &stayed,
                )?;
            } else {
                lines(
                    out,
                    "changed lists; replaced only with --apply --replace-lists",
                    &self.changed_lists,
                )?;
            }
        }
        if self.applied {
            record(
                out,
                "",
                &[
                    ("copied", self.copied.to_string()),
                    ("unchanged", self.unchanged.to_string()),
                    ("kept", self.kept.to_string()),
                    ("failed", self.failed.len().to_string()),
                    ("not reached", self.remaining.to_string()),
                    ("lists", self.lists.to_string()),
                ],
            )?;
            if let Some(copies) = &self.copies {
                record(out, "", &[("copies of replaced lists", copies.clone())])?;
            }
            let kept_lists: Vec<String> = self
                .kept_lists
                .iter()
                .filter(|path| {
                    let lower = path.to_lowercase();
                    !self
                        .changed_lists
                        .iter()
                        .any(|list| list.to_lowercase() == lower)
                })
                .cloned()
                .collect();
            lines(out, "kept lists that could not be written", &kept_lists)?;
            let failed: Vec<Vec<String>> = self
                .failed
                .iter()
                .map(|track| vec![track.reason.clone(), track.title.clone()])
                .collect();
            table(out, &[whole("NOT COPIED"), whole("TRACK")], failed)?;
            if let Some(stop) = &self.stopped {
                writeln!(out, "stopped: {}", clean(&stop.message))?;
            }
        }
        lines(out, "notes", &self.warnings)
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
        Ok(())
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
    let mut fields = vec![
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
    ];
    if let Some(dvs) = &deck.dvs {
        let mode = dvs_mode(dvs.mode, dvs.effective_mode);
        fields.push(("dvs", format!("{mode}, {}", dvs_lock_label(dvs.lock))));
    }
    if let Some(mixer) = &deck.mixer {
        fields.push(("gain", format!("{:+.1} dB", mixer.gain_db)));
        let volume = if mixer.volume_db <= -59.95 {
            format!("{:.1} dB (silent)", mixer.volume_db)
        } else {
            format!("{:+.1} dB", mixer.volume_db)
        };
        fields.push(("volume", volume));
        if !mixer.bands.is_empty() {
            let bands: Vec<String> = mixer
                .bands
                .iter()
                .map(|band| {
                    let name = clean(&band.name);
                    let mut text = if band.killed {
                        format!("{name} killed")
                    } else {
                        format!("{name} {:+.1} dB", band.playing_db)
                    };
                    if band.killed || (band.stored_db - band.playing_db).abs() > 0.05 {
                        let _ = write!(text, " (stored {:+.1} dB)", band.stored_db);
                    }
                    text
                })
                .collect();
            fields.push(("bands", bands.join(", ")));
        }
        fields.push(("headphone cue", on_off(mixer.headphone_cue)));
        if deck.source == DeckSource::Live {
            let live = &mixer.live;
            let hpf = if live.hpf_hz < 20.0 {
                "off".into()
            } else {
                format!("{:.0} Hz", live.hpf_hz)
            };
            fields.push((
                "live",
                format!(
                    "RIAA {}, HPF {}, width {:.0}%, buffer {:.0} ms",
                    on_off(live.riaa),
                    hpf,
                    live.width_percent,
                    live.buffer_ms
                ),
            ));
        }
    }
    fields
}

impl Render for DeckStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "Deck {}", deck_name(self.deck))?;
        record(out, "  ", &deck_fields(self))
    }
}

impl Render for UpdateStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let update = if self.checking {
            "checking"
        } else if self.update_available {
            "available"
        } else if self.latest_version.is_some() {
            "up to date"
        } else {
            "unknown"
        };
        let text = |value: &Option<String>| value.clone().unwrap_or_else(|| "-".into());
        record(
            out,
            "",
            &[
                ("update", update.into()),
                ("current", self.current_version.clone()),
                ("latest", text(&self.latest_version)),
                ("release page", text(&self.release_url)),
                (
                    "daily check",
                    if self.check_for_updates { "on" } else { "off" }.into(),
                ),
            ],
        )
    }
}

/// Decimal units, as drives are sold and as the app shows them.
fn size(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1.0e6;
    if megabytes < 1_000.0 {
        format!("{megabytes:.0} MB")
    } else {
        format!("{:.1} GB", megabytes / 1_000.0)
    }
}

/// Length, size, kind, counts and lost audio of a recording.
fn take_summary(take: &RecordStatusResult) -> String {
    let mut parts = vec![time(take.seconds, false), size(take.bytes)];
    if take.multitrack {
        parts.push("multitrack".into());
    }
    parts.push(format!(
        "{}, {}",
        count(take.tracks as usize, "track"),
        count(take.markers as usize, "marker")
    ));
    if take.lost_seconds > 0.0 {
        parts.push(format!("{:.1} s lost", take.lost_seconds.max(0.1)));
    }
    parts.join(" · ")
}

fn time_left(minutes: u64) -> String {
    match minutes {
        0 => "less than a minute left".into(),
        1..120 => format!("about {} left", count(minutes as usize, "minute")),
        _ => format!("about {} hours left", minutes / 60),
    }
}

impl Render for RecordStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let left = self.minutes_left.map(time_left);
        match self.state {
            RecordState::Idle => match left {
                Some(left) => writeln!(out, "Not recording · {left}"),
                None => writeln!(out, "Not recording"),
            },
            RecordState::Recording => {
                write!(out, "Recording {}", take_summary(self))?;
                match left {
                    Some(left) => writeln!(out, " · {left}"),
                    None => writeln!(out),
                }
            }
            RecordState::Finishing => writeln!(out, "Finishing {}", take_summary(self)),
            RecordState::Waiting => writeln!(
                out,
                "A recording waits in SLKTR: {}\nExport or delete it there.",
                take_summary(self)
            ),
            RecordState::Saving => writeln!(out, "Saving {}", take_summary(self)),
        }
    }
}

impl Render for RecordMarkerResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Marker {} at {}",
            self.number,
            time(self.seconds, false)
        )
    }
}

fn tooltip_mode_label(mode: TooltipMode) -> &'static str {
    match mode {
        TooltipMode::Detailed => "detailed",
        TooltipMode::Simple => "simple",
        TooltipMode::Off => "off",
    }
}

fn isolator_mode_label(mode: IsolatorMode) -> &'static str {
    match mode {
        IsolatorMode::SoundSystem => "sound_system",
        IsolatorMode::Club => "club",
        IsolatorMode::Standard => "standard",
    }
}

fn locale_label(locale: Locale) -> &'static str {
    match locale {
        Locale::En => "en",
        Locale::Es => "es",
    }
}

impl Render for AppSettingsResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        record(
            out,
            "",
            &[
                ("tooltip mode", tooltip_mode_label(self.tooltip_mode).into()),
                ("language", locale_label(self.locale).into()),
                ("isolator", isolator_mode_label(self.isolator_mode).into()),
            ],
        )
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
        let mut fields = vec![
            ("version", self.version.clone()),
            ("pid", self.pid.to_string()),
            ("mode", format!("{console}, {layout}")),
            ("tooltip mode", tooltip_mode_label(self.tooltip_mode).into()),
            ("language", locale_label(self.locale).into()),
            ("audio", audio.into()),
            (
                "master deck",
                self.master_deck.map_or("-", deck_name).into(),
            ),
            ("crossfader", crossfader),
        ];
        if let Some(recording) = self.recording {
            fields.push(("recording", on_off(recording)));
        }
        if let Some(auto_dj) = self.auto_dj {
            fields.push(("auto dj", on_off(auto_dj)));
        }
        if let Some(enter_deck) = self.enter_deck {
            fields.push(("enter deck", deck_name(enter_deck).into()));
        }
        if let Some(cue_split) = self.cue_split {
            fields.push(("cue split", on_off(cue_split)));
        }
        record(out, "", &fields)?;
        for deck in [&self.deck_a, &self.deck_b] {
            writeln!(out)?;
            deck.render(out)?;
        }
        if let Some(mic) = &self.mic {
            writeln!(out)?;
            writeln!(out, "Mic")?;
            let duck = if mic.talkover_active {
                format!("-{:.1} dB", mic.talkover_duck_db)
            } else {
                "idle".into()
            };
            record(
                out,
                "  ",
                &[
                    ("enabled", on_off(mic.enabled)),
                    ("capture", capture_kind_label(mic.capture_state).into()),
                    ("mute", on_off(mic.mute)),
                    ("ptt", on_off(mic.ptt_active)),
                    (
                        "talkover",
                        format!("{} ({duck})", on_off(mic.talkover_enabled)),
                    ),
                    (
                        "level",
                        format!(
                            "peak {:.0}% / rms {:.0}%",
                            mic.peak_level * 100.0,
                            mic.rms_level * 100.0
                        ),
                    ),
                ],
            )?;
        }
        if let Some(fx) = &self.fx {
            writeln!(out)?;
            writeln!(out, "FX Rack")?;
            record(
                out,
                "  ",
                &[
                    (
                        "echo",
                        format!(
                            "{} (sync {}, ping-pong {})",
                            on_off(fx.echo_enabled),
                            on_off(fx.echo_sync),
                            on_off(fx.echo_ping_pong)
                        ),
                    ),
                    (
                        "reverb",
                        format!(
                            "{} ({})",
                            on_off(fx.reverb_enabled),
                            reverb_kind_label(fx.reverb_kind)
                        ),
                    ),
                    (
                        "return",
                        format!(
                            "{:.0}%, HPF {:.0} Hz, kill {}",
                            fx.return_level * 100.0,
                            fx.return_hpf_hz,
                            on_off(fx.return_kill)
                        ),
                    ),
                ],
            )?;
        }
        if let Some(update) = &self.update
            && update.update_available
            && let Some(latest) = &update.latest_version
        {
            writeln!(out)?;
            record(
                out,
                "",
                &[(
                    "update",
                    match &update.release_url {
                        Some(url) => format!("{latest} available ({url})"),
                        None => format!("{latest} available"),
                    },
                )],
            )?;
        }
        Ok(())
    }
}

fn capture_kind_label(kind: MicCaptureKind) -> &'static str {
    match kind {
        MicCaptureKind::Off => "off",
        MicCaptureKind::Open => "open",
        MicCaptureKind::NoDevice => "no device",
        MicCaptureKind::Failed => "failed",
        MicCaptureKind::Lost => "lost",
    }
}

fn echo_division_label(division: EchoDivision) -> &'static str {
    match division {
        EchoDivision::Quarter => "1/4",
        EchoDivision::DottedEighth => "1/8d",
        EchoDivision::Eighth => "1/8",
    }
}

fn echo_time_mode_label(mode: EchoTimeMode) -> &'static str {
    match mode {
        EchoTimeMode::Tape => "tape",
        EchoTimeMode::Clean => "clean",
    }
}

fn reverb_kind_label(kind: ReverbKind) -> &'static str {
    match kind {
        ReverbKind::Spring => "spring",
        ReverbKind::Room => "room",
    }
}

impl Render for MicStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "Mic")?;
        let hpf = if self.hpf_hz < 20.0 {
            "off".into()
        } else {
            format!("{:.0} Hz", self.hpf_hz)
        };
        let talkover = format!(
            "{} (depth {:.1} dB, threshold {:.1} dB, {})",
            on_off(self.talkover_enabled),
            self.talkover_depth_db,
            self.talkover_threshold_db,
            if self.talkover_active {
                format!("ducking -{:.1} dB", self.talkover_duck_db)
            } else {
                "idle".into()
            }
        );
        let mut fields = vec![
            ("enabled", on_off(self.enabled)),
            (
                "device",
                self.device
                    .clone()
                    .unwrap_or_else(|| "system default".into()),
            ),
            ("capture", capture_kind_label(self.capture_state).into()),
            ("gain", format!("{:+.1} dB", self.gain_db)),
            ("hpf", hpf),
            (
                "eq",
                format!(
                    "low {:+.1} dB, high {:+.1} dB",
                    self.eq_low_db, self.eq_high_db
                ),
            ),
            ("mute", on_off(self.mute)),
            ("ptt", on_off(self.ptt_active)),
            ("talkover", talkover),
            (
                "voice",
                format!(
                    "pitch {:+.1} st, filter {:.0}%",
                    self.pitch_st,
                    self.voice_filter * 100.0
                ),
            ),
            (
                "sends",
                format!(
                    "echo {:.0}%, reverb {:.0}%",
                    self.echo_send * 100.0,
                    self.reverb_send * 100.0
                ),
            ),
            (
                "level",
                format!(
                    "peak {:.0}% / rms {:.0}%",
                    self.peak_level * 100.0,
                    self.rms_level * 100.0
                ),
            ),
        ];
        if let Some(error) = &self.capture_error {
            fields.push(("error", error.clone()));
        }
        record(out, "  ", &fields)
    }
}

impl Render for FxStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "Tape Echo")?;
        record(
            out,
            "  ",
            &[
                ("enabled", on_off(self.echo.enabled)),
                (
                    "delay",
                    format!(
                        "{:.0} ms (sync {}, division {})",
                        self.echo.time_ms,
                        on_off(self.echo.sync),
                        echo_division_label(self.echo.division)
                    ),
                ),
                (
                    "time mode",
                    echo_time_mode_label(self.echo.echo_time_mode).into(),
                ),
                ("feedback", format!("{:.0}%", self.echo.feedback * 100.0)),
                ("tone", format!("{:.0}%", self.echo.tone * 100.0)),
                ("filter", format!("{:.0} Hz", self.echo.filter_hz)),
                (
                    "saturation",
                    format!("{:.0}%", self.echo.saturation * 100.0),
                ),
                ("ping-pong", on_off(self.echo.ping_pong)),
                (
                    "echo->reverb",
                    format!("{:.0}%", self.echo.to_reverb_send * 100.0),
                ),
                ("return", format!("{:.0}%", self.echo.return_level * 100.0)),
            ],
        )?;
        writeln!(out)?;
        writeln!(out, "Reverb")?;
        record(
            out,
            "  ",
            &[
                ("enabled", on_off(self.reverb.enabled)),
                ("kind", reverb_kind_label(self.reverb.kind).into()),
                ("decay", format!("{:.0}%", self.reverb.decay * 100.0)),
                ("damping", format!("{:.0}%", self.reverb.damping * 100.0)),
                ("tone", format!("{:.0}%", self.reverb.tone * 100.0)),
                ("pre-delay", format!("{:.0} ms", self.reverb.pre_delay_ms)),
                (
                    "return",
                    format!("{:.0}%", self.reverb.return_level * 100.0),
                ),
            ],
        )?;
        writeln!(out)?;
        writeln!(out, "FX Return")?;
        record(
            out,
            "  ",
            &[
                ("level", format!("{:.0}%", self.master_return.level * 100.0)),
                ("hpf", format!("{:.0} Hz", self.master_return.hpf_hz)),
                ("kill", on_off(self.master_return.kill)),
            ],
        )?;
        writeln!(out)?;
        writeln!(out, "FX Sends")?;
        let pair = |p: slktr_ipc::protocol::FxSendPair| {
            format!(
                "echo {:.0}%, reverb {:.0}%",
                p.echo * 100.0,
                p.reverb * 100.0
            )
        };
        record(
            out,
            "  ",
            &[
                ("deck a", pair(self.sends.deck_a)),
                ("deck b", pair(self.sends.deck_b)),
                ("mic", pair(self.sends.mic)),
                ("siren", pair(self.sends.siren)),
            ],
        )
    }
}

fn hotplug_label(state: HotplugState) -> &'static str {
    match state {
        HotplugState::Ready => "ready",
        HotplugState::Fallback => "fallback (a chosen device is missing)",
        HotplugState::Lost => "lost",
        HotplugState::Recovering => "recovering",
    }
}

impl Render for AudioDevicesResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let rows = self
            .devices
            .iter()
            .map(|d| {
                let rates: Vec<String> = d.sample_rates.iter().map(u32::to_string).collect();
                let limit = |frames: Option<u32>| frames.map_or("?".into(), |n| n.to_string());
                let buffer = match (d.buffer_frames_min, d.buffer_frames_max) {
                    (None, None) => "-".into(),
                    (min, max) => format!("{}-{}", limit(min), limit(max)),
                };
                let default = match (d.default_input, d.default_output) {
                    (true, true) => "in+out",
                    (true, false) => "in",
                    (false, true) => "out",
                    (false, false) => "-",
                };
                vec![
                    d.name.clone(),
                    d.host.clone(),
                    d.input_channels.to_string(),
                    d.output_channels.to_string(),
                    default.into(),
                    or_dash(Some(&rates.join(","))),
                    buffer,
                    d.id.clone(),
                ]
            })
            .collect();
        table(
            out,
            &[
                left("NAME", TITLE_WIDTH),
                left("HOST", TAG_WIDTH),
                right("IN"),
                right("OUT"),
                whole("DEFAULT"),
                left("RATES", TITLE_WIDTH),
                whole("BUFFER"),
                whole("ID"),
            ],
            rows,
        )?;
        writeln!(out, "{}", count(self.devices.len(), "device"))
    }
}

impl Render for AudioStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let yes_no = |on: bool| if on { "yes" } else { "no" }.to_owned();
        let mut fields = vec![
            (
                "audio",
                if self.running { "running" } else { "stopped" }.into(),
            ),
            ("output", or_dash(self.output.as_deref())),
            (
                "sample rate",
                format!(
                    "{} Hz (engine {} Hz)",
                    self.device_sample_rate, self.engine_sample_rate
                ),
            ),
            (
                "buffer",
                self.buffer_frames
                    .map_or("-".into(), |n| format!("{n} frames")),
            ),
            (
                "latency",
                self.output_latency_ms
                    .map_or("-".into(), |ms| format!("{ms:.1} ms")),
            ),
            ("full duplex", yes_no(self.full_duplex)),
            ("booth level", format!("{:+.1} dB", self.booth_gain_db)),
            ("devices", hotplug_label(self.hotplug).into()),
            ("dropouts", self.xruns.to_string()),
        ];
        if let Some(error) = &self.last_error {
            fields.push(("error", error.clone()));
        }
        record(out, "", &fields)?;
        if !self.routes.is_empty() {
            writeln!(out)?;
            let rows = self
                .routes
                .iter()
                .map(|r| {
                    vec![
                        r.bus.clone(),
                        r.pair.clone(),
                        yes_no(r.active),
                        or_dash(r.device.as_deref()),
                    ]
                })
                .collect();
            let columns = [
                whole("OUTPUT"),
                whole("PAIR"),
                whole("ACTIVE"),
                whole("DEVICE"),
            ];
            table(out, &columns, rows)?;
        }
        if !self.inputs.is_empty() {
            writeln!(out)?;
            let rows = self
                .inputs
                .iter()
                .map(|i| {
                    vec![
                        i.slot.clone(),
                        i.pair.clone(),
                        yes_no(i.active),
                        i.mode.clone(),
                        i.sample_rate.map_or("-".into(), |hz| hz.to_string()),
                        or_dash(i.device.as_deref()),
                    ]
                })
                .collect();
            let columns = [
                whole("INPUT"),
                whole("PAIR"),
                whole("ACTIVE"),
                whole("MODE"),
                right("RATE"),
                whole("DEVICE"),
            ];
            table(out, &columns, rows)?;
        }
        Ok(())
    }
}

fn dvs_mode_label(mode: DvsMode) -> &'static str {
    match mode {
        DvsMode::Int => "INT",
        DvsMode::Abs => "ABS",
        DvsMode::Rel => "REL",
        DvsMode::Thru => "THRU",
    }
}

/// The chosen mode, and the one in force when that is another.
fn dvs_mode(mode: DvsMode, effective: DvsMode) -> String {
    if mode == effective {
        dvs_mode_label(mode).into()
    } else {
        format!(
            "{} (now {})",
            dvs_mode_label(mode),
            dvs_mode_label(effective)
        )
    }
}

fn dvs_lock_label(lock: DvsLockState) -> &'static str {
    match lock {
        DvsLockState::Unlocked => "unlocked",
        DvsLockState::Acquiring => "acquiring",
        DvsLockState::Locked => "locked",
    }
}

fn dvs_format_label(format: DvsTimecodeFormat) -> &'static str {
    match format {
        DvsTimecodeFormat::SeratoVinylA => "Serato vinyl side A",
        DvsTimecodeFormat::SeratoVinylB => "Serato vinyl side B",
        DvsTimecodeFormat::SeratoCd => "Serato CD",
        DvsTimecodeFormat::TraktorVinylA => "Traktor vinyl side A",
        DvsTimecodeFormat::TraktorVinylB => "Traktor vinyl side B",
        DvsTimecodeFormat::TraktorMk2 => "Traktor MK2",
        DvsTimecodeFormat::MixvibesVinyl => "MixVibes vinyl",
    }
}

fn dvs_loss_label(policy: DvsSignalLossPolicy) -> &'static str {
    match policy {
        DvsSignalLossPolicy::FallbackInt => "fall back to INT",
        DvsSignalLossPolicy::Hold => "hold",
        DvsSignalLossPolicy::Stop => "stop",
    }
}

fn dvs_calibration_label(state: DvsCalibrationState) -> &'static str {
    match state {
        DvsCalibrationState::Idle => "idle",
        DvsCalibrationState::Measuring => "measuring",
        DvsCalibrationState::Complete => "complete",
        DvsCalibrationState::Failed => "failed",
    }
}

fn percent(ratio: f32) -> String {
    format!("{:.0}%", ratio * 100.0)
}

impl Render for DvsDeckStatus {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "Deck {}", deck_name(self.deck))?;
        record(
            out,
            "  ",
            &[
                ("mode", dvs_mode(self.mode, self.effective_mode)),
                ("lock", dvs_lock_label(self.lock).into()),
                ("signal", percent(self.signal_quality)),
                ("format", dvs_format_label(self.format).into()),
                ("riaa", on_off(self.riaa)),
                ("input gain", format!("{:+.1} dB", self.input_gain_db)),
                ("threshold", format!("{:.1} dB", self.threshold_db)),
                ("lead-in", format!("{:.1} s", self.lead_in_seconds)),
                ("sticker lock", format!("{:.2} s", self.lead_in_offset_secs)),
                ("swap channels", on_off(self.swap_channels)),
                (
                    "signal loss",
                    format!(
                        "{} after {} ms",
                        dvs_loss_label(self.on_signal_loss),
                        self.hold_ms
                    ),
                ),
                ("auto relock", on_off(self.auto_relock)),
                (
                    "calibration",
                    dvs_calibration_label(self.calibration).into(),
                ),
            ],
        )
    }
}

impl Render for DvsStatusResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        self.deck_a.render(out)?;
        writeln!(out)?;
        self.deck_b.render(out)
    }
}

impl Render for DvsCalibrateResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "Deck {}", deck_name(self.deck))?;
        let mut fields = vec![("calibration", dvs_calibration_label(self.state).into())];
        if let Some(gain) = self.recommended_gain_db {
            fields.push(("recommended gain", format!("{gain:+.1} dB")));
        }
        if let Some(threshold) = self.recommended_threshold_db {
            fields.push(("recommended threshold", format!("{threshold:.1} dB")));
        }
        if let Some(error) = self.phase_error_deg {
            fields.push(("phase error", format!("{error:+.1} degrees")));
        }
        if let Some(quality) = self.signal_quality {
            fields.push(("signal", percent(quality)));
        }
        record(out, "  ", &fields)
    }
}

fn timecode(seconds: Option<f64>) -> String {
    seconds.map_or_else(|| "-".into(), |seconds| time(seconds, true))
}

impl Render for DvsTelemetryResult {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "Deck {}", deck_name(self.deck))?;
        let mut fields = vec![
            ("mode", dvs_mode_label(self.effective_mode).into()),
            ("lock", dvs_lock_label(self.lock).into()),
            ("signal", percent(self.signal_quality)),
            (
                "level",
                format!(
                    "left {:.1} dB, right {:.1} dB",
                    self.level_left_db, self.level_right_db
                ),
            ),
            (
                "speed",
                format!(
                    "{:+.2} rpm (rate {:+.3}, pitch {:+.2}%)",
                    self.rpm, self.rate, self.pitch_percent
                ),
            ),
            ("timecode", timecode(self.timecode_seconds)),
            ("raw timecode", timecode(self.raw_timecode_seconds)),
            (
                "phase",
                format!(
                    "{:+.2} rad (error {:+.3})",
                    self.phase_radians, self.phase_error
                ),
            ),
            ("dropped", format!("{} frames", self.dropped_frames)),
            ("relocks", self.relocks.to_string()),
        ];
        if !self.scope.is_empty() {
            fields.push((
                "scope",
                format!("{} (values with --json)", count(self.scope.len(), "point")),
            ));
        }
        record(out, "  ", &fields)
    }
}

/// Telemetry as one line of `--watch`; the same JSON as [`DvsTelemetryResult`].
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct TelemetryLine(pub DvsTelemetryResult);

impl Render for TelemetryLine {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let t = &self.0;
        writeln!(
            out,
            "Deck {}  {:4}  {:9}  signal {:>4}  {:>+7.2} rpm  {:>+7.2}%  L {:>6.1} R {:>6.1} dB  {}",
            deck_name(t.deck),
            dvs_mode_label(t.effective_mode),
            dvs_lock_label(t.lock),
            percent(t.signal_quality),
            t.rpm,
            t.pitch_percent,
            t.level_left_db,
            t.level_right_db,
            timecode(t.timecode_seconds),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn telemetry() -> DvsTelemetryResult {
        DvsTelemetryResult {
            deck: DeckId::A,
            sequence: 7,
            effective_mode: DvsMode::Rel,
            lock: DvsLockState::Locked,
            signal_quality: 0.98,
            level_left_db: -12.0,
            level_right_db: -12.5,
            rpm: -33.5,
            rate: -1.005,
            pitch_percent: 0.5,
            timecode_seconds: None,
            raw_timecode_seconds: None,
            phase_radians: 1.5,
            phase_error: 0.0,
            dropped_frames: 0,
            relocks: 1,
            scope: vec![[0.5, -0.5]],
        }
    }

    #[test]
    fn output_is_safe_for_scripts_and_terminals() {
        // Scripts read `--watch` line by line, in both forms.
        // A watched snapshot is one line and the same json.
        {
            let line = TelemetryLine(telemetry());
            let mut text = Vec::new();
            line.render(&mut text).unwrap();
            let text = String::from_utf8(text).unwrap();
            assert_eq!(text.lines().count(), 1, "{text}");
            assert!(
                text.contains("REL") && text.contains("-33.50 rpm"),
                "{text}"
            );
            assert_eq!(
                serde_json::to_string(&line).unwrap(),
                serde_json::to_string(&telemetry()).unwrap()
            );
        }
        // Control characters are removed.
        {
            assert_eq!(
                clean("a\u{1b}[2J\u{9b}\u{202e}\r\nb"),
                "a\u{fffd}[2J\u{fffd}\u{fffd}  b"
            );
            assert_eq!(escape_c1("\"\u{9b}é\""), r#""\u009bé""#);
        }
    }
    #[test]
    fn usb_export_output_reports_only_lists_that_were_replaced() {
        use slktr_core::ops::usb::{DriveInfo, StopReport, UsbCounts, UsbExportReport};
        let base = || UsbExportReport {
            applied: true,
            dry_run: false,
            drive: DriveInfo {
                root: r"E:\".into(),
                label: "STICK".into(),
                format: "exFAT".into(),
                free: 1_000_000_000,
                size: 2_000_000_000,
                removable: true,
                file_system: "exfat",
            },
            counts: UsbCounts::default(),
            changed_lists: vec!["SLKTR/rekordbox.xml".into()],
            left_out: Vec::new(),
            has_pioneer: false,
            earlier: 0,
            needed: 0,
            fits: true,
            warnings: Vec::new(),
            copied: 0,
            unchanged: 0,
            kept: 0,
            failed: Vec::new(),
            remaining: 0,
            lists: 0,
            replaced_lists: Vec::new(),
            kept_lists: Vec::new(),
            copies: None,
            stopped: None,
        };
        let render = |report: &UsbExportReport| {
            let mut bytes = Vec::new();
            report.render(&mut bytes).unwrap();
            String::from_utf8(bytes).unwrap()
        };
        // Stopped before any list was replaced, for example when the backup fails.
        let mut stopped = base();
        stopped.stopped = Some(StopReport {
            kind: "failed",
            message: "Could not copy the list.".into(),
        });
        let text = render(&stopped);
        assert!(
            text.contains("exported  no (stopped before the end)"),
            "{text}"
        );
        assert!(!text.contains("replaced lists"), "{text}");
        assert!(
            !text.contains("kept lists another program changed"),
            "the list was neither replaced nor kept: {text}"
        );
        assert!(text.contains("stopped: Could not copy the list."), "{text}");
        // One list replaced for real.
        let mut replaced = base();
        replaced.replaced_lists = vec!["SLKTR/rekordbox.xml".into()];
        replaced.copies = Some(r"D:\backups\crates".into());
        let text = render(&replaced);
        assert!(text.contains("exported  yes"), "{text}");
        assert!(
            text.contains("replaced lists (copies saved on the computer)"),
            "{text}"
        );
        assert!(text.contains(r"D:\backups\crates"), "{text}");
    }
}
