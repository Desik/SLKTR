use super::{
    Result, Revision, file_metadata, fingerprint_values, for_each_imported, repoint_decks,
    rewrite_imported, sql_error,
};
use crate::analysis::tags::read_tags;
use crate::crate_list::scan_folder;
use crate::db::{LibraryDb, repoint_import_members};
use crate::track_meta::{FileFingerprint, path_cache_key};
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Why this row needs further attention before it can be applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelinkIssue {
    NoCandidate,
    UnavailableDestination,
    UnconfirmedDuration,
    Ambiguous,
    DestinationOccupied,
    IncompleteSearch,
    UnresolvedTracks,
}

#[derive(Debug, PartialEq)]
pub struct RelinkCandidate {
    pub path: PathBuf,
    /// Prefix match: 100. Smart match: 100 within 0.10 s, 90 within 1.0 s, 50
    /// for a filename alone, and 0 if both durations are known and disagree.
    pub score: u8,
    pub duration_secs: Option<f64>,
    fingerprint: FileFingerprint,
}

#[derive(Debug)]
pub struct RelinkRow {
    pub old: PathBuf,
    pub duration_secs: Option<f64>,
    pub candidates: Vec<RelinkCandidate>,
    pub issue: Option<RelinkIssue>,
    key: String,
    in_tracks: bool,
}

#[derive(Debug)]
pub struct RootRelocation {
    pub scope: String,
    pub old: PathBuf,
    pub new: PathBuf,
    pub issue: Option<RelinkIssue>,
    key: String,
}

#[derive(Debug)]
pub struct RelinkPreview {
    rows: Vec<RelinkRow>,
    roots: Vec<RootRelocation>,
    revision: Revision,
    missing_only: bool,
}

impl RelinkPreview {
    pub fn rows(&self) -> &[RelinkRow] {
        &self.rows
    }

    pub fn roots(&self) -> &[RootRelocation] {
        &self.roots
    }

    /// Keep only the checked rows from a smart relink review. The mask must
    /// have one value per row in its current order.
    pub fn retain_selected(&mut self, selected: &[bool]) -> Result<()> {
        if !self.missing_only || selected.len() != self.rows.len() {
            return Err("The selection must match the smart relink preview rows.".into());
        }
        if self
            .rows
            .iter()
            .zip(selected)
            .any(|(row, checked)| *checked && row.issue.is_some())
        {
            return Err("The selection includes a relink row that needs attention.".into());
        }
        let mut selected = selected.iter().copied();
        self.rows.retain(|_| selected.next() == Some(true));
        Ok(())
    }
}

struct TrackPath {
    path: PathBuf,
    duration: Option<f64>,
    in_tracks: bool,
    audio: bool,
}

fn positive_duration(seconds: f64) -> bool {
    seconds.is_finite() && seconds > 0.0
}

fn track_paths(conn: &Connection) -> Result<BTreeMap<String, TrackPath>> {
    let mut statement = conn
        .prepare("SELECT path_key, path, duration_secs, media_kind FROM tracks")
        .map_err(sql_error)?;
    let mut tracks = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                TrackPath {
                    path: PathBuf::from(row.get::<_, String>(1)?),
                    duration: row
                        .get::<_, Option<f64>>(2)?
                        .filter(|s| positive_duration(*s)),
                    in_tracks: true,
                    audio: row.get::<_, String>(3)? == "audio",
                },
            ))
        })
        .map_err(sql_error)?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        .map_err(sql_error)?;
    for_each_imported(conn, |track| {
        if let Some(path) = track
            .get("path")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let path = PathBuf::from(path);
            tracks
                .entry(path_cache_key(&path))
                .or_insert_with(|| TrackPath {
                    path,
                    duration: track
                        .get("duration")
                        .and_then(Value::as_f64)
                        .filter(|s| positive_duration(*s)),
                    in_tracks: false,
                    audio: true,
                });
        }
        Ok(false)
    })?;
    Ok(tracks)
}

/// Map a saved folder prefix to an existing local directory, including configured roots.
/// Both present and missing source paths can be moved. Occupied destinations require a
/// separate merge review. Blocked rows are listed in the preview.
pub fn preview_prefix_relocation(
    db: &LibraryDb,
    old_prefix: &Path,
    new_prefix: &Path,
) -> Result<RelinkPreview> {
    let prefix = path_cache_key(old_prefix);
    if prefix.is_empty()
        || !new_prefix.is_absolute()
        || !new_prefix.is_dir()
        || new_prefix.to_str().is_none()
    {
        return Err(
            "Choose a saved folder prefix and an existing absolute destination folder.".into(),
        );
    }
    let revision = Revision::read(&db.conn)?;
    let tracks = track_paths(&db.conn)?;
    let mut rows = Vec::new();
    for (key, track) in &tracks {
        let Some(new) = prefix_target(&prefix, new_prefix, &track.path) else {
            continue;
        };
        if new.as_os_str() == track.path.as_os_str() {
            continue;
        }
        let candidate = file_metadata(&new).ok().map(|metadata| RelinkCandidate {
            path: new.clone(),
            score: 100,
            duration_secs: None,
            fingerprint: FileFingerprint::from_metadata(&metadata),
        });
        let issue = if occupied(&tracks, key, &new) {
            Some(RelinkIssue::DestinationOccupied)
        } else if candidate.is_none() {
            Some(RelinkIssue::UnavailableDestination)
        } else {
            None
        };
        rows.push(RelinkRow {
            old: track.path.clone(),
            duration_secs: track.duration,
            candidates: vec![candidate.unwrap_or(RelinkCandidate {
                path: new,
                score: 0,
                duration_secs: None,
                fingerprint: FileFingerprint::default(),
            })],
            issue,
            key: key.clone(),
            in_tracks: track.in_tracks,
        });
    }
    flag_shared_destinations(&mut rows);
    let roots = plan_roots(&db.conn, &prefix, new_prefix, &rows)?;
    revision.check(&db.conn)?;
    Ok(RelinkPreview {
        rows,
        roots,
        revision,
        missing_only: false,
    })
}

// Match normalized component boundaries, but keep the original spelling of the suffix.
fn prefix_target(prefix: &str, target: &Path, old: &Path) -> Option<PathBuf> {
    let key = path_cache_key(old);
    if key == prefix {
        return Some(target.to_path_buf());
    }
    let suffix = key.strip_prefix(prefix)?;
    let suffix = if prefix.ends_with('/') {
        suffix
    } else {
        suffix.strip_prefix('/')?
    };
    let count = suffix.split('/').count();
    let raw = old.to_str()?.replace('\\', "/");
    let mut pieces: Vec<_> = raw
        .rsplit('/')
        .filter(|part| !part.is_empty())
        .take(count)
        .collect();
    if pieces.len() != count
        || pieces
            .iter()
            .any(|part| matches!(*part, "." | "..") || part.contains(':'))
    {
        return None;
    }
    pieces.reverse();
    let mut result = target.to_path_buf();
    result.extend(pieces);
    Some(result)
}

fn plan_roots(
    conn: &Connection,
    prefix: &str,
    target: &Path,
    tracks: &[RelinkRow],
) -> Result<Vec<RootRelocation>> {
    let mut statement = conn
        .prepare(
            "SELECT scope, path_key, path FROM library_roots ORDER BY scope, sort_order, path_key",
        )
        .map_err(sql_error)?;
    let stored = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                PathBuf::from(row.get::<_, String>(2)?),
            ))
        })
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    let mut roots = Vec::new();
    for (scope, key, old) in &stored {
        let Some(new) = prefix_target(prefix, target, old) else {
            continue;
        };
        if new.as_os_str() == old.as_os_str() {
            continue;
        }
        let new_key = path_cache_key(&new);
        let issue =
            if new_key != *key && stored.iter().any(|(s, k, _)| s == scope && *k == new_key) {
                Some(RelinkIssue::DestinationOccupied)
            } else if tracks.iter().any(|track| {
                track.issue.is_some() && prefix_target(key, &new, &track.old).is_some()
            }) {
                Some(RelinkIssue::UnresolvedTracks)
            } else if !new.is_dir() {
                Some(RelinkIssue::UnavailableDestination)
            } else {
                None
            };
        roots.push(RootRelocation {
            scope: scope.clone(),
            key: key.clone(),
            old: old.clone(),
            new,
            issue,
        });
    }
    Ok(roots)
}

/// Search a local folder for missing audio. Only a unique filename and duration match
/// is eligible to apply. Search errors and limits block suggestions from being applied.
pub fn preview_smart_relink(db: &LibraryDb, search_root: &Path) -> Result<RelinkPreview> {
    if !search_root.is_absolute() || search_root.to_str().is_none() {
        return Err("Choose an absolute search folder with a Unicode path.".into());
    }
    let revision = Revision::read(&db.conn)?;
    let tracks = track_paths(&db.conn)?;
    let scan = scan_folder(search_root);
    if let Some(error) = scan.root_error {
        return Err(format!("{}: {error}", search_root.display()));
    }
    let incomplete = scan.truncated || scan.skipped > 0;
    let mut candidates = HashMap::<String, Vec<PathBuf>>::new();
    for entry in scan.entries {
        if let Some(name) = filename(&entry.path) {
            candidates.entry(name).or_default().push(entry.path);
        }
    }
    let mut probes = HashMap::new();
    let mut rows = Vec::new();
    for (key, track) in &tracks {
        if !track.audio || !is_missing(&track.path) {
            continue;
        }
        let mut matches = Vec::new();
        let mut probe_failed = false;
        if let Some(paths) = filename(&track.path).and_then(|name| candidates.get(&name)) {
            for path in paths {
                let probe = probes.entry(path).or_insert_with(|| {
                    let fingerprint = FileFingerprint::from_metadata(&file_metadata(path).ok()?);
                    let duration = read_tags(path).ok()?.duration;
                    Some((fingerprint, duration))
                });
                let Some((fingerprint, duration)) = *probe else {
                    probe_failed = true;
                    continue;
                };
                let score = match track.duration.zip(duration) {
                    Some((old, new)) if (old - new).abs() <= 0.10 => 100,
                    Some((old, new)) if (old - new).abs() <= 1.0 => 90,
                    Some(_) => 0,
                    None => 50,
                };
                matches.push(RelinkCandidate {
                    path: path.clone(),
                    score,
                    duration_secs: duration,
                    fingerprint,
                });
            }
        }
        matches.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
        let issue = match matches.as_slice() {
            _ if incomplete || probe_failed => Some(RelinkIssue::IncompleteSearch),
            [] => Some(RelinkIssue::NoCandidate),
            [best, ..] if best.score == 0 => Some(RelinkIssue::NoCandidate),
            [best, ..] if best.score < 90 => Some(RelinkIssue::UnconfirmedDuration),
            [_, other, ..] if other.score >= 90 => Some(RelinkIssue::Ambiguous),
            [_, other, ..] if other.score == 50 => Some(RelinkIssue::UnconfirmedDuration),
            [best, ..] if occupied(&tracks, key, &best.path) => {
                Some(RelinkIssue::DestinationOccupied)
            }
            _ => None,
        };
        rows.push(RelinkRow {
            old: track.path.clone(),
            key: key.clone(),
            duration_secs: track.duration,
            in_tracks: track.in_tracks,
            candidates: matches,
            issue,
        });
    }
    flag_shared_destinations(&mut rows);
    revision.check(&db.conn)?;
    Ok(RelinkPreview {
        rows,
        roots: Vec::new(),
        revision,
        missing_only: true,
    })
}

fn filename(path: &Path) -> Option<String> {
    // Saved foreign paths can contain backslashes even on Unix.
    let name = path.to_str()?.rsplit(['/', '\\']).next()?;
    Some(path_cache_key(Path::new(name)))
}

fn is_missing(path: &Path) -> bool {
    matches!(std::fs::metadata(path), Err(error) if error.kind() == ErrorKind::NotFound)
}

fn occupied(tracks: &BTreeMap<String, TrackPath>, key: &str, new: &Path) -> bool {
    let new_key = path_cache_key(new);
    new_key != key && tracks.contains_key(&new_key)
}

fn flag_shared_destinations(rows: &mut [RelinkRow]) {
    let mut claims = HashMap::new();
    for row in rows.iter().filter(|row| row.issue.is_none()) {
        *claims
            .entry(path_cache_key(&row.candidates[0].path))
            .or_insert(0) += 1;
    }
    for row in rows.iter_mut().filter(|row| row.issue.is_none()) {
        if claims[&path_cache_key(&row.candidates[0].path)] > 1 {
            row.issue = Some(RelinkIssue::Ambiguous);
        }
    }
}

/// Apply all eligible rows from a reviewed preview. The count includes track paths
/// and configured roots. Any stale database or changed destination aborts the batch.
pub fn apply_relink(db: &mut LibraryDb, preview: &RelinkPreview) -> Result<usize> {
    let tx = db
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql_error)?;
    preview.revision.check(&tx)?;
    tx.execute_batch("PRAGMA defer_foreign_keys = ON")
        .map_err(sql_error)?;
    let mut replacements = BTreeMap::new();
    let mut applied = 0;
    for row in preview.rows.iter().filter(|row| row.issue.is_none()) {
        let candidate = &row.candidates[0];
        let path = candidate
            .path
            .to_str()
            .ok_or("Destination path must be Unicode")?;
        let current = FileFingerprint::from_metadata(&file_metadata(&candidate.path)?);
        if current != candidate.fingerprint || (preview.missing_only && !is_missing(&row.old)) {
            return Err(format!("A relink file changed after the preview: {}", path));
        }
        let new_key = path_cache_key(&candidate.path);
        if row.in_tracks {
            move_track(&tx, row, &new_key, path, current)?;
        }
        replacements.insert(row.key.as_str(), (path, Some(current)));
        applied += 1;
    }
    for root in preview.roots.iter().filter(|root| root.issue.is_none()) {
        if !root.new.is_dir() {
            return Err(format!(
                "Relocation folder is unavailable: {}",
                root.new.display()
            ));
        }
        let key = path_cache_key(&root.new);
        let path = root
            .new
            .to_str()
            .ok_or("Destination path must be Unicode")?;
        let updated = tx.execute(
            "UPDATE library_roots SET path_key = ?3, path = ?4 WHERE scope = ?1 AND path_key = ?2",
            params![root.scope, root.key, key, path],
        ).map_err(sql_error)?;
        if updated != 1 {
            return Err("A relocated folder changed after the preview".into());
        }
        applied += 1;
    }
    rewrite_imported(&tx, &replacements)?;
    tx.commit().map_err(sql_error)?;
    Ok(applied)
}

fn move_track(
    conn: &Connection,
    row: &RelinkRow,
    new_key: &str,
    path: &str,
    fingerprint: FileFingerprint,
) -> Result<()> {
    let (mtime, size) = fingerprint_values(fingerprint)?;
    let updated = conn
        .execute(
            "UPDATE tracks SET path_key = ?2, path = ?3, file_mtime = ?4, file_size = ?5
         WHERE path_key = ?1 AND path = ?6",
            params![row.key, new_key, path, mtime, size, row.old.to_str()],
        )
        .map_err(sql_error)?;
    if updated != 1 {
        return Err(format!("Relink source changed: {}", row.old.display()));
    }
    if row.key != new_key {
        follow_track(conn, &row.key, new_key)?;
    }
    Ok(())
}

/// Everything that names a track by its key follows it.
fn follow_track(conn: &Connection, old_key: &str, new_key: &str) -> Result<()> {
    for sql in [
        "UPDATE track_tags SET path_key = ?2 WHERE path_key = ?1",
        "UPDATE crate_tracks SET path_key = ?2 WHERE path_key = ?1",
        "UPDATE prepare_tracks SET path_key = ?2 WHERE path_key = ?1",
        "UPDATE deck_tracks SET path_key = ?2 WHERE path_key = ?1",
    ] {
        conn.execute(sql, params![old_key, new_key])
            .map_err(sql_error)?;
    }
    repoint_decks(conn, old_key, new_key)?;
    repoint_import_members(conn, old_key, new_key)
}

/// A track whose drive has another letter now. It is the same file, so its size and time stand.
#[derive(Debug)]
pub(crate) struct TrackPathMove {
    pub old_key: String,
    pub old: PathBuf,
    pub new: PathBuf,
}

/// Moves tracks to free places, inside the transaction of the caller.
pub(crate) fn move_track_paths(conn: &Connection, moves: &[TrackPathMove]) -> Result<()> {
    conn.execute_batch("PRAGMA defer_foreign_keys = ON")
        .map_err(sql_error)?;
    let mut replacements = BTreeMap::new();
    for track in moves {
        let path = track
            .new
            .to_str()
            .ok_or("Destination path must be Unicode")?;
        let new_key = path_cache_key(&track.new);
        let updated = conn
            .execute(
                "UPDATE tracks SET path_key = ?2, path = ?3 WHERE path_key = ?1",
                params![track.old_key, new_key, path],
            )
            .map_err(sql_error)?;
        if updated != 1 {
            return Err(format!("Relink source changed: {}", track.old.display()));
        }
        follow_track(conn, &track.old_key, &new_key)?;
        replacements.insert(track.old_key.as_str(), (path, None));
    }
    rewrite_imported(conn, &replacements)
}
