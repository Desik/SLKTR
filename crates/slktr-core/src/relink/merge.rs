use super::{
    Result, Revision, file_metadata, fingerprint_values, repoint_decks, rewrite_imported, sql_error,
};
use crate::db::{LibraryDb, repoint_import_members};
use crate::track_meta::{FileFingerprint, HOT_CUE_SLOTS, path_cache_key};
use rusqlite::{
    Connection, TransactionBehavior, params, params_from_iter, types::Value as SqlValue,
};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct DuplicateGroup {
    pub paths: Vec<PathBuf>,
}

#[derive(Debug, Default)]
pub struct DuplicateScan {
    pub groups: Vec<DuplicateGroup>,
    pub unreadable: Vec<PathBuf>,
}

#[derive(Debug)]
pub struct MergeConflict {
    pub source: PathBuf,
    pub field: String,
}

#[derive(Debug)]
pub struct CueSlotMove {
    pub source: PathBuf,
    /// Slot indices are zero-based.
    pub from: u8,
    pub to: u8,
}

#[derive(Debug)]
pub struct DuplicateMergePreview {
    kept: MediaFile,
    duplicates: Vec<MediaFile>,
    conflicts: Vec<MergeConflict>,
    cue_moves: Vec<CueSlotMove>,
    metadata: Vec<SqlValue>,
    revision: Revision,
}

impl DuplicateMergePreview {
    pub fn kept(&self) -> &Path {
        &self.kept.path
    }

    pub fn duplicates(&self) -> impl Iterator<Item = &Path> {
        self.duplicates.iter().map(|file| file.path.as_path())
    }

    /// Metadata conflicts block the entire merge, leaving both records available.
    pub fn conflicts(&self) -> &[MergeConflict] {
        &self.conflicts
    }

    /// Proposed moves to free cue slots. Applying these requires explicit approval.
    pub fn cue_moves(&self) -> &[CueSlotMove] {
        &self.cue_moves
    }
}

#[derive(Debug)]
struct MediaFile {
    path: PathBuf,
    key: String,
    fingerprint: FileFingerprint,
}

/// Find sets of byte-identical, nonempty audio files represented in the database.
/// The size and end samples only narrow the search. Each reported group is
/// confirmed by comparing the complete files. Offline tracks are skipped.
pub fn detect_duplicates(db: &LibraryDb, cancelled: &dyn Fn() -> bool) -> Result<DuplicateScan> {
    let mut statement = db
        .conn
        .prepare("SELECT path FROM tracks WHERE media_kind = 'audio' ORDER BY path_key")
        .map_err(sql_error)?;
    let paths = statement
        .query_map([], |row| Ok(PathBuf::from(row.get::<_, String>(0)?)))
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    let mut scan = DuplicateScan::default();
    let mut sizes = BTreeMap::<u64, Vec<PathBuf>>::new();
    for path in paths {
        check_cancelled(cancelled)?;
        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() && metadata.len() > 0 => {
                sizes.entry(metadata.len()).or_default().push(path);
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => scan.unreadable.push(path),
            _ => {}
        }
    }
    for (size, paths) in sizes.into_iter().filter(|(_, paths)| paths.len() > 1) {
        let mut buckets = BTreeMap::<u64, Vec<Vec<PathBuf>>>::new();
        for path in paths {
            check_cancelled(cancelled)?;
            let Ok(sample) = sample_file(&path, size) else {
                scan.unreadable.push(path);
                continue;
            };
            let groups = buckets.entry(sample).or_default();
            let mut matched = None;
            for (index, group) in groups.iter().enumerate() {
                match same_bytes(&group[0], &path) {
                    Ok(true) => {
                        matched = Some(index);
                        break;
                    }
                    Ok(false) => {}
                    Err(_) => {
                        scan.unreadable.push(group[0].clone());
                        scan.unreadable.push(path.clone());
                    }
                }
            }
            if let Some(index) = matched {
                groups[index].push(path);
            } else {
                groups.push(vec![path]);
            }
        }
        scan.groups.extend(
            buckets
                .into_values()
                .flatten()
                .filter(|paths| paths.len() > 1)
                .map(|paths| DuplicateGroup { paths }),
        );
    }
    scan.unreadable.sort();
    scan.unreadable.dedup();
    scan.groups.sort_by(|a, b| a.paths[0].cmp(&b.paths[0]));
    Ok(scan)
}

fn check_cancelled(cancelled: &dyn Fn() -> bool) -> Result<()> {
    if cancelled() {
        Err("Duplicate search cancelled".into())
    } else {
        Ok(())
    }
}

fn sample_file(path: &Path, size: u64) -> io::Result<u64> {
    let mut file = File::open(path)?;
    let mut bytes = [0u8; 4096];
    let count = size.min(bytes.len() as u64) as usize;
    let mut hash = DefaultHasher::new();
    file.read_exact(&mut bytes[..count])?;
    bytes[..count].hash(&mut hash);
    if size > bytes.len() as u64 {
        file.seek(SeekFrom::End(-(bytes.len() as i64)))?;
        file.read_exact(&mut bytes)?;
        bytes.hash(&mut hash);
    }
    Ok(hash.finish())
}

fn same_bytes(left: &Path, right: &Path) -> io::Result<bool> {
    let mut left = File::open(left)?;
    let mut right = File::open(right)?;
    let mut remaining = left.metadata()?.len();
    if remaining == 0 || remaining != right.metadata()?.len() {
        return Ok(false);
    }
    let mut a = [0u8; 16 * 1024];
    let mut b = [0u8; 16 * 1024];
    while remaining > 0 {
        let count = remaining.min(a.len() as u64) as usize;
        left.read_exact(&mut a[..count])?;
        right.read_exact(&mut b[..count])?;
        if a[..count] != b[..count] {
            return Ok(false);
        }
        remaining -= count as u64;
    }
    Ok(left.read(&mut a[..1])? == 0 && right.read(&mut b[..1])? == 0)
}

// Conflicting non-null fields are shown in the preview and block the merge. File
// fingerprint fields come from the kept file, and play history is consolidated.
const METADATA: &[&str] = &[
    "in_library",
    "title",
    "artist",
    "album",
    "format",
    "duration_secs",
    "bpm",
    "musical_key",
    "genre",
    "riddim",
    "art_hash",
    "added_at",
    "last_played_at",
    "play_count",
    "analysis_json",
    "saved_loops_json",
    "rating",
    "track_color",
    "comments",
    "deep_audit_version",
    "deep_audit_json",
];

fn read_media(conn: &Connection, path: &Path) -> Result<(MediaFile, Vec<SqlValue>)> {
    let key = path_cache_key(path);
    let sql = format!(
        "SELECT path, {} FROM tracks WHERE path_key = ?1 AND media_kind = 'audio'",
        METADATA.join(", ")
    );
    let (path, metadata) = conn
        .query_row(&sql, [&key], |row| {
            let path = PathBuf::from(row.get::<_, String>(0)?);
            let metadata = (1..=METADATA.len())
                .map(|i| row.get(i))
                .collect::<rusqlite::Result<Vec<SqlValue>>>()?;
            Ok((path, metadata))
        })
        .map_err(|error| format!("Read track {}: {error}", path.display()))?;
    let fingerprint = FileFingerprint::from_metadata(&file_metadata(&path)?);
    Ok((
        MediaFile {
            path,
            key,
            fingerprint,
        },
        metadata,
    ))
}

/// Preview a merge of one or more byte-identical audio tracks into the selected track.
/// Lossy metadata conflicts block apply. Distinct cues sharing a slot can move into
/// unused slots when the reviewed moves are explicitly approved.
pub fn preview_duplicate_merge(
    db: &LibraryDb,
    keep: &Path,
    remove: &[PathBuf],
) -> Result<DuplicateMergePreview> {
    if remove.is_empty() {
        return Err("Select at least one duplicate to merge.".into());
    }
    let revision = Revision::read(&db.conn)?;
    let (kept, metadata) = read_media(&db.conn, keep)?;
    let mut keys = BTreeSet::from([kept.key.clone()]);
    let mut preview = DuplicateMergePreview {
        kept,
        duplicates: Vec::new(),
        conflicts: Vec::new(),
        cue_moves: Vec::new(),
        metadata,
        revision,
    };
    let mut analyses = Vec::new();
    for path in remove {
        let (duplicate, metadata) = read_media(&db.conn, path)?;
        if !keys.insert(duplicate.key.clone()) {
            return Err(format!("Track selected more than once: {}", path.display()));
        }
        verify_identical(&preview.kept, &duplicate)?;
        let titles = [stem(&preview.kept.path), stem(&duplicate.path)];
        for ((field, kept), value) in METADATA.iter().zip(&mut preview.metadata).zip(metadata) {
            if *field == "analysis_json" {
                analyses.push((duplicate.path.clone(), value));
            } else if field.starts_with("deep_audit") {
                // The cached result names its own file, so it never moves to another entry.
            } else if *field == "title" {
                if !merge_title(kept, value, &titles) {
                    preview.conflicts.push(MergeConflict {
                        source: duplicate.path.clone(),
                        field: "title".into(),
                    });
                }
            } else if !merge_field(field, kept, value) {
                preview.conflicts.push(MergeConflict {
                    source: duplicate.path.clone(),
                    field: (*field).into(),
                });
            }
        }
        preview.duplicates.push(duplicate);
    }
    merge_analysis(&mut preview, analyses)?;
    preview.revision.check(&db.conn)?;
    Ok(preview)
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A title that only repeats the file name is a placeholder, so it gives way to a real one.
fn merge_title(kept: &mut SqlValue, other: SqlValue, stems: &[String; 2]) -> bool {
    let placeholder =
        |value: &SqlValue, stem: &String| matches!(value, SqlValue::Text(title) if title == stem);
    if placeholder(&other, &stems[1]) {
        return true;
    }
    if placeholder(kept, &stems[0]) {
        *kept = other;
        return true;
    }
    merge_field("title", kept, other)
}

fn merge_field(field: &str, kept: &mut SqlValue, other: SqlValue) -> bool {
    if other == SqlValue::Null || *kept == other {
        // Equal play counts still represent separate histories.
        if field == "play_count"
            && let SqlValue::Integer(count) = other
        {
            return add_count(kept, count);
        }
        return true;
    }
    if *kept == SqlValue::Null {
        *kept = other;
        return true;
    }
    if let (SqlValue::Integer(left), SqlValue::Integer(right)) = (&mut *kept, &other) {
        match field {
            "in_library" | "last_played_at" => *left = (*left).max(*right),
            "added_at" => *left = (*left).min(*right),
            "play_count" => return add_count(kept, *right),
            _ => return false,
        }
        return true;
    }
    if kept == &SqlValue::Text(String::new()) {
        *kept = other;
        return true;
    }
    if matches!(&other, SqlValue::Text(value) if value.is_empty()) {
        return true;
    }
    false
}

fn add_count(kept: &mut SqlValue, other: i64) -> bool {
    if let SqlValue::Integer(count) = kept
        && let Some(sum) = count.checked_add(other)
    {
        *count = sum;
        true
    } else {
        false
    }
}

fn analysis_object(value: SqlValue) -> Result<Map<String, Value>> {
    match value {
        SqlValue::Null => Ok(Map::new()),
        SqlValue::Text(json) => serde_json::from_str(&json)
            .map_err(|error| format!("Cannot merge invalid track analysis: {error}")),
        _ => Err("Invalid track analysis storage".into()),
    }
}

fn merge_analysis(
    preview: &mut DuplicateMergePreview,
    analyses: Vec<(PathBuf, SqlValue)>,
) -> Result<()> {
    let index = METADATA
        .iter()
        .position(|field| *field == "analysis_json")
        .unwrap();
    let original = preview.metadata[index].clone();
    if original == SqlValue::Null && analyses.iter().all(|(_, value)| *value == SqlValue::Null) {
        return Ok(());
    }
    let mut kept = analysis_object(original)?;
    let mut cues = BTreeMap::new();
    let mut collisions = Vec::new();
    let kept_path = preview.kept.path.clone();
    collect_cues(
        &mut kept,
        &kept_path,
        &mut cues,
        &mut collisions,
        &mut preview.conflicts,
    )?;
    for (path, value) in analyses {
        let mut other = analysis_object(value)?;
        collect_cues(
            &mut other,
            &path,
            &mut cues,
            &mut collisions,
            &mut preview.conflicts,
        )?;
        for (field, value) in other {
            if value.is_null() {
                continue;
            }
            let existing = kept.entry(field.clone()).or_insert(Value::Null);
            if existing.is_null() {
                *existing = value;
            } else if *existing != value {
                preview.conflicts.push(MergeConflict {
                    source: path.clone(),
                    field: format!("analysis.{field}"),
                });
            }
        }
    }
    for (source, from, mut cue) in collisions {
        if let Some(to) = (0..HOT_CUE_SLOTS).find(|slot| !cues.contains_key(slot)) {
            cue.insert("index".into(), Value::from(to));
            cues.insert(to, cue);
            preview.cue_moves.push(CueSlotMove { source, from, to });
        } else {
            preview.conflicts.push(MergeConflict {
                source,
                field: format!("hot cue slot {} (no free slot)", from + 1),
            });
        }
    }
    kept.insert(
        "hot_cues".into(),
        Value::Array(cues.into_values().map(Value::Object).collect()),
    );
    preview.metadata[index] = SqlValue::Text(Value::Object(kept).to_string());
    Ok(())
}

fn collect_cues(
    analysis: &mut Map<String, Value>,
    source: &Path,
    cues: &mut BTreeMap<u8, Map<String, Value>>,
    collisions: &mut Vec<(PathBuf, u8, Map<String, Value>)>,
    conflicts: &mut Vec<MergeConflict>,
) -> Result<()> {
    let Some(raw) = analysis.remove("hot_cues") else {
        return Ok(());
    };
    let Value::Array(raw) = raw else {
        return Err(format!("Invalid hot cue list on {}", source.display()));
    };
    let mut seen = BTreeSet::new();
    for value in raw {
        let Value::Object(mut cue) = value else {
            return Err(format!("Invalid hot cue on {}", source.display()));
        };
        let slot = cue
            .get("index")
            .map_or(Some(0), Value::as_u64)
            .and_then(|index| u8::try_from(index).ok())
            .filter(|index| *index < HOT_CUE_SLOTS);
        let Some(slot) = slot else {
            conflicts.push(MergeConflict {
                source: source.to_path_buf(),
                field: "unsupported hot cue slot".into(),
            });
            continue;
        };
        cue.insert("index".into(), Value::from(slot));
        if !seen.insert(slot) {
            conflicts.push(MergeConflict {
                source: source.to_path_buf(),
                field: format!("repeated hot cue slot {}", slot + 1),
            });
            continue;
        }
        match cues.entry(slot) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(cue);
            }
            std::collections::btree_map::Entry::Occupied(entry) if entry.get() != &cue => {
                collisions.push((source.to_path_buf(), slot, cue));
            }
            _ => {}
        }
    }
    Ok(())
}

fn verify_identical(kept: &MediaFile, duplicate: &MediaFile) -> Result<()> {
    if kept.fingerprint.size != duplicate.fingerprint.size
        || !same_bytes(&kept.path, &duplicate.path)
            .map_err(|error| format!("Compare audio files: {error}"))?
    {
        return Err(format!(
            "Audio files differ: {} and {}",
            kept.path.display(),
            duplicate.path.display()
        ));
    }
    check_fingerprint(kept)?;
    check_fingerprint(duplicate)
}

fn check_fingerprint(file: &MediaFile) -> Result<()> {
    if FileFingerprint::from_metadata(&file_metadata(&file.path)?) == file.fingerprint {
        Ok(())
    } else {
        Err(format!(
            "Audio file changed after the preview: {}",
            file.path.display()
        ))
    }
}

/// Apply a reviewed, conflict-free merge. `approve_cue_moves` must only be true
/// after the reviewer accepts the slot changes. Keeps every audio file on disk.
pub fn apply_duplicate_merge(
    db: &mut LibraryDb,
    preview: &DuplicateMergePreview,
    approve_cue_moves: bool,
) -> Result<usize> {
    if !preview.conflicts.is_empty() {
        return Err("Resolve the metadata conflicts before merging these tracks.".into());
    }
    if !approve_cue_moves && !preview.cue_moves.is_empty() {
        return Err("Review and approve the hot cue slot changes before merging.".into());
    }
    preview.revision.check(&db.conn)?;
    for duplicate in &preview.duplicates {
        verify_identical(&preview.kept, duplicate)?;
    }
    let tx = db
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql_error)?;
    preview.revision.check(&tx)?;
    check_fingerprint(&preview.kept)?;
    let (mtime, size) = fingerprint_values(preview.kept.fingerprint)?;
    let columns = METADATA
        .iter()
        .enumerate()
        .map(|(i, field)| format!("{field} = ?{}", i + 4))
        .collect::<Vec<_>>()
        .join(", ");
    let sql =
        format!("UPDATE tracks SET file_mtime = ?2, file_size = ?3, {columns} WHERE path_key = ?1");
    let args = [
        SqlValue::Text(preview.kept.key.clone()),
        mtime.map_or(SqlValue::Null, SqlValue::Integer),
        SqlValue::Integer(size),
    ];
    if tx
        .execute(&sql, params_from_iter(args.iter().chain(&preview.metadata)))
        .map_err(sql_error)?
        != 1
    {
        return Err("The track to keep is no longer in the library.".into());
    }
    let path = preview
        .kept
        .path
        .to_str()
        .ok_or("Kept track path must be Unicode")?;
    let mut replacements = BTreeMap::new();
    for duplicate in &preview.duplicates {
        check_fingerprint(duplicate)?;
        merge_memberships(&tx, &duplicate.key, &preview.kept.key)?;
        replacements.insert(
            duplicate.key.as_str(),
            (path, Some(preview.kept.fingerprint)),
        );
        if tx
            .execute("DELETE FROM tracks WHERE path_key = ?1", [&duplicate.key])
            .map_err(sql_error)?
            != 1
        {
            return Err("A duplicate is no longer in the library.".into());
        }
    }
    rewrite_imported(&tx, &replacements)?;
    tx.commit().map_err(sql_error)?;
    Ok(preview.duplicates.len())
}

fn merge_memberships(conn: &Connection, old: &str, new: &str) -> Result<()> {
    for sql in [
        "INSERT INTO track_tags (path_key, tag, position)
         SELECT ?2, tag, coalesce((SELECT max(position) FROM track_tags WHERE path_key = ?2), -1)
                        + row_number() OVER (ORDER BY position, tag)
         FROM track_tags WHERE path_key = ?1
         ON CONFLICT (path_key, tag) DO NOTHING",
        "INSERT INTO crate_tracks (crate_id, path_key, position)
         SELECT crate_id, ?2, position FROM crate_tracks WHERE path_key = ?1
         ON CONFLICT (crate_id, path_key) DO NOTHING",
        "INSERT INTO prepare_tracks (path_key, position)
         SELECT ?2, position FROM prepare_tracks WHERE path_key = ?1
         ON CONFLICT (path_key) DO NOTHING",
        "INSERT INTO deck_tracks (deck, path_key)
         SELECT deck, ?2 FROM deck_tracks WHERE path_key = ?1
         ON CONFLICT (deck, path_key) DO NOTHING",
        // The user chose this entry, so no source may remove it later.
        "UPDATE import_tracks SET created = 0, path_key = ?2 WHERE path_key IN (?1, ?2)",
    ] {
        conn.execute(sql, params![old, new]).map_err(sql_error)?;
    }
    repoint_import_members(conn, old, new)?;
    repoint_decks(conn, old, new)
}
