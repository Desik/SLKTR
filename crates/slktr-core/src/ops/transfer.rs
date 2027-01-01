//! `library import` and `library export`: the same steps as the window of the app.
//!
//! Without `apply` nothing is written. What removes, replaces or changes music files needs its own
//! confirmation on top, with the number from the dry run where there is one. A number that no
//! longer fits is refused, so that nobody agrees to something they have not seen.

use super::care::absolute;
use super::{OpError, OpResult, backups_to_keep, config_dir, needs_app_closed};
use crate::db::LibraryDb;
use crate::exchange::{
    ExchangeFormat, ExportSelection, ExportTarget, ImportMode, ImportOptions, ImportSummary,
    MarkPlan, MarkResult, RemovalBlock, TrackAction, Warnings, export_library, import_with_backup,
    library_hosts, plan_export, plan_marks, preview_import, read_for_import, recognize, run_export,
    write_file_marks,
};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Tracks and files listed in a report. The counts are always complete.
const LISTED: usize = 50;

/// How a front end stops a long run, and what it knows about the app.
pub struct Session<'a> {
    pub cancelled: &'a dyn Fn() -> bool,
    /// SLKTR answered, or it could not be found out whether it runs.
    pub app_open: bool,
    pub note: &'a mut dyn FnMut(&str),
}

fn failed(message: impl Into<String>) -> OpError {
    OpError::Failed(message.into())
}

pub(super) fn open(db: &Path) -> OpResult<(LibraryDb, &Path)> {
    let config = config_dir(db)?;
    Ok((LibraryDb::open(db)?, config))
}

pub(super) fn texts(warnings: &Warnings) -> Vec<String> {
    warnings.iter().map(|warning| warning.text()).collect()
}

// ── Import ────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct ImportArgs {
    /// A library file or folder of another program.
    pub source: PathBuf,
    /// Also remove what the source brought in earlier and no longer has.
    pub mirror: bool,
    /// Network computers whose files may be opened.
    pub open_network: Vec<String>,
    pub apply: bool,
    /// For a Mirror: [`ImportReport::removals`] of the dry run.
    pub accept_removals: Option<usize>,
    /// For a Mirror with [`ImportReport::large_removal`].
    pub accept_large_removal: bool,
}

#[derive(Debug, Serialize)]
pub struct ImportReport {
    /// False for a dry run.
    pub applied: bool,
    pub format: &'static str,
    pub source: String,
    pub mode: &'static str,
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub duplicates: usize,
    pub missing: usize,
    pub unsupported: usize,
    /// Tracks where the library kept its own version of a detail.
    pub kept_details: usize,
    pub playlists_added: usize,
    pub playlists_changed: usize,
    pub removed_tracks: usize,
    pub removed_entries: usize,
    pub removed_playlists: usize,
    /// The sum of the three above, to confirm a Mirror with.
    pub removals: usize,
    /// The removal takes out much of the library and needs a second confirmation.
    pub large_removal: bool,
    /// The first of the tracks that go.
    pub removes: Vec<String>,
    /// Why a Mirror removes nothing this time.
    pub nothing_removed_because: Option<&'static str>,
    /// Tracks left out, because they are on these network computers.
    pub not_opened: usize,
    pub network: Vec<String>,
    pub notes: Vec<String>,
    /// The library as it was before.
    pub backup: Option<String>,
}

pub fn import(db: &Path, args: &ImportArgs, session: Session) -> OpResult<ImportReport> {
    let source = absolute(&args.source)?;
    if args.apply && args.mirror {
        config_dir(db)?;
        needs_app_closed(db, session.app_open, "a Mirror import")?;
    }
    let (mut db, config) = open(db)?;
    let (format, source) = recognize(&source)?;
    (session.note)(&format!("reading {}", source.display()));
    let mut hosts = library_hosts(&db)?;
    hosts.extend(args.open_network.iter().cloned());
    let exchange = read_for_import(format, &source, &hosts, &|_| {}, session.cancelled)?;
    let options = ImportOptions {
        mode: if args.mirror {
            ImportMode::Mirror
        } else {
            ImportMode::Merge
        },
        trusted_hosts: args.open_network.clone(),
        in_use: Vec::new(),
    };
    let mut preview = preview_import(&db, exchange, &options, session.cancelled)?;
    let ImportSummary {
        added,
        updated,
        unchanged,
        duplicates,
        missing,
        unsupported,
        not_opened,
        removed,
        kept_details,
        playlists_added,
        playlists_changed,
        playlists_removed,
        entries_removed,
        ..
    } = *preview.summary();
    let removals = if args.mirror {
        removed + entries_removed + playlists_removed
    } else {
        0
    };
    let mut report = ImportReport {
        applied: false,
        format: format.id(),
        source: source.display().to_string(),
        mode: if args.mirror { "mirror" } else { "merge" },
        added,
        updated,
        unchanged,
        duplicates,
        missing,
        unsupported,
        kept_details,
        playlists_added,
        playlists_changed,
        removed_tracks: removed,
        removed_entries: entries_removed,
        removed_playlists: playlists_removed,
        removals,
        large_removal: preview.large_removal(),
        removes: preview
            .changes()
            .iter()
            .filter(|change| change.action == TrackAction::Remove)
            .take(LISTED)
            .map(|change| change.path.display().to_string())
            .collect(),
        nothing_removed_because: preview.removal_block().map(|block| match block {
            RemovalBlock::IncompleteSource => "part of the source could not be read",
            RemovalBlock::EmptySource => "the source is empty now",
        }),
        not_opened,
        network: preview.network_hosts().to_vec(),
        notes: texts(preview.warnings()),
        backup: None,
    };
    if !args.apply {
        return Ok(report);
    }
    if let Some(reason) = report.nothing_removed_because {
        return Err(failed(format!(
            "Mirror is not available, because {reason}; nothing was imported. Merge still works"
        )));
    }
    if removals > 0 && args.accept_removals != Some(removals) {
        return Err(failed(format!(
            "nothing was imported: this Mirror removes {removed} tracks, {entries_removed} \
             playlist entries and {playlists_removed} playlists. Confirm the removal of \
             {removals} explicitly"
        )));
    }
    if preview.large_removal() {
        if !args.accept_large_removal {
            return Err(failed(format!(
                "nothing was imported: this Mirror removes a large part, {removed} of {} tracks \
                 and {entries_removed} of {} playlist entries. That needs its own confirmation",
                preview.summary().owned_tracks,
                preview.summary().owned_entries
            )));
        }
        preview.accept_large_removal();
    }
    let (_, backup) = import_with_backup(&mut db, config, backups_to_keep(config), &preview)?;
    report.applied = true;
    report.backup = Some(backup.display().to_string());
    Ok(report)
}

// ── Export ────────────────────────────────────────────────────────────────────────────────

/// The names of the export formats in the command line and MCP.
pub const EXPORT_FORMATS: [(&str, ExchangeFormat); 4] = [
    ("rekordbox", ExchangeFormat::Rekordbox),
    ("serato", ExchangeFormat::Serato),
    ("traktor", ExchangeFormat::Traktor),
    ("m3u8", ExchangeFormat::M3u8),
];

#[derive(Clone, Debug, Default)]
pub struct ExportArgs {
    /// One of [`EXPORT_FORMATS`].
    pub format: String,
    pub target: PathBuf,
    /// Names of crates and imported libraries. Empty for everything.
    pub crates: Vec<String>,
    /// M3U8 only.
    pub relative: bool,
    pub apply: bool,
    /// Replace what [`ExportReport::replaces`] lists.
    pub replace: bool,
    /// Serato only: also write cues and loops into the music files.
    pub write_cues: bool,
    /// [`CueReport::files`] of the dry run.
    pub accept_file_changes: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct ExportReport {
    /// False for a dry run.
    pub applied: bool,
    pub format: &'static str,
    pub path: String,
    pub tracks: usize,
    pub playlists: usize,
    /// Files or crates of the same name that are replaced.
    pub replaces: Vec<String>,
    /// The folder with copies of the replaced Serato crates.
    pub copies: Option<String>,
    pub left_out: Vec<String>,
    pub cues: Option<CueReport>,
    /// The library stored the new state of a music file.
    #[serde(skip)]
    pub changed: bool,
}

/// Cues and loops for the music files.
#[derive(Debug, Default, Serialize)]
pub struct CueReport {
    /// Music files that get cues. There is no undo.
    pub files: usize,
    /// Left alone because of their type, by extension.
    pub unsupported: BTreeMap<String, usize>,
    pub missing: usize,
    pub written: usize,
    pub up_to_date: usize,
    pub not_changed: Vec<NotChanged>,
    /// Not reached before the time ran out or the run was stopped. The same call goes on there.
    pub remaining: usize,
}

#[derive(Debug, Serialize)]
pub struct NotChanged {
    pub path: String,
    pub reason: String,
}

pub(super) fn selection(db: &LibraryDb, wanted: &[String]) -> OpResult<ExportSelection> {
    if wanted.is_empty() {
        return Ok(ExportSelection::Everything);
    }
    let library = db.load()?.library;
    let (mut crates, mut imported) = (Vec::new(), Vec::new());
    for name in wanted {
        if library.custom_crates.iter().any(|list| list.name == *name) {
            crates.push(name.clone());
            continue;
        }
        let mut found = library
            .virtual_crates
            .iter()
            .filter(|list| list.name == *name || list.id == *name);
        let Some(list) = found.next() else {
            return Err(failed(format!("no crate or imported library \"{name}\"")));
        };
        if found.next().is_some() {
            return Err(failed(format!(
                "\"{name}\" matches more than one imported library"
            )));
        }
        imported.push(list.id.clone());
    }
    Ok(ExportSelection::Crates { crates, imported })
}

pub fn export(db: &Path, args: &ExportArgs, session: Session) -> OpResult<ExportReport> {
    let format = EXPORT_FORMATS
        .iter()
        .find(|(name, _)| *name == args.format)
        .map(|(_, format)| *format)
        .ok_or_else(|| OpError::Invalid(format!("unknown export format \"{}\"", args.format)))?;
    if args.write_cues && format != ExchangeFormat::Serato {
        return Err(failed(
            "only an export to Serato writes cues into music files",
        ));
    }
    let target = ExportTarget {
        format,
        path: absolute(&args.target)?,
        relative: args.relative,
    };
    if args.apply && args.write_cues {
        config_dir(db)?;
        needs_app_closed(db, session.app_open, "writing into music files")?;
    }
    let (mut db, config) = open(db)?;
    let selection = selection(&db, &args.crates)?;
    let exchange = export_library(&db, "SLKTR", &selection, session.cancelled)?;
    let mut plan = plan_export(&exchange, &target)?;
    let marks = args
        .write_cues
        .then(|| plan_marks(&exchange, &plan.crate_tracks, &[]));
    if let Some(marks) = &marks {
        plan = plan.with_marks(marks);
    }
    let mut report = ExportReport {
        applied: false,
        format: format.id(),
        path: plan.report.path.display().to_string(),
        tracks: plan.report.tracks,
        playlists: plan.report.playlists,
        replaces: plan.replaces.clone(),
        copies: None,
        left_out: texts(&plan.report.warnings),
        cues: marks.as_ref().map(cue_report),
        changed: false,
    };
    if !args.apply {
        return Ok(report);
    }
    if !plan.replaces.is_empty() && !args.replace {
        let names: Vec<&str> = plan.replaces.iter().take(10).map(String::as_str).collect();
        return Err(failed(format!(
            "nothing was written: {} exist already ({}). Replacing them needs an explicit \
             confirmation",
            plan.replaces.len(),
            names.join(", ")
        )));
    }
    let files = marks.as_ref().map_or(0, |marks| marks.ready.len());
    if files > 0 && args.accept_file_changes != Some(files) {
        return Err(failed(format!(
            "nothing was written: this changes {files} music files, and there is no undo. Confirm \
             {files} file changes explicitly"
        )));
    }
    let done = run_export(&exchange, &target, &plan.replaces, &config.join("backups"))?;
    report.applied = true;
    report.copies = done.copies.map(|copies| copies.display().to_string());
    if let (Some(marks), Some(cues)) = (marks, &mut report.cues) {
        report.changed = write_cues(&mut db, &marks, cues, session);
    }
    Ok(report)
}

fn cue_report(plan: &MarkPlan) -> CueReport {
    CueReport {
        files: plan.ready.len(),
        unsupported: plan.unsupported.clone(),
        missing: plan.missing,
        ..CueReport::default()
    }
}

/// The crates are written by now, so a problem with one file goes into the report.
fn write_cues(
    db: &mut LibraryDb,
    plan: &MarkPlan,
    report: &mut CueReport,
    session: Session,
) -> bool {
    let mut changed = false;
    report.remaining = plan.ready.len();
    write_file_marks(&plan.ready, &Vec::new, session.cancelled, &mut |outcome| {
        report.remaining -= 1;
        let problem = match outcome.result {
            MarkResult::UpToDate => {
                report.up_to_date += 1;
                None
            }
            MarkResult::Written { before, after } => {
                report.written += 1;
                changed = true;
                db.replace_fingerprint(&outcome.path, before, after)
                    .err()
                    .map(|error| format!("written, but SLKTR will analyze it again: {error}"))
            }
            MarkResult::NotChanged(reason) => Some(reason),
        };
        if let Some(reason) = problem {
            report.not_changed.push(NotChanged {
                path: outcome.path.display().to_string(),
                reason,
            });
        }
        (session.note)(&format!(
            "{} of {} music files",
            plan.ready.len() - report.remaining,
            plan.ready.len()
        ));
    });
    changed
}
