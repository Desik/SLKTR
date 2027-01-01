//! Preview, import and export against a real database in a temporary folder.

use super::super::*;
use super::TempDir;
use crate::crate_list::CrateEntry;
use crate::db::LibraryDb;
use crate::importers::TrackMove;
use crate::track_meta::{FileFingerprint, ImportedPlaylist, TrackAnalysis, path_cache_key};
use rusqlite::types::Value;
use std::path::PathBuf;

const GO: &dyn Fn() -> bool = &|| false;

pub(super) struct Lab {
    pub(super) dir: TempDir,
    pub(super) db: LibraryDb,
}

impl Lab {
    pub(super) fn new() -> Self {
        let dir = TempDir::new();
        let db = LibraryDb::open(&dir.0.join("config/library.db")).unwrap();
        Self { dir, db }
    }

    pub(super) fn song(&self, name: &str) -> PathBuf {
        let path = self.dir.0.join("music").join(name);
        if !path.exists() {
            self.dir.write(&format!("music/{name}"), name);
        }
        path
    }

    /// A Rekordbox source with one playlist, `Set`, that lists every track.
    fn source(&self, file: &str, tracks: Vec<ExchangeTrack>) -> LibraryExchange {
        let mut exchange = LibraryExchange::new(ExchangeFormat::Rekordbox, file);
        exchange.source.path = self.dir.0.join(file);
        let mut set = ExchangePlaylist::new("Set");
        set.tracks = (0..tracks.len()).collect();
        exchange.tracks = tracks;
        exchange.playlists.push(set);
        exchange
    }

    pub(super) fn songs(&self, file: &str, names: &[&str]) -> LibraryExchange {
        let tracks = names
            .iter()
            .map(|name| full(self.song(name), name))
            .collect();
        self.source(file, tracks)
    }

    pub(super) fn preview(&self, exchange: &LibraryExchange, mode: ImportMode) -> ImportPreview {
        let options = ImportOptions {
            mode,
            ..ImportOptions::default()
        };
        preview_import(&self.db, exchange.clone(), &options, GO).unwrap()
    }

    pub(super) fn import(&mut self, exchange: &LibraryExchange, mode: ImportMode) -> ImportPreview {
        let preview = self.preview(exchange, mode);
        let done = apply_import(&mut self.db, &preview).unwrap();
        assert_eq!(done, preview.summary);
        preview
    }

    pub(super) fn merge(&mut self, exchange: &LibraryExchange) -> ImportPreview {
        self.import(exchange, ImportMode::Merge)
    }

    pub(super) fn mirror(&mut self, exchange: &LibraryExchange) -> ImportPreview {
        self.import(exchange, ImportMode::Mirror)
    }

    pub(super) fn collection(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .db
            .load()
            .unwrap()
            .library
            .entries
            .iter()
            .map(|entry| entry.path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    pub(super) fn tree(&self) -> Vec<ImportedPlaylist> {
        let json: String = self.value("SELECT playlists_json FROM imported_crates");
        serde_json::from_str(&json).unwrap()
    }

    pub(super) fn value<T: rusqlite::types::FromSql>(&self, sql: &str) -> T {
        self.db.conn.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    pub(super) fn run(&self, sql: &str) {
        self.db.conn.execute_batch(sql).unwrap();
    }

    /// Everything in the database, to prove that nothing changed.
    pub(super) fn dump(&self) -> Vec<(String, Vec<Vec<Value>>)> {
        let conn = &self.db.conn;
        let mut tables = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .unwrap();
        let tables: Vec<String> = tables
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        tables
            .into_iter()
            .map(|table| {
                let mut rows = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
                let width = rows.column_count();
                let rows = rows
                    .query_map([], |row| (0..width).map(|i| row.get(i)).collect())
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap();
                (table, rows)
            })
            .collect()
    }
}

/// A track with a value for everything.
pub(super) fn full(path: PathBuf, title: &str) -> ExchangeTrack {
    ExchangeTrack {
        external_id: Some(title.to_owned()),
        path,
        title: Some(format!("Title {title}")),
        artist: Some("Artist".into()),
        album: Some("Album".into()),
        genre: Some("Dub".into()),
        comments: Some("From the source".into()),
        duration: Some(100.0),
        bpm: Some(140.0),
        tempo: vec![TempoMarker {
            start: 0.5,
            bpm: 140.0,
            beats_per_bar: 4,
            beat_in_bar: 1,
        }],
        key: crate::track_meta::MusicalKey::parse("8A"),
        rating: Some(3),
        color: Some(0x11_22_33),
        cues: vec![
            hot(0, 1.0),
            ExchangeCue {
                position: 9.0,
                label: Some("memory".into()),
                ..ExchangeCue::default()
            },
        ],
        loops: vec![SavedLoop {
            start: 4.0,
            end: 8.0,
            slot: Some(1),
            label: Some("Loop".into()),
            color: None,
        }],
        marks_unread: false,
        grid_unread: false,
        details_unread: false,
        slktr_only: Vec::new(),
        plays: None,
    }
}

pub(super) fn hot(slot: u8, position: f64) -> ExchangeCue {
    ExchangeCue {
        slot: Some(slot),
        position,
        color: Some(0xFF_00_00),
        ..ExchangeCue::default()
    }
}

fn entry(path: PathBuf, title: &str) -> CrateEntry {
    CrateEntry {
        path,
        title: title.into(),
        artist: None,
        format: "MP3".into(),
        duration: Some(100.0),
        media_kind: crate::crate_list::MediaKind::Audio,
        thumb_hash: None,
    }
}

fn action_of(preview: &ImportPreview, name: &str) -> TrackAction {
    preview
        .changes()
        .iter()
        .find(|change| change.path.ends_with(name))
        .unwrap_or_else(|| panic!("no line for {name}"))
        .action
}

// ── Preview and apply ─────────────────────────────────────────────────────────────────────

#[test]
fn a_dry_run_reports_everything_and_writes_nothing() {
    let mut lab = Lab::new();
    let known = lab.song("known.mp3");
    lab.db.upsert_track(&entry(known.clone(), "Known")).unwrap();
    let mut exchange = lab.songs("a.xml", &["new.mp3", "known.mp3"]);
    exchange.tracks[0].cues.push(hot(5, 50.0));
    let new = exchange.tracks[0].path.clone();
    exchange.tracks.push(full(new, "again"));
    exchange
        .tracks
        .push(full(lab.dir.0.join("music/gone.mp3"), "gone"));
    exchange.tracks.push(full(lab.song("text.txt"), "text"));
    exchange.playlists[0].tracks = vec![0, 1, 2, 3, 4];

    let before = lab.dump();
    let changes = lab.db.conn.total_changes();
    let preview = lab.preview(&exchange, ImportMode::Merge);
    assert_eq!(lab.db.conn.total_changes(), changes);
    assert_eq!(lab.dump(), before);

    let summary = preview.summary();
    assert_eq!(
        (
            summary.added,
            summary.updated,
            summary.duplicates,
            summary.missing
        ),
        (2, 1, 1, 1)
    );
    assert_eq!(summary.unsupported, 1);
    assert_eq!((summary.playlists_added, summary.removed), (1, 0));
    assert_eq!(preview.warnings().count(WarningKind::CueBeyondPads), 1);
    assert_eq!(preview.warnings().count(WarningKind::MemoryCue), 3);
    assert_eq!(action_of(&preview, "gone.mp3"), TrackAction::Add);
    assert!(preview.changes()[3].missing);

    apply_import(&mut lab.db, &preview).unwrap();
    assert_eq!(
        lab.collection(),
        ["known.mp3", "new.mp3"],
        "a missing file is no track"
    );
    let set = &lab.tree()[0];
    assert_eq!(
        set.tracks.len(),
        4,
        "the repeat stays, the text file does not"
    );
    assert!(set.tracks[3].missing);
    let title: String = lab.value("SELECT title FROM tracks WHERE path LIKE '%known.mp3'");
    assert_eq!(title, "Known", "a first import only fills gaps");
    // A second run has nothing to do.
    let again = lab.merge(&exchange);
    assert_eq!((again.summary().updated, again.summary().unchanged), (0, 3));
    assert_eq!(again.summary().playlists_changed, 0);
}

#[test]
fn every_detail_reaches_the_library_and_comes_back() {
    let mut lab = Lab::new();
    let exchange = lab.songs("a.xml", &["one.mp3"]);
    lab.merge(&exchange);
    let out = export_library(&lab.db, "Out", &ExportSelection::Everything, GO).unwrap();
    let mut track = out.tracks[0].clone();
    track.external_id = Some("one.mp3".into());
    assert_eq!(track, exchange.tracks[0], "also the memory cue");
    assert_eq!(out.playlists[0].children, exchange.playlists);

    // Through a file into an empty library.
    let target = lab.dir.0.join("out.xml");
    let report = rekordbox::write(&out, &target).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let mut other = Lab::new();
    let read = rekordbox::read(&target).unwrap();
    other.merge(&read);
    for column in [
        "title",
        "album",
        "comments",
        "rating",
        "track_color",
        "bpm",
        "musical_key",
    ] {
        let sql = format!("SELECT {column} FROM tracks");
        assert_eq!(
            lab.value::<Value>(&sql),
            other.value::<Value>(&sql),
            "{column}"
        );
    }
    let deck = other.db.load().unwrap().analysis;
    let analysis = deck.get(&exchange.tracks[0].path).unwrap();
    assert_eq!(analysis.hot_cues.len(), 1);
    assert_eq!(analysis.downbeat_offset, 0.5);
}

#[test]
fn a_stale_preview_is_refused_before_a_backup_is_spent() {
    let mut lab = Lab::new();
    let exchange = lab.songs("a.xml", &["one.mp3"]);
    let config = lab.dir.0.join("config");
    let preview = lab.preview(&exchange, ImportMode::Merge);
    lab.db.upsert_track(&entry(lab.song("x.mp3"), "X")).unwrap();
    let error = import_with_backup(&mut lab.db, &config, 5, &preview).unwrap_err();
    assert!(error.contains("new preview"), "{error}");
    assert!(!config.join("backups").exists());

    // The same through another connection, as when a second program writes.
    let preview = lab.preview(&exchange, ImportMode::Merge);
    let mut other = LibraryDb::open(&config.join("library.db")).unwrap();
    other.upsert_track(&entry(lab.song("y.mp3"), "Y")).unwrap();
    assert!(apply_import(&mut lab.db, &preview).is_err());

    let preview = lab.preview(&exchange, ImportMode::Merge);
    let (summary, backup) = import_with_backup(&mut lab.db, &config, 5, &preview).unwrap();
    assert_eq!(summary.added, 1);
    assert_eq!(lab.collection(), ["one.mp3", "x.mp3", "y.mp3"]);
    drop((lab.db, other));
    crate::backup::restore(&config, &backup).unwrap();
    let restored = LibraryDb::open(&config.join("library.db")).unwrap();
    assert_eq!(
        restored.load().unwrap().library.entries.len(),
        2,
        "as before the import"
    );
}

#[test]
fn a_failure_at_the_last_step_changes_nothing() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["one.mp3", "two.mp3"]));
    lab.run(
        "CREATE TRIGGER fail BEFORE DELETE ON tracks
         BEGIN SELECT RAISE(ABORT, 'drive full'); END;",
    );
    let mut next = lab.songs("a.xml", &["one.mp3", "three.mp3"]);
    next.tracks[0].rating = Some(5);
    let preview = lab.preview(&next, ImportMode::Mirror);
    assert_eq!(preview.summary().removed, 1);
    let before = lab.dump();
    let error = apply_import(&mut lab.db, &preview).unwrap_err();
    assert!(error.contains("drive full"), "{error}");
    assert_eq!(lab.dump(), before);
}

#[test]
fn a_cancelled_preview_gives_no_plan() {
    let lab = Lab::new();
    let exchange = lab.songs("a.xml", &["one.mp3", "two.mp3"]);
    for allowed in 0..3 {
        let calls = std::cell::Cell::new(0);
        let cancelled = || calls.replace(calls.get() + 1) >= allowed;
        let options = ImportOptions::default();
        assert!(preview_import(&lab.db, exchange.clone(), &options, &cancelled).is_err());
    }
}

// ── Details ───────────────────────────────────────────────────────────────────────────────

#[test]
fn later_imports_follow_the_source_but_keep_what_the_user_changed() {
    let mut lab = Lab::new();
    let mut exchange = lab.songs("a.xml", &["one.mp3"]);
    lab.merge(&exchange);
    lab.run("UPDATE tracks SET rating = 1");
    let track = &mut exchange.tracks[0];
    track.rating = Some(5);
    track.comments = None;
    track.album = Some("New album".into());
    track.cues[0].position = 2.0;
    track.bpm = Some(141.0);
    track.tempo[0].bpm = 141.0;
    let preview = lab.merge(&exchange);
    let line = &preview.changes()[0];
    assert_eq!(line.action, TrackAction::Update);
    assert_eq!(line.kept, [Field::Rating]);
    assert_eq!(
        line.changed,
        [Field::Album, Field::Comments, Field::Tempo, Field::Cues]
    );
    assert_eq!(lab.value::<i64>("SELECT rating FROM tracks"), 1);
    assert_eq!(
        lab.value::<Option<String>>("SELECT comments FROM tracks"),
        None
    );
    let analysis = lab.db.load().unwrap().analysis;
    let analysis = analysis.get(&exchange.tracks[0].path).unwrap();
    assert_eq!(analysis.bpm, Some(141.0));
    assert_eq!(analysis.hot_cues[0].position_seconds, 2.0);

    // The user's rating survives when the source gives the same one again.
    assert_eq!(lab.merge(&exchange).summary().updated, 0);
    assert_eq!(lab.value::<i64>("SELECT rating FROM tracks"), 1);
}

#[test]
fn a_first_import_adds_cues_to_free_pads_only() {
    let mut lab = Lab::new();
    let path = lab.song("one.mp3");
    lab.db.upsert_track(&entry(path.clone(), "Mine")).unwrap();
    let mut analysis = TrackAnalysis::new(FileFingerprint::from_path(&path).unwrap());
    analysis.set_bpm(140.02, 0.9);
    analysis.hot_cues = vec![crate::track_meta::HotCue {
        index: 0,
        position_seconds: 33.0,
        label: Some("mine".into()),
        color: None,
    }];
    lab.db
        .merge_analysis(&path, analysis.fingerprint, &analysis)
        .unwrap();
    let mut exchange = lab.songs("a.xml", &["one.mp3"]);
    exchange.tracks[0].cues.push(hot(2, 60.0));
    let preview = lab.merge(&exchange);
    assert_eq!(preview.changes()[0].kept, [Field::Title, Field::Cues]);
    let stored = lab.db.load().unwrap().analysis;
    let stored = stored.get(&path).unwrap();
    let cues: Vec<_> = stored
        .hot_cues
        .iter()
        .map(|c| (c.index, c.position_seconds))
        .collect();
    assert_eq!(cues, [(0, 33.0), (2, 60.0)]);
    assert_eq!(stored.bpm, Some(140.02));
    assert!(stored.beat_grid.is_some(), "the grid fits the BPM");
}

#[test]
fn playlist_files_never_change_track_details() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["one.mp3"]));
    let path = lab.dir.write(
        "l.m3u8",
        "#EXTINF:5,Other - Name\nmusic/one.mp3\n#EXTINF:7,B - C\nmusic/two.mp3\n",
    );
    lab.song("two.mp3");
    let preview = lab.merge(&m3u8::read(&path).unwrap());
    assert_eq!(
        (preview.summary().added, preview.summary().unchanged),
        (1, 1)
    );
    let one: String = lab.value("SELECT title FROM tracks WHERE path LIKE '%one.mp3'");
    let two: String =
        lab.value("SELECT artist || '/' || title FROM tracks WHERE path LIKE '%two.mp3'");
    assert_eq!((one.as_str(), two.as_str()), ("Title one.mp3", "B/C"));
}

#[test]
fn loops_of_a_newer_build_stay_as_they_are() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["one.mp3"]));
    let foreign = r#"{"version":9,"shape":"round"}"#;
    lab.run(&format!("UPDATE tracks SET saved_loops_json = '{foreign}'"));
    let mut next = lab.songs("a.xml", &["one.mp3"]);
    next.tracks[0].loops.clear();
    let preview = lab.merge(&next);
    assert_eq!(preview.warnings().count(WarningKind::UnreadableLoops), 1);
    assert_eq!(
        lab.value::<String>("SELECT saved_loops_json FROM tracks"),
        foreign
    );
}

// ── Mirror and ownership ──────────────────────────────────────────────────────────────────

#[test]
fn mirror_removes_only_what_the_source_brought() {
    let mut lab = Lab::new();
    let mine = lab.song("mine.mp3");
    lab.db.upsert_track(&entry(mine, "Mine")).unwrap();
    lab.merge(&lab.songs("a.xml", &["stay.mp3", "drop.mp3", "mine.mp3"]));
    let next = lab.songs("a.xml", &["stay.mp3"]);

    // Merge is the default and removes nothing.
    let preview = preview_import(&lab.db, next.clone(), &ImportOptions::default(), GO).unwrap();
    assert_eq!(preview.mode(), ImportMode::Merge);
    lab.merge(&next);
    assert_eq!(lab.collection().len(), 3);
    assert_eq!(lab.tree()[0].tracks.len(), 3);

    let preview = lab.mirror(&next);
    assert_eq!(action_of(&preview, "drop.mp3"), TrackAction::Remove);
    assert_eq!(
        action_of(&preview, "mine.mp3"),
        TrackAction::Keep(KeepReason::NotFromSource)
    );
    assert_eq!(lab.collection(), ["mine.mp3", "stay.mp3"]);
    assert_eq!(
        lab.tree()[0].tracks.len(),
        1,
        "the entries were the source's"
    );
    assert_eq!(preview.summary().entries_removed, 2);
    assert!(
        lab.dir.0.join("music/drop.mp3").exists(),
        "audio files are never deleted"
    );
    assert_eq!(lab.value::<i64>("SELECT COUNT(*) FROM import_tracks"), 1);
}

#[test]
fn mirror_keeps_a_track_that_another_source_has() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["shared.mp3", "a.mp3"]));
    lab.merge(&lab.songs("b.xml", &["shared.mp3", "b.mp3"]));
    let preview = lab.mirror(&lab.songs("a.xml", &["a.mp3"]));
    assert_eq!(
        action_of(&preview, "shared.mp3"),
        TrackAction::Keep(KeepReason::OtherSource)
    );
    assert_eq!(lab.collection(), ["a.mp3", "b.mp3", "shared.mp3"]);
    // Nothing about source B changed, also not through its own tracks.
    let owned: i64 = lab.value(
        "SELECT COUNT(*) FROM import_tracks i JOIN import_sources s ON s.id = i.source_id
         WHERE s.source_path LIKE '%b.xml'",
    );
    assert_eq!(owned, 2);
    // B did not add it, so B does not take it away either.
    let preview = lab.mirror(&lab.songs("b.xml", &["b.mp3"]));
    assert_eq!(
        action_of(&preview, "shared.mp3"),
        TrackAction::Keep(KeepReason::NotFromSource)
    );
}

#[test]
fn mirror_keeps_a_track_in_a_library_folder() {
    let mut lab = Lab::new();
    let all = lab.songs("a.xml", &["crate/in.mp3", "crate 2/out.mp3", "stay.mp3"]);
    lab.merge(&all);
    // Only the folder is known. The scan has not reached the track yet.
    lab.db
        .import_scan(&[lab.dir.0.join("music/crate")], &[])
        .unwrap();
    let preview = lab.mirror(&lab.songs("a.xml", &["stay.mp3"]));
    assert_eq!(
        action_of(&preview, "in.mp3"),
        TrackAction::Keep(KeepReason::LibraryFolder)
    );
    assert_eq!(action_of(&preview, "out.mp3"), TrackAction::Remove);
    assert_eq!(lab.collection(), ["in.mp3", "stay.mp3"]);
}

#[test]
fn mirror_keeps_what_the_user_added_used_or_edited() {
    let mut lab = Lab::new();
    let names = [
        "crate.mp3",
        "prepare.mp3",
        "deck.mp3",
        "rated.mp3",
        "tagged.mp3",
        "played.mp3",
        "byhand.mp3",
        "readded.mp3",
        "plain.mp3",
        "stay.mp3",
    ];
    lab.merge(&lab.songs("a.xml", &names));
    let songs: Vec<PathBuf> = names.iter().map(|name| lab.song(name)).collect();
    let key = |index: usize| path_cache_key(&songs[index]).replace('\'', "''");
    lab.db.set_crate_tracks("Mine", &songs[..1]).unwrap();
    lab.db.set_prepare(&songs[1..2]).unwrap();
    lab.run(&format!(
        "INSERT INTO deck_tracks (deck, path_key) VALUES (0, '{}');
         UPDATE tracks SET rating = 5 WHERE path_key = '{}';
         INSERT INTO track_tags (path_key, tag, position) VALUES ('{}', 'x', 0);
         UPDATE tracks SET in_library = 0 WHERE path_key = '{}';
         UPDATE tracks SET in_library = 1 WHERE path_key = '{}';",
        key(2),
        key(3),
        key(4),
        key(7),
        key(7)
    ));
    // The library file holds the plays, so they still protect the track after a restart.
    lab.db
        .record_plays(&[(path_cache_key(&songs[5]), 1_700_000_000)])
        .unwrap();
    lab.db = LibraryDb::open(&lab.dir.0.join("config/library.db")).unwrap();
    lab.db
        .import_tracks(&[entry(songs[6].clone(), "By hand")])
        .unwrap();
    let preview = lab.mirror(&lab.songs("a.xml", &["stay.mp3"]));
    use KeepReason::*;
    for (name, reason) in [
        ("crate.mp3", InUse),
        ("prepare.mp3", InUse),
        ("deck.mp3", InUse),
        ("rated.mp3", Edited),
        ("tagged.mp3", Edited),
        ("played.mp3", Edited),
        ("byhand.mp3", NotFromSource),
        ("readded.mp3", NotFromSource),
    ] {
        assert_eq!(
            action_of(&preview, name),
            TrackAction::Keep(reason),
            "{name}"
        );
    }
    assert_eq!(preview.summary().removed, 1);
    assert_eq!(lab.collection().len(), names.len() - 1);
    assert_eq!(lab.value::<i64>("SELECT COUNT(*) FROM crate_tracks"), 1);
}

#[test]
fn mirror_never_trusts_an_incomplete_or_empty_source() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["one.mp3", "two.mp3"]));
    let mut partial = lab.songs("a.xml", &["one.mp3"]);
    partial.complete = false;
    let empty = lab.songs("a.xml", &[]);
    for (source, reason) in [
        (partial, RemovalBlock::IncompleteSource),
        (empty, RemovalBlock::EmptySource),
    ] {
        let preview = lab.mirror(&source);
        assert_eq!(preview.removal_block(), Some(reason));
        assert_eq!(
            preview.summary().removed + preview.summary().entries_removed,
            0
        );
        assert_eq!(lab.collection(), ["one.mp3", "two.mp3"]);
        assert_eq!(lab.tree()[0].tracks.len(), 2);
    }
    // The claims are still there for a good read.
    let preview = lab.mirror(&lab.songs("a.xml", &["one.mp3"]));
    assert_eq!(
        (preview.summary().removed, preview.removal_block()),
        (1, None)
    );
    assert_eq!(lab.collection(), ["one.mp3"]);
}

#[test]
fn mirror_keeps_playlist_entries_that_the_user_made() {
    let mut lab = Lab::new();
    let mut first = lab.songs("a.xml", &["one.mp3", "two.mp3"]);
    let mut old = ExchangePlaylist::new("Old");
    old.tracks = vec![0];
    let mut shared = ExchangePlaylist::new("Shared");
    shared.tracks = vec![0];
    first.playlists.extend([old, shared]);
    lab.merge(&first);
    // The user puts a track of their own into two of the source's playlists, and adds a playlist.
    let mine = lab.song("mine.mp3");
    let mut tree = lab.tree();
    let own = crate::track_meta::ImportedTrack::new(mine);
    tree[0].tracks.push(own.clone());
    tree[2].tracks.push(own.clone());
    tree.push(ImportedPlaylist {
        name: "Mine".into(),
        tracks: vec![own],
        children: Vec::new(),
    });
    let json = serde_json::to_string(&tree).unwrap();
    lab.db
        .conn
        .execute("UPDATE imported_crates SET playlists_json = ?1", [json])
        .unwrap();

    let preview = lab.mirror(&lab.songs("a.xml", &["one.mp3"]));
    let left: Vec<(String, usize)> = lab
        .tree()
        .into_iter()
        .map(|list| (list.name, list.tracks.len()))
        .collect();
    let expected = [("Set", 2), ("Shared", 1), ("Mine", 1)];
    assert_eq!(left, expected.map(|(name, count)| (name.to_owned(), count)));
    assert_eq!(preview.summary().playlists_removed, 1);
    assert_eq!(preview.summary().entries_removed, 3);
    // Again, now that `Shared` is only the user's.
    lab.mirror(&lab.songs("a.xml", &["one.mp3"]));
    assert_eq!(lab.tree().len(), 3);
}

#[test]
fn ownership_follows_a_moved_and_a_merged_track() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["old.mp3", "stay.mp3"]));
    let old = lab.song("old.mp3");
    let new = lab.dir.0.join("music/new.mp3");
    std::fs::rename(&old, &new).unwrap();
    lab.db
        .move_tracks(&[TrackMove {
            fingerprint: FileFingerprint::from_path(&new).unwrap(),
            old: old.clone(),
            new: new.clone(),
        }])
        .unwrap();
    // The source still names the old place. That is the same track, not a missing one.
    let mut source = lab.source("a.xml", vec![full(old.clone(), "old.mp3")]);
    source.tracks.push(full(lab.song("stay.mp3"), "stay.mp3"));
    source.playlists[0].tracks = vec![0, 1];
    let preview = lab.mirror(&source);
    let summary = preview.summary();
    assert_eq!(
        (summary.unchanged, summary.missing, summary.removed),
        (2, 0, 0)
    );
    assert_eq!(lab.collection(), ["new.mp3", "stay.mp3"]);
    assert_eq!(lab.tree()[0].tracks.len(), 2);

    // Merged into a track of the user's, it is no longer the source's to remove.
    let copy = lab.dir.write("music/copy.mp3", "old.mp3");
    lab.db
        .upsert_track(&entry(copy.clone(), "Title old.mp3"))
        .unwrap();
    let merge = crate::relink::preview_duplicate_merge(&lab.db, &copy, &[new]).unwrap();
    crate::relink::apply_duplicate_merge(&mut lab.db, &merge, true).unwrap();
    let preview = lab.mirror(&lab.songs("a.xml", &["stay.mp3"]));
    assert_eq!(
        action_of(&preview, "copy.mp3"),
        TrackAction::Keep(KeepReason::NotFromSource)
    );
    assert_eq!(lab.collection(), ["copy.mp3", "stay.mp3"]);
}

#[test]
fn a_track_that_comes_back_from_missing_joins_the_library() {
    let mut lab = Lab::new();
    let path = lab.dir.0.join("music/late.mp3");
    let source = lab.source("a.xml", vec![full(path, "late.mp3")]);
    assert_eq!(lab.merge(&source).summary().missing, 1);
    assert!(lab.collection().is_empty());
    lab.song("late.mp3");
    let preview = lab.merge(&source);
    assert_eq!((preview.summary().added, preview.summary().missing), (1, 0));
    assert_eq!(lab.collection(), ["late.mp3"]);
    // The other way round, a drive that is not connected loses nothing.
    std::fs::remove_file(lab.dir.0.join("music/late.mp3")).unwrap();
    assert_eq!(lab.mirror(&source).summary().removed, 0);
    assert_eq!(lab.collection(), ["late.mp3"]);
}

#[cfg(windows)]
#[test]
fn network_computers_are_not_opened_without_permission() {
    let mut lab = Lab::new();
    let path = parse_location(r"\\slktr-test.invalid\music\a.mp3").unwrap();
    let source = lab.source("a.xml", vec![full(path, "a"), full(lab.song("b.mp3"), "b")]);
    let preview = lab.merge(&source);
    assert_eq!(preview.network_hosts(), ["slktr-test.invalid"]);
    assert_eq!(preview.changes()[0].action, TrackAction::NotOpened);
    assert_eq!(preview.warnings().count(WarningKind::UntrustedNetwork), 1);
    assert_eq!(lab.collection(), ["b.mp3"]);
}

// ── Export ────────────────────────────────────────────────────────────────────────────────

#[test]
fn exports_take_a_selection_and_the_tempo_the_dj_hears() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["one.mp3", "two.mp3", "three.mp3"]));
    let one = lab.song("one.mp3");
    lab.db
        .set_crate_tracks("Mine", &[lab.song("two.mp3"), one.clone()])
        .unwrap();
    let json: String = lab.value("SELECT analysis_json FROM tracks WHERE path LIKE '%one.mp3'");
    let mut json: serde_json::Value = serde_json::from_str(&json).unwrap();
    json["bpm_multiplier"] = serde_json::to_value(crate::track_meta::BpmMultiplier::Half).unwrap();
    lab.db
        .conn
        .execute(
            "UPDATE tracks SET analysis_json = ?1 WHERE path LIKE '%one.mp3'",
            [json.to_string()],
        )
        .unwrap();
    let selection = ExportSelection::Crates {
        crates: vec!["Mine".into()],
        imported: Vec::new(),
    };
    let out = export_library(&lab.db, "Mine", &selection, GO).unwrap();
    assert_eq!(out.tracks.len(), 2);
    assert_eq!(out.playlists.len(), 1);
    assert_eq!(out.tracks[1].bpm, Some(70.0));
    assert_eq!(out.tracks[1].tempo[0].bpm, 70.0);
    let gone = ExportSelection::Crates {
        crates: vec!["Gone".into()],
        imported: Vec::new(),
    };
    assert!(export_library(&lab.db, "x", &gone, GO).is_err());
    assert!(export_library(&lab.db, "x", &ExportSelection::Everything, &|| true).is_err());

    // A playlist with tracks and children, which other programs cannot have.
    let mut tree = lab.tree();
    let child = ImportedPlaylist {
        name: "Child".into(),
        ..ImportedPlaylist::default()
    };
    tree[0].children.push(child);
    lab.db
        .conn
        .execute(
            "UPDATE imported_crates SET playlists_json = ?1",
            [serde_json::to_string(&tree).unwrap()],
        )
        .unwrap();
    let out = export_library(&lab.db, "All", &ExportSelection::Everything, GO).unwrap();
    let set = &out.playlists[1].children[0];
    assert!(set.is_folder && set.tracks.is_empty());
    assert_eq!(
        (set.children[0].name.as_str(), set.children[0].tracks.len()),
        ("Set", 3)
    );
    let report = rekordbox::write(&out, &lab.dir.0.join("all.xml")).unwrap();
    assert_eq!((report.tracks, report.playlists), (3, 3));
}

#[test]
fn cues_that_nobody_read_are_not_cues_that_were_removed() {
    let mut lab = Lab::new();
    let mut source = lab.songs("a.xml", &["one.mp3"]);
    lab.merge(&source);
    source.tracks[0].marks_unread = true;
    source.tracks[0].cues.clear();
    source.tracks[0].loops.clear();
    let preview = lab.merge(&source);
    assert!(preview.changes()[0].changed.is_empty());
    // And the record still has them, for the import after this one.
    source.tracks[0].marks_unread = false;
    let preview = lab.preview(&source, ImportMode::Merge);
    assert_eq!(preview.changes()[0].changed, [Field::Loops, Field::Cues]);
}

#[test]
fn a_partial_read_does_not_clear_what_the_last_one_knew() {
    let mut lab = Lab::new();
    let full = lab.songs("a.xml", &["one.mp3"]);
    lab.merge(&full);
    let mut bare = full.clone();
    bare.tracks[0] = ExchangeTrack {
        path: full.tracks[0].path.clone(),
        ..ExchangeTrack::default()
    };
    // Damaged parts were left out, or a crate only names the file.
    for (complete, unread) in [(false, false), (true, true)] {
        bare.complete = complete;
        bare.tracks[0].details_unread = unread;
        bare.tracks[0].marks_unread = unread;
        let preview = lab.preview(&bare, ImportMode::Merge);
        assert!(preview.changes()[0].changed.is_empty(), "{complete}");
    }
    // A complete read that says nothing means that the DJ removed it.
    bare.tracks[0].details_unread = false;
    bare.tracks[0].marks_unread = false;
    let preview = lab.preview(&bare, ImportMode::Merge);
    assert!(preview.changes()[0].changed.contains(&Field::Cues));
    assert!(preview.changes()[0].changed.len() > 2);
}

/// Changes the saved analysis of one track, as the deck and the tag editor do.
fn edit(lab: &mut Lab, path: &std::path::Path, change: impl FnOnce(&mut TrackAnalysis)) {
    let mut cache = lab.db.load().unwrap().analysis;
    let mut analysis = cache.get(path).cloned().unwrap_or_default();
    change(&mut analysis);
    cache.insert(
        path.to_owned(),
        FileFingerprint::from_path(path).unwrap(),
        analysis,
    );
    let entry = cache.get_entry(path).unwrap();
    crate::db::store_cached(&lab.db.conn, &path_cache_key(path), Some(entry)).unwrap();
}

#[test]
fn mirror_keeps_a_genre_or_grid_that_the_user_set() {
    for format in [ExchangeFormat::Rekordbox, ExchangeFormat::M3u8] {
        let mut lab = Lab::new();
        let source = |lab: &Lab, names: &[&str]| {
            let mut source = lab.songs("a", names);
            source.format = format;
            for track in &mut source.tracks {
                *track = ExchangeTrack {
                    path: track.path.clone(),
                    ..ExchangeTrack::default()
                };
            }
            source
        };
        let first = source(&lab, &["genre.mp3", "grid.mp3", "analyzed.mp3", "stay.mp3"]);
        lab.merge(&first);
        let path = |lab: &Lab, name: &str| lab.song(name);
        let grid = || crate::track_meta::BeatGrid::constant(140.0, 0.5);
        let song = path(&lab, "genre.mp3");
        edit(&mut lab, &song, |a| a.genre = Some("Steppers".into()));
        let song = path(&lab, "grid.mp3");
        edit(&mut lab, &song, |a| {
            a.beat_grid = grid();
            a.nudge_beat_grid(0.01).unwrap();
        });
        // What analysis finds by itself is not the user's work.
        let song = path(&lab, "analyzed.mp3");
        edit(&mut lab, &song, |a| {
            a.beat_grid = grid();
            a.set_bpm(140.0, 1.0);
        });
        let last = source(&lab, &["stay.mp3"]);
        let preview = lab.mirror(&last);
        for name in ["genre.mp3", "grid.mp3"] {
            let kept = TrackAction::Keep(KeepReason::Edited);
            assert_eq!(action_of(&preview, name), kept, "{name}");
        }
        assert_eq!(action_of(&preview, "analyzed.mp3"), TrackAction::Remove);
    }
}

#[test]
fn a_moved_downbeat_in_a_variable_grid_is_a_user_edit() {
    let mut lab = Lab::new();
    let mut source = lab.songs("a.xml", &["one.mp3"]);
    source.tracks[0].tempo.push(TempoMarker {
        start: 20.0,
        bpm: 150.0,
        beats_per_bar: 4,
        beat_in_bar: 1,
    });
    lab.merge(&source);
    let song = lab.song("one.mp3");
    edit(&mut lab, &song, |a| assert!(a.set_downbeat(1.75)));
    source.tracks[0].tempo[1].bpm = 151.0;
    let preview = lab.merge(&source);
    assert_eq!(preview.changes()[0].kept, [Field::Tempo]);
    let analysis = lab.db.load().unwrap().analysis;
    assert_eq!(analysis.get(&song).unwrap().downbeat_offset, 1.75);
}

#[test]
fn mirror_keeps_tracks_that_the_caller_is_using() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["deck.mp3", "stay.mp3"]));
    let options = ImportOptions {
        mode: ImportMode::Mirror,
        in_use: vec![lab.song("deck.mp3")],
        ..ImportOptions::default()
    };
    let preview = preview_import(&lab.db, lab.songs("a.xml", &["stay.mp3"]), &options, GO).unwrap();
    assert_eq!(
        action_of(&preview, "deck.mp3"),
        TrackAction::Keep(KeepReason::InUse)
    );
}

#[test]
fn relink_keeps_the_claim_of_the_source_at_the_new_path() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["old.mp3", "stay.mp3"]));
    let mut other = lab.songs("b.xml", &["new.mp3"]);
    other.tracks[0] = ExchangeTrack {
        path: lab.song("new.mp3"),
        ..ExchangeTrack::default()
    };
    other.playlists.clear();
    lab.merge(&other);
    let (old, new) = (lab.song("old.mp3"), lab.song("new.mp3"));
    let fingerprint = FileFingerprint::from_path(&new).unwrap();
    let step = TrackMove {
        old,
        new,
        fingerprint,
    };
    assert_eq!(lab.db.move_tracks(&[step]).unwrap(), 1);
    let preview = lab.mirror(&lab.songs("a.xml", &["stay.mp3"]));
    assert_eq!(preview.summary().removed, 0);
    // The other source still finds its track, and may not remove it either.
    assert_eq!(lab.merge(&other).summary().added, 0);
    let mut empty = lab.songs("b.xml", &["stay.mp3"]);
    empty.playlists.clear();
    assert_eq!(lab.mirror(&empty).summary().removed, 0);
    assert_eq!(lab.collection(), ["new.mp3", "stay.mp3"]);
}

#[test]
fn a_large_removal_needs_a_yes() {
    let mut lab = Lab::new();
    let names: Vec<String> = (0..60).map(|n| format!("{n}.mp3")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    lab.merge(&lab.songs("a.xml", &names));
    let small = lab.preview(&lab.songs("a.xml", &names[..45]), ImportMode::Mirror);
    assert_eq!(
        (small.summary().removed, small.large_removal()),
        (15, false)
    );
    let cut = lab.songs("a.xml", &names[..40]);
    let mut preview = lab.preview(&cut, ImportMode::Mirror);
    assert!(preview.large_removal());
    let done = preview.summary();
    assert_eq!((done.removed, done.owned_tracks), (20, 60));
    assert_eq!((done.entries_removed, done.owned_entries), (20, 60));
    let before = lab.dump();
    assert!(apply_import(&mut lab.db, &preview).is_err());
    assert_eq!(lab.dump(), before);
    preview.accept_large_removal();
    apply_import(&mut lab.db, &preview).unwrap();
    assert_eq!(lab.collection().len(), 40);
}

#[test]
fn a_mark_that_cannot_be_used_is_not_one_that_was_removed() {
    let mut lab = Lab::new();
    let source = lab.songs("a.xml", &["one.mp3"]);
    lab.merge(&source);
    for (kind, field) in [
        (WarningKind::InvalidCue, Field::Cues),
        (WarningKind::InvalidLoop, Field::Loops),
        (WarningKind::InvalidTempo, Field::Tempo),
    ] {
        let mut dropped = source.clone();
        let track = &mut dropped.tracks[0];
        match field {
            Field::Cues => track.cues.clear(),
            Field::Loops => track.loops.clear(),
            _ => track.tempo.clear(),
        }
        let preview = lab.preview(&dropped, ImportMode::Merge);
        assert_eq!(preview.changes()[0].changed, [field], "read and gone");
        dropped.tracks[0].drop_mark(kind, &mut dropped.warnings);
        let preview = lab.preview(&dropped, ImportMode::Merge);
        assert!(preview.changes()[0].changed.is_empty(), "{kind:?}");
        assert_eq!(dropped.warnings.count(kind), 1);
    }
}

/// A library far larger than usual goes through everything once.
/// `scripts/verify.ps1 -Package slktr-core -Filter measure_a_large_library -Measure`
#[test]
#[ignore = "takes long, run it with -Measure"]
fn measure_a_large_library() {
    const TRACKS: usize = 50_000;
    let mut lab = Lab::new();
    let mut started = std::time::Instant::now();
    let mut step = |name: &str| {
        println!("{name}: {:.1} s", started.elapsed().as_secs_f64());
        started = std::time::Instant::now();
    };
    let tracks = (0..TRACKS)
        .map(|n| full(lab.song(&format!("{}/{n}.mp3", n % 500)), &n.to_string()))
        .collect();
    step("make the files");
    let mut source = lab.source("large.xml", tracks);
    for n in 0..1_000 {
        let mut list = ExchangePlaylist::new(format!("List {n}"));
        list.tracks = (0..200).map(|at| (n * 131 + at * 7) % TRACKS).collect();
        source.playlists.push(list);
    }
    let added = lab.merge(&source).summary.added;
    assert_eq!(added, TRACKS);
    step("first import");
    let again = lab.merge(&source).summary;
    assert_eq!((again.added, again.updated), (0, 0));
    step("the same import again");
    let config = lab.dir.0.join("config");
    let backup = crate::backup::snapshot(&config, &lab.dir.0.join("backups"), true).unwrap();
    step("backup as ZIP");
    let before = lab.db.load().unwrap();
    step("load");
    lab.run("DELETE FROM tracks WHERE rowid % 2 = 0");
    crate::backup::restore(&config, &backup).unwrap();
    step("restore");
    let after = LibraryDb::open(&config.join("library.db")).unwrap();
    let back = after.load().unwrap();
    assert_eq!(back.library.entries.len(), TRACKS);
    assert!(back.library.entries == before.library.entries);
    assert!(back.library.virtual_crates == before.library.virtual_crates);
    assert!(back.analysis == before.analysis);
    step("compare");
    let everything = ExportSelection::Everything;
    let library = export_library(&after, "SLKTR", &everything, GO).unwrap();
    assert_eq!(library.tracks.len(), TRACKS);
    let backups = lab.dir.0.join("backups");
    for (format, name) in [
        (ExchangeFormat::Rekordbox, "out.xml"),
        (ExchangeFormat::Traktor, "out.nml"),
        (ExchangeFormat::Serato, "out/_Serato_"),
        (ExchangeFormat::M3u8, "lists"),
    ] {
        let path = lab.dir.0.join(name);
        if path.extension().is_none() {
            std::fs::create_dir_all(&path).unwrap();
        }
        let target = ExportTarget {
            format,
            path,
            relative: false,
        };
        run_export(&library, &target, &[], &backups).unwrap();
        step(&format!("export {format:?}"));
    }
}
