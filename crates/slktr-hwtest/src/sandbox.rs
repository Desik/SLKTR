//! The small music folder of the RELINK test. Nothing here touches any other file or track.

use crate::live::App;
use crate::store::Store;
use crate::undo::{UndoEntry, UndoList};
use rusqlite::Connection;
use slktr_core::db::{LibraryDb, LibrarySnapshot};
use slktr_core::ops;
use slktr_core::track_meta::path_cache_key;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// Folder of the suite's own tracks, inside the test folder.
pub(crate) const FOLDER: &str = "test-music";
const MOVED_FOLDER: &str = "test-music-moved";
/// Names are clear so the DJ knows these are the suite's tracks, not their music.
const TRACK_NAMES: [&str; 3] = [
    "SLKTR Test Track 1.wav",
    "SLKTR Test Track 2.wav",
    "SLKTR Test Track 3.wav",
];
const TONES_HZ: [f64; 3] = [220.0, 277.182_630_1, 329.627_556_2];
const SAMPLE_RATE: u32 = 48_000;
const SECONDS: u32 = 20;
/// Peak amplitude of about -25 dBFS, well below the -20 dBFS limit.
const AMPLITUDE: f64 = 1_800.0;

/// Where [`move_folder`] puts the tracks. The DJ chooses this folder for RELINK.
pub(crate) fn moved_folder(store: &Store) -> PathBuf {
    store.dir().join(MOVED_FOLDER)
}

fn folder_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Resolves a path that may not exist yet by canonicalising its nearest existing ancestor.
fn resolved_path(path: &Path) -> Result<PathBuf, String> {
    if path.exists() {
        return std::fs::canonicalize(path)
            .map_err(|error| format!("could not read {}: {error}", path.display()));
    }
    let mut tail = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        if current.exists() {
            let mut base = std::fs::canonicalize(&current)
                .map_err(|error| format!("could not read {}: {error}", current.display()))?;
            for part in tail.iter().rev() {
                base.push(part);
            }
            return Ok(base);
        }
        let Some(name) = current.file_name().map(|name| name.to_os_string()) else {
            return Err(format!("Cannot use the path {}.", path.display()));
        };
        tail.push(name);
        let Some(parent) = current.parent() else {
            return Err(format!("Cannot use the path {}.", path.display()));
        };
        if parent == current {
            return Err(format!("Cannot use the path {}.", path.display()));
        }
        current = parent.to_path_buf();
    }
}

/// Refuses any path that is not strictly inside the suite's own folder.
fn ensure_inside(store: &Store, path: &Path) -> Result<PathBuf, String> {
    let base = std::fs::canonicalize(store.dir())
        .map_err(|error| format!("could not read {}: {error}", store.dir().display()))?;
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        store.dir().join(path)
    };
    if full
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(format!(
            "Refusing to touch {}: it is not inside the test folder {}.",
            full.display(),
            store.dir().display()
        ));
    }
    let resolved = resolved_path(&full)?;
    if resolved == base || !resolved.starts_with(&base) {
        return Err(format!(
            "Refusing to touch {}: it is not inside the test folder {}.",
            full.display(),
            store.dir().display()
        ));
    }
    Ok(full)
}

fn folder_path(store: &Store, name: &str) -> Result<PathBuf, String> {
    let path = store.dir().join(name);
    ensure_inside(store, &path)?;
    Ok(path)
}

fn write_tone(path: &Path, frequency: f64) -> Result<(), String> {
    let temporary = path.with_extension("wav.tmp");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let frames = SAMPLE_RATE as usize * SECONDS as usize;
    let fade = (SAMPLE_RATE as f64 * 0.05) as usize;
    let written = (|| -> Result<(), String> {
        let mut writer = hound::WavWriter::create(&temporary, spec)
            .map_err(|error| format!("could not write {}: {error}", temporary.display()))?;
        for index in 0..frames {
            let seconds = index as f64 / f64::from(SAMPLE_RATE);
            let fade_in = (index as f64 / fade as f64).min(1.0);
            let fade_out = ((frames - 1 - index) as f64 / fade as f64).min(1.0);
            let envelope = fade_in.min(fade_out).max(0.0);
            let sample = (AMPLITUDE
                * envelope
                * (std::f64::consts::TAU * frequency * seconds).sin())
            .round() as i16;
            writer
                .write_sample(sample)
                .map_err(|error| format!("could not write {}: {error}", temporary.display()))?;
        }
        writer
            .finalize()
            .map_err(|error| format!("could not finish {}: {error}", temporary.display()))
    })();
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    if path.exists() {
        std::fs::remove_file(path)
            .map_err(|error| format!("could not replace {}: {error}", path.display()))?;
    }
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        format!("could not save {}: {error}", path.display())
    })
}

fn ensure_tracks(folder: &Path, protected: &HashSet<String>) -> Result<(), String> {
    std::fs::create_dir_all(folder)
        .map_err(|error| format!("could not create {}: {error}", folder.display()))?;
    for (name, tone) in TRACK_NAMES.iter().zip(TONES_HZ) {
        let path = folder.join(name);
        // Never rewrite a file that SLKTR has loaded or is playing.
        if protected.contains(&path_cache_key(&path)) && path.is_file() {
            continue;
        }
        write_tone(&path, tone)?;
    }
    Ok(())
}

fn clear_our_files(
    store: &Store,
    folder: &Path,
    protected: &HashSet<String>,
) -> Result<(), String> {
    ensure_inside(store, folder)?;
    for name in TRACK_NAMES {
        let path = folder.join(name);
        ensure_inside(store, &path)?;
        if protected.contains(&path_cache_key(&path)) {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!("Could not delete {}: {error}", path.display()));
            }
        }
    }
    remove_if_empty(folder)
}

fn remove_if_empty(folder: &Path) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Ok(());
    };
    if entries.take(1).next().is_some() {
        return Ok(());
    }
    match std::fs::remove_dir(folder) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not remove {}: {error}", folder.display())),
    }
}

/// Generates the suite's three quiet test tracks, adds their folder to the library and tells
/// SLKTR to reload.
pub(crate) fn add(store: &Store, app: &mut dyn App) -> Result<(), String> {
    let folder = folder_path(store, FOLDER)?;
    let moved = folder_path(store, MOVED_FOLDER)?;
    // Recorded before the first change: a crash from here on can still clean up.
    UndoList::new(store).record(UndoEntry::TestTracks {
        folder: folder_string(&folder),
    })?;
    // Leftovers of an interrupted earlier run, only our own exact files.
    let protected = protected_keys(store, app)?;
    clear_our_files(store, &moved, &protected)?;
    ensure_tracks(&folder, &protected)?;
    ops::scan::run(
        store.library_path(),
        std::slice::from_ref(&folder),
        &mut |_| {},
    )
    .map_err(|error| error.message().to_owned())?;
    app.reload_library().map_err(|error| error.to_string())?;
    Ok(())
}

/// Renames the test folder to `test-music-moved`, so SLKTR sees its tracks as missing.
pub(crate) fn move_folder(store: &Store, app: &mut dyn App) -> Result<(), String> {
    let source = folder_path(store, FOLDER)?;
    let dest = folder_path(store, MOVED_FOLDER)?;
    if !source.is_dir() {
        return Err(format!(
            "The test music folder {} is not there. Start the test again.",
            source.display()
        ));
    }
    if dest.exists() {
        return Err(format!(
            "Cannot move the test music folder: {} already exists.",
            dest.display()
        ));
    }
    let list = UndoList::new(store);
    list.record(UndoEntry::TestTracks {
        folder: folder_string(&dest),
    })?;
    if let Err(error) = std::fs::rename(&source, &dest) {
        // Nothing moved: point the undo entry back at the folder that is still there.
        let _ = list.record(UndoEntry::TestTracks {
            folder: folder_string(&source),
        });
        return Err(format!("Could not move the test music folder: {error}"));
    }
    app.reload_library().map_err(|error| {
        format!("The test music folder was moved, but SLKTR did not reload: {error}")
    })
}

fn library_snapshot(store: &Store) -> Result<Option<LibrarySnapshot>, String> {
    let path = store.library_path();
    if !path.is_file() {
        return Ok(None);
    }
    let db = LibraryDb::open(path)?;
    Ok(Some(db.load()?))
}

/// True only when all three library rows still point at the old folder and its files are gone.
pub(crate) fn missing(store: &Store) -> Result<bool, String> {
    let old = folder_path(store, FOLDER)?;
    let moved = folder_path(store, MOVED_FOLDER)?;
    let Some(snapshot) = library_snapshot(store)? else {
        return Ok(false);
    };
    for name in TRACK_NAMES {
        let old_path = old.join(name);
        let moved_path = moved.join(name);
        let old_key = path_cache_key(&old_path);
        let moved_key = path_cache_key(&moved_path);
        let at_old = snapshot
            .library
            .entries
            .iter()
            .any(|entry| path_cache_key(&entry.path) == old_key);
        let at_moved = snapshot
            .library
            .entries
            .iter()
            .any(|entry| path_cache_key(&entry.path) == moved_key);
        if !at_old || at_moved || old_path.exists() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// True only when all three rows point at the moved folder and a cue the DJ set is still stored.
pub(crate) fn relinked(store: &Store) -> Result<bool, String> {
    let old = folder_path(store, FOLDER)?;
    let moved = folder_path(store, MOVED_FOLDER)?;
    let Some(snapshot) = library_snapshot(store)? else {
        return Ok(false);
    };
    let mut cue_kept = false;
    for name in TRACK_NAMES {
        let old_path = old.join(name);
        let moved_path = moved.join(name);
        if !moved_path.is_file() {
            return Ok(false);
        }
        let old_key = path_cache_key(&old_path);
        let moved_key = path_cache_key(&moved_path);
        let Some(row) = snapshot
            .library
            .entries
            .iter()
            .find(|entry| path_cache_key(&entry.path) == moved_key)
        else {
            return Ok(false);
        };
        if path_cache_key(&row.path) != moved_key {
            return Ok(false);
        }
        if snapshot
            .library
            .entries
            .iter()
            .any(|entry| path_cache_key(&entry.path) == old_key)
        {
            return Ok(false);
        }
        if snapshot
            .analysis
            .get(&row.path)
            .is_some_and(|analysis| !analysis.hot_cues.is_empty())
        {
            cue_kept = true;
        }
    }
    Ok(cue_kept)
}

/// Keys of test tracks SLKTR has loaded or is playing. Those files stay untouched.
fn protected_keys(store: &Store, app: &mut dyn App) -> Result<HashSet<String>, String> {
    let old = folder_path(store, FOLDER)?;
    let moved = folder_path(store, MOVED_FOLDER)?;
    let mut protected = HashSet::new();
    // If SLKTR is closed, no track is loaded or playing.
    let Ok(status) = app.status() else {
        return Ok(protected);
    };
    for deck in [&status.deck_a, &status.deck_b] {
        let deck_key = deck
            .path_key
            .as_deref()
            .map(|key| path_cache_key(Path::new(key)));
        for name in TRACK_NAMES {
            let old_key = path_cache_key(&old.join(name));
            let moved_key = path_cache_key(&moved.join(name));
            let same_file_name = deck
                .path_key
                .as_deref()
                .and_then(|key| key.rsplit(['/', '\\']).next())
                .is_some_and(|last| last.eq_ignore_ascii_case(name));
            let same_title = deck.path_key.is_none()
                && deck.duration_seconds > 0.0
                && deck.title.as_deref().is_some_and(|title| {
                    Path::new(name)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .is_some_and(|stem| stem.eq_ignore_ascii_case(title))
                });
            if deck_key.as_deref() == Some(old_key.as_str())
                || deck_key.as_deref() == Some(moved_key.as_str())
                || same_file_name
                || same_title
            {
                protected.insert(old_key);
                protected.insert(moved_key);
            }
        }
    }
    Ok(protected)
}

/// True when the folder holds anything besides the suite's three files. Used to keep the
/// registered folder root when something else lives there.
fn folder_has_other_entries(folder: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        !TRACK_NAMES
            .iter()
            .any(|ours| ours.eq_ignore_ascii_case(&name))
    })
}

/// Deletes only the library rows of the three exact test files. Returns whether a protected row
/// was deliberately left alone.
fn remove_rows_and_roots(
    store: &Store,
    old: &Path,
    moved: &Path,
    protected: &HashSet<String>,
) -> Result<bool, String> {
    let library = store.library_path();
    if !library.is_file() {
        return Ok(false);
    }
    let mut protected_row = false;
    {
        let mut db = LibraryDb::open(library)?;
        for folder in [old, moved] {
            for name in TRACK_NAMES {
                let path = folder.join(name);
                if protected.contains(&path_cache_key(&path)) {
                    protected_row = true;
                    continue;
                }
                db.remove_track(&path)?;
            }
        }
    }
    // Remove only our own registered folder roots. The direct statement leaves every other
    // root and every excluded folder exactly as the DJ set them.
    let conn = Connection::open(library)
        .map_err(|error| format!("could not open {}: {error}", library.display()))?;
    conn.busy_timeout(Duration::from_secs(5)).map_err(|error| {
        format!(
            "could not set a wait time for {}: {error}",
            library.display()
        )
    })?;
    for folder in [old, moved] {
        let folder_key = path_cache_key(folder);
        let has_protected = TRACK_NAMES
            .iter()
            .any(|name| protected.contains(&path_cache_key(&folder.join(name))));
        if !has_protected && !folder_has_other_entries(folder) {
            conn.execute(
                "DELETE FROM library_roots WHERE scope = 'library' AND path_key = ?1",
                [&folder_key],
            )
            .map_err(|error| format!("could not remove the test folder root: {error}"))?;
        }
    }
    Ok(protected_row)
}

fn update_undo_after_cleanup(store: &Store, remaining_folder: Option<&Path>) -> Result<(), String> {
    let mut list: Vec<UndoEntry> = store.read_json("undo.json")?.unwrap_or_default();
    match remaining_folder {
        None => {
            let before = list.len();
            list.retain(|entry| !matches!(entry, UndoEntry::TestTracks { .. }));
            if list.len() != before {
                store.write_json("undo.json", &list)?;
            }
        }
        Some(folder) => {
            let folder = folder_string(folder);
            let mut found = false;
            for entry in &mut list {
                if let UndoEntry::TestTracks { folder: current } = entry {
                    *current = folder.clone();
                    found = true;
                }
            }
            if !found {
                list.push(UndoEntry::TestTracks { folder });
            }
            store.write_json("undo.json", &list)?;
        }
    }
    Ok(())
}

/// Returns whether every test track was removed. A track that SLKTR has loaded or is playing is
/// kept, so the caller can keep its undo entry.
fn cleanup(store: &Store, app: &mut dyn App, update_undo: bool) -> Result<bool, String> {
    let old = folder_path(store, FOLDER)?;
    let moved = folder_path(store, MOVED_FOLDER)?;
    let protected = protected_keys(store, app)?;
    let protected_row = remove_rows_and_roots(store, &old, &moved, &protected)?;
    let mut protected_file = false;
    for folder in [&old, &moved] {
        ensure_inside(store, folder)?;
        for name in TRACK_NAMES {
            let path = folder.join(name);
            ensure_inside(store, &path)?;
            if protected.contains(&path_cache_key(&path)) {
                if path.exists() {
                    protected_file = true;
                }
                continue;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!("Could not delete {}: {error}", path.display()));
                }
            }
        }
        remove_if_empty(folder)?;
    }
    // Let SLKTR show the library without the removed rows. If SLKTR is closed, cleaning still
    // succeeded, so this does not fail the cleanup.
    let _ = app.reload_library();
    let old_left = TRACK_NAMES.iter().any(|name| old.join(name).exists());
    let moved_left = TRACK_NAMES.iter().any(|name| moved.join(name).exists());
    let left_over = protected_row || protected_file || old_left || moved_left;
    if update_undo {
        if left_over {
            let remaining = if moved_left || moved.exists() {
                moved.clone()
            } else {
                old.clone()
            };
            update_undo_after_cleanup(store, Some(&remaining))?;
        } else {
            update_undo_after_cleanup(store, None)?;
        }
    }
    Ok(!left_over)
}

/// Deletes only the suite's own library rows, its registered folder root, and its exact files
/// and folders. Anything else in the library or on disk is left alone.
pub(crate) fn remove(store: &Store, app: &mut dyn App) -> Result<(), String> {
    let old = folder_path(store, FOLDER)?;
    let moved = folder_path(store, MOVED_FOLDER)?;
    let current = if moved.exists() { moved } else { old };
    UndoList::new(store).record(UndoEntry::TestTracks {
        folder: folder_string(&current),
    })?;
    cleanup(store, app, true).map(|_| ())
}

/// Used by [`crate::undo::UndoList::restore`] for a `TestTracks` entry. The entry stays until the
/// caller removes it after this succeeds.
pub(crate) fn restore_cleanup(
    store: &Store,
    app: &mut dyn App,
    folder: &str,
) -> Result<(), String> {
    ensure_inside(store, Path::new(folder))?;
    if cleanup(store, app, false)? {
        Ok(())
    } else {
        Err("A test track is loaded or playing in SLKTR, so the test tracks were kept.".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::AppError;
    use crate::undo::Restored;
    use slktr_core::crate_list::CrateEntry;
    use slktr_core::importers::TrackMove;
    use slktr_core::track_meta::{FileFingerprint, HotCue, TrackAnalysis};
    use slktr_ipc::protocol::{
        AppMode, AppStatusResult, AudioSetParams, ConsoleKind, DeckId, DeckSource,
        DeckStatusResult, DvsStatusResult, DvsTelemetryResult, IsolatorMode, LayoutKind,
        MidiMonitorResult, MidiStatusResult, MidiTargetsResult,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "slktr-hwtest-sandbox-{tag}-{}-{id}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn deck(id: DeckId) -> DeckStatusResult {
        DeckStatusResult {
            deck: id,
            source: DeckSource::File,
            loading: false,
            is_playing: false,
            playhead_samples: 0,
            playhead_seconds: 0.0,
            sample_rate: 48_000,
            duration_seconds: 0.0,
            playback_rate: 1.0,
            bpm: None,
            key: None,
            title: None,
            artist: None,
            path_key: None,
            loop_active: false,
            loop_beats: None,
            sync: false,
            master: false,
            quantize: false,
            load_error: None,
            dvs: None,
            mixer: None,
        }
    }

    struct FakeApp {
        reloads: u32,
        loaded: Option<(DeckId, String, bool)>,
    }

    impl FakeApp {
        fn new() -> Self {
            Self {
                reloads: 0,
                loaded: None,
            }
        }
    }

    impl App for FakeApp {
        fn now_ms(&mut self) -> u64 {
            1_798_502_340_000
        }

        fn status(&mut self) -> Result<AppStatusResult, AppError> {
            let mut a = deck(DeckId::A);
            let mut b = deck(DeckId::B);
            if let Some((which, key, playing)) = &self.loaded {
                let target = if *which == DeckId::A { &mut a } else { &mut b };
                target.path_key = Some(key.clone());
                target.is_playing = *playing;
                target.duration_seconds = 20.0;
                target.title = key.rsplit('/').next().map(str::to_owned);
            }
            Ok(AppStatusResult {
                version: "0.2.2".into(),
                pid: 1,
                mode: AppMode {
                    console: ConsoleKind::Dj,
                    layout: LayoutKind::DualDeck,
                },
                tooltip_mode: Default::default(),
                locale: Default::default(),
                audio_running: true,
                master_deck: None,
                crossfader: 0.0,
                deck_a: a,
                deck_b: b,
                mic: None,
                fx: None,
                audio: None,
                update: None,
                built: None,
                recording: None,
                auto_dj: None,
                enter_deck: None,
                cue_split: None,
            })
        }

        fn isolator_mode(&mut self) -> Result<IsolatorMode, AppError> {
            Ok(IsolatorMode::SoundSystem)
        }

        fn audio_devices(&mut self) -> Result<slktr_ipc::protocol::AudioDevicesResult, AppError> {
            Ok(slktr_ipc::protocol::AudioDevicesResult {
                generation: 1,
                devices: Vec::new(),
            })
        }

        fn dvs_status(&mut self) -> Result<DvsStatusResult, AppError> {
            Err(AppError::Other("not needed".into()))
        }

        fn dvs_telemetry(&mut self, _deck: DeckId) -> Result<DvsTelemetryResult, AppError> {
            Err(AppError::Other("not needed".into()))
        }

        fn midi_status(&mut self) -> Result<MidiStatusResult, AppError> {
            Ok(MidiStatusResult {
                input_port: None,
                wanted_input_port: None,
                input_status: String::new(),
                output_port: None,
                wanted_output_port: None,
                output_status: String::new(),
                feedback_enabled: false,
                soft_takeover: false,
                active_preset: String::new(),
                binding_count: 0,
                led_rule_count: 0,
                dropped_in: 0,
                dropped_out: 0,
                learn_active: false,
            })
        }

        fn midi_targets(&mut self) -> Result<MidiTargetsResult, AppError> {
            Ok(MidiTargetsResult {
                targets: Vec::new(),
            })
        }

        fn midi_monitor(&mut self, _after: Option<u64>) -> Result<MidiMonitorResult, AppError> {
            Err(AppError::Other("not needed".into()))
        }

        fn set_isolator_mode(&mut self, _mode: IsolatorMode) -> Result<(), AppError> {
            Ok(())
        }

        fn set_pickup(&mut self, _on: bool) -> Result<(), AppError> {
            Ok(())
        }

        fn set_audio(&mut self, _params: &AudioSetParams) -> Result<(), AppError> {
            Ok(())
        }

        fn reload_library(&mut self) -> Result<(), AppError> {
            self.reloads += 1;
            Ok(())
        }
    }

    fn dj_setup(temp: &TempDir) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let config = temp.path().join("config");
        let store_dir = config.join("equipment-tests");
        let library = config.join("library.db");
        let dj_dir = config.join("dj");
        std::fs::create_dir_all(&dj_dir).unwrap();
        let dj_file = dj_dir.join("My DJ Track.wav");
        std::fs::write(&dj_file, b"pretend this is the DJ's music").unwrap();
        let mut db = LibraryDb::open(&library).unwrap();
        let entry = CrateEntry::from_path(dj_file.clone()).unwrap();
        db.import_tracks(&[entry]).unwrap();
        let fingerprint = FileFingerprint::from_path(&dj_file).unwrap();
        let mut analysis = TrackAnalysis::new(fingerprint);
        analysis.set_bpm(140.0, 1.0);
        analysis.tags = vec!["dub".into()];
        analysis.hot_cues = vec![HotCue {
            index: 0,
            position_seconds: 12.5,
            label: Some("Drop".into()),
            color: None,
        }];
        db.merge_analysis(&dj_file, fingerprint, &analysis).unwrap();
        (config, store_dir, library, dj_file)
    }

    fn dj_snapshot(library: &Path, dj_file: &Path) -> (Vec<PathBuf>, Option<TrackAnalysis>) {
        let db = LibraryDb::open(library).unwrap();
        let snapshot = db.load().unwrap();
        let paths = snapshot
            .library
            .entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        let analysis = snapshot.analysis.get(dj_file).cloned();
        (paths, analysis)
    }

    fn read_wav(path: &Path) -> (hound::WavSpec, usize, i32) {
        let mut reader = hound::WavReader::open(path).unwrap();
        let spec = reader.spec();
        let mut frames = 0usize;
        let mut peak = 0i32;
        for sample in reader.samples::<i16>() {
            let value = sample.unwrap();
            frames += 1;
            peak = peak.max(i32::from(value).abs());
        }
        (spec, frames, peak)
    }

    #[test]
    fn test_tracks_are_added_relinked_and_cleaned_up() {
        // Add moves relinks and removes only the suite files.
        {
            let temp = TempDir::new("flow");
            let (config, store_dir, library, dj_file) = dj_setup(&temp);
            // A file with a test track name outside the store folder must never be touched.
            let outside = config.join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            let outside_track = outside.join(TRACK_NAMES[0]);
            std::fs::write(&outside_track, b"not the suite's file").unwrap();

            let store = Store::open_with_library(&store_dir, &library).unwrap();
            let mut app = FakeApp::new();
            add(&store, &mut app).unwrap();
            assert_eq!(app.reloads, 1);

            let old_folder = store_dir.join(FOLDER);
            let moved_folder = store_dir.join(MOVED_FOLDER);
            for (index, name) in TRACK_NAMES.iter().enumerate() {
                let path = old_folder.join(name);
                assert!(path.is_file(), "{name}");
                let (spec, frames, peak) = read_wav(&path);
                assert_eq!(spec.channels, 1, "{name}");
                assert_eq!(spec.sample_rate, 48_000, "{name}");
                assert_eq!(frames, 48_000 * 20, "{name}");
                // -20 dBFS of a signed 16-bit sample.
                assert!(peak <= 3_276, "{name}: peak {peak}");
                assert!(peak > 0, "{name}");
                let _ = index;
            }
            let pending = UndoList::new(&store).pending().unwrap();
            assert!(matches!(
                pending.as_slice(),
                [UndoEntry::TestTracks { folder }] if folder.ends_with(FOLDER)
            ));

            // The DJ loads a test track and places a hot cue. SLKTR saves it in the library.
            let cued = old_folder.join(TRACK_NAMES[1]);
            {
                let mut db = LibraryDb::open(&library).unwrap();
                let fingerprint = FileFingerprint::from_path(&cued).unwrap();
                let mut analysis = TrackAnalysis::new(fingerprint);
                analysis.hot_cues = vec![HotCue {
                    index: 0,
                    position_seconds: 1.5,
                    label: None,
                    color: None,
                }];
                db.merge_analysis(&cued, fingerprint, &analysis).unwrap();
            }

            move_folder(&store, &mut app).unwrap();
            assert_eq!(app.reloads, 2);
            assert!(!old_folder.exists());
            assert!(moved_folder.is_dir());
            assert!(missing(&store).unwrap());
            assert!(!relinked(&store).unwrap());

            // SLKTR's RELINK moves the three rows to the new folder.
            {
                let mut db = LibraryDb::open(&library).unwrap();
                let moves: Vec<TrackMove> = TRACK_NAMES
                    .iter()
                    .map(|name| {
                        let new = moved_folder.join(name);
                        TrackMove {
                            old: old_folder.join(name),
                            new: new.clone(),
                            fingerprint: FileFingerprint::from_path(&new).unwrap(),
                        }
                    })
                    .collect();
                assert_eq!(db.move_tracks(&moves).unwrap(), 3);
            }
            assert!(!missing(&store).unwrap());
            assert!(relinked(&store).unwrap());
            let (paths, dj_analysis) = dj_snapshot(&library, &dj_file);
            assert!(paths.iter().any(|path| path == &dj_file), "{paths:?}");
            let analysis = dj_analysis.unwrap();
            assert_eq!(analysis.tags, ["dub"]);
            assert_eq!(analysis.hot_cues[0].label.as_deref(), Some("Drop"));
            assert!(
                std::fs::read_dir(&moved_folder).unwrap().count() == 3,
                "only the three test tracks are in the moved folder"
            );

            remove(&store, &mut app).unwrap();
            assert!(!old_folder.exists());
            assert!(!moved_folder.exists());
            assert!(!store_dir.exists() || !store_dir.join(FOLDER).exists());
            assert!(outside_track.is_file());
            assert_eq!(
                std::fs::read(&outside_track).unwrap(),
                b"not the suite's file"
            );
            assert_eq!(
                std::fs::read(&dj_file).unwrap(),
                b"pretend this is the DJ's music"
            );
            let db = LibraryDb::open(&library).unwrap();
            let snapshot = db.load().unwrap();
            assert!(
                snapshot
                    .library
                    .entries
                    .iter()
                    .all(|entry| !TRACK_NAMES.contains(
                        &entry
                            .path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                    )),
                "no test track row is left"
            );
            assert!(
                snapshot
                    .library
                    .folders
                    .iter()
                    .all(|folder| !folder.ends_with(FOLDER) && !folder.ends_with(MOVED_FOLDER)),
                "{:?}",
                snapshot.library.folders
            );
            let dj = snapshot.analysis.get(&dj_file).unwrap();
            assert_eq!(dj.tags, ["dub"]);
            assert_eq!(dj.hot_cues[0].position_seconds, 12.5);
            assert!(
                snapshot
                    .library
                    .entries
                    .iter()
                    .any(|entry| entry.path == dj_file)
            );
            drop(db);
            drop(store);
            // The store folder itself may stay; its lock file is ours and harmless.
            assert!(!store_dir.join("test-music").exists());
        }
        // Relinked is false without the dj cue.
        {
            let temp = TempDir::new("nocue");
            let (_config, store_dir, library, _dj_file) = dj_setup(&temp);
            let store = Store::open_with_library(&store_dir, &library).unwrap();
            let mut app = FakeApp::new();
            add(&store, &mut app).unwrap();
            let old_folder = store_dir.join(FOLDER);
            let moved_folder = store_dir.join(MOVED_FOLDER);
            move_folder(&store, &mut app).unwrap();
            {
                let mut db = LibraryDb::open(&library).unwrap();
                let moves: Vec<TrackMove> = TRACK_NAMES
                    .iter()
                    .map(|name| {
                        let new = moved_folder.join(name);
                        TrackMove {
                            old: old_folder.join(name),
                            new: new.clone(),
                            fingerprint: FileFingerprint::from_path(&new).unwrap(),
                        }
                    })
                    .collect();
                db.move_tracks(&moves).unwrap();
            }
            // The rows are at the new place, but nobody set a cue.
            assert!(!relinked(&store).unwrap());

            // One cue on one moved track is enough.
            let first = moved_folder.join(TRACK_NAMES[0]);
            {
                let mut db = LibraryDb::open(&library).unwrap();
                let fingerprint = FileFingerprint::from_path(&first).unwrap();
                let mut analysis = TrackAnalysis::new(fingerprint);
                analysis.hot_cues = vec![HotCue {
                    index: 0,
                    position_seconds: 0.5,
                    label: None,
                    color: None,
                }];
                db.merge_analysis(&first, fingerprint, &analysis).unwrap();
            }
            assert!(relinked(&store).unwrap());
            remove(&store, &mut app).unwrap();
            assert!(UndoList::new(&store).pending().unwrap().is_empty());
        }
        // Undo restore cleans up the test tracks.
        {
            let temp = TempDir::new("undo");
            let (config, store_dir, library, _dj_file) = dj_setup(&temp);
            let store = Store::open_with_library(&store_dir, &library).unwrap();
            let mut app = FakeApp::new();
            add(&store, &mut app).unwrap();
            assert!(store_dir.join(FOLDER).is_dir());
            let restored = UndoList::new(&store).restore(&mut app, false).unwrap();
            assert!(matches!(restored.as_slice(), [Restored::Done(_)]));
            assert!(!store_dir.join(FOLDER).exists());
            assert!(UndoList::new(&store).pending().unwrap().is_empty());
            let db = LibraryDb::open(&library).unwrap();
            let snapshot = db.load().unwrap();
            assert!(
                snapshot.library.entries.len() == 1,
                "only the DJ track stays"
            );
            assert!(snapshot.library.folders.is_empty());
            assert!(config.join("library.db").is_file());
        }
    }

    #[test]
    fn cleanup_keeps_loaded_tracks_and_refuses_outside_folders() {
        // Remove keeps a loaded or playing test track.
        {
            let temp = TempDir::new("loaded");
            let (_config, store_dir, library, dj_file) = dj_setup(&temp);
            let store = Store::open_with_library(&store_dir, &library).unwrap();
            let mut app = FakeApp::new();
            add(&store, &mut app).unwrap();
            let folder = store_dir.join(FOLDER);
            let loaded = folder.join(TRACK_NAMES[0]);
            app.loaded = Some((DeckId::A, path_cache_key(&loaded), true));
            remove(&store, &mut app).unwrap();

            // The playing track and its row are still there; the other two are gone.
            assert!(loaded.is_file());
            assert!(!folder.join(TRACK_NAMES[1]).exists());
            assert!(!folder.join(TRACK_NAMES[2]).exists());
            let db = LibraryDb::open(&library).unwrap();
            let snapshot = db.load().unwrap();
            let keys: Vec<String> = snapshot
                .library
                .entries
                .iter()
                .map(|entry| path_cache_key(&entry.path))
                .collect();
            assert!(keys.contains(&path_cache_key(&loaded)));
            assert!(!keys.contains(&path_cache_key(&folder.join(TRACK_NAMES[1]))));
            assert!(snapshot.library.folders.iter().any(|f| f.ends_with(FOLDER)));
            drop(snapshot);
            drop(db);
            let pending = UndoList::new(&store).pending().unwrap();
            assert!(matches!(
                pending.as_slice(),
                [UndoEntry::TestTracks { folder }] if folder.ends_with(FOLDER)
            ));
            assert_eq!(
                std::fs::read(&dj_file).unwrap(),
                b"pretend this is the DJ's music"
            );

            // Once the deck lets go, a second cleanup removes the rest.
            app.loaded = None;
            remove(&store, &mut app).unwrap();
            assert!(!folder.exists());
            assert!(UndoList::new(&store).pending().unwrap().is_empty());
        }
        // Refuses a folder outside the store folder.
        {
            let temp = TempDir::new("refuse");
            let store_dir = temp.path().join("config").join("equipment-tests");
            let library = temp.path().join("config").join("library.db");
            let store = Store::open_with_library(&store_dir, &library).unwrap();
            let outside = temp.path().join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            let file = outside.join(TRACK_NAMES[0]);
            std::fs::write(&file, b"keep me").unwrap();
            let mut app = FakeApp::new();

            let error = restore_cleanup(&store, &mut app, &outside.to_string_lossy()).unwrap_err();
            assert!(error.contains("not inside"), "{error}");
            assert_eq!(std::fs::read(&file).unwrap(), b"keep me");

            let tricky = store_dir.join("..").join("outside");
            let error = restore_cleanup(&store, &mut app, &tricky.to_string_lossy()).unwrap_err();
            assert!(error.contains("not inside"), "{error}");
            assert_eq!(std::fs::read(&file).unwrap(), b"keep me");

            // The same refusal holds when the undo entry was tampered with.
            UndoList::new(&store)
                .record(UndoEntry::TestTracks {
                    folder: outside.to_string_lossy().into_owned(),
                })
                .unwrap();
            let restored = UndoList::new(&store).restore(&mut app, false).unwrap();
            match restored.as_slice() {
                [Restored::Failed { reason, .. }] => {
                    assert!(reason.contains("not inside"), "{reason}")
                }
                other => panic!("expected Failed, got {other:?}"),
            }
            assert_eq!(std::fs::read(&file).unwrap(), b"keep me");
            assert_eq!(UndoList::new(&store).pending().unwrap().len(), 1);
        }
    }
}
