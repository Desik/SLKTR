//! One evening with SLKTR, from the import to the files for the next set. Every file is made up and
//! in a temporary folder, and no sound device is used.

use super::*;
use crate::deck_load_tests::TempDir;
use crate::library_io::SaveState;
use slktr_core::exchange::{
    self, ExchangeFormat, ExchangePlaylist, ExchangeTrack, ExportSelection, ExportTarget,
    ImportOptions, LibraryExchange,
};
use slktr_core::health::scan_library;
use slktr_core::recording::export::{ExportChoices, MainFormat, Mp3Preset};
use slktr_core::usb_export::{UsbDrive, UsbList, UsbOptions, plan_with, run_with};

fn wait(state: &mut State, what: &str, done: impl Fn(&State) -> bool) {
    let started = Instant::now();
    while !done(state) {
        let status = state.status.en();
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{what}: {status}"
        );
        std::thread::sleep(Duration::from_millis(2));
        state.poll_library_io();
        state.poll_recording();
    }
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_library_goes_from_import_to_a_recorded_set_and_a_usb_drive() {
    let dir = TempDir::new("whole-evening");
    let file = dir.0.join("library.db");
    let backups = dir.0.join("backups");
    let songs = [dir.tone("one.wav", 12), dir.tone("two.wav", 3)];

    // A Rekordbox library is imported, and the health scan finds nothing wrong with it.
    let mut source = LibraryExchange::new(ExchangeFormat::Slktr, "Made up");
    source.tracks = songs
        .iter()
        .zip(["One", "Two"])
        .map(|(path, title)| ExchangeTrack {
            path: path.clone(),
            title: Some(title.into()),
            artist: Some("Nobody".into()),
            ..ExchangeTrack::default()
        })
        .collect();
    let mut playlist = ExchangePlaylist::new("Friday");
    playlist.tracks = vec![1, 0];
    source.playlists.push(playlist);
    let target = |name: &str| ExportTarget {
        format: ExchangeFormat::Rekordbox,
        path: dir.0.join(name),
        relative: false,
    };
    exchange::run_export(&source, &target("from.xml"), &[], &backups).unwrap();
    let source = exchange::read_source(ExchangeFormat::Rekordbox, &dir.0.join("from.xml"), &|| {
        false
    })
    .unwrap();
    {
        let mut db = LibraryDb::open(&file).unwrap();
        let options = ImportOptions::default();
        let preview = exchange::preview_import(&db, source, &options, &|| false).unwrap();
        assert_eq!(exchange::apply_import(&mut db, &preview).unwrap().added, 2);
        let health = scan_library(&db, &dir.0.join("art"), &|| false).unwrap();
        assert_eq!((health.tracks_checked, health.issues.len()), (2, 0));
    }

    // The set is recorded with separate tracks while the language changes.
    let mut state = State::with_library(Some(file.clone()));
    state.settings.layout = LayoutMode::DualDeck;
    state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
    state.settings.record_multitrack = true;
    state.settings.record_track_seconds = 2;
    state.settings.recording_folder = Some(dir.0.clone());
    state.settings.locale = Locale::En;
    assert_eq!(state.library.entries.len(), 2);
    state.load_track(0, songs[0].clone());
    state.wait_for_deck_loads();
    let mut output = vec![0.0; 2_048];
    state.engine.render_stopped(&mut output);
    state.record_start().unwrap();
    let english = state.status.clone();
    state.engine.play_deck(0);
    let end = state.engine.rendered_seconds() + 5.0;
    while state.engine.rendered_seconds() < end {
        state.engine.render_stopped(&mut output);
        state.count_plays();
        state.poll_recording();
        if state.settings.locale == Locale::En && state.engine.rendered_seconds() > end - 2.5 {
            state.settings.locale = Locale::Es;
        }
        // The writer needs a moment, because this is much faster than a real set.
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_ne!(english.get(Locale::Es), english.get(Locale::En));
    state.settings.locale = Locale::En;
    state.record_stop().unwrap();
    wait(&mut state, "stop", |state| {
        matches!(state.recording, RecordingUi::Pending(_))
    });
    let RecordingUi::Pending(id) = state.recording else {
        unreachable!()
    };
    let take = state.engine.waiting_recording(id).unwrap().source;
    assert_eq!(take.format.channels, 6, "multitrack");
    assert_eq!(take.log.tracks.len(), 1);
    let heard = &take.log.tracks[0];
    assert_eq!((&*heard.artist, &*heard.title), ("Nobody", "One"));

    // It becomes WAV and MP3 files.
    let out = dir.0.join("out");
    std::fs::create_dir(&out).unwrap();
    state.settings.recording_folder = Some(out.clone());
    state.settings.record_quick_save = true;
    state.settings.record_export = ExportChoices {
        main: MainFormat::Wav24,
        mp3: Some(Mp3Preset::V0),
        ..ExportChoices::default()
    };
    state.toggle_recording();
    wait(&mut state, "export", |state| {
        state.recording == RecordingUi::Idle
    });
    let made = names(&out);
    for end in [".wav", ".mp3"] {
        let count = made.iter().filter(|name| name.ends_with(end)).count();
        assert_eq!(count, 3, "{end}: {made:?}");
    }
    for name in made.iter().filter(|name| name.ends_with(".cue")) {
        let text = std::fs::read_to_string(out.join(name)).unwrap();
        assert!(text.contains("One"), "{text}");
    }
    wait(&mut state, "save", |state| {
        state.persistence.save == SaveState::Clean
    });
    drop(state);

    // The library goes to a drive and back to Rekordbox, with the play of this evening.
    let db = LibraryDb::open(&file).unwrap();
    let everything = ExportSelection::Everything;
    let library = exchange::export_library(&db, "SLKTR", &everything, &|| false).unwrap();
    let plays: Vec<u32> = library
        .tracks
        .iter()
        .map(|track| track.plays.unwrap_or_default().count)
        .collect();
    assert_eq!(plays.iter().sum::<u32>(), 1);
    exchange::run_export(&library, &target("back.xml"), &[], &backups).unwrap();
    let back = std::fs::read_to_string(dir.0.join("back.xml")).unwrap();
    assert_eq!(back.matches("PlayCount=\"1\"").count(), 1);

    let root = dir.0.join("drive");
    std::fs::create_dir(&root).unwrap();
    let drive = UsbDrive {
        root: root.clone(),
        id: String::new(),
        label: "MADE UP".into(),
        format: "FAT32".into(),
        free: 1 << 40,
        size: 1 << 41,
        removable: true,
    };
    let options = UsbOptions {
        lists: vec![UsbList::Rekordbox, UsbList::Serato],
        ..UsbOptions::default()
    };
    let ask = |_: &Path| Some("made-up".to_owned());
    for copied in [2, 0] {
        let plan = plan_with(
            library.clone(),
            &[],
            &drive,
            &options,
            &mut |_| {},
            &|| false,
            &ask,
        )
        .unwrap();
        let report = run_with(&plan, &backups, &mut |_| {}, &|| false, &ask);
        assert_eq!(report.stopped, None);
        assert_eq!((report.copied, report.failed.len()), (copied, 0));
        assert_eq!(report.unchanged, 2 - copied);
    }
    // The music of the DJ is as it was.
    for (song, seconds) in songs.iter().zip([12, 3]) {
        let bytes = std::fs::metadata(song).unwrap().len();
        assert_eq!(bytes, 44 + seconds * 44_100 * 4);
    }
    let health = scan_library(&db, &dir.0.join("art"), &|| false).unwrap();
    assert_eq!((health.tracks_checked, health.issues.len()), (2, 0));
}
