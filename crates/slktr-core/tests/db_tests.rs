//! Integration tests for the SQLite library (`slktr_core::db`).
//!
//! Every test uses its own temp directory and never touches the user's config directory.

use rusqlite::Connection;
use slktr_core::crate_list::{CrateEntry, CrateList, MediaKind, VirtualCrate};
use slktr_core::db::{LibraryDb, LibrarySnapshot, SCHEMA_VERSION};
use slktr_core::importers::TrackMove;
use slktr_core::library::{CustomCrate, LibraryState};
use slktr_core::smart_crate::{
    MatchMode, SmartCrate, SmartCrateRule, TextMatchOp, evaluate_smart_crate,
};
use slktr_core::track_meta::{
    AnalysisSource, BeatGrid, BpmMultiplier, FileFingerprint, HotCue, ImportSource,
    ImportedPlaylist, ImportedTrack, LibrarySidebarSelection, LibrarySortColumn, MusicalKey,
    SortDirection, TrackAnalysis, TrackAnalysisCache, path_cache_key,
};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

// ── Shared helpers ────────────────────────────────────────────────────────────────────────

/// Unique temp directory, removed on drop. Declare it before the connections that live in it so
/// they close first.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "slktr-db-test-{}-{name}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn listing(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn p(path: &str) -> PathBuf {
    PathBuf::from(path)
}

fn key(path: &str) -> String {
    path_cache_key(Path::new(path))
}

fn open(dir: &TempDir) -> LibraryDb {
    LibraryDb::open(&dir.file("library.db")).unwrap()
}

/// A second, raw connection for inspecting or poking tables.
fn raw(dir: &TempDir) -> Connection {
    let conn = Connection::open(dir.file("library.db")).unwrap();
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    conn
}

fn count(conn: &Connection, sql: &str, param: &str) -> i64 {
    conn.query_row(sql, [param], |row| row.get(0)).unwrap()
}

fn crate_count(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM crates", [], |row| row.get(0))
        .unwrap()
}

fn rows_of(conn: &Connection, table: &str, path: &str) -> i64 {
    count(
        conn,
        &format!("SELECT COUNT(*) FROM {table} WHERE path_key = ?1"),
        &key(path),
    )
}

fn entry(path: &str, title: &str) -> CrateEntry {
    let format = Path::new(path)
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_uppercase())
        .unwrap_or_default();
    CrateEntry {
        path: p(path),
        title: title.to_owned(),
        artist: None,
        format,
        duration: None,
        media_kind: MediaKind::Audio,
        thumb_hash: None,
    }
}

fn rich(path: &str, title: &str, artist: &str, duration: f64, art: &str) -> CrateEntry {
    CrateEntry {
        artist: Some(artist.to_owned()),
        duration: Some(duration),
        thumb_hash: Some(art.to_owned()),
        ..entry(path, title)
    }
}

fn empty() -> LibrarySnapshot {
    LibrarySnapshot::default()
}

fn apply_moves(snapshot: &mut LibrarySnapshot, moves: &[TrackMove]) {
    snapshot.library.move_tracks(moves);
    snapshot.decks[0].move_tracks(moves);
    snapshot.decks[1].move_tracks(moves);
    snapshot.analysis.move_tracks(moves);
}

/// Everything the database persists must match; runtime-only fields are ignored. Excluded
/// folders are private to the library state and are covered by `sync(..) == 0` in callers.
fn assert_same(got: &LibrarySnapshot, want: &LibrarySnapshot) {
    let (g, w) = (&got.library, &want.library);
    assert_eq!(g.entries, w.entries, "library entries");
    assert_eq!(g.folders, w.folders, "library folders");
    assert_eq!(g.virtual_crates, w.virtual_crates, "library imports");
    assert_eq!(g.prepare, w.prepare, "prepare");
    assert_eq!(g.custom_crates, w.custom_crates, "custom crates");
    assert_eq!(g.smart_crates, w.smart_crates, "smart crates");
    for (index, (g, w)) in got.decks.iter().zip(&want.decks).enumerate() {
        assert_eq!(g.entries, w.entries, "deck {index} entries");
        assert_eq!(g.folders, w.folders, "deck {index} folders");
        assert_eq!(g.selected, w.selected, "deck {index} selected");
        assert_eq!(g.loaded, w.loaded, "deck {index} loaded");
        assert_eq!(g.auto_next, w.auto_next, "deck {index} auto_next");
        assert_eq!(
            g.virtual_crates, w.virtual_crates,
            "deck {index} imported crates"
        );
    }
    assert_eq!(got.analysis, want.analysis, "analysis cache");
}

// ── Rich fixture ──────────────────────────────────────────────────────────────────────────

const ZULU: &str = "/music/zulu.mp3";
const ALPHA: &str = "/music/alpha.flac";
const CLIP: &str = "/music/clip.wav";
const MID: &str = "/crate-drive/mid.wav";
const BARE: &str = "/music/bare.mp3";
const GHOST: &str = "/external/ghost.mp3";
const SOLO: &str = "/decks/b/solo.mp3";

fn imported_track(path: &str, analysis: TrackAnalysis, missing: bool) -> ImportedTrack {
    ImportedTrack {
        title: Path::new(path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        artist: "Imported Artist".into(),
        duration: Some(61.5),
        analysis,
        missing,
        ..ImportedTrack::new(p(path))
    }
}

fn imported_crates(id: &str, source: ImportSource, origin: Option<&str>) -> VirtualCrate {
    let fingerprint = FileFingerprint {
        size: 42,
        modified_unix_ms: Some(7),
    };
    let mut analysis = TrackAnalysis::new(fingerprint);
    analysis.bpm = Some(100.0);
    analysis.hot_cues = vec![HotCue {
        index: 1,
        position_seconds: 3.5,
        label: Some("In".into()),
        color: Some(0x112233),
    }];
    let mut nested = ImportedPlaylist::new("Nested");
    nested.tracks = vec![imported_track(GHOST, analysis.clone(), false)];
    let mut set = ImportedPlaylist::new("Set");
    set.tracks = vec![
        imported_track(ZULU, analysis, false),
        imported_track("/gone/missing.mp3", TrackAnalysis::default(), true),
    ];
    set.children = vec![nested];
    VirtualCrate {
        id: id.into(),
        name: format!("Import {id}"),
        source,
        origin: origin.map(p),
        playlists: vec![set, ImportedPlaylist::new("Empty")],
    }
}

fn smart_crates() -> Vec<SmartCrate> {
    vec![
        SmartCrate {
            id: "s-all".into(),
            name: "All rules".into(),
            match_mode: MatchMode::All,
            rules: vec![
                SmartCrateRule::Bpm {
                    min: Some(120.0),
                    max: Some(135.0),
                    half_double: true,
                },
                SmartCrateRule::Key {
                    key: "8A".into(),
                    harmonic: true,
                },
                SmartCrateRule::Genre {
                    op: TextMatchOp::Equals,
                    value: "Dancehall".into(),
                },
                SmartCrateRule::RiddimTag {
                    op: TextMatchOp::NotContains,
                    value: "zinc".into(),
                },
            ],
        },
        SmartCrate {
            id: "s-any".into(),
            name: "Any rules".into(),
            match_mode: MatchMode::Any,
            rules: vec![
                SmartCrateRule::Genre {
                    op: TextMatchOp::Contains,
                    value: "dance".into(),
                },
                SmartCrateRule::RiddimTag {
                    op: TextMatchOp::NotEquals,
                    value: "x".into(),
                },
                SmartCrateRule::Bpm {
                    min: None,
                    max: Some(75.0),
                    half_double: false,
                },
            ],
        },
    ]
}

fn fixture() -> LibrarySnapshot {
    let zulu = CrateEntry {
        format: "MP3".into(),
        ..rich(ZULU, "Zulu", "Z Artist", 201.5, "abc123")
    };
    let alpha = rich(ALPHA, "Alpha", "Alpha Band", 180.25, "def456");
    let clip = CrateEntry {
        media_kind: MediaKind::Video,
        ..rich(CLIP, "Clip", "Video Artist", 95.0, "vid789")
    };
    let mid = entry(MID, "Mid");
    let solo = entry(SOLO, "Solo");

    let mut library = LibraryState::new();
    library.folders = vec![p("/music"), p("/crate-drive")];
    assert!(library.remove_folder(&p("/music/skip")));
    library.entries = vec![
        zulu.clone(),
        alpha.clone(),
        clip.clone(),
        mid.clone(),
        entry(BARE, "Bare"),
    ];
    library.custom_crates = vec![
        CustomCrate {
            name: "Warm-up".into(),
            tracks: vec![p(ZULU), p(ALPHA), p(GHOST)],
        },
        CustomCrate {
            name: "Peak".into(),
            tracks: vec![p(CLIP)],
        },
    ];
    library.prepare = vec![p(CLIP), p(ZULU), p(GHOST)];
    library.smart_crates = smart_crates();
    library.virtual_crates = vec![
        imported_crates(
            "rekordbox:/exports/rb.xml",
            ImportSource::Rekordbox,
            Some("/exports/rb.xml"),
        ),
        imported_crates("serato:lists", ImportSource::Serato, None),
    ];
    library.invalidate_indexes();

    let mut deck_a = CrateList::new();
    deck_a.entries = vec![mid, zulu];
    deck_a.folders = vec![p("/music")];
    deck_a.selected = 1;
    deck_a.loaded = Some(0);
    deck_a.auto_next = true;
    deck_a.virtual_crates = vec![imported_crates("m3u:a", ImportSource::M3u, Some("/a.m3u"))];
    let mut deck_b = CrateList::new();
    deck_b.entries = vec![alpha, solo];
    deck_b.folders = vec![p("/decks/b")];
    deck_b.selected = 1;
    deck_b.virtual_crates = vec![imported_crates("m3u:b", ImportSource::M3u, None)];

    let mut analysis = TrackAnalysisCache::new();
    let fingerprint = FileFingerprint {
        size: 5_000_000,
        modified_unix_ms: Some(1_700_000_000_123),
    };
    let mut variable = TrackAnalysis::new(fingerprint);
    variable.bpm = Some(128.0);
    variable.bpm_confidence = 0.8;
    variable.beat_grid = Some(BeatGrid::variable(
        128.0,
        0.25,
        vec![0.25, 0.72, 1.2],
        vec![0.25],
        vec![0.25],
    ));
    variable.hot_cues = vec![
        HotCue {
            index: 0,
            position_seconds: 12.5,
            label: Some("Drop".into()),
            color: Some(0x00FF_8800),
        },
        HotCue {
            index: 3,
            position_seconds: 64.0,
            label: None,
            color: None,
        },
    ];
    variable.key = Some(MusicalKey::minor(9));
    variable.key_confidence = 0.6;
    variable.bpm_multiplier = BpmMultiplier::Double;
    variable.downbeat_offset = 0.25;
    variable.source = AnalysisSource::Audio;
    variable.artist = Some("Analysis Artist".into());
    variable.genre = Some("Dancehall".into());
    variable.riddim = Some("Fever".into());
    variable.tags = vec!["dub".into(), "heavy".into()];
    analysis.insert(p(ZULU), fingerprint, variable);

    let fingerprint = FileFingerprint {
        size: 3_000_000,
        modified_unix_ms: None,
    };
    let mut constant = TrackAnalysis::new(fingerprint);
    constant.bpm = Some(70.0);
    constant.bpm_confidence = 0.9;
    constant.beat_grid = BeatGrid::constant(140.0, 0.1);
    constant.key = Some(MusicalKey::major(0));
    constant.bpm_multiplier = BpmMultiplier::Half;
    constant.source = AnalysisSource::Tags;
    analysis.insert(p(ALPHA), fingerprint, constant);

    let tags_only = TrackAnalysis {
        riddim: Some("Zinc".into()),
        tags: vec!["x".into()],
        ..TrackAnalysis::default()
    };
    analysis.insert(p(GHOST), FileFingerprint::default(), tags_only);

    LibrarySnapshot {
        library,
        decks: [deck_a, deck_b],
        analysis,
    }
}

// ── 1. Full snapshot round trip ───────────────────────────────────────────────────────────

#[test]
fn snapshot_round_trips_and_runtime_state_starts_fresh() {
    let dir = TempDir::new("roundtrip");
    let mut db = open(&dir);
    let mut saved = fixture();

    // Runtime-only state must not be stored.
    saved.library.selection = LibrarySidebarSelection::CustomCrate("Peak".into());
    saved.library.search_text = "zul".into();
    saved.library.played_tracks.insert(key(ZULU));
    saved
        .library
        .expanded_nodes
        .insert(LibrarySidebarSelection::Folder(p("/music")));
    saved.library.sort_column = LibrarySortColumn::Bpm;
    saved.library.sort_direction = SortDirection::Desc;
    saved.library.key_match_only = true;
    saved.library.bpm_window_pct = Some(3.0);
    saved.decks[0].expanded.insert(p("/music"));

    assert!(db.sync(&empty(), &saved).unwrap() > 0);
    let loaded = db.load().unwrap();
    assert_same(&loaded, &saved);

    let library = &loaded.library;
    assert_eq!(library.selection, LibrarySidebarSelection::AllTracks);
    assert!(library.search_text.is_empty());
    assert!(library.played_tracks.is_empty());
    assert!(library.expanded_nodes.is_empty());
    assert_eq!(library.sort_column, LibrarySortColumn::Default);
    assert_eq!(library.sort_direction, SortDirection::Asc);
    assert!(!library.key_match_only);
    assert_eq!(library.bpm_window_pct, None);
    assert!(loaded.decks[0].expanded.is_empty());

    assert!(!library.folder_includes(&p("/music"), &p("/music/skip/a.mp3")));
    assert!(library.folder_includes(&p("/music"), &p("/music/zulu.mp3")));
    assert_eq!(library.entries[2].media_kind, MediaKind::Video);

    // Loaded and saved are indistinguishable to the diff, including the private excluded roots.
    assert_eq!(db.sync(&loaded, &saved).unwrap(), 0);
    assert_eq!(db.sync(&saved, &loaded).unwrap(), 0);

    drop(db);
    let reopened = open(&dir).load().unwrap();
    assert_same(&reopened, &saved);
}

// ── 2. Incremental sync ───────────────────────────────────────────────────────────────────

#[test]
fn sync_is_atomic_and_incremental() {
    {
        // Sync writes only the difference.
        let dir = TempDir::new("incremental");
        let mut db = open(&dir);
        db.sync(&empty(), &fixture()).unwrap();
        let prev = db.load().unwrap();

        let mut next = prev.clone();
        // ALPHA is still used by a crate and deck B; BARE is referenced by nothing.
        next.library
            .entries
            .retain(|e| e.path != p(BARE) && e.path != p(ALPHA));
        next.library
            .entries
            .push(entry("/music/newcomer.mp3", "Newcomer"));
        next.library.custom_crates[1].name = "PEAK".into();
        next.library.prepare.reverse();
        next.analysis.set_track_tags(
            &p(ZULU),
            Some("Dancehall".into()),
            Some("Fever".into()),
            vec!["dub".into(), "wobble".into()],
        );
        assert!(next.analysis.remove(&p(ALPHA)).is_some());
        next.library.smart_crates.retain(|s| s.id != "s-any");
        next.library.invalidate_indexes();

        // Another process edits a track this process never touched.
        let other = raw(&dir);
        other
            .execute(
                "UPDATE tracks SET play_count = 7, title = 'Renamed elsewhere' WHERE path_key = ?1",
                [key(MID)],
            )
            .unwrap();
        let mut expected = next.clone();
        for e in expected
            .library
            .entries
            .iter_mut()
            .chain(expected.decks[0].entries.iter_mut())
            .filter(|e| e.path == p(MID))
        {
            e.title = "Renamed elsewhere".into();
        }

        assert!(db.sync(&prev, &next).unwrap() > 0);
        let loaded = db.load().unwrap();
        assert_same(&loaded, &expected);
        assert_eq!(db.sync(&loaded, &expected).unwrap(), 0);

        assert_eq!(rows_of(&other, "tracks", BARE), 0, "unreferenced row gone");
        let (in_library, bpm_set, json_set): (bool, bool, bool) = other
            .query_row(
                "SELECT in_library, bpm IS NOT NULL, analysis_json IS NOT NULL
             FROM tracks WHERE path_key = ?1",
                [key(ALPHA)],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert!(!in_library && !bpm_set && !json_set, "kept as a plain row");
        let play_count: i64 = other
            .query_row(
                "SELECT play_count FROM tracks WHERE path_key = ?1",
                [key(MID)],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            play_count, 7,
            "untouched row keeps the other writer's value"
        );
        let names: Vec<String> = other
            .prepare("SELECT name FROM crates ORDER BY sort_order")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(names, ["Warm-up", "PEAK"]);
    }
    {
        // Failed sync persists nothing and can be retried.
        let dir = TempDir::new("atomic");
        let mut db = open(&dir);
        db.sync(&empty(), &fixture()).unwrap();
        let prev = db.load().unwrap();

        let mut next = prev.clone();
        next.library
            .entries
            .push(entry("/music/new1.mp3", "New One"));
        next.library.custom_crates.push(CustomCrate {
            name: "Fresh".into(),
            tracks: vec![p("/music/new1.mp3"), p(ZULU)],
        });
        next.library.prepare.push(p("/music/new1.mp3"));
        next.library.smart_crates.push(SmartCrate {
            id: "s-new".into(),
            name: "New".into(),
            match_mode: MatchMode::All,
            rules: vec![],
        });
        next.analysis
            .set_track_tags(&p(ZULU), None, Some("Other".into()), vec!["z".into()]);
        next.decks[1].auto_next = true;
        next.library.invalidate_indexes();

        // Earlier tables are written before the smart crate insert hits the trigger.
        let other = raw(&dir);
        other
            .execute_batch(
                "CREATE TRIGGER boom BEFORE INSERT ON smart_crates
             BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )
            .unwrap();
        let error = db.sync(&prev, &next).expect_err("sync must fail");
        assert!(error.contains("boom"), "{error}");
        assert_same(&db.load().unwrap(), &prev);
        assert_eq!(rows_of(&other, "tracks", "/music/new1.mp3"), 0);
        assert_eq!(
            count(
                &other,
                "SELECT COUNT(*) FROM crates WHERE name = ?1",
                "Fresh"
            ),
            0
        );

        other.execute_batch("DROP TRIGGER boom;").unwrap();
        assert!(db.sync(&prev, &next).unwrap() > 0);
        let loaded = db.load().unwrap();
        assert_same(&loaded, &next);
        assert_eq!(db.sync(&loaded, &next).unwrap(), 0);
    }
}

// ── 3. Targeted analysis merge ────────────────────────────────────────────────────────────

#[test]
fn merge_analysis_keeps_user_tags_and_matches_the_in_memory_cache() {
    let dir = TempDir::new("merge");
    let mut db = open(&dir);
    let path = p("/music/dub.mp3");
    let fingerprint = FileFingerprint {
        size: 1000,
        modified_unix_ms: Some(10),
    };
    let messy_tags: Vec<String> = [" Dub ", "dub", "DUB", "Heavy   Bass", "   ", "heavy bass"]
        .map(String::from)
        .to_vec();
    let mut incoming = TrackAnalysis::new(fingerprint);
    incoming.bpm = Some(142.0);
    incoming.key = Some(MusicalKey::minor(2));
    incoming.riddim = Some("Other".into());
    incoming.tags = vec!["incoming".into()];

    // The same calls on a plain cache are the oracle.
    let mut oracle = TrackAnalysisCache::new();
    oracle.set_track_tags(
        &path,
        Some("  Dance   Hall ".into()),
        Some("  Cure  ".into()),
        messy_tags.clone(),
    );
    oracle.merge_analysis(path.clone(), fingerprint, incoming.clone());

    db.set_track_tags(
        &path,
        Some("  Dance   Hall "),
        Some("  Cure  "),
        &messy_tags,
    )
    .unwrap();
    db.merge_analysis(&path, fingerprint, &incoming).unwrap();

    let loaded = db.load().unwrap();
    let got = loaded.analysis.get(&path).unwrap();
    assert_eq!(got.riddim.as_deref(), Some("Cure"), "user riddim wins");
    assert_eq!(got.tags, ["Dub", "Heavy Bass"], "user tags win, normalized");
    assert_eq!(got.genre.as_deref(), Some("Dance Hall"));
    assert_eq!(got.bpm, Some(142.0));
    assert_eq!(got.key, Some(MusicalKey::minor(2)));
    assert_eq!(loaded.analysis.fingerprint(&path), Some(fingerprint));
    assert_eq!(loaded.analysis, oracle);

    // Indexed columns follow the analysis.
    let conn = raw(&dir);
    let (riddim, bpm, camelot): (String, f64, String) = conn
        .query_row(
            "SELECT riddim, bpm, musical_key FROM tracks WHERE path_key = ?1",
            [key("/music/dub.mp3")],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (riddim.as_str(), bpm, camelot),
        ("Cure", 142.0, MusicalKey::minor(2).camelot())
    );

    // Unknown tracks get a stub row that is not part of the collection.
    db.set_track_tags(
        &p("/new/stub.mp3"),
        None,
        None,
        &["a".into(), "A".into(), "b".into()],
    )
    .unwrap();
    oracle.set_track_tags(
        &p("/new/stub.mp3"),
        None,
        None,
        vec!["a".into(), "A".into(), "b".into()],
    );
    let (in_library, title): (bool, String) = conn
        .query_row(
            "SELECT in_library, title FROM tracks WHERE path_key = ?1",
            [key("/new/stub.mp3")],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((in_library, title.as_str()), (false, "stub"));
    let loaded = db.load().unwrap();
    assert!(loaded.library.entries.is_empty());
    assert_eq!(loaded.analysis, oracle);

    // Setting tags again replaces genre, riddim and tags but keeps measured values.
    db.set_track_tags(&path, None, None, &[]).unwrap();
    oracle.set_track_tags(&path, None, None, vec![]);
    assert_eq!(db.load().unwrap().analysis, oracle);
    assert_eq!(rows_of(&conn, "track_tags", "/music/dub.mp3"), 0);

    // Empty paths are rejected rather than stored.
    assert!(db.set_track_tags(Path::new(""), None, None, &[]).is_err());
    assert!(
        db.merge_analysis(Path::new(""), fingerprint, &incoming)
            .is_err()
    );
}

#[test]
fn reanalysis_and_a_stale_delta_save_keep_saved_metadata() {
    let dir = TempDir::new("save-metadata");
    let mut db = open(&dir);
    db.sync(&empty(), &fixture()).unwrap();
    let path = p(ZULU);
    let previous = db.load().unwrap();
    let mut next = previous.clone();
    next.library.entries[0].title = "New title".into();

    let conn = raw(&dir);
    conn.execute(
        "UPDATE tracks SET saved_loops_json = ?2, rating = 0, track_color = 1056816,
            comments = 'Soundcheck', deep_audit_version = 3, deep_audit_json = '{}'
         WHERE path_key = ?1",
        rusqlite::params![
            key(ZULU),
            r#"{"version":1,"loops":[{"start":4,"end":8,"slot":1,"label":"Intro"}]}"#
        ],
    )
    .unwrap();
    let stored_cues = previous.analysis.get(&path).unwrap().hot_cues.clone();
    let updated_fingerprint = FileFingerprint {
        size: 789,
        modified_unix_ms: Some(123),
    };
    let mut analyzed = TrackAnalysis::new(updated_fingerprint);
    analyzed.bpm = Some(130.0);
    analyzed.hot_cues = vec![
        HotCue {
            index: stored_cues[0].index,
            position_seconds: 99.0,
            ..HotCue::default()
        },
        HotCue {
            index: 7,
            position_seconds: 17.0,
            ..HotCue::default()
        },
    ];
    db.merge_analysis(&path, updated_fingerprint, &analyzed)
        .unwrap();
    db.sync(&previous, &next).unwrap();
    drop(db);

    let db = open(&dir);
    let loaded = db.load().unwrap();
    let merged = loaded.analysis.get(&path).unwrap();
    assert_eq!(merged.bpm, Some(130.0));
    assert_eq!(merged.fingerprint, updated_fingerprint);
    assert_eq!(
        merged.hot_cues,
        [stored_cues.as_slice(), &analyzed.hot_cues[1..]].concat()
    );
    assert_eq!(loaded.library.entries[0].title, "New title");
    let metadata: (String, i64, i64, String, i64, String) = conn
        .query_row(
            "SELECT saved_loops_json, rating, track_color, comments,
                    deep_audit_version, deep_audit_json FROM tracks WHERE path_key = ?1",
            [key(ZULU)],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        metadata,
        (
            r#"{"version":1,"loops":[{"start":4,"end":8,"slot":1,"label":"Intro"}]}"#.into(),
            0,
            1_056_816,
            "Soundcheck".into(),
            3,
            "{}".into(),
        )
    );
}

// ── 4. Static crates and PREPARE ──────────────────────────────────────────────────────────

#[test]
fn crates_and_smart_crates_persist_in_order() {
    {
        // Crate and prepare setters keep order dedupe and cascade.
        let dir = TempDir::new("crates");
        let mut db = open(&dir);
        let (a, b, c) = ("/m/x/a.mp3", "/m/x/b.mp3", "/m/x/c.mp3");

        let mut variants = vec![p(a), p("\\m\\x\\a.mp3"), p(b)];
        if cfg!(windows) {
            variants.push(p("/M/X/A.MP3"));
        }
        db.set_crate_tracks("Warm", &variants).unwrap();
        db.set_crate_tracks("Cool", &[p(c)]).unwrap();
        let loaded = db.load().unwrap();
        let crates: Vec<_> = loaded
            .library
            .custom_crates
            .iter()
            .map(|c| (c.name.as_str(), c.tracks.clone()))
            .collect();
        assert_eq!(
            crates,
            [("Warm", vec![p(a), p(b)]), ("Cool", vec![p(c)])],
            "first spelling wins, creation order kept"
        );

        // Names are case-insensitive: the existing crate is replaced in place.
        db.set_crate_tracks("warm", &[p(b), p(a), p(c)]).unwrap();
        let loaded = db.load().unwrap();
        assert_eq!(loaded.library.custom_crates[0].name, "Warm");
        assert_eq!(loaded.library.custom_crates[0].tracks, [p(b), p(a), p(c)]);

        db.set_prepare(&[p(c), p(a), p("\\m\\x\\a.mp3"), p(b)])
            .unwrap();
        assert_eq!(db.load().unwrap().library.prepare, [p(c), p(a), p(b)]);

        assert!(!db.rename_crate("Warm", "cool").unwrap(), "name taken");
        assert!(!db.rename_crate("missing", "x").unwrap());
        assert!(db.rename_crate("Warm", "WARM").unwrap(), "case-only rename");
        assert_eq!(db.load().unwrap().library.custom_crates[0].name, "WARM");

        // Put the track on a deck and tag it, then delete it everywhere.
        let mut snapshot = db.load().unwrap();
        snapshot.decks[0].entries.push(entry(a, "A"));
        let before = db.load().unwrap();
        db.sync(&before, &snapshot).unwrap();
        db.set_track_tags(&p(a), None, Some("Riddim"), &["t".into()])
            .unwrap();

        let conn = raw(&dir);
        for table in [
            "tracks",
            "track_tags",
            "crate_tracks",
            "prepare_tracks",
            "deck_tracks",
        ] {
            assert_eq!(rows_of(&conn, table, a), 1, "{table} before remove");
        }
        assert!(db.remove_track(&p(a)).unwrap());
        for table in [
            "tracks",
            "track_tags",
            "crate_tracks",
            "prepare_tracks",
            "deck_tracks",
        ] {
            assert_eq!(rows_of(&conn, table, a), 0, "{table} after remove");
        }
        assert!(!db.remove_track(&p(a)).unwrap());
        assert!(!db.remove_track(Path::new("")).unwrap());
        let loaded = db.load().unwrap();
        assert_eq!(loaded.library.custom_crates[0].tracks, [p(b), p(c)]);
        assert_eq!(loaded.library.prepare, [p(c), p(b)]);
        assert!(loaded.decks[0].entries.is_empty());

        // Removing a crate keeps its tracks.
        assert!(db.remove_crate("COOL").unwrap());
        assert!(!db.remove_crate("cool").unwrap());
        assert_eq!(rows_of(&conn, "tracks", c), 1);
        assert_eq!(db.load().unwrap().library.custom_crates.len(), 1);
    }
    {
        // Smart crates persist in order and evaluate identically.
        let dir = TempDir::new("smart");
        let mut db = open(&dir);

        type Row = (
            &'static str,
            f64,
            MusicalKey,
            Option<&'static str>,
            Option<&'static str>,
            &'static [&'static str],
        );
        let rows: [Row; 4] = [
            (
                "t0",
                90.0,
                MusicalKey::minor(9),
                Some("Dancehall"),
                Some("Fever"),
                &[],
            ),
            (
                "t1",
                128.0,
                MusicalKey::minor(9),
                Some("House"),
                None,
                &["peak"],
            ),
            (
                "t2",
                64.0,
                MusicalKey::major(0),
                Some("dancehall"),
                Some("Zinc"),
                &["Dub"],
            ),
            (
                "t3",
                140.0,
                MusicalKey::minor(4),
                None,
                None,
                &["dub", "peak"],
            ),
        ];
        let mut base = LibrarySnapshot::default();
        for (name, bpm, key, genre, riddim, tags) in rows {
            let path = format!("/smart/{name}.mp3");
            base.library.entries.push(entry(&path, name));
            let mut analysis = TrackAnalysis::new(FileFingerprint::default());
            analysis.bpm = Some(bpm);
            analysis.key = Some(key);
            analysis.genre = genre.map(Into::into);
            analysis.riddim = riddim.map(Into::into);
            analysis.tags = tags.iter().map(|t| (*t).to_owned()).collect();
            base.analysis
                .insert(p(&path), FileFingerprint::default(), analysis);
        }
        base.library
            .entries
            .push(entry("/smart/t4-unanalyzed.mp3", "t4"));
        db.sync(&empty(), &base).unwrap();

        let crates = vec![
            SmartCrate {
                id: "bpm".into(),
                name: "Tempo".into(),
                match_mode: MatchMode::All,
                rules: vec![SmartCrateRule::Bpm {
                    min: Some(120.0),
                    max: Some(135.0),
                    half_double: true,
                }],
            },
            SmartCrate {
                id: "any".into(),
                name: "Any".into(),
                match_mode: MatchMode::Any,
                rules: vec![
                    SmartCrateRule::Genre {
                        op: TextMatchOp::Equals,
                        value: "DANCEHALL".into(),
                    },
                    SmartCrateRule::RiddimTag {
                        op: TextMatchOp::Contains,
                        value: "peak".into(),
                    },
                ],
            },
            SmartCrate {
                id: "key".into(),
                name: "Key".into(),
                match_mode: MatchMode::All,
                rules: vec![
                    SmartCrateRule::Key {
                        key: MusicalKey::minor(9).camelot(),
                        harmonic: true,
                    },
                    SmartCrateRule::RiddimTag {
                        op: TextMatchOp::NotEquals,
                        value: "zinc".into(),
                    },
                ],
            },
        ];
        for smart in &crates {
            db.upsert_smart_crate(smart).unwrap();
        }

        let evaluate = |snapshot: &LibrarySnapshot, smart: &SmartCrate| {
            evaluate_smart_crate(&snapshot.library, &snapshot.analysis, smart)
        };
        let mut in_memory = base.clone();
        in_memory.library.smart_crates = crates.clone();
        let loaded = db.load().unwrap();
        assert_eq!(
            loaded.library.smart_crates, crates,
            "order and content kept"
        );
        let before: Vec<_> = crates.iter().map(|s| evaluate(&in_memory, s)).collect();
        let after: Vec<_> = loaded
            .library
            .smart_crates
            .iter()
            .map(|s| evaluate(&loaded, s))
            .collect();
        assert_eq!(before, after);
        assert!(before.iter().all(|matches| !matches.is_empty()));
        assert_ne!(before[0], before[1], "the rules actually differ");

        // Update keeps the slot; removal closes the gap.
        let updated = SmartCrate {
            name: "Renamed".into(),
            match_mode: MatchMode::Any,
            rules: vec![SmartCrateRule::Genre {
                op: TextMatchOp::NotContains,
                value: "house".into(),
            }],
            ..crates[0].clone()
        };
        db.upsert_smart_crate(&updated).unwrap();
        let loaded = db.load().unwrap();
        assert_eq!(loaded.library.smart_crates[0], updated);
        assert_eq!(loaded.library.smart_crates.len(), 3);
        in_memory.library.smart_crates[0] = updated.clone();
        assert_eq!(evaluate(&loaded, &updated), evaluate(&in_memory, &updated));

        assert!(db.remove_smart_crate("any").unwrap());
        assert!(!db.remove_smart_crate("any").unwrap());
        let ids: Vec<_> = db
            .load()
            .unwrap()
            .library
            .smart_crates
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, ["bpm", "key"]);
    }
    {
        // Saving a smart crate creates updates and renames.
        let dir = TempDir::new("save-smart");
        let mut db = open(&dir);
        let bpm = |min| SmartCrateRule::Bpm {
            min: Some(min),
            max: None,
            half_double: false,
        };
        let any = MatchMode::Any;
        let (first, created) = db
            .save_smart_crate(None, " Fast ", MatchMode::All, vec![bpm(160.0)])
            .unwrap();
        assert!(created && first.name == "Fast" && !first.id.is_empty());
        let (other, _) = db.save_smart_crate(None, "Slow", any, vec![]).unwrap();
        // The same name updates in place; an ID also allows renaming.
        let (updated, created) = db
            .save_smart_crate(None, "FAST", any, vec![bpm(170.0)])
            .unwrap();
        assert!(!created && updated.id == first.id);
        let (renamed, created) = db
            .save_smart_crate(Some(&first.id), "Jungle", any, vec![bpm(170.0)])
            .unwrap();
        assert!(!created);
        assert_eq!(db.load().unwrap().library.smart_crates, [renamed, other]);
        // Neither a taken name nor an unknown ID changes anything.
        let before = db.load().unwrap().library.smart_crates;
        assert!(
            db.save_smart_crate(Some(&first.id), "slow", any, vec![])
                .is_err()
        );
        assert!(
            db.save_smart_crate(Some("nope"), "New", any, vec![])
                .is_err()
        );
        assert_eq!(db.load().unwrap().library.smart_crates, before);
    }
}

// ── 5. Smart Crate CRUD and evaluation ────────────────────────────────────────────────────

// ── 6. Bulk import ────────────────────────────────────────────────────────────────────────

#[test]
fn bulk_import_counts_new_tracks_and_preserves_stored_data() {
    let dir = TempDir::new("import");
    let mut db = open(&dir);
    let first: Vec<CrateEntry> = (0..3000)
        .map(|i| {
            rich(
                &format!("/bulk/{i:05}.mp3"),
                &format!("Track {i}"),
                &format!("Artist {}", i % 50),
                100.0 + f64::from(i),
                &format!("h{i}"),
            )
        })
        .collect();

    // A crate-only stub is promoted into the collection and counts as new.
    db.set_crate_tracks("Stubs", &[p("/bulk/stub.mp3")])
        .unwrap();
    let mut batch = first.clone();
    batch.push(entry("/bulk/stub.mp3", "Stub"));
    batch.push(first[0].clone()); // duplicate inside one batch
    assert_eq!(db.import_tracks(&batch).unwrap(), 3001);

    let fingerprint = FileFingerprint {
        size: 9,
        modified_unix_ms: Some(9),
    };
    db.set_track_tags(
        &p("/bulk/00007.mp3"),
        Some("Dub"),
        Some("Cure"),
        &["x".into()],
    )
    .unwrap();
    let mut analysis = TrackAnalysis::new(fingerprint);
    analysis.bpm = Some(120.0);
    db.merge_analysis(&p("/bulk/00008.mp3"), fingerprint, &analysis)
        .unwrap();
    let analysed = db.load().unwrap().analysis;
    assert_eq!(analysed.len(), 2);

    // Re-import a bare scan of the same files plus five new ones.
    let mut rescan: Vec<CrateEntry> = first
        .iter()
        .map(|e| entry(e.path.to_str().unwrap(), &e.title))
        .collect();
    rescan.extend((0..5).map(|i| entry(&format!("/bulk/new{i}.mp3"), "New")));
    assert_eq!(db.import_tracks(&rescan).unwrap(), 5);
    assert_eq!(db.import_tracks(&rescan).unwrap(), 0);
    assert_eq!(db.import_tracks(&first).unwrap(), 0);

    let loaded = db.load().unwrap();
    // The promoted stub keeps the rowid it was created with, so it leads the collection.
    assert_eq!(loaded.library.entries[0], entry("/bulk/stub.mp3", "Stub"));
    assert!(
        loaded.library.entries[1..3001] == first[..],
        "details and order kept"
    );
    assert_eq!(loaded.library.entries.len(), 3000 + 1 + 5);
    assert_eq!(loaded.analysis, analysed, "analysis and tags untouched");
    assert_eq!(
        loaded.library.custom_crates[0].tracks,
        [p("/bulk/stub.mp3")]
    );
}

// ── 7. Failure atomicity ──────────────────────────────────────────────────────────────────

// ── 8. WAL concurrency ────────────────────────────────────────────────────────────────────

fn live_snapshot(generation: usize) -> LibrarySnapshot {
    let tracks: Vec<PathBuf> = (0..2 + generation % 3)
        .map(|i| p(&format!("/live/g{generation}_{i}.mp3")))
        .collect();
    let mut snapshot = LibrarySnapshot::default();
    snapshot.library.prepare = tracks.iter().rev().cloned().collect();
    snapshot.library.custom_crates = vec![CustomCrate {
        name: "Live".into(),
        tracks,
    }];
    snapshot
}

fn generation_of(path: &Path) -> usize {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    name[1..name.find('_').unwrap()].parse().unwrap()
}

/// Each transaction swaps a crate and PREPARE together, so a torn read shows two generations.
fn check_live_invariant(snapshot: &LibrarySnapshot) -> Option<usize> {
    let library = &snapshot.library;
    let Some(live) = library.custom_crates.first() else {
        assert!(library.prepare.is_empty(), "prepare without its crate");
        return None;
    };
    assert_eq!(library.custom_crates.len(), 1);
    let generation = generation_of(&live.tracks[0]);
    assert_eq!(
        live.tracks,
        live_snapshot(generation).library.custom_crates[0].tracks
    );
    assert_eq!(library.prepare, live_snapshot(generation).library.prepare);
    Some(generation)
}

#[test]
fn concurrent_readers_writers_and_openers_are_safe() {
    {
        // Readers always see a consistent snapshot while a writer commits.
        const GENERATIONS: usize = 120;
        let dir = TempDir::new("wal-reader");
        let mut writer = open(&dir);
        let reader = open(&dir);
        let start = Barrier::new(2);
        let done = AtomicBool::new(false);
        let loads = AtomicUsize::new(0);

        let (seen, reader) = thread::scope(|scope| {
            let (start, done, loads) = (&start, &done, &loads);
            let handle = scope.spawn(move || {
                let mut seen = HashSet::new();
                start.wait();
                loop {
                    let finished = done.load(Ordering::Acquire);
                    let snapshot = reader.load().expect("reader must never fail");
                    seen.extend(check_live_invariant(&snapshot));
                    loads.fetch_add(1, Ordering::Release);
                    if finished {
                        return (seen, reader);
                    }
                }
            });
            start.wait();
            let mut previous = empty();
            for generation in 1..=GENERATIONS {
                let next = live_snapshot(generation);
                writer
                    .sync(&previous, &next)
                    .expect("writer must never fail");
                previous = next;
                if generation % 10 == 0 {
                    // Let the reader complete two loads that began after this commit.
                    let base = loads.load(Ordering::Acquire);
                    while loads.load(Ordering::Acquire) < base + 2 && !handle.is_finished() {
                        thread::yield_now();
                    }
                }
            }
            done.store(true, Ordering::Release);
            handle.join().unwrap()
        });

        assert!(seen.len() >= 2, "reader overlapped the writer: {seen:?}");
        assert_eq!(
            check_live_invariant(&reader.load().unwrap()),
            Some(GENERATIONS)
        );
    }
    {
        // Open read transaction and other writers never block a writer.
        let dir = TempDir::new("wal-writers");
        let mut db = open(&dir);
        let path = dir.file("library.db");

        // A reader holding a snapshot does not block commits and keeps its old view.
        let reader = raw(&dir);
        reader.execute_batch("BEGIN").unwrap();
        assert_eq!(crate_count(&reader), 0);
        db.set_crate_tracks("While reading", &[p("/w/a.mp3")])
            .unwrap();
        assert_eq!(crate_count(&reader), 0);

        // Two writers hammering the same file succeed thanks to busy_timeout.
        let start = Barrier::new(2);
        thread::scope(|scope| {
            for id in 0..2 {
                let (start, path) = (&start, &path);
                scope.spawn(move || {
                    let mut db = LibraryDb::open(path).unwrap();
                    start.wait();
                    for i in 0..25 {
                        let track = p(&format!("/w/{id}_{i}.mp3"));
                        db.set_crate_tracks(&format!("w{id}-{i}"), std::slice::from_ref(&track))
                            .unwrap();
                        db.set_track_tags(&track, None, Some("r"), &[format!("t{i}")])
                            .unwrap();
                    }
                });
            }
        });
        assert_eq!(crate_count(&reader), 0);
        reader.execute_batch("COMMIT").unwrap();
        assert_eq!(crate_count(&reader), 51);
        assert_eq!(db.load().unwrap().analysis.len(), 50);
    }
    {
        // Two threads opening a brand new file both succeed.
        let dir = TempDir::new("wal-open");
        for round in 0..6 {
            let fresh = dir.file(&format!("fresh{round}.db"));
            let start = Barrier::new(2);
            thread::scope(|scope| {
                for id in 0..2 {
                    let (start, fresh) = (&start, &fresh);
                    scope.spawn(move || {
                        start.wait();
                        let mut db = LibraryDb::open(fresh).unwrap();
                        db.set_crate_tracks(&format!("c{id}"), &[p("/f/a.mp3")])
                            .unwrap();
                    });
                }
            });
            let loaded = LibraryDb::open(&fresh).unwrap().load().unwrap();
            assert_eq!(loaded.library.custom_crates.len(), 2);
        }
    }
    {
        // Scans add roots and tag edits never lose concurrent changes.
        let dir = TempDir::new("scan-edit");
        let mut db = open(&dir);
        let (music, dub, track) = (p("/music"), p("/music/dub"), "/music/dub/one.wav");
        db.set_library_roots(&[p("/old")], &[dub.clone(), p("/old/skip")])
            .unwrap();
        let scan = [entry(track, "One")];
        assert_eq!(db.import_scan(&[dub.clone(), music.clone()], &scan), Ok(1));
        assert_eq!(db.import_scan(std::slice::from_ref(&music), &scan), Ok(0));
        let library = db.load().unwrap().library;
        assert_eq!(library.folders, [p("/old"), dub.clone(), music]);
        assert!(library.folder_includes(&dub, &p(track)), "exclusion lifted");
        assert!(!library.folder_includes(&p("/old"), &p("/old/skip/x.wav")));

        // Two processes each add tags to the same track: every edit must survive.
        let start = Barrier::new(2);
        thread::scope(|scope| {
            for writer in 0..2 {
                let (dir, start) = (&dir, &start);
                scope.spawn(move || {
                    let mut db = open(dir);
                    start.wait();
                    for n in 0..25 {
                        let tag = format!("w{writer}-{n}");
                        db.edit_track_tags(&p(track), |tags| tags.tags.push(tag))
                            .unwrap();
                    }
                });
            }
        });
        let edited = db
            .edit_track_tags(&p(track), |tags| tags.riddim = Some("  Stalag ".into()))
            .unwrap()
            .unwrap();
        assert_eq!(edited.tags.len(), 50);
        assert_eq!(edited.riddim.as_deref(), Some("Stalag"), "normalized");
        let unknown = db.edit_track_tags(&p("/music/none.wav"), |_| panic!("no such track"));
        assert_eq!(unknown, Ok(None));
    }
}

// ── 9. Schema guard ───────────────────────────────────────────────────────────────────────

fn indexed_columns(conn: &Connection, table: &str) -> BTreeSet<String> {
    let indexes: Vec<String> = conn
        .prepare(&format!("PRAGMA index_list({table})"))
        .unwrap()
        .query_map([], |row| row.get(1))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    indexes
        .iter()
        .flat_map(|index| {
            conn.prepare(&format!("PRAGMA index_info({index})"))
                .unwrap()
                .query_map([], |row| row.get::<_, String>(2))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        })
        .collect()
}

#[test]
fn schema_is_versioned_indexed_and_newer_files_are_left_untouched() {
    let dir = TempDir::new("schema");
    drop(open(&dir));
    drop(open(&dir)); // reopening an existing file is a no-op
    let conn = raw(&dir);
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(version, 3);
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    let tracks = indexed_columns(&conn, "tracks");
    for column in ["bpm", "musical_key", "genre", "riddim"] {
        assert!(tracks.contains(column), "tracks.{column} is indexed");
    }
    assert!(indexed_columns(&conn, "track_tags").contains("tag"));
    conn.execute_batch(
        "INSERT INTO tracks
            (path_key, path, title, saved_loops_json, rating, track_color, comments,
             deep_audit_version, deep_audit_json)
         VALUES ('track', 'track', 'Track', '[]', 5, 16711680, 'Cue at chorus', 1, '{}');
         INSERT INTO import_sources
            (format, source_path, source_path_key, last_mtime, last_size, last_sync_at, mode)
         VALUES ('m3u8', 'first.m3u8', 'first.m3u8', NULL, NULL, NULL, 'merge'),
                ('m3u8', 'second.m3u8', 'second.m3u8', 123, 5000000000, 456, 'merge');",
    )
    .unwrap();
    let sizes = conn
        .prepare("SELECT last_size FROM import_sources ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get::<_, Option<i64>>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(sizes, [None, Some(5_000_000_000)]);
    assert!(
        conn.execute("UPDATE import_sources SET last_size = -1", [])
            .is_err()
    );
    drop(conn);

    let future = dir.file("future.db");
    {
        let conn = Connection::open(&future).unwrap();
        conn.execute_batch(
            "CREATE TABLE precious (x); INSERT INTO precious VALUES (1); PRAGMA user_version = 99;",
        )
        .unwrap();
    }
    let bytes = std::fs::read(&future).unwrap();
    let listing = dir.listing();
    let error = LibraryDb::open(&future).err().expect("newer file rejected");
    assert!(error.contains("99") && error.contains("newer"), "{error}");
    assert_eq!(
        std::fs::read(&future).unwrap(),
        bytes,
        "file left byte-identical"
    );
    assert_eq!(dir.listing(), listing, "no -wal or -shm files appeared");
}

// ── Decks and relink moves ────────────────────────────────────────────────────────────────

#[test]
fn move_tracks_requires_an_explicit_merge_for_destination_metadata() {
    let dir = TempDir::new("move-conflict");
    let mut db = open(&dir);
    db.sync(&empty(), &fixture()).unwrap();
    let destination = "/music/destination.mp3";
    db.upsert_track(&entry(destination, "Destination")).unwrap();
    let conn = raw(&dir);
    let moves = [
        TrackMove {
            old: p(ALPHA),
            new: p("/moved/alpha.mp3"),
            fingerprint: FileFingerprint::default(),
        },
        TrackMove {
            old: p(ZULU),
            new: p(destination),
            fingerprint: FileFingerprint::default(),
        },
    ];

    conn.execute(
        "UPDATE tracks SET rating = 0 WHERE path_key = ?1",
        [key(destination)],
    )
    .unwrap();
    let error = db.move_tracks(&moves).unwrap_err();
    assert!(error.contains("explicit merge required"), "{error}");
    assert_eq!(rows_of(&conn, "tracks", "/moved/alpha.mp3"), 0);
    let rating: i64 = conn
        .query_row(
            "SELECT rating FROM tracks WHERE path_key = ?1",
            [key(destination)],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rating, 0);

    conn.execute(
        "UPDATE tracks SET rating = NULL WHERE path_key = ?1",
        [key(destination)],
    )
    .unwrap();
    let mut analysis = TrackAnalysis::default();
    analysis.hot_cues.push(HotCue {
        index: 0,
        position_seconds: 7.5,
        label: Some("Keep".into()),
        color: None,
    });
    db.merge_analysis(&p(destination), FileFingerprint::default(), &analysis)
        .unwrap();
    let before = db.load().unwrap();
    let error = db.move_tracks(&moves).unwrap_err();
    assert!(error.contains("explicit merge required"), "{error}");
    assert_same(&open(&dir).load().unwrap(), &before);
}

#[test]
fn move_tracks_keeps_data_and_rolls_back_safely() {
    {
        // Move tracks keeps row data children and order across reload.
        let dir = TempDir::new("move-keeps");
        let mut db = open(&dir);
        db.sync(&empty(), &fixture()).unwrap();
        let raw = raw(&dir);
        raw.execute(
            "UPDATE tracks SET play_count = 4, last_played_at = 1700, added_at = 123
         WHERE path_key = ?1",
            [key(ZULU)],
        )
        .unwrap();
        let old_rowid: i64 = raw
            .query_row(
                "SELECT rowid FROM tracks WHERE path_key = ?1",
                [key(ZULU)],
                |row| row.get(0),
            )
            .unwrap();

        let moved_path = "/moved/zulu.mp3";
        let fingerprint = FileFingerprint {
            size: 9_000_000,
            modified_unix_ms: Some(1_800_000_000_000),
        };
        let moves = [TrackMove {
            old: p(ZULU),
            new: p(moved_path),
            fingerprint,
        }];
        assert_eq!(db.move_tracks(&moves).unwrap(), 1);

        assert_eq!(rows_of(&raw, "tracks", ZULU), 0);
        let row: (i64, i64, i64, i64, i64, i64, String) = raw
            .query_row(
                "SELECT rowid, added_at, play_count, last_played_at, file_size, file_mtime, path
             FROM tracks WHERE path_key = ?1",
                [key(moved_path)],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(row.0, old_rowid, "the row is updated in place");
        assert_eq!((row.1, row.2, row.3), (123, 4, 1700));
        assert_eq!(row.4, 9_000_000);
        assert_eq!(row.5, 1_800_000_000_000);
        assert_eq!(row.6, moved_path);
        assert_eq!(rows_of(&raw, "track_tags", moved_path), 2);
        assert_eq!(rows_of(&raw, "crate_tracks", moved_path), 1);
        assert_eq!(rows_of(&raw, "prepare_tracks", moved_path), 1);
        assert_eq!(rows_of(&raw, "deck_tracks", moved_path), 1);
        drop(raw);

        let loaded = db.load().unwrap();
        let paths: Vec<_> = loaded.library.entries.iter().map(|e| &e.path).collect();
        assert_eq!(
            paths,
            [&p(moved_path), &p(ALPHA), &p(CLIP), &p(MID), &p(BARE)]
        );
        let entry = &loaded.library.entries[0];
        assert_eq!(entry.title, "Zulu");
        assert_eq!(entry.artist.as_deref(), Some("Z Artist"));
        assert_eq!(entry.format, "MP3");
        assert_eq!(entry.duration, Some(201.5));
        assert_eq!(entry.thumb_hash.as_deref(), Some("abc123"));
        assert_eq!(
            loaded.library.custom_crates[0].tracks,
            [p(moved_path), p(ALPHA), p(GHOST)]
        );
        assert_eq!(loaded.library.prepare, [p(CLIP), p(moved_path), p(GHOST)]);
        assert_eq!(
            loaded.decks[0].selected_entry().unwrap().path,
            p(moved_path)
        );
        assert_eq!(
            loaded.decks[0]
                .loaded
                .map(|index| loaded.decks[0].entries[index].path.clone()),
            Some(p(MID))
        );
        assert!(loaded.analysis.get(&p(ZULU)).is_none());
        let analysis = loaded.analysis.get(&p(moved_path)).unwrap();
        assert_eq!(analysis.hot_cues.len(), 2);
        assert!(analysis.beat_grid.is_some());
        assert_eq!(analysis.bpm_multiplier, BpmMultiplier::Double);
        assert_eq!(analysis.genre.as_deref(), Some("Dancehall"));
        assert_eq!(analysis.riddim.as_deref(), Some("Fever"));
        assert_eq!(analysis.tags, ["dub", "heavy"]);
        assert_eq!(
            loaded.analysis.fingerprint(&p(moved_path)),
            Some(fingerprint)
        );

        drop(db);
        let reopened = open(&dir).load().unwrap();
        assert_same(&reopened, &loaded);
    }
    {
        // Failed move persists nothing and missing old rows are skipped.
        let dir = TempDir::new("move-failed");
        let mut db = open(&dir);
        db.sync(&empty(), &fixture()).unwrap();
        let before = db.load().unwrap();
        let skipped = [TrackMove {
            old: p("/gone/old.wav"),
            new: p("/moved/new.wav"),
            fingerprint: FileFingerprint::default(),
        }];
        assert_eq!(db.move_tracks(&skipped).unwrap(), 0);
        assert_same(&db.load().unwrap(), &before);

        let raw = raw(&dir);
        raw.execute_batch(
            "CREATE TRIGGER fail_move BEFORE UPDATE OF path_key ON tracks
         WHEN NEW.path_key = '/boom.mp3'
         BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )
        .unwrap();
        let fingerprint = FileFingerprint {
            size: 77,
            modified_unix_ms: Some(88),
        };
        let moves = [
            TrackMove {
                old: p(ZULU),
                new: p("/moved/zulu.mp3"),
                fingerprint,
            },
            TrackMove {
                old: p(ALPHA),
                new: p("/boom.mp3"),
                fingerprint,
            },
        ];
        assert!(db.move_tracks(&moves).is_err());
        assert_same(&db.load().unwrap(), &before);
        assert_eq!(rows_of(&raw, "tracks", "/moved/zulu.mp3"), 0);
        assert_eq!(rows_of(&raw, "tracks", ZULU), 1);
        assert_eq!(rows_of(&raw, "track_tags", ZULU), 2);
        assert_eq!(rows_of(&raw, "crate_tracks", ZULU), 1);
        assert_eq!(rows_of(&raw, "prepare_tracks", ZULU), 1);
        assert_eq!(rows_of(&raw, "deck_tracks", ZULU), 1);
    }
    {
        // Move onto an existing row keeps the old track and collapses references.
        let dir = TempDir::new("move-existing");
        let mut db = open(&dir);
        let duplicate = "/music/zulu-duplicate.mp3";
        let mut saved = fixture();
        saved
            .library
            .entries
            .insert(1, entry(duplicate, "Duplicate"));
        saved.library.custom_crates[0].tracks.push(p(duplicate));
        saved.library.prepare.push(p(duplicate));
        let bare_fingerprint = FileFingerprint {
            size: 11,
            modified_unix_ms: Some(22),
        };
        let mut bare = TrackAnalysis::new(bare_fingerprint);
        bare.bpm = Some(90.0);
        saved.analysis.insert(p(duplicate), bare_fingerprint, bare);
        db.sync(&empty(), &saved).unwrap();
        let raw = raw(&dir);
        raw.execute(
            "UPDATE tracks SET play_count = 6, added_at = 55 WHERE path_key = ?1",
            [key(ZULU)],
        )
        .unwrap();
        let fingerprint = FileFingerprint {
            size: 6_000_000,
            modified_unix_ms: Some(1_900_000_000_000),
        };
        let moves = [TrackMove {
            old: p(ZULU),
            new: p(duplicate),
            fingerprint,
        }];
        assert_eq!(db.move_tracks(&moves).unwrap(), 1);

        let loaded = db.load().unwrap();
        let paths: Vec<_> = loaded.library.entries.iter().map(|e| &e.path).collect();
        assert_eq!(
            paths,
            [&p(duplicate), &p(ALPHA), &p(CLIP), &p(MID), &p(BARE)]
        );
        assert_eq!(loaded.library.entries[0].title, "Zulu");
        assert_eq!(loaded.library.entries[0].duration, Some(201.5));
        assert_eq!(
            loaded.library.custom_crates[0].tracks,
            [p(duplicate), p(ALPHA), p(GHOST)]
        );
        assert_eq!(loaded.library.prepare, [p(CLIP), p(duplicate), p(GHOST)]);
        assert_eq!(rows_of(&raw, "tracks", ZULU), 0);
        assert_eq!(rows_of(&raw, "track_tags", duplicate), 2);
        assert_eq!(rows_of(&raw, "crate_tracks", duplicate), 1);
        assert_eq!(rows_of(&raw, "prepare_tracks", duplicate), 1);
        let row: (i64, i64) = raw
            .query_row(
                "SELECT added_at, play_count FROM tracks WHERE path_key = ?1",
                [key(duplicate)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(row, (55, 6));
        let analysis = loaded.analysis.get(&p(duplicate)).unwrap();
        assert_eq!(analysis.hot_cues.len(), 2, "old analysis is kept");
        assert_eq!(analysis.bpm, Some(128.0), "bare new analysis is dropped");
        assert_eq!(analysis.tags, ["dub", "heavy"]);
        assert_eq!(analysis.bpm_multiplier, BpmMultiplier::Double);
        assert_eq!(analysis.genre.as_deref(), Some("Dancehall"));
        assert_eq!(analysis.riddim.as_deref(), Some("Fever"));

        let mut expected = saved.clone();
        apply_moves(&mut expected, &moves);
        assert_same(&loaded, &expected);
    }
    {
        // Sync after a move writes nothing extra and moves are repeatable.
        let dir = TempDir::new("move-sync");
        let mut db = open(&dir);
        db.sync(&empty(), &fixture()).unwrap();
        let before = db.load().unwrap();
        let moves = [TrackMove {
            old: p(ZULU),
            new: p("/moved/zulu.mp3"),
            fingerprint: FileFingerprint {
                size: 4_000_000,
                modified_unix_ms: Some(1_700_000_000_999),
            },
        }];
        let mut moved_baseline = before.clone();
        apply_moves(&mut moved_baseline, &moves);
        let mut moved_memory = before.clone();
        apply_moves(&mut moved_memory, &moves);

        assert_eq!(db.move_tracks(&moves).unwrap(), 1);
        assert_eq!(db.sync(&moved_baseline, &moved_memory).unwrap(), 0);
        assert_same(&db.load().unwrap(), &moved_memory);

        apply_moves(&mut moved_memory, &moves);
        apply_moves(&mut moved_baseline, &moves);
        assert_eq!(db.sync(&moved_baseline, &moved_memory).unwrap(), 0);
        assert_same(&db.load().unwrap(), &moved_memory);
    }
}

#[test]
fn plays_add_up_and_survive_every_save() {
    let dir = TempDir::new("plays");
    let mut db = open(&dir);
    let empty = db.load().unwrap();
    let mut next = empty.clone();
    next.library.entries.push(entry("music/one.mp3", "One"));
    db.sync(&empty, &next).unwrap();
    let one = key("music/one.mp3");
    let history = |dir: &TempDir| -> (i64, Option<i64>) {
        raw(dir)
            .query_row(
                "SELECT play_count, last_played_at FROM tracks WHERE path_key = ?1",
                [&one],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    };
    assert_eq!(history(&dir), (0, None));
    assert_eq!(db.record_plays(&[(one.clone(), 2_000)]).unwrap(), 1);
    assert_eq!(history(&dir), (1, Some(2_000)));
    // A clock that was set back never makes the date older. An unknown track is left out.
    let plays = [(one.clone(), 1_000), ("gone.mp3".to_owned(), 3_000)];
    assert_eq!(db.record_plays(&plays).unwrap(), 1);
    assert_eq!(history(&dir), (2, Some(2_000)));

    // The app saves the whole library and knows nothing of the plays.
    let prev = next.clone();
    next.library.entries[0].title = "New title".into();
    db.sync(&prev, &next).unwrap();
    drop(db);
    let db = open(&dir);
    assert_eq!(db.load().unwrap().library.entries[0].title, "New title");
    assert_eq!(history(&dir), (2, Some(2_000)));
}

// ── Files of the version before ───────────────────────────────────────────────────────────

/// `tests/fixtures/0.2.4` was made by the code of 0.2.4 from the same `fixture()`.
#[test]
fn a_library_and_settings_of_0_2_4_open_without_loss() {
    use slktr_core::preset::{AppSettings, SoundPreset};
    use std::io::Read;
    let dir = TempDir::new("from-0-2-4");
    let mut bytes = Vec::new();
    let packed: &[u8] = include_bytes!("fixtures/0.2.4/library.db.gz");
    flate2::read::GzDecoder::new(packed)
        .read_to_end(&mut bytes)
        .unwrap();
    std::fs::write(dir.file("library.db"), bytes).unwrap();
    let version = |conn: &Connection| {
        count(
            conn,
            "SELECT user_version FROM pragma_user_version WHERE ?1 <> ''",
            "x",
        )
    };
    assert_eq!(version(&raw(&dir)), 1, "the version of 0.2.4");

    // As `fixture()` came back in 0.2.4: what belongs to one run is not saved.
    let wanted = {
        let now = TempDir::new("made-now");
        let mut db = open(&now);
        db.sync(&empty(), &fixture()).unwrap();
        db.load().unwrap()
    };
    for round in 0..2 {
        let db = open(&dir);
        assert_same(&db.load().unwrap(), &wanted);
        assert_eq!(version(&raw(&dir)), SCHEMA_VERSION, "round {round}");
    }
    // The way back: the saved copy is still a library of 0.2.4, with everything in it.
    let back = TempDir::new("back-to-0-2-4");
    let copy = dir.file("library.db.pre-v2").join("library.db");
    std::fs::copy(copy, back.file("library.db")).unwrap();
    assert_eq!(version(&raw(&back)), 1, "the copy has the old format");
    assert_same(&open(&back).load().unwrap(), &wanted);

    let old: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/0.2.4/settings.json")).unwrap();
    let settings: AppSettings = serde_json::from_value(old.clone()).unwrap();
    settings.validate().unwrap();
    let now = serde_json::to_value(&settings).unwrap();
    for (name, value) in old.as_object().unwrap() {
        assert_eq!(&now[name], value, "{name}");
    }
    assert_eq!(settings.locale, slktr_core::tooltips::Locale::Es);

    let text = include_str!("fixtures/0.2.4/default_preset.json");
    let preset = SoundPreset::from_json(text).unwrap();
    let old: serde_json::Value = serde_json::from_str(text).unwrap();
    let values = old["parameters"].as_object().unwrap();
    assert_eq!(preset.parameters.len(), values.len());
    for (name, value) in values {
        assert_eq!(
            f64::from(preset.parameters[name]) as f32,
            value.as_f64().unwrap() as f32,
            "{name}"
        );
    }
}
