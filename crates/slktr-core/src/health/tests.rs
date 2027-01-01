use super::*;
use crate::art_cache::ArtCache;
use crate::crate_list::CrateEntry;
use crate::track_meta::path_cache_key;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "slktr-health-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn add_track(db: &mut LibraryDb, path: &Path) {
    let entry = CrateEntry::from_path(path.to_path_buf()).unwrap();
    db.upsert_track(&entry).unwrap();
}

fn write_wav(path: &Path, frames: usize, tones: &[usize]) {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for frame in 0..frames {
        let sample: f64 = tones
            .iter()
            .map(|&frequency| {
                (std::f64::consts::TAU * frequency as f64 * frame as f64 / 48_000.0).sin() * 2000.0
            })
            .sum();
        writer.write_sample(sample as i16).unwrap();
        writer.write_sample(-sample as i16).unwrap();
    }
    writer.finalize().unwrap();
}

#[test]
fn fast_scan_reports_file_reference_and_art_issues_in_stable_order() {
    let directory = TestDir::new();
    let mut db = LibraryDb::open_in_memory().unwrap();
    let good = directory.0.join("good.wav");
    let missing = directory.0.join("a-missing.wav");
    let empty = directory.0.join("b-empty.wav");
    let broken = directory.0.join("c-broken.wav");
    write_wav(&good, 1024, &[440]);
    fs::write(&empty, []).unwrap();
    fs::write(&broken, b"unrecognizable audio data").unwrap();
    for path in [&broken, &empty, &good, &missing] {
        add_track(&mut db, path);
    }
    db.conn
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO prepare_tracks VALUES ('missing-row', 0);
             INSERT INTO track_tags VALUES ('missing-row', 'first', 0);
             INSERT INTO track_tags VALUES ('missing-row', 'second', 1);
             PRAGMA foreign_keys = ON;",
        )
        .unwrap();
    let art = ArtCache::with_root(directory.0.join("art"));
    art.put("valid", b"GIF89a").unwrap();
    art.put("broken", b"GIF89a").unwrap();
    let dead = art.root().join("br").join("broken.gif");
    fs::write(&dead, b"invalid").unwrap();
    let before = fs::metadata(art.root().join("va/valid.gif"))
        .unwrap()
        .modified()
        .unwrap();
    let report = scan_library(&db, art.root(), &|| false).unwrap();
    assert_eq!(report.tracks_checked, 4);
    assert_eq!(
        report.issues,
        [
            HealthIssue::MissingFile(missing),
            HealthIssue::EmptyFile(empty),
            HealthIssue::UnreadableHeader(broken),
            HealthIssue::OrphanedReference {
                table: "prepare_tracks".into(),
                path_key: "missing-row".into(),
                owner: None,
            },
            HealthIssue::OrphanedReference {
                table: "track_tags".into(),
                path_key: "missing-row".into(),
                owner: None,
            },
            HealthIssue::DeadArtEntry(dead),
        ]
    );
    assert_eq!(
        scan_library(&db, art.root(), &|| false).unwrap().issues,
        report.issues
    );
    assert_eq!(
        fs::metadata(art.root().join("va/valid.gif"))
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
}

#[test]
fn a_record_that_nothing_shows_is_not_counted() {
    let directory = TestDir::new();
    let mut db = LibraryDb::open_in_memory().unwrap();
    let names = ["library", "queue", "deck", "tree", "hidden"];
    for name in names {
        add_track(&mut db, &directory.0.join(format!("{name}.wav")));
    }
    let key = |name: &str| path_cache_key(&directory.0.join(format!("{name}.wav")));
    db.conn
        .execute(
            "UPDATE tracks SET in_library = path_key = ?1",
            [key("library")],
        )
        .unwrap();
    db.conn
        .execute("INSERT INTO prepare_tracks VALUES (?1, 0)", [key("queue")])
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO deck_tracks (deck, path_key) VALUES (0, ?1)",
            [key("deck")],
        )
        .unwrap();
    let mut playlist = ImportedPlaylist::new("Old import");
    playlist.tracks.push(crate::track_meta::ImportedTrack {
        path: directory.0.join("tree.wav"),
        ..Default::default()
    });
    let json = |text: &str| {
        db.conn
            .execute(
                "INSERT OR REPLACE INTO imported_crates
                    (scope, id, name, source, origin, playlists_json, sort_order)
                 VALUES ('library', 'm3u:x', 'x', 'm3u', NULL, ?1, 0)",
                [text],
            )
            .unwrap();
        scan_library(&db, &directory.0.join("art"), &|| false).unwrap()
    };
    let report = json(&serde_json::to_string(&[playlist]).unwrap());
    assert_eq!(report.tracks_checked, 4);
    assert_eq!(report.issues.len(), 4);
    let hidden = HealthIssue::MissingFile(directory.0.join("hidden.wav"));
    assert!(!report.issues.contains(&hidden));
    assert_eq!(
        json("damaged").tracks_checked,
        5,
        "nothing is left out by mistake"
    );
}

#[test]
fn audio_audit_detects_cutoff_caches_silence_and_invalidates_changed_files() {
    let directory = TestDir::new();
    let mut db = LibraryDb::open_in_memory().unwrap();
    let path = directory.0.join("audit.wav");
    write_wav(&path, 16_384, &[]);
    add_track(&mut db, &path);
    assert!(audit_track(&db, &path, &|| true).is_err());
    assert_eq!(
        audit_track(&db, &path, &|| false).unwrap(),
        DeepAuditResult {
            outcome: DeepAuditOutcome::Silent,
            cached: false,
        }
    );
    assert!(audit_track(&db, &path, &|| false).unwrap().cached);

    // Keep the file size the same and set an explicit later mtime, independent of clock
    // granularity. The tones below the edge are in adjacent bands and have opposite phase
    // on the two channels.
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    write_wav(&path, 16_384, &[750, 5250, 15_235, 15_750]);
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified + std::time::Duration::from_secs(2))
        .unwrap();
    let result = audit_track(&db, &path, &|| false).unwrap();
    assert!(!result.cached);
    assert!(matches!(
        result.outcome,
        DeepAuditOutcome::PossibleBandwidthLimit { cutoff_hz: 16_000 }
    ));

    db.conn
        .execute("UPDATE tracks SET deep_audit_version = -1", [])
        .unwrap();
    assert_eq!(audit_track(&db, &path, &|| false).unwrap(), result);

    write_wav(&path, 20_480, &[440]);
    assert_eq!(
        audit_track(&db, &path, &|| false).unwrap(),
        DeepAuditResult {
            outcome: DeepAuditOutcome::NoClearCutoff,
            cached: false,
        }
    );
    fs::remove_file(&path).unwrap();
    assert!(audit_track(&db, &path, &|| false).is_err());
    let cache_cleared: bool = db
        .conn
        .query_row(
            "SELECT deep_audit_version IS NULL AND deep_audit_json IS NULL FROM tracks",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(cache_cleared);
}
