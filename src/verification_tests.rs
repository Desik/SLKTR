//! Phase 3.02 verification tests.
//!
//! Kept in a dedicated module so the folder-tree, drop-routing and persistence assertions can
//! be reviewed together without scattering test-only code through the runtime modules.

use super::*;
use crate::crate_list::*;
use crate::drop_files::*;
use crate::preset::LayoutMode;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Unique temp root with an unwind-safe cleanup. Every test owns one so parallel test threads
/// never share a folder, and a failed assertion still removes what it created.
struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(label: &str) -> Self {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "slktr-verify-{label}-{}-{nanos}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create unique temp root");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn dir(&self, relative: impl AsRef<Path>) -> PathBuf {
        let path = self.path.join(relative);
        std::fs::create_dir_all(&path).expect("create temp directory");
        path
    }

    fn file(&self, relative: impl AsRef<Path>) -> PathBuf {
        let path = self.path.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create temp file parent");
        }
        std::fs::write(&path, b"audio").expect("write temp audio file");
        path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn track_index(list: &CrateList, path: &Path) -> usize {
    list.entries
        .iter()
        .position(|entry| entry.path == path)
        .unwrap_or_else(|| panic!("entry {} missing from crate", path.display()))
}

#[test]
fn folder_tree_expands_collapses_counts_and_reveals() {
    let root = TempRoot::new("tree");
    let alpha = root.dir("Alpha");
    let inner = root.dir("Alpha/Inner");
    let beta = root.dir("Beta");
    let two = root.file("Alpha/Inner/two.wav");
    let one = root.file("Alpha/one.wav");
    root.file("Beta/three.aiff");
    let root_track = root.file("loose.mp3");
    root.file("notes.txt");

    let scan = scan_folder(root.path());
    assert!(scan.root_error.is_none(), "root scan failed: {scan:?}");
    assert!(!scan.truncated);
    assert_eq!(scan.skipped, 0);
    assert_eq!(scan.entries.len(), 4, "only supported audio is indexed");

    let mut list = CrateList::new();
    let added = list.add_scan(scan);
    assert_eq!(added, 4);
    assert_eq!(list.folders, vec![root.path().to_path_buf()]);
    assert!(
        list.expanded.contains(root.path()),
        "a newly added root starts open"
    );

    // A fresh scan opens only the root; Alpha and Beta contribute one row each while closed,
    // and the root's own track is the last row at depth 1.
    let rows = list.visible_rows();
    assert_eq!(rows.len(), 4, "row layout: {rows:?}");
    assert!(rows[0].is_folder());
    assert_eq!(rows[0].depth, 0);
    assert_eq!(rows[0].track_count, 4, "recursive root count");
    assert!(rows[0].expanded);

    assert_eq!(rows[1].label, "Alpha");
    assert_eq!(rows[1].depth, 1);
    assert_eq!(rows[1].track_count, 2, "recursive count includes Inner");
    assert!(!rows[1].expanded);
    assert!(rows[1].path == alpha);

    assert_eq!(rows[2].label, "Beta");
    assert_eq!(rows[2].depth, 1);
    assert_eq!(rows[2].track_count, 1);

    assert_eq!(rows[3].track_index(), Some(track_index(&list, &root_track)));
    assert_eq!(rows[3].depth, 1);

    // Enter on the Alpha folder toggles it, and the cursor stays on the folder row.
    let activation = list.activate_visible(1);
    assert_eq!(
        activation,
        Some(CrateActivation::Folder {
            path: alpha.clone(),
            expanded: true,
        })
    );
    assert_eq!(list.selected_row, 1);

    let rows = list.visible_rows();
    assert_eq!(rows.len(), 6, "Alpha now contributes Inner and one track");
    assert!(rows[1].expanded);
    assert_eq!(rows[2].label, "Inner");
    assert_eq!(rows[2].depth, 2);
    assert_eq!(rows[2].track_count, 1);
    assert_eq!(rows[3].label, "one");
    assert_eq!(rows[3].track_index(), Some(track_index(&list, &one)));
    assert_eq!(rows[3].depth, 2);
    assert_eq!(rows[4].label, "Beta", "sibling folders close before tracks");
    assert_eq!(rows[5].track_index(), Some(track_index(&list, &root_track)));

    // Expanding the nested folder recurses one level deeper for its track.
    assert!(list.toggle_folder(&inner));
    let rows = list.visible_rows();
    assert_eq!(rows.len(), 7);
    assert!(rows[2].expanded);
    assert_eq!(rows[3].track_index(), Some(track_index(&list, &two)));
    assert_eq!(rows[3].depth, 3);
    assert_eq!(rows[4].label, "one");
    assert_eq!(rows[4].depth, 2);

    // Collapsing Alpha hides every descendant row, not just the folder header.
    assert!(!list.toggle_folder(&alpha));
    let rows = list.visible_rows();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[1].label, "Alpha");
    assert!(!rows[1].expanded);
    for hidden in [&inner, &one, &two] {
        assert!(
            rows.iter()
                .all(|row| row.path.as_path() != hidden.as_path()),
            "{} must be hidden while Alpha is collapsed",
            hidden.display()
        );
    }

    // reveal_entry re-expands the ancestors and lands the cursor on the hidden track.
    let two_index = track_index(&list, &two);
    assert_eq!(list.reveal_entry(two_index), Some(3));
    assert_eq!(list.selected, two_index);
    assert_eq!(list.selected_row, 3);
    let rows = list.visible_rows();
    assert_eq!(
        rows[3].kind,
        CrateRowKind::Track { index: two_index },
        "revealed row is the nested track"
    );
    assert_eq!(rows[3].depth, 3);
    assert_eq!(rows[3].path, two);

    // expand_all opens every folder that contains a track; collapse_all closes the roots.
    list.expand_all();
    let rows = list.visible_rows();
    assert_eq!(rows.len(), 8);
    assert_eq!(rows.iter().filter(|row| row.is_folder()).count(), 4);
    assert_eq!(
        rows.iter()
            .filter(|row| row.track_index().is_some())
            .count(),
        list.entries.len()
    );
    assert!(list.expanded.contains(&beta));
    assert!(list.expanded.contains(&inner));

    list.collapse_all();
    let rows = list.visible_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, CrateRowKind::Folder);
    assert!(rows[0].path == root.path());
}

#[test]
fn supported_audio_filter_is_case_insensitive_and_skips_unsupported() {
    let root = TempRoot::new("filter");
    root.dir("Mixed");
    root.file("Mixed/LOUD.WAV");
    root.file("Mixed/Chill.Aiff");
    root.file("Mixed/lower.Mp3");
    root.file("Mixed/DRUM.opus");
    root.file("Mixed/notes.txt");
    root.file("Mixed/take.ogg.tmp");
    root.file("Mixed/no_extension");
    root.dir("Mixed/folder.wav");
    root.file("top.flac");

    for supported in [
        "TRACK.WAV",
        "track.Aiff",
        "track.aif",
        "track.FLAC",
        "track.M4A",
        "track.aac",
        "track.OGG",
        "track.opus",
        "track.mp3",
    ] {
        assert!(
            is_supported_audio(Path::new(supported)),
            "{supported} should be supported"
        );
    }
    for rejected in ["track.txt", "take.ogg.tmp", "track", "track.wav.bak"] {
        assert!(
            !is_supported_audio(Path::new(rejected)),
            "{rejected} should be rejected"
        );
    }

    let scan = scan_folder(root.path());
    assert!(scan.root_error.is_none(), "root scan failed: {scan:?}");
    assert!(!scan.truncated);
    assert_eq!(scan.skipped, 0);
    assert_eq!(scan.entries.len(), 5, "mixed tree: {:?}", scan.entries);

    let mut titles = scan
        .entries
        .iter()
        .map(|entry| entry.title.to_ascii_lowercase())
        .collect::<Vec<_>>();
    titles.sort();
    assert_eq!(titles, ["chill", "drum", "loud", "lower", "top"]);

    let format_of = |title: &str| {
        scan.entries
            .iter()
            .find(|entry| entry.title.eq_ignore_ascii_case(title))
            .map(|entry| entry.format.as_str())
    };
    assert_eq!(format_of("Chill"), Some("AIFF"));
    assert_eq!(format_of("DRUM"), Some("OPUS"));
    assert_eq!(format_of("LOUD"), Some("WAV"));
    assert_eq!(format_of("lower"), Some("MP3"));
    assert_eq!(format_of("top"), Some("FLAC"));

    assert!(
        !scan
            .entries
            .iter()
            .any(|entry| entry.path == root.path().join("Mixed/folder.wav")),
        "a directory named like audio is not a track"
    );

    let mut list = CrateList::new();
    list.add_scan(scan);
    assert_eq!(list.entries.len(), 5);
    assert_eq!(list.folders.len(), 1);
}

#[test]
fn drop_routing_normalizes_targets_and_separates_batches() {
    let root = TempRoot::new("drop");
    let folder = root.dir("Set");
    root.file("Set/inner.wav");
    let wav = root.file("tune.WAV");
    let aiff = root.file("chill.Aiff");
    let mp3 = root.file("roll.mp3");
    let txt = root.file("notes.txt");
    let tmp = root.file("take.ogg.tmp");
    let paths = vec![
        wav.clone(),
        folder.clone(),
        aiff.clone(),
        mp3.clone(),
        txt.clone(),
        tmp.clone(),
    ];

    let batch = classify_drop(&paths);
    assert_eq!(batch.audio, vec![wav.clone(), aiff.clone(), mp3.clone()]);
    assert_eq!(batch.folders, vec![folder.clone()]);
    assert_eq!(batch.unsupported, vec![txt.clone(), tmp.clone()]);
    assert_eq!(
        batch.audio.len() + batch.folders.len() + batch.unsupported.len(),
        paths.len()
    );

    let audio = vec![wav.clone(), aiff.clone(), mp3.clone()];
    let unsupported = vec![txt.clone(), tmp.clone()];

    for (target, expected_deck) in [
        (DropTarget::Deck(0), 0),
        (DropTarget::Deck(1), 1),
        (DropTarget::Deck(9), 1),
    ] {
        match plan_drop(target, &paths) {
            DropAction::Deck { deck, batch } => {
                assert_eq!(deck, expected_deck, "deck normalization for {target:?}");
                assert_eq!(batch.audio, audio);
                assert_eq!(batch.folders, vec![folder.clone()]);
                assert_eq!(batch.unsupported, unsupported);
            }
            other => panic!("expected a deck route for {target:?}, got {other:?}"),
        }
    }

    for (target, expected_deck) in [
        (DropTarget::Crate(0), 0),
        (DropTarget::Crate(1), 1),
        (DropTarget::Crate(9), 1),
    ] {
        match plan_drop(target, &paths) {
            DropAction::Crate { deck, batch } => {
                assert_eq!(deck, expected_deck, "crate normalization for {target:?}");
                assert_eq!(batch.audio, audio);
                assert_eq!(batch.folders, vec![folder.clone()]);
                assert_eq!(batch.unsupported, unsupported);
            }
            other => panic!("expected a crate route for {target:?}, got {other:?}"),
        }
    }

    for (target, expected_pad) in [
        (DropTarget::SamplePad(0), 0),
        (DropTarget::SamplePad(4), 4),
        (DropTarget::SamplePad(9), 9),
        (DropTarget::SamplePad(20), 15),
    ] {
        match plan_drop(target, &paths) {
            DropAction::Pad { pad, batch } => {
                assert_eq!(pad, expected_pad, "pad normalization for {target:?}");
                assert_eq!(batch.audio, audio);
                assert_eq!(batch.unsupported, unsupported);
                assert!(
                    !batch.audio.contains(&folder),
                    "a folder never enters the pad audio list"
                );
                assert!(
                    !accepts_audio_file(&folder),
                    "the pad loader rejects folders explicitly"
                );
            }
            other => panic!("expected a pad route for {target:?}, got {other:?}"),
        }
    }

    // Deck and crate drops take folders; pads accept one supported audio file only.
    assert!(accepts_folder_or_audio(&folder));
    assert!(accepts_folder_or_audio(&wav));
    assert!(accepts_folder_or_audio(&aiff));
    assert!(!accepts_folder_or_audio(&txt));
    assert!(!accepts_folder_or_audio(&tmp));
    assert!(!accepts_audio_file(&folder));
    assert!(accepts_audio_file(&wav));
    assert!(accepts_audio_file(&aiff));
    assert!(accepts_audio_file(&mp3));
    assert!(!accepts_audio_file(&txt));
    assert!(!accepts_audio_file(&tmp));

    assert_eq!(target_label(DropTarget::Deck(0)), "Deck A");
    assert_eq!(target_label(DropTarget::Deck(9)), "Deck B");
    assert_eq!(
        target_label(DropTarget::Crate(0)),
        "the crate drawer (CRATE A)"
    );
    assert_eq!(
        target_label(DropTarget::Crate(9)),
        "the crate drawer (CRATE B)"
    );
    assert_eq!(target_label(DropTarget::SamplePad(0)), "sample pad 01");
    assert_eq!(target_label(DropTarget::SamplePad(9)), "sample pad 10");
    assert_eq!(target_label(DropTarget::SamplePad(16)), "sample pad 16");

    let mut hover = DropHover::default();
    assert!(!hover.any());

    hover.set(DropTarget::Deck(0), true);
    assert!(hover.deck(0));
    assert!(hover.any());
    hover.set(DropTarget::Deck(9), true);
    assert!(
        hover.deck(1),
        "out-of-range deck hover normalizes to Deck B"
    );
    hover.set(DropTarget::Deck(0), false);
    assert!(!hover.deck(0));
    assert!(hover.deck(1));
    hover.set(DropTarget::Deck(1), false);
    assert!(!hover.any());

    hover.set(DropTarget::Crate(7), true);
    assert!(hover.crate_drawer());
    assert!(hover.any());
    hover.set(DropTarget::SamplePad(2), true);
    assert!(hover.pad(2));
    hover.set(DropTarget::SamplePad(16), true);
    assert!(hover.pad(15), "out-of-range pad hover normalizes to pad 16");
    hover.set(DropTarget::SamplePad(2), false);
    assert!(!hover.pad(2));
    assert!(hover.pad(15));

    hover.clear();
    assert!(!hover.any());
    assert!(!hover.crate_drawer());
    assert!(!hover.deck(1));
    assert!(!hover.pad(15));
}

#[test]
fn session_boot_clears_persisted_loaded_markers_but_mark_loaded_sets_them() {
    let mut a = CrateList::new();
    let mut b = CrateList::new();
    a.entries
        .push(CrateEntry::from_path(PathBuf::from("demo-a.wav")).unwrap());
    b.entries
        .push(CrateEntry::from_path(PathBuf::from("demo-b.mp3")).unwrap());
    a.selected = 0;
    a.auto_next = true;
    a.folders.push(PathBuf::from("demo/crate-a"));
    a.loaded = Some(0);
    b.loaded = Some(0);

    clear_session_crate_markers(&mut a, &mut b);

    assert_eq!(a.loaded, None, "Deck A LOADED marker is session-only");
    assert_eq!(b.loaded, None, "Deck B LOADED marker is session-only");
    assert_eq!(a.entries.len(), 1);
    assert_eq!(b.entries.len(), 1);
    assert_eq!(a.selected, 0);
    assert!(a.auto_next);
    assert_eq!(a.folders, vec![PathBuf::from("demo/crate-a")]);

    // A real load in this session still paints the marker and records the duration.
    a.mark_loaded(0, Some(31.5));
    assert_eq!(a.loaded, Some(0));
    assert_eq!(a.entries[0].duration, Some(31.5));
    assert_eq!(b.loaded, None);

    // Out-of-range loads never invent a marker.
    b.mark_loaded(9, Some(1.0));
    assert_eq!(b.loaded, None);
}

#[test]
fn schema_v3_dual_crate_round_trip_keeps_tree_and_runtime_state_out() {
    let root = TempRoot::new("schema");
    let deck_a_root = root.dir("Deck A");
    let set_one = root.dir("Deck A/Set One");
    root.file("Deck A/alpha.wav");
    root.file("Deck A/beta.wav");
    root.file("Deck A/Set One/delta.wav");
    root.file("Deck A/Set One/gamma.wav");

    let deck_b_root = root.dir("Deck B");
    let night = root.dir("Deck B/Night");
    root.file("Deck B/echo.mp3");
    root.file("Deck B/foxtrot.flac");
    root.file("Deck B/Night/golf.WAV");

    let mut a = CrateList::new();
    assert_eq!(a.add_scan(scan_folder(&deck_a_root)), 4);
    let mut b = CrateList::new();
    assert_eq!(b.add_scan(scan_folder(&deck_b_root)), 3);

    a.select(1); // beta
    a.mark_loaded(3, Some(31.5)); // gamma
    a.auto_next = true;
    a.expand_folder(&set_one);
    a.sync_selection();
    assert_eq!(a.selected, 1);
    assert_eq!(a.loaded, Some(3));
    assert_eq!(a.selected_row, 5);
    assert!(!a.expanded.is_empty());

    b.select(2); // golf
    b.mark_loaded(0, Some(12.0)); // echo
    b.auto_next = false;
    b.expand_folder(&night);
    b.sync_selection();
    assert_eq!(b.selected, 2);
    assert_eq!(b.loaded, Some(0));
    assert_eq!(b.selected_row, 2);

    let file = root.path().join("backup").join("crates.json");
    save_crates_to_path(&a, &b, &file).expect("save dual crate");

    let raw = std::fs::read_to_string(&file).expect("read saved crate");
    let value: serde_json::Value = serde_json::from_str(&raw).expect("valid crate json");
    assert_eq!(value["schema_version"].as_u64(), Some(3));
    let decks = value.get("decks").expect("schema v3 writes a decks object");
    assert!(decks.get("a").is_some());
    assert!(decks.get("b").is_some());

    let deck_a_json = &value["decks"]["a"];
    let deck_b_json = &value["decks"]["b"];
    assert_eq!(deck_a_json["entries"].as_array().map(Vec::len), Some(4));
    assert_eq!(deck_b_json["entries"].as_array().map(Vec::len), Some(3));
    assert_eq!(deck_a_json["folders"].as_array().map(Vec::len), Some(1));
    assert_eq!(deck_b_json["folders"].as_array().map(Vec::len), Some(1));
    assert_eq!(deck_a_json["selected"].as_u64(), Some(1));
    assert_eq!(deck_a_json["loaded"].as_u64(), Some(3));
    assert_eq!(deck_a_json["auto_next"].as_bool(), Some(true));
    assert_eq!(deck_b_json["selected"].as_u64(), Some(2));
    assert_eq!(deck_b_json["loaded"].as_u64(), Some(0));
    assert_eq!(deck_b_json["auto_next"].as_bool(), Some(false));
    assert!(deck_a_json["entries"][3]["duration"].is_number());

    assert!(
        !raw.contains("\"expanded\""),
        "folder expansion is runtime-only"
    );
    assert!(
        !raw.contains("\"selected_row\""),
        "the visible cursor is runtime-only"
    );

    let (restored_a, restored_b) = load_crates_from_path(&file)
        .expect("load dual crate")
        .expect("saved crate exists");

    assert_eq!(restored_a.entries, a.entries);
    assert_eq!(restored_b.entries, b.entries);
    assert_eq!(restored_a.folders, a.folders);
    assert_eq!(restored_b.folders, b.folders);
    assert_eq!(restored_a.selected, 1);
    assert_eq!(restored_a.loaded, Some(3));
    assert!(restored_a.auto_next);
    assert_eq!(restored_a.entries[3].duration, Some(31.5));
    assert_eq!(restored_b.selected, 2);
    assert_eq!(restored_b.loaded, Some(0));
    assert!(!restored_b.auto_next);

    // Expansion and the row cursor reset on load; `selected` still points at the track.
    assert!(restored_a.expanded.is_empty());
    assert!(restored_b.expanded.is_empty());
    assert_eq!(restored_a.selected_row, 0);
    assert_eq!(restored_b.selected_row, 0);
    assert_eq!(restored_a.entries[restored_a.selected].title, "beta");
    assert_eq!(restored_b.entries[restored_b.selected].title, "golf");
}

#[test]
fn missing_scan_root_reports_error_without_panicking() {
    let root = TempRoot::new("missing");
    let missing = root.path().join("does-not-exist");

    let scan = scan_folder(&missing);
    assert!(scan.entries.is_empty());
    assert!(scan.root_error.is_some());
    assert!(!scan.truncated);

    let mut list = CrateList::new();
    assert_eq!(list.add_scan(scan), 0);
    assert!(list.folders.is_empty());
    assert!(list.visible_rows().is_empty());

    assert!(
        CrateList::load_from_path(&root.path().join("absent.json"))
            .expect("missing crate is not an error")
            .is_none()
    );
    assert!(
        load_crates_from_path(&root.path().join("absent.json"))
            .expect("missing dual crate is not an error")
            .is_none()
    );
}

/// Pads 1, 9 and 16 cover both pad rows (the second row was appended without renumbering), and
/// every value they carry must survive the stable-key preset JSON round trip.
#[test]
fn sixteen_pad_preset_round_trip_preserves_loop_and_start() {
    // (slot, pad number label, gain, echo send, reverb send, start, play mode)
    const STAGED: [(usize, &str, f32, f32, f32, f32, f32); 3] = [
        (0, "01", 0.55, 0.11, 0.22, 0.10, 0.0),
        (8, "09", 1.05, 0.66, 0.77, 0.45, 1.0),
        (15, "16", 1.35, 0.88, 0.33, 0.92, 1.0),
    ];
    let store = ParamStore::new();
    for &(slot, _, gain, echo, reverb, start, mode) in &STAGED {
        store.set(ParamId::SAMPLE_GAIN[slot], gain);
        store.set(ParamId::SAMPLE_ECHO_SEND[slot], echo);
        store.set(ParamId::SAMPLE_REVERB_SEND[slot], reverb);
        store.set(ParamId::SAMPLE_START[slot], start);
        store.set(ParamId::SAMPLE_PLAY_MODE[slot], mode);
    }
    store.set(ParamId::MASTER_GAIN, -7.5);
    store.set(ParamId::FILTER_CUTOFF_HZ, 4_321.0);

    let preset = crate::preset::SoundPreset::from_store(&store, "Sixteen Pad Round Trip");
    let json = preset.to_json_pretty().expect("serialize preset json");
    let parsed = crate::preset::SoundPreset::from_json(&json).expect("parse preset json");
    for key in [
        "pad_9_play_mode",
        "pad_16_play_mode",
        "pad_9_start",
        "pad_16_start",
    ] {
        assert!(
            parsed.parameters.contains_key(key),
            "preset JSON is missing {key}"
        );
    }

    // FX-only user preset recall leaves pad gains, start positions and play modes alone while
    // still applying the pad FX sends and master insert parameters.
    let fx_only = ParamStore::new();
    parsed
        .apply(&fx_only)
        .expect("apply parsed preset (FX only)");
    for &(slot, _, gain, _, _, start, mode) in &STAGED {
        assert_eq!(fx_only.get(ParamId::SAMPLE_GAIN[slot]), 0.75);
        assert_eq!(fx_only.get(ParamId::SAMPLE_START[slot]), 0.0);
        assert_eq!(fx_only.get(ParamId::SAMPLE_PLAY_MODE[slot]), 0.0);
        assert_eq!(fx_only.get(ParamId::MASTER_GAIN), 0.0);
        assert_ne!(fx_only.get(ParamId::SAMPLE_GAIN[slot]), gain);
        assert_eq!(fx_only.get(ParamId::SAMPLE_START[slot]), 0.0);
        let _ = (start, mode);
    }
    for &(slot, _, _, echo, reverb, _, _) in &STAGED {
        assert!((fx_only.get(ParamId::SAMPLE_ECHO_SEND[slot]) - echo).abs() <= 1.0e-6);
        assert!((fx_only.get(ParamId::SAMPLE_REVERB_SEND[slot]) - reverb).abs() <= 1.0e-6);
    }
    assert_eq!(fx_only.get(ParamId::FILTER_CUTOFF_HZ), 4_321.0);

    // The debug snapshot restore path still round-trips every stored parameter.
    let fresh = ParamStore::new();
    parsed
        .apply_full(&fresh)
        .expect("apply parsed preset (full)");

    for &(slot, pad, gain, echo, reverb, start, mode) in &STAGED {
        for (id, expected, label) in [
            (ParamId::SAMPLE_GAIN[slot], gain, "gain"),
            (ParamId::SAMPLE_ECHO_SEND[slot], echo, "echo send"),
            (ParamId::SAMPLE_REVERB_SEND[slot], reverb, "reverb send"),
            (ParamId::SAMPLE_START[slot], start, "start"),
            (ParamId::SAMPLE_PLAY_MODE[slot], mode, "play mode"),
        ] {
            let actual = fresh.get(id);
            assert!(
                (actual - expected).abs() <= 1.0e-6,
                "pad {pad} {label}: expected {expected}, got {actual}"
            );
        }
        assert_eq!(
            fresh.get_choice(ParamId::SAMPLE_PLAY_MODE[slot]),
            if mode >= 0.5 { 1 } else { 0 },
            "pad {pad} loop mode choice"
        );
        assert_eq!(
            fresh.get(ParamId::SAMPLE_START[slot]),
            start,
            "pad {pad} start is exact in the store"
        );
    }

    for (id, expected) in [
        (ParamId::MASTER_GAIN, -7.5),
        (ParamId::FILTER_CUTOFF_HZ, 4_321.0),
    ] {
        let actual = fresh.get(id);
        assert!(
            (actual - expected).abs() <= 1.0e-6,
            "{}: expected {expected}, got {actual}",
            id.key()
        );
    }
}

#[test]
fn sixteen_pad_parameter_keys_are_stable_and_midi_learnable() {
    for pad in 1..=16 {
        let slot = pad - 1;
        let expected = [
            (format!("pad_{pad}_gain"), ParamId::SAMPLE_GAIN[slot]),
            (
                format!("pad_{pad}_echo_send"),
                ParamId::SAMPLE_ECHO_SEND[slot],
            ),
            (
                format!("pad_{pad}_reverb_send"),
                ParamId::SAMPLE_REVERB_SEND[slot],
            ),
            (
                format!("pad_{pad}_play_mode"),
                ParamId::SAMPLE_PLAY_MODE[slot],
            ),
            (format!("pad_{pad}_start"), ParamId::SAMPLE_START[slot]),
        ];
        for (key, expected_id) in expected {
            let resolved = ParamId::from_key(&key);
            assert_eq!(
                resolved,
                Some(expected_id),
                "{key} must resolve to {}",
                expected_id.key()
            );
            assert!(
                resolved.is_some_and(ParamId::is_midi_learnable),
                "{key} must stay a MIDI Learn target"
            );
        }
    }

    for slot in 0..crate::audio::sampler::PAD_COUNT {
        assert_eq!(
            ParamId::SAMPLE_PLAY_MODE[slot].spec().variants,
            &["OneShot", "Loop"][..],
            "pad {} play mode variants",
            slot + 1
        );
        assert_eq!(
            ParamId::SAMPLE_START[slot].spec().default,
            0.0,
            "pad {} start defaults to the beginning",
            slot + 1
        );
    }
}

#[test]
fn inline_sampler_and_edit_bay_fit_the_1360_floor() {
    // Read through black_box so the check stays a runtime assertion instead of a const-folded
    // literal comparison (clippy::assertions_on_constants).
    let sampler_height = std::hint::black_box(crate::ui::INLINE_SAMPLER_HEIGHT);
    assert!(
        sampler_height <= 860.0,
        "the inline sampler must fit the 1360x860 floor, got {sampler_height}"
    );
    assert_eq!(
        crate::ui::edit_bay_width(LayoutMode::SingleDeck, 1360.0),
        420.0,
        "single-deck edit bay is the full-width strip column"
    );

    for (width, min, max) in [(1360.0, 300.0, 430.0), (1920.0, 400.0, 430.0)] {
        let bay = crate::ui::edit_bay_width(LayoutMode::DualDeck, width);
        assert!(
            (min..=max).contains(&bay),
            "dual edit bay at {width}: expected {min}..={max}, got {bay}"
        );
        assert!(
            bay > 200.0,
            "dual edit bay at {width} must stay usable, got {bay}"
        );
    }
}
