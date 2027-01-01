use super::*;
use crate::db::LibraryDb;
use crate::track_meta::path_cache_key;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("slktr-relink-{}-{id}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn add_track(db: &LibraryDb, path: &Path, duration: f64) -> String {
    let key = path_cache_key(path);
    db.conn
        .execute(
            "INSERT INTO tracks (path_key, path, title, duration_secs, in_library)
         VALUES (?1, ?2, 'Test track', ?3, 1)",
            params![key, path.to_str().unwrap(), duration],
        )
        .unwrap();
    key
}

fn wav(path: &Path, seconds: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut wav = hound::WavWriter::create(
        path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for _ in 0..8000 * seconds {
        wav.write_sample(0i16).unwrap();
    }
    wav.finalize().unwrap();
}

fn imported(db: &LibraryDb, path: &Path) {
    let json = serde_json::json!([{
        "name": "Parent",
        "children": [{
            "name": "Shared",
            "tracks": [{"path": path, "title": "Imported title", "future_field": "keep me"}]
        }]
    }]);
    db.conn
        .execute(
            "INSERT INTO imported_crates (scope, id, name, source, playlists_json, sort_order)
         VALUES ('library', 'imported', 'Imported', 'm3u', ?1, 0)",
            [json.to_string()],
        )
        .unwrap();
}

fn assert_imported_path(db: &LibraryDb, path: &Path) {
    let json: String = db
        .conn
        .query_row("SELECT playlists_json FROM imported_crates", [], |row| {
            row.get(0)
        })
        .unwrap();
    let json: Value = serde_json::from_str(&json).unwrap();
    let track = &json[0]["children"][0]["tracks"][0];
    assert_eq!(track["path"], path.to_str().unwrap());
    assert_eq!(track["future_field"], "keep me");
    assert_eq!(track["missing"], false);
}

fn count(db: &LibraryDb, query: &str) -> i64 {
    db.conn.query_row(query, [], |row| row.get(0)).unwrap()
}

#[test]
fn prefix_rekeys_track_references_and_configured_root() {
    let dir = TempDir::new();
    let old_root = dir.0.join("Old");
    let old = old_root.join("Song.wav");
    let sibling = dir.0.join("Oldies").join("Song.wav");
    let new_root = dir.0.join("New");
    let new = new_root.join("Song.wav");
    let db_path = dir.0.join("library.db");
    wav(&new, 2);
    let mut db = LibraryDb::open(&db_path).unwrap();
    let old_key = add_track(&db, &old, 2.0);
    add_track(&db, &sibling, 2.0);
    db.conn.execute(
        "UPDATE tracks SET rating = 0, track_color = 16711935, comments = 'preserve',
         saved_loops_json = '[{}]', deep_audit_version = 1, deep_audit_json = '{}' WHERE path_key = ?1",
        [&old_key],
    ).unwrap();
    db.conn.execute(
        "INSERT INTO library_roots (scope, path_key, path, sort_order) VALUES ('library', ?1, ?2, 7)",
        params![path_cache_key(&old_root), old_root.to_str().unwrap()],
    ).unwrap();
    db.conn
        .execute("INSERT INTO prepare_tracks VALUES (?1, 3)", [&old_key])
        .unwrap();
    db.conn
        .execute("INSERT INTO decks VALUES (0, ?1, ?1, 0)", [&old_key])
        .unwrap();
    db.conn
        .execute("INSERT INTO deck_tracks VALUES (0, ?1)", [&old_key])
        .unwrap();
    imported(&db, &old);

    let preview = preview_prefix_relocation(&db, &old_root, &new_root).unwrap();
    assert_eq!(preview.rows().len(), 1);
    assert_eq!(preview.roots().len(), 1);
    assert_eq!(apply_relink(&mut db, &preview).unwrap(), 2);
    drop(db);
    let db = LibraryDb::open(&db_path).unwrap();
    let new_key = path_cache_key(&new);
    let moved: String = db
        .conn
        .query_row(
            "SELECT path_key FROM tracks WHERE rating = 0 AND track_color = 16711935
         AND comments = 'preserve' AND saved_loops_json = '[{}]' AND deep_audit_version = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(moved, new_key);
    let refs: i64 = db
        .conn
        .query_row(
            "SELECT count(*) FROM prepare_tracks p JOIN deck_tracks dt USING (path_key)
         JOIN decks d ON d.selected_key = dt.path_key AND d.loaded_key = dt.path_key
         WHERE p.path_key = ?1 AND p.position = 3",
            [&new_key],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(refs, 1);
    let root: String = db
        .conn
        .query_row(
            "SELECT path FROM library_roots WHERE sort_order = 7",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(root, new_root.to_str().unwrap());
    assert_imported_path(&db, &new);
    assert_eq!(
        count(&db, "SELECT count(*) FROM pragma_foreign_key_check"),
        0
    );
}

#[test]
fn smart_relink_ranks_lengths_and_applies_only_selected_unique_matches() {
    let dir = TempDir::new();
    let root = dir.0.join("New");
    let song = root.join("A").join("Song.wav");
    wav(&song, 2);
    wav(&root.join("B").join("Song.wav"), 5);
    wav(&root.join("A").join("Twin.wav"), 2);
    wav(&root.join("B").join("Twin.wav"), 2);
    wav(&root.join("Skip.wav"), 2);
    let mut db = LibraryDb::open_in_memory().unwrap();
    let missing = dir.0.join("Old");
    add_track(&db, &missing.join("Song.wav"), 2.0);
    let skip = add_track(&db, &missing.join("Skip.wav"), 2.0);
    add_track(&db, &missing.join("Twin.wav"), 2.0);
    let mut preview = preview_smart_relink(&db, &root).unwrap();
    assert_eq!(preview.rows().len(), 3);
    let song_row = &preview.rows()[1];
    assert_eq!(song_row.candidates[0].path, song);
    assert_eq!(song_row.candidates[0].score, 100);
    assert_eq!(song_row.candidates[1].score, 0);
    assert_eq!(preview.rows()[2].issue, Some(RelinkIssue::Ambiguous));
    assert!(preview.retain_selected(&[false, true, true]).is_err());
    preview.retain_selected(&[false, true, false]).unwrap();
    assert_eq!(apply_relink(&mut db, &preview).unwrap(), 1);
    let path: String = db
        .conn
        .query_row(
            "SELECT path FROM tracks WHERE path_key = ?1",
            [&skip],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(path, missing.join("Skip.wav").to_str().unwrap());
}

#[test]
fn prefix_collision_and_failed_batch_leave_both_records() {
    let dir = TempDir::new();
    let old = dir.0.join("Old");
    let new = dir.0.join("New");
    for name in ["A.wav", "B.wav", "C.wav"] {
        wav(&new.join(name), 1);
    }
    let mut db = LibraryDb::open_in_memory().unwrap();
    for name in ["A.wav", "B.wav", "C.wav"] {
        add_track(&db, &old.join(name), 1.0);
    }
    add_track(&db, &new.join("C.wav"), 1.0);
    db.conn
        .execute_batch(
            "CREATE TRIGGER fail_move BEFORE UPDATE OF path ON tracks
         WHEN OLD.path LIKE '%B.wav' BEGIN SELECT RAISE(ABORT, 'test rollback'); END;",
        )
        .unwrap();
    let preview = preview_prefix_relocation(&db, &old, &new).unwrap();
    assert_eq!(
        preview.rows()[2].issue,
        Some(RelinkIssue::DestinationOccupied)
    );
    assert!(apply_relink(&mut db, &preview).is_err());
    assert_eq!(
        // GLOB minds the letter case. The temporary folder of a Mac has "folders" in its path.
        count(&db, "SELECT count(*) FROM tracks WHERE path GLOB '*Old*'"),
        3
    );
    assert_eq!(count(&db, "SELECT count(*) FROM tracks"), 4);
}

#[test]
fn duplicate_merge_requires_cue_review_and_survives_reopen() {
    let dir = TempDir::new();
    let a = dir.0.join("A.wav");
    let b = dir.0.join("B.wav");
    let different = dir.0.join("C.wav");
    wav(&a, 1);
    fs::copy(&a, &b).unwrap();
    let mut bytes = fs::read(&a).unwrap();
    bytes[8000] ^= 1;
    fs::write(&different, bytes).unwrap();
    let db_path = dir.0.join("library.db");
    let mut db = LibraryDb::open(&db_path).unwrap();
    let keep = add_track(&db, &a, 1.0);
    let remove = add_track(&db, &b, 1.0);
    add_track(&db, &different, 1.0);
    for (key, second) in [(&keep, 0.25), (&remove, 0.75)] {
        let json = serde_json::json!({ "hot_cues": [{"index": 0, "position_seconds": second,
            "color": 16711680, "label": "Cue"}] });
        db.conn
            .execute(
                "UPDATE tracks SET analysis_json = ?2, play_count = 1 WHERE path_key = ?1",
                params![key, json.to_string()],
            )
            .unwrap();
    }
    db.conn
        .execute(
            "UPDATE tracks SET rating = 0, comments = 'preserve' WHERE path_key = ?1",
            [&remove],
        )
        .unwrap();
    // Untagged copies are titled after their files, and audit results name the file they describe.
    for (key, title) in [(&keep, "A"), (&remove, "B")] {
        db.conn
            .execute(
                "UPDATE tracks SET title = ?2, deep_audit_version = 1, deep_audit_json = ?2
            WHERE path_key = ?1",
                params![key, title],
            )
            .unwrap();
    }
    db.conn
        .execute_batch("INSERT INTO crates VALUES (1, 'Shared', 0), (2, 'Duplicate only', 1)")
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO crate_tracks VALUES (1, ?1, 5), (1, ?2, 8), (2, ?2, 2)",
            params![keep, remove],
        )
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO track_tags VALUES (?1, 'First', 0), (?2, 'Second', 0)",
            params![keep, remove],
        )
        .unwrap();
    db.conn
        .execute("INSERT INTO prepare_tracks VALUES (?1, 4)", [&remove])
        .unwrap();
    db.conn
        .execute("INSERT INTO deck_tracks VALUES (1, ?1)", [&remove])
        .unwrap();
    db.conn
        .execute("INSERT INTO decks VALUES (1, ?1, ?1, 0)", [&remove])
        .unwrap();
    imported(&db, &b);

    let scan = detect_duplicates(&db, &|| false).unwrap();
    assert_eq!(scan.groups.len(), 1);
    assert_eq!(scan.groups[0].paths, [a.clone(), b.clone()]);
    let preview = preview_duplicate_merge(&db, &a, std::slice::from_ref(&b)).unwrap();
    assert!(preview.conflicts().is_empty());
    assert_eq!(preview.cue_moves().len(), 1);
    assert_eq!(
        (preview.cue_moves()[0].from, preview.cue_moves()[0].to),
        (0, 1)
    );
    assert!(apply_duplicate_merge(&mut db, &preview, false).is_err());
    assert_eq!(count(&db, "SELECT count(*) FROM tracks"), 3);
    assert_eq!(apply_duplicate_merge(&mut db, &preview, true).unwrap(), 1);
    drop(db);
    let db = LibraryDb::open(&db_path).unwrap();
    assert_eq!(count(&db, "SELECT count(*) FROM tracks"), 2);
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM crate_tracks WHERE position IN (5, 2)"
        ),
        2
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM track_tags WHERE tag IN ('First', 'Second')"
        ),
        2
    );
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM prepare_tracks p JOIN deck_tracks dt USING (path_key)
        JOIN decks d ON d.selected_key = dt.path_key AND d.loaded_key = dt.path_key"
        ),
        1
    );
    let analysis: String = db.conn.query_row(
        "SELECT analysis_json FROM tracks WHERE title = 'A' AND deep_audit_json = 'A' AND play_count = 2 AND rating = 0 AND comments = 'preserve'",
        [], |row| row.get(0)).unwrap();
    let analysis: Value = serde_json::from_str(&analysis).unwrap();
    assert_eq!(analysis["hot_cues"][1]["index"], 1);
    assert_eq!(analysis["hot_cues"][1]["position_seconds"], 0.75);
    assert_eq!(analysis["hot_cues"][1]["color"], 16711680);
    assert_imported_path(&db, &a);
    assert_eq!(
        count(&db, "SELECT count(*) FROM pragma_foreign_key_check"),
        0
    );
    assert!(a.is_file() && b.is_file() && different.is_file());
}

#[test]
fn metadata_conflicts_and_queued_writes_block_duplicate_merge() {
    let dir = TempDir::new();
    let a = dir.0.join("A.wav");
    let b = dir.0.join("B.wav");
    wav(&a, 1);
    fs::copy(&a, &b).unwrap();
    let db_path = dir.0.join("library.db");
    let mut db = LibraryDb::open(&db_path).unwrap();
    let keep = add_track(&db, &a, 1.0);
    let remove = add_track(&db, &b, 1.0);
    let preview = preview_duplicate_merge(&db, &a, std::slice::from_ref(&b)).unwrap();
    let queued = LibraryDb::open(&db_path).unwrap();
    queued
        .conn
        .execute(
            "UPDATE tracks SET saved_loops_json = '[1]' WHERE path_key = ?1",
            [&keep],
        )
        .unwrap();
    queued
        .conn
        .execute(
            "UPDATE tracks SET saved_loops_json = '[2]' WHERE path_key = ?1",
            [&remove],
        )
        .unwrap();
    assert!(apply_duplicate_merge(&mut db, &preview, true).is_err());
    let preview = preview_duplicate_merge(&db, &a, &[b]).unwrap();
    assert_eq!(preview.conflicts()[0].field, "saved_loops_json");
    assert!(apply_duplicate_merge(&mut db, &preview, true).is_err());
    assert_eq!(
        count(
            &db,
            "SELECT count(*) FROM tracks WHERE saved_loops_json IS NOT NULL"
        ),
        2
    );
}
