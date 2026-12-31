use super::*;
use crate::actions::{ActionId, KeyChord, KeyCode};
use crate::db::LibraryDb;
use rusqlite::Connection;
use std::io::Write;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn test_dir() -> Stage {
    Stage::new(&std::env::temp_dir()).unwrap()
}

fn add_track(db: &Connection, path: &str, title: &str) {
    db.execute(
        "INSERT INTO tracks (path_key, path, in_library, title, rating, comments)
         VALUES (?1, ?1, 1, ?2, 5, 'keep this comment')",
        [path, title],
    )
    .unwrap();
}

#[test]
fn backup_round_trips_committed_wal_settings_and_keybinds() {
    let temp = test_dir();
    let config = temp.path.join("source");
    let db = LibraryDb::open(&config.join(DATABASE)).unwrap();
    db.conn
        .pragma_update(None, "wal_autocheckpoint", 0)
        .unwrap();
    add_track(&db.conn, "mix.wav", "Original");
    db.conn
        .execute(
            "INSERT INTO library_roots VALUES ('library', 'music', 'Music', 0)",
            [],
        )
        .unwrap();
    assert!(config.join("library.db-wal").metadata().unwrap().len() > 32);

    let mut settings = AppSettings::default();
    let chord = KeyChord {
        code: KeyCode::F12,
        ctrl: true,
        shift: false,
        alt: false,
    };
    settings
        .keybinds
        .rebind(ActionId::ToggleRecord, Some(chord), false);
    assert_eq!(
        settings.keybinds.chord_for(ActionId::ToggleRecord),
        Some(chord)
    );
    let settings = serde_json::to_vec(&settings).unwrap();
    fs::write(config.join(SETTINGS), &settings).unwrap();

    for zipped in [false, true] {
        let backup = snapshot(&config, &temp.path.join("backups"), zipped).unwrap();
        let shown = preview(&backup).unwrap();
        assert!(shown.saved_at.as_ref().is_some_and(|time| time.len() == 16));
        assert_eq!(
            shown,
            BackupPreview {
                track_count: 1,
                folder_count: 1,
                has_settings: true,
                saved_at: shown.saved_at.clone(),
            }
        );
        let target = temp.path.join(format!("restored-{zipped}"));
        if zipped {
            let old = LibraryDb::open(&target.join(DATABASE)).unwrap();
            add_track(&old.conn, "old.wav", "Previous live data");
            fs::write(target.join(SETTINGS), b"old settings").unwrap();
        }
        restore(&target, &backup).unwrap();
        assert_eq!(fs::read(target.join(SETTINGS)).unwrap(), settings);
        let restored = LibraryDb::open(&target.join(DATABASE)).unwrap();
        let track: (String, i64, String) = restored
            .conn
            .query_row("SELECT title, rating, comments FROM tracks", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!(track, ("Original".into(), 5, "keep this comment".into()));
    }
}

#[test]
fn backup_rejects_bad_zip_entries_before_touching_live_data() {
    let temp = test_dir();
    let config = temp.path.join("live");
    let db = LibraryDb::open(&config.join(DATABASE)).unwrap();
    add_track(&db.conn, "live.wav", "Live");
    fs::write(config.join(SETTINGS), b"existing settings").unwrap();
    let cases: [&[&str]; 3] = [
        &["../settings.json"],
        &["library.db-wal"],
        &["settings.json", "slktr-settings.json"],
    ];
    for (index, names) in cases.into_iter().enumerate() {
        let path = temp.path.join(format!("bad-{index}.zip"));
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        for name in names {
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file(*name, options).unwrap();
            zip.write_all(b"bad entry").unwrap();
        }
        drop(zip.finish().unwrap());
        assert!(preview(&path).is_err());
        assert!(restore(&config, &path).is_err());
        let title: String = db
            .conn
            .query_row("SELECT title FROM tracks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(title, "Live");
        assert_eq!(
            fs::read(config.join(SETTINGS)).unwrap(),
            b"existing settings"
        );
    }
}

#[test]
fn backup_rejects_foreign_databases_and_damaged_settings() {
    let temp = test_dir();
    let bundle = temp.path.join("bundle");
    fs::create_dir(&bundle).unwrap();
    let foreign = Connection::open(bundle.join(DATABASE)).unwrap();
    foreign
        .execute_batch("CREATE TABLE tracks (path TEXT); PRAGMA user_version = 2;")
        .unwrap();
    drop(foreign);
    assert!(preview(&bundle).unwrap_err().contains("SLKTR"));

    let config = temp.path.join("valid");
    drop(LibraryDb::open(&config.join(DATABASE)).unwrap());
    let bundle = snapshot(&config, &temp.path, false).unwrap();
    assert!(!preview(&bundle).unwrap().has_settings);
    fs::write(bundle.join(SETTINGS), b"{broken").unwrap();
    assert!(preview(&bundle).unwrap_err().contains("settings"));
    fs::remove_file(bundle.join(SETTINGS)).unwrap();

    // SQLite skips CHECK constraints on read-only connections, which once hid this damage.
    let damaged = Connection::open(bundle.join(DATABASE)).unwrap();
    damaged
        .execute_batch(
            "PRAGMA ignore_check_constraints = ON;
             INSERT INTO tracks (path_key, path, title, rating) VALUES ('a', 'a', 'A', 9);",
        )
        .unwrap();
    drop(damaged);
    assert!(preview(&bundle).unwrap_err().contains("integrity"));
    assert!(restore(&config, &bundle).unwrap_err().contains("integrity"));
}

#[test]
fn backup_restores_app_settings_from_a_portable_bundle() {
    let temp = test_dir();
    let config = temp.path.join("source");
    drop(LibraryDb::open(&config.join(DATABASE)).unwrap());
    let settings = serde_json::to_vec(&AppSettings::default()).unwrap();
    fs::write(config.join(SETTINGS), &settings).unwrap();
    let portable = crate::portable::export_from_config_dir(&config, "0.2.5").unwrap();
    crate::portable::write_portable_file(&config.join(PORTABLE_SETTINGS), &portable).unwrap();
    fs::remove_file(config.join(SETTINGS)).unwrap();

    let backup = snapshot(&config, &temp.path, true).unwrap();
    assert!(preview(&backup).unwrap().has_settings);
    let target = temp.path.join("restored");
    restore(&target, &backup).unwrap();
    let restored = fs::read(target.join(SETTINGS)).unwrap();
    assert_eq!(
        serde_json::from_slice::<AppSettings>(&restored).unwrap(),
        AppSettings::default()
    );
}

#[test]
fn backup_rolls_back_settings_when_sqlite_cannot_replace_the_library() {
    let temp = test_dir();
    let source = temp.path.join("source");
    fs::create_dir(&source).unwrap();
    let raw = Connection::open(source.join(DATABASE)).unwrap();
    raw.execute_batch("PRAGMA page_size = 8192; VACUUM;")
        .unwrap();
    drop(raw);
    let source_db = LibraryDb::open(&source.join(DATABASE)).unwrap();
    add_track(&source_db.conn, "source.wav", "Replacement");
    fs::write(
        source.join(SETTINGS),
        serde_json::to_vec(&AppSettings::default()).unwrap(),
    )
    .unwrap();
    let backup = snapshot(&source, &temp.path, false).unwrap();

    // SQLite cannot change the page size of a WAL destination during an online copy.
    let target = temp.path.join("target");
    let original_db = LibraryDb::open(&target.join(DATABASE)).unwrap();
    let page_size: i64 = original_db
        .conn
        .pragma_query_value(None, "page_size", |row| row.get(0))
        .unwrap();
    assert_ne!(page_size, 8192);
    add_track(&original_db.conn, "live.wav", "Original");
    fs::write(target.join(SETTINGS), b"old settings").unwrap();
    assert!(
        restore(&target, &backup)
            .unwrap_err()
            .contains("copy SQLite database")
    );
    assert_eq!(fs::read(target.join(SETTINGS)).unwrap(), b"old settings");
    let title: String = original_db
        .conn
        .query_row("SELECT title FROM tracks", [], |row| row.get(0))
        .unwrap();
    assert_eq!(title, "Original");
}

#[cfg(unix)]
#[test]
fn backup_rejects_symlinked_folder_entries() {
    let temp = test_dir();
    let config = temp.path.join("source");
    drop(LibraryDb::open(&config.join(DATABASE)).unwrap());
    let backup = snapshot(&config, &temp.path, false).unwrap();
    std::os::unix::fs::symlink(config.join(DATABASE), backup.join(SETTINGS)).unwrap();
    assert!(preview(&backup).unwrap_err().contains("link"));
}

#[test]
fn only_the_oldest_automatic_backups_are_deleted() {
    let temp = test_dir();
    let config = temp.path.join("source");
    drop(LibraryDb::open(&config.join(DATABASE)).unwrap());
    let folder = config.join("backups");
    let old = |name: &str, file: &str| {
        let path = folder.join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join(file), b"old").unwrap();
        path
    };
    let oldest = old("SLKTR-auto-backup-2026-01-01-120000", DATABASE);
    let second = old("SLKTR-auto-backup-2026-01-01-120000-2", DATABASE);
    let tenth = old("SLKTR-auto-backup-2026-01-01-120000-10", DATABASE);
    let kept = [
        old("SLKTR-auto-backup-2026-01-01-110000", "my notes.txt"),
        old("SLKTR-auto-backup-my own copy", DATABASE),
        old("SLKTR-backup-2026-01-01-120000", DATABASE),
        old("pre-import-2026-01-01", DATABASE),
        snapshot(&config, &folder, false).unwrap(),
        snapshot(&config, &folder, true).unwrap(),
    ];

    // Copies of replaced Serato crates can hold the DJ's work, so all of them stay.
    let backups = config.join("backups");
    let crates = [
        "2020-01-01-000000",
        "2020-01-01-000000-2",
        "2020-01-02-000000",
    ]
    .map(|time| backups.join(format!("{SERATO_CRATES}-{time}/Roots.crate")));
    for file in &crates {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"mine").unwrap();
    }

    let first = automatic_snapshot(&config, 0).unwrap();
    assert!([&oldest, &second, &tenth].iter().all(|path| path.exists()));

    let newest = automatic_snapshot(&config, 3).unwrap();
    assert!(!oldest.exists() && !second.exists());
    assert!(tenth.exists() && first.exists() && newest.exists());

    let last = automatic_snapshot(&config, 1).unwrap();
    assert!(!tenth.exists() && !first.exists() && !newest.exists());
    assert_eq!(preview(&last).unwrap().track_count, 0);
    assert!(kept.iter().all(|path| path.exists()));
    assert!(crates.iter().all(|file| fs::read(file).unwrap() == b"mine"));
}

#[test]
fn recent_backups_list_the_newest_and_a_missing_folder_returns() {
    let temp = test_dir();
    let config = temp.path.join("source");
    drop(LibraryDb::open(&config.join(DATABASE)).unwrap());
    let (drive, away) = (temp.path.join("drive"), temp.path.join("unplugged"));
    let auto = config.join("backups");
    let folder = |parent: &Path, name: &str| {
        fs::create_dir_all(parent.join(name)).unwrap();
        fs::write(parent.join(name).join(DATABASE), b"1234").unwrap();
    };
    folder(&auto, "SLKTR-auto-backup-2026-01-02-120000-2");
    folder(&auto, "SLKTR-auto-backup-2026-01-02-120000-10");
    folder(&auto, "SLKTR-auto-backup-2026-01-01-120000");
    folder(&auto, "SLKTR-auto-backup-2025-12-31-120000");
    folder(&auto, "pre-import-2026-02-02");
    folder(&drive, "SLKTR-backup-2026-01-03-090500");
    fs::write(drive.join("SLKTR-backup-2026-01-04-120000.zip"), b"123").unwrap();
    // The name alone is not enough.
    fs::create_dir(drive.join("SLKTR-backup-2026-01-05-120000")).unwrap();

    let folders = [drive.clone(), drive.clone(), auto];
    let names = |list: &[BackupFile]| -> Vec<String> {
        list.iter()
            .map(|file| file.path.file_name().unwrap().to_str().unwrap().into())
            .collect()
    };
    let list = recent(&config, &folders, 5);
    assert_eq!(
        names(&list),
        [
            "SLKTR-backup-2026-01-04-120000.zip",
            "SLKTR-backup-2026-01-03-090500",
            "SLKTR-auto-backup-2026-01-02-120000-10",
            "SLKTR-auto-backup-2026-01-02-120000-2",
            "SLKTR-auto-backup-2026-01-01-120000",
        ]
    );
    assert!(list[0].zipped && !list[0].automatic && list[0].size == 3);
    assert!(!list[2].zipped && list[2].automatic && list[2].size == 4);
    assert_eq!(list[1].made_at, "2026-01-03 09:05");

    fs::rename(&drive, &away).unwrap();
    assert!(
        recent(&config, &folders, 5)
            .iter()
            .all(|file| file.automatic)
    );
    fs::rename(&away, &drive).unwrap();
    assert_eq!(recent(&config, &folders, 5), list);
}

#[test]
fn backups_of_every_library_version_can_be_restored() {
    for version in 1..=crate::db::SCHEMA_VERSION {
        let temp = test_dir();
        let config = temp.path.join("config");
        fs::create_dir_all(&config).unwrap();
        let file = config.join(DATABASE);
        let old = crate::db::reference_schema(version).unwrap();
        old.execute(
            "INSERT INTO tracks (path_key, path, in_library, title) VALUES ('a', 'a', 1, 'Old')",
            [],
        )
        .unwrap();
        old.pragma_update(None, "user_version", version).unwrap();
        old.execute("VACUUM INTO ?1", [file.to_str().unwrap()])
            .unwrap();
        let backup = snapshot(&config, &temp.path.join("backups"), true).unwrap();
        fs::remove_file(&file).unwrap();
        drop(LibraryDb::open(&file).unwrap());
        restore(&config, &backup).unwrap();
        let restored = LibraryDb::open(&file).unwrap();
        let entries = restored.load().unwrap().library.entries;
        assert_eq!(entries.len(), 1, "version {version}");
        assert_eq!(entries[0].title, "Old");
    }
}
