//! One way to export for the window, the command line and MCP: first a plan, then the files.

use super::file::read_limited;
use super::file_marks::MarkPlan;
use super::m3u8::{self, PathMode, Rendered};
use super::model::{ExchangeFormat, ExchangePlaylist, LibraryExchange};
use super::warning::WarningKind;
use super::{ExportReport, rekordbox, serato, traktor};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Longest file name of a playlist, without its extension.
const MAX_NAME: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportTarget {
    pub format: ExchangeFormat,
    /// The file for Rekordbox and Traktor, the `_Serato_` folder, or the folder for the M3U8
    /// files, one for each playlist.
    pub path: PathBuf,
    /// M3U8 only: paths that start at the folder of the playlist.
    pub relative: bool,
}

impl ExportTarget {
    pub const FORMATS: [ExchangeFormat; 4] = [
        ExchangeFormat::Rekordbox,
        ExchangeFormat::Serato,
        ExchangeFormat::Traktor,
        ExchangeFormat::M3u8,
    ];
}

/// What an export will write.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportPlan {
    pub report: ExportReport,
    /// The crates or files that exist already with other contents.
    pub replaces: Vec<String>,
    /// Serato only: the positions of the tracks that are in a crate. Their files are the ones that
    /// can get cues, see [`super::plan_marks`].
    pub crate_tracks: Vec<usize>,
}

impl ExportPlan {
    /// Serato only: the music files get cues too, so the report names only the refused ones.
    pub fn with_marks(mut self, marks: &MarkPlan) -> Self {
        let warnings = &mut self.report.warnings;
        warnings.remove(WarningKind::MarksNotWritten);
        for (extension, count) in &marks.unsupported {
            let example = format!("{count} {extension}");
            warnings.add_many(WarningKind::MarksRefused, *count, example);
        }
        for (count, reason) in [(marks.on_deck, "on a deck"), (marks.missing, "not found")] {
            let example = format!("{count} {reason}");
            warnings.add_many(WarningKind::MarksRefused, count, example);
        }
        self
    }
}

/// Works out an export. Writes nothing.
pub fn plan_export(
    exchange: &LibraryExchange,
    target: &ExportTarget,
) -> Result<ExportPlan, String> {
    let path = target.path.as_path();
    if target.format == ExchangeFormat::Serato {
        let (report, replaces, crate_tracks) = serato::plan(exchange, path)?;
        return Ok(ExportPlan {
            report,
            replaces,
            crate_tracks,
        });
    }
    let (report, replaces) = match target.format {
        ExchangeFormat::Rekordbox => (rekordbox::plan(exchange, path)?, existing(path)),
        ExchangeFormat::Traktor => (traktor::plan(exchange, path)?, existing(path)),
        ExchangeFormat::M3u8 => {
            let (report, files) = playlists(exchange, target)?;
            let taken = files.iter().filter(|file| file.state == FileState::Other);
            (report, taken.map(|file| name_of(&file.path)).collect())
        }
        _ => return Err("SLKTR cannot export to this format.".into()),
    };
    Ok(ExportPlan {
        report,
        replaces,
        crate_tracks: Vec::new(),
    })
}

/// Writes the export. `agreed` has the names from [`ExportPlan::replaces`] that the user agreed to
/// replace. If anything else is in the way, nothing is written.
///
/// Serato crates are first copied into a new folder in `backups`.
pub fn run_export(
    exchange: &LibraryExchange,
    target: &ExportTarget,
    agreed: &[String],
    backups: &Path,
) -> Result<ExportReport, String> {
    let path = target.path.as_path();
    // Something can have appeared since the user looked.
    let refuse = |replaces: &[String]| match replaces.iter().find(|name| !agreed.contains(name)) {
        Some(name) => Err(format!("{name} exists already. Nothing was written.")),
        None => Ok(()),
    };
    match target.format {
        ExchangeFormat::Serato => {
            let (_, replaces, _) = serato::plan(exchange, path)?;
            refuse(&replaces)?;
            serato::write(exchange, path, (!replaces.is_empty()).then_some(backups))
        }
        ExchangeFormat::Rekordbox => {
            refuse(&existing(path))?;
            create_parent(path)?;
            rekordbox::write(exchange, path)
        }
        ExchangeFormat::Traktor => {
            refuse(&existing(path))?;
            create_parent(path)?;
            traktor::write(exchange, path)
        }
        ExchangeFormat::M3u8 => {
            let (report, files) = playlists(exchange, target)?;
            let taken = files.iter().filter(|file| file.state == FileState::Other);
            refuse(&taken.map(|file| name_of(&file.path)).collect::<Vec<_>>())?;
            create_folder(path)?;
            save_playlists(&files)?;
            Ok(report)
        }
        _ => Err("SLKTR cannot export to this format.".into()),
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn existing(path: &Path) -> Vec<String> {
    path.symlink_metadata()
        .map(|_| name_of(path))
        .into_iter()
        .collect()
}

fn create_folder(folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder)
        .map_err(|error| format!("Could not create {}: {error}", folder.display()))
}

fn create_parent(path: &Path) -> Result<(), String> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or(Ok(()), create_folder)
}

// ── M3U8 ──────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileState {
    New,
    /// It has exactly these contents.
    Same,
    Other,
}

struct PlaylistFile {
    path: PathBuf,
    list: Rendered,
    state: FileState,
}

/// One file for each playlist. The names of the folders around it become part of its name.
fn playlists(
    exchange: &LibraryExchange,
    target: &ExportTarget,
) -> Result<(ExportReport, Vec<PlaylistFile>), String> {
    let mut warnings = exchange.warnings.clone();
    let mut files: Vec<PlaylistFile> = Vec::new();
    let mut taken = HashSet::new();
    let mut listed = HashSet::new();
    let mut written = HashSet::new();
    let mut parents: Vec<&str> = Vec::new();
    for (depth, playlist) in exchange.walk_playlists() {
        parents.truncate(depth);
        parents.push(&playlist.name);
        listed.extend(playlist.tracks.iter().copied());
        if playlist.is_folder && playlist.tracks.is_empty() {
            continue;
        }
        let wanted = parents.join(" - ");
        let mut base = serato::clean_name(&wanted, false, false);
        while base.len() > MAX_NAME {
            base.pop();
        }
        let mut name = base.clone();
        let mut number = 1;
        while !taken.insert(name.to_lowercase()) {
            number += 1;
            name = format!("{base} ({number})");
        }
        if name != wanted {
            warnings.add(WarningKind::RenamedPlaylist, playlist.name.clone());
        }
        let path = target.path.join(format!("{name}.m3u8"));
        let mode = if target.relative {
            PathMode::Relative
        } else {
            PathMode::Absolute
        };
        let alone = ExchangePlaylist {
            name: playlist.name.clone(),
            tracks: playlist.tracks.clone(),
            ..ExchangePlaylist::default()
        };
        let list = m3u8::render(exchange, &alone, &path, mode)?;
        warnings.extend(&list.warnings);
        written.extend(list.written.iter().cloned());
        let state = match path.symlink_metadata() {
            Err(_) => FileState::New,
            Ok(_) => {
                let limit = list.text.len() as u64;
                if read_limited(&path, limit).is_ok_and(|old| old == list.text.as_bytes()) {
                    FileState::Same
                } else {
                    FileState::Other
                }
            }
        };
        files.push(PlaylistFile { path, list, state });
    }
    warnings.add_many(
        WarningKind::UnlistedTrack,
        exchange.tracks.len().saturating_sub(listed.len()),
        "",
    );
    let report = ExportReport {
        path: target.path.clone(),
        tracks: written.len(),
        playlists: files.len(),
        warnings,
        copies: None,
    };
    Ok((report, files))
}

/// A failure removes the new files written so far.
fn save_playlists(files: &[PlaylistFile]) -> Result<(), String> {
    for (done, file) in files.iter().enumerate() {
        if file.state == FileState::Same {
            continue;
        }
        if let Err(error) = m3u8::save(&file.list, &file.path) {
            for file in &files[..done] {
                if file.state == FileState::New {
                    let _ = fs::remove_file(&file.path);
                }
            }
            return Err(format!("{error}. Removed the new files of this export."));
        }
    }
    Ok(())
}
