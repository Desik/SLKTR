//! The IMPORT AND EXPORT window, with made-up places. Nothing here looks at the real computer.

use super::transfer::words::{self, pick};
use super::transfer::{ListKind, Notice, Tab, View};
use super::*;
use crate::deck_load_tests::TempDir;
use crate::ui::settings::SettingsTab;
use slktr_core::exchange::detect::{Places, System};
use slktr_core::exchange::{ExchangeFormat, ImportMode, MarkResult, SourceStatus, WarningKind};
use std::fs;

fn places(root: &Path) -> Places {
    let system = if cfg!(windows) {
        System::Windows
    } else if cfg!(target_os = "macos") {
        System::Mac
    } else {
        System::Linux
    };
    let mut places = Places::new(system, root.to_owned(), "data");
    places.drives_known = true;
    places
}

/// A Rekordbox library with one playlist of all tracks. The second value of a file is the time of
/// its first hot cue.
fn rekordbox(file: &Path, tracks: &[(PathBuf, Option<f64>)]) {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><DJ_PLAYLISTS Version="1.0.0"><COLLECTION Entries="{}">"#,
        tracks.len()
    );
    let mut list = String::new();
    for (index, (path, cue)) in tracks.iter().enumerate() {
        let name = path.file_stem().unwrap().to_string_lossy();
        let path = path.to_string_lossy().replace('\\', "/");
        let cue = cue.map_or(String::new(), |at| {
            format!(r#"<POSITION_MARK Name="" Type="0" Start="{at}" Num="0"/>"#)
        });
        xml += &format!(
            r#"<TRACK TrackID="{index}" Name="{name}" Location="file://localhost/{}">{cue}</TRACK>"#,
            path.trim_start_matches('/')
        );
        list += &format!(r#"<TRACK Key="{index}"/>"#);
    }
    xml += &format!(
        r#"</COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT" Count="1"><NODE Name="Set" Type="1" KeyType="0" Entries="{}">{list}</NODE></NODE></PLAYLISTS></DJ_PLAYLISTS>"#,
        tracks.len()
    );
    fs::write(file, xml).unwrap();
}

/// One silent second, in a file type that can hold cues for Serato.
fn aiff(path: &Path) {
    const FRAMES: u32 = 44_100;
    let mut file = b"FORM".to_vec();
    file.extend((4 + 26 + 16 + FRAMES * 2).to_be_bytes());
    file.extend(b"AIFFCOMM");
    file.extend(18_u32.to_be_bytes());
    file.extend(1_u16.to_be_bytes());
    file.extend(FRAMES.to_be_bytes());
    file.extend(16_u16.to_be_bytes());
    file.extend([0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0]);
    file.extend(b"SSND");
    file.extend((8 + FRAMES * 2).to_be_bytes());
    file.extend([0; 8]);
    file.resize(file.len() + FRAMES as usize * 2, 0);
    fs::write(path, file).unwrap();
}

fn until(state: &mut State, what: &str, done: impl Fn(&State) -> bool) {
    let started = Instant::now();
    while !done(state) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{what}: {:?} {}",
            state.transfer.view,
            state.status
        );
        state.poll_library_io();
        state.poll_transfer();
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn review(state: &State) -> &transfer::Review {
    let import = state.transfer.import.as_ref().expect("an import");
    import.review.as_ref().expect("a review")
}

fn ready(state: &State) -> bool {
    matches!(state.transfer.view, View::Review) && !state.transfer.import.as_ref().unwrap().checking
}

fn imported(state: &State) -> bool {
    matches!(state.transfer.view, View::Imported(_))
}

fn backups(dir: &TempDir) -> usize {
    fs::read_dir(dir.0.join("config/backups")).map_or(0, Iterator::count)
}

fn open(dir: &TempDir) -> State {
    let config = dir.0.join("config");
    fs::create_dir_all(&config).unwrap();
    fs::create_dir_all(dir.0.join("home/Music")).unwrap();
    let mut state = State::with_library(Some(config.join("library.db")));
    state.transfer.places = Some(places(&dir.0.join("home")));
    state
}

#[test]
fn a_library_is_found_reviewed_merged_and_mirrored() {
    let dir = TempDir::new("transfer-import");
    let mut state = open(&dir);
    let serato = dir.0.join("home/Music/_Serato_");
    fs::create_dir_all(&serato).unwrap();
    fs::write(serato.join("database V2"), b"made up").unwrap();
    let xml = dir.0.join("rekordbox.xml");
    let tracks: Vec<_> = (0..40)
        .map(|n| (dir.0.join(format!("track {n:02}.wav")), None))
        .collect();
    // One file is missing. Its track stays in the playlist, but does not join the collection.
    let real = dir.wav("track 00.wav", 1);
    for (path, _) in &tracks[2..] {
        fs::copy(&real, path).unwrap();
    }
    rekordbox(&xml, &tracks);

    // Nothing is searched before the page opens.
    state.poll_transfer();
    assert!(state.transfer.detection.is_none());
    state.crate_deck = 1;
    state.open_settings(SettingsTab::Library);
    state.open_transfer(Tab::Import);
    until(&mut state, "search", |state| !state.transfer.searching);
    let found = state.transfer.new_libraries();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((&found[0].path, found[0].blocked), (&serato, None));
    assert!(state.transfer.sources.is_empty());

    // A file that is no library says so on the page.
    let text = dir.0.join("notes.txt");
    fs::write(&text, "hello").unwrap();
    state.import_path(text);
    until(&mut state, "no library", |state| {
        matches!(state.transfer.view, View::Page) && !state.transfer.searching
    });
    assert!(matches!(state.transfer.notice, Some(Notice::Text(_))));

    // While a source is read, no other library job starts, also when the window is hidden.
    state.import_path(xml.clone());
    state.close_editor();
    assert!(state.transfer.running() && state.library_job_busy());
    state.reset_library();
    assert!(state.status.contains("Wait"), "{}", state.status);
    let backup = state.start_library_backup(dir.0.join("copy"), false, |_, _| {});
    assert!(backup.is_err());
    until(&mut state, "review", ready);
    assert_eq!(state.status, "The import is ready to review.");
    state.open_transfer(Tab::Export);
    assert!(matches!(state.transfer.view, View::Review), "shows the run");
    let summary = &review(&state).summary;
    assert_eq!((summary.added, summary.missing), (40, 1));
    assert_eq!(backups(&dir), 0, "nothing is written before IMPORT");
    state.show_import_tracks(ListKind::Missing);
    let View::Tracks(list) = &state.transfer.view else {
        panic!()
    };
    assert_eq!(list.rows.len(), 1);
    assert!(state.transfer_back());

    state.confirm_import();
    until(&mut state, "import", imported);
    assert_eq!(state.library.entries.len(), 39);
    assert_eq!(state.library.virtual_crates.len(), 1);
    assert!(state.crate_a.virtual_crates.is_empty());
    assert_eq!(state.active_crate_deck(), 1, "the target deck stays");
    assert_eq!(backups(&dir), 1);
    assert!(state.analysis_seen.contains_key(&path_cache_key(&real)));

    // The page knows it now. After a change, RE-IMPORT needs one click and removes nothing.
    state.close_editor();
    state.open_transfer(Tab::Import);
    until(&mut state, "check", |state| !state.transfer.searching);
    let status = |state: &State| state.transfer.sources[0].status;
    assert_eq!(status(&state), Some(SourceStatus::Unchanged));
    rekordbox(&xml, &tracks[..10]);
    state.search_libraries();
    until(&mut state, "check", |state| !state.transfer.searching);
    assert_eq!(status(&state), Some(SourceStatus::Updated));
    let path = state.transfer.sources[0].path.clone();
    state.import_source(ExchangeFormat::Rekordbox, path.clone(), true);
    until(&mut state, "re-import", imported);
    assert_eq!(state.library.entries.len(), 39);
    assert_eq!(backups(&dir), 2);

    // The path is right, but it is another drive than the one that was imported. That needs a look.
    state.open_transfer(Tab::Import);
    state.leave_transfer_view();
    until(&mut state, "check", |state| !state.transfer.searching);
    state.transfer.sources[0].volume = Some(slktr_core::exchange::Volume {
        id: "1a2b-3c4d".into(),
        root: dir.0.clone(),
    });
    state.import_source(ExchangeFormat::Rekordbox, path.clone(), true);
    until(&mut state, "another drive", ready);
    assert_eq!(backups(&dir), 2);

    // A Mirror that takes out most of it asks twice. CANCEL changes nothing.
    state.import_source(ExchangeFormat::Rekordbox, path, false);
    until(&mut state, "review", ready);
    assert!(!review(&state).removes());
    state.set_import_mode(ImportMode::Mirror);
    state.confirm_import();
    assert!(
        matches!(state.transfer.view, View::Review),
        "numbers are old"
    );
    until(&mut state, "mirror", ready);
    assert_eq!(review(&state).summary.removed, 30);
    assert!(review(&state).large);
    state.confirm_import();
    assert_eq!(state.confirmation(), Some(&PendingModal::LargeRemoval));
    state.resolve_large_removal(false);
    assert!(ready(&state));

    // A crate made since the review keeps its track, so the numbers are shown again.
    let kept = tracks[39].0.clone();
    state.library_action(LibraryAction::CreateCrate("Mine".into()));
    state.library.custom_crates[0].tracks.push(kept.clone());
    state.schedule_library_save();
    state.confirm_import();
    state.resolve_large_removal(true);
    until(&mut state, "new review", ready);
    let notice = &state.transfer.import.as_ref().unwrap().notice;
    assert_eq!(*notice, Some(Notice::LibraryChanged));
    assert_eq!(review(&state).summary.removed, 29);
    assert_eq!((state.library.entries.len(), backups(&dir)), (39, 2));

    state.confirm_import();
    assert!(
        state.confirmation().is_some(),
        "the new numbers need a yes too"
    );
    state.resolve_large_removal(true);
    until(&mut state, "mirror", imported);
    assert_eq!(state.library.entries.len(), 10);
    assert!(state.library.entries.iter().any(|entry| entry.path == kept));
    assert_eq!(backups(&dir), 3);
}

#[test]
fn an_export_asks_before_it_replaces_or_changes_music_files() {
    let dir = TempDir::new("transfer-export");
    let mut state = open(&dir);
    let songs = [dir.0.join("one.aiff"), dir.0.join("two.aiff")];
    songs.iter().for_each(|song| aiff(song));
    let xml = dir.0.join("rekordbox.xml");
    let wav = dir.wav("three.wav", 1);
    rekordbox(
        &xml,
        &[
            (songs[0].clone(), Some(0.25)),
            (songs[1].clone(), Some(0.5)),
            (wav, Some(0.75)),
        ],
    );
    state.open_transfer(Tab::Import);
    state.import_path(xml);
    until(&mut state, "review", ready);
    state.confirm_import();
    until(&mut state, "import", imported);
    state.close_editor();

    let planned = |state: &State| state.transfer.export.planned().is_some();
    let exported = |state: &State| matches!(state.transfer.view, View::Exported(_));
    state.open_transfer(Tab::Export);
    state.change_export(|export| export.format = ExchangeFormat::Serato);
    until(&mut state, "plan", planned);
    let folder = dir.0.join("home/Music/_Serato_");
    assert_eq!(state.transfer.export.path(), Some(&folder));
    assert!(!state.transfer.export.cues, "off every time");
    assert!(!folder.exists(), "a plan writes nothing");
    let before = fs::read(&songs[0]).unwrap();
    state.confirm_export();
    until(&mut state, "export", exported);
    assert!(folder.join("Subcrates").is_dir());
    assert_eq!(fs::read(&songs[0]).unwrap(), before);

    // Another version of the crates on the drive is replaced only after REPLACE, with a copy.
    let list = fs::read_dir(folder.join("Subcrates"))
        .unwrap()
        .map(|file| file.unwrap().path())
        .find(|path| path.to_string_lossy().contains("Set"))
        .unwrap();
    fs::write(&list, b"made in Serato").unwrap();
    state.close_editor();
    state.open_transfer(Tab::Export);
    until(&mut state, "plan", planned);
    assert_eq!(state.transfer.export.planned().unwrap().replaces.len(), 1);

    // The question names the files. The one on a deck stays as it is.
    state.load_track(0, songs[1].clone());
    state.wait_for_deck_loads();
    state.change_export(|export| export.cues = true);
    until(&mut state, "plan", planned);
    let cues = state
        .transfer
        .export
        .planned()
        .unwrap()
        .cues
        .clone()
        .unwrap();
    assert_eq!((cues.files, cues.on_deck), (1, 1));
    assert_eq!(cues.unsupported.get("WAV"), Some(&1));
    state.confirm_export();
    assert_eq!(state.confirmation(), Some(&PendingModal::ChangeMusicFiles));
    state.resolve_change_music_files(false);
    assert_eq!(fs::read(&songs[0]).unwrap(), before);
    assert_eq!(fs::read(&list).unwrap(), b"made in Serato");
    let analyzed = state.analysis_cache.get(&songs[0]).is_some();
    state.confirm_export();
    state.resolve_change_music_files(true);
    assert!(state.library_job_busy());
    until(&mut state, "export", exported);
    let View::Exported(done) = &state.transfer.view else {
        panic!()
    };
    assert_eq!(done.counts(), [1, 0, 2], "{:?}", done.outcomes);
    assert!(matches!(
        done.outcomes[0].result,
        MarkResult::Written { .. }
    ));
    let copies = done.report.copies.clone().expect("copies of the crate");
    assert!(copies.starts_with(dir.0.join("config/backups")));
    assert_ne!(fs::read(&songs[0]).unwrap(), before);
    assert_ne!(fs::read(&list).unwrap(), b"made in Serato");
    // The library knows the new state of the file, so it is not analyzed again.
    let now = FileFingerprint::from_path(&songs[0]).unwrap();
    assert!(analyzed && state.analysis_cache.is_current(&songs[0], now));
    until(&mut state, "save", |state| {
        !state.persistence.save.is_unsaved()
    });
    state.close_editor();
    state.open_transfer(Tab::Export);
    assert!(!state.transfer.export.cues);
}

/// A line of LEFT OUT fits, and says how many names it does not show. The tooltip has them all.
#[test]
fn a_line_of_left_out_loses_no_name() {
    let mut state = State::with_library(None);
    for (stage, shown) in [
        ("rekordbox", "Tags, riddim, play history."),
        (
            "crates",
            "Cues, loops, beat grid, BPM, key, rating, color, tags, ",
        ),
        (
            "serato",
            "Beat grid, BPM, key, rating, color, tags, riddim, ",
        ),
        (
            "cues",
            "Cues and loops of 33 music files: 9 M4A, 2 OPUS, 20 WAV, 2 on a deck.",
        ),
    ] {
        state.stage_transfer(stage);
        let planned = state.transfer.export.planned().unwrap();
        let warnings = &planned.report.warnings;
        let line = |warning| words::warning(Locale::En, warning);
        assert!(
            warnings.iter().any(|w| line(w).starts_with(shown)),
            "{stage}"
        );
        let off = warnings
            .iter()
            .any(|w| line(w) == "Cues and loops of 445 tracks.");
        assert_eq!(off, stage == "serato", "{stage}");
        for locale in [Locale::En, Locale::Es] {
            for warning in warnings.iter() {
                let line = words::warning(locale, warning);
                let whole = words::whole_warning(locale, warning);
                assert!(line.chars().count() <= words::LINE, "{line}");
                let more = pick(locale, " more.", " más.");
                assert!(line == whole || line.ends_with(more), "{line}");
                let count = |text: &str| text.matches(", ").count() + 1;
                if warning.kind == WarningKind::NotInFormat {
                    assert_eq!(count(&whole), warning.examples.len(), "{whole}");
                }
                if line != whole {
                    let hidden = line.rsplit(' ').nth(1).unwrap().parse::<usize>().unwrap();
                    assert_eq!(count(&line) + hidden, warning.examples.len(), "{line}");
                }
            }
        }
    }
}

/// A library that SLKTR cannot read is listed with the reason and without a button.
#[test]
fn a_blocked_library_has_a_reason_and_no_button() {
    let mut rt = app().headless_runtime(MIN_WINDOW_SIZE, rune::Env::default());
    rt.update(|state, _| state.stage_transfer("import"));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let libraries = rt.state.transfer.new_libraries();
    let blocked: Vec<_> = libraries.iter().map(|l| l.blocked.is_some()).collect();
    assert!(blocked.contains(&true) && blocked.contains(&false));
    for (index, blocked) in blocked.into_iter().enumerate() {
        let key = format!("transfer-found-{index}");
        let button = rt
            .elements()
            .iter()
            .any(|element| element.key.as_deref() == Some(key.as_str()));
        assert_eq!(button, !blocked, "{key}");
    }
}

/// Every view is drawn once in each language, at the smallest window.
#[test]
fn every_view_draws_in_both_languages() {
    let stages = [
        "import",
        "nothing",
        "merge",
        "mirror",
        "large-ask",
        "network",
        "changed",
        "gone",
        "notes",
        "reading",
        "hidden",
        "importing",
        "imported",
        "failed",
        "rekordbox",
        "crates",
        "traktor",
        "serato",
        "cues-ask",
        "replace",
        "exporting",
        "exported",
    ];
    for locale in [Locale::En, Locale::Es] {
        for stage in stages {
            let mut rt = app().headless_runtime(MIN_WINDOW_SIZE, rune::Env::default());
            rt.update(|state, _| {
                state.settings.locale = locale;
                state.stage_transfer(stage);
            });
            rt.frame(1.0 / 60.0);
            rt.frame(1.0 / 60.0);
            let key = if stage == "hidden" {
                "transfer-footer"
            } else {
                "transfer-card"
            };
            let card = rt
                .elements()
                .iter()
                .find(|element| element.key.as_deref() == Some(key))
                .map(|element| element.rect)
                .unwrap_or_else(|| panic!("{stage}: nothing drawn"));
            let question = match stage {
                "large-ask" => Some("large-removal-confirm"),
                "cues-ask" => Some("change-files-confirm"),
                _ => None,
            };
            if let Some(key) = question {
                let drawn = rt
                    .elements()
                    .iter()
                    .any(|element| element.key.as_deref() == Some(key));
                assert!(drawn, "{stage}: no question");
            }
            assert!(
                card[1] >= 0.0 && card[1] + card[3] <= MIN_WINDOW_SIZE.1,
                "{stage} {locale:?} does not fit: {card:?}"
            );
        }
    }
}
