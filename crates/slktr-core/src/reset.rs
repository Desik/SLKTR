//! A reset runs only after the app worker has made a verified snapshot.
use crate::db::LibraryDb;

impl LibraryDb {
    /// Clear every library scope without deleting media or changing the schema.
    pub fn reset_library(&mut self) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        // Foreign keys cascade to tags, memberships, prepare and deck tracks.
        tx.execute_batch(
            "DELETE FROM tracks; DELETE FROM crates; DELETE FROM decks;
            DELETE FROM smart_crates; DELETE FROM library_roots; DELETE FROM imported_crates;
            DELETE FROM import_sources;",
        )
        .map_err(|e| format!("Reset failed: {e}"))?;
        tx.commit().map_err(|e| e.to_string())
    }
}

#[test]
fn reset_rolls_back_all_scopes_on_failure() {
    let mut db = LibraryDb::open_in_memory().unwrap();
    db.conn.execute_batch("INSERT INTO crates VALUES (1,'Old',1);
    INSERT INTO import_sources(format,source_path,source_path_key,mode) VALUES('xml','a','a','merge');
    CREATE TRIGGER refuse BEFORE DELETE ON import_sources BEGIN SELECT RAISE(ABORT,'busy'); END;").unwrap();
    assert!(db.reset_library().is_err());
    let count = |db: &LibraryDb| {
        db.conn
            .query_row(
                "SELECT (SELECT count(*) FROM crates)+(SELECT count(*) FROM import_sources)",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
    };
    assert_eq!(count(&db), 2);
    db.conn.execute_batch("DROP TRIGGER refuse").unwrap();
    db.reset_library().unwrap();
    assert_eq!(count(&db), 0);
}
