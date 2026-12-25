//! Session markers, out-of-range drop targets and the panel sizes of the smallest window.
//!
//! `slktr-core` owns the folder tree, scan, drop classification and pad preset tests.

use super::*;
use crate::crate_list::*;
use crate::deck_load_tests::TempDir;
use crate::drop_files::*;
use crate::preset::LayoutMode;
use std::path::PathBuf;

/// A folder named like a track is never one, and a stray target index picks the last real one.
#[test]
fn drops_clamp_their_target_and_never_take_a_folder_for_a_track() {
    let dir = TempDir::new("drop-clamp");
    let folder = dir.0.join("set.wav");
    std::fs::create_dir_all(&folder).unwrap();
    let track = dir.wav("tune.wav", 1);

    let scan = scan_folder(&dir.0);
    assert_eq!(scan.entries.len(), 1, "{:?}", scan.entries);
    assert_eq!(scan.entries[0].path, track);

    let paths = [track, folder];
    for (target, expected) in [
        (DropTarget::Deck(9), 1),
        (DropTarget::Crate(9), 1),
        (DropTarget::SamplePad(15), 15),
        (DropTarget::SamplePad(20), 15),
    ] {
        let (index, batch) = match plan_drop(target.clone(), &paths) {
            DropAction::Deck { deck, batch } | DropAction::Crate { deck, batch } => (deck, batch),
            DropAction::Pad { pad, batch } => (pad, batch),
            other => panic!("{target:?} went to {other:?}"),
        };
        assert_eq!(index, expected, "{target:?}");
        assert_eq!(batch.audio, paths[..1], "{target:?}");
    }

    let mut hover = DropHover::default();
    hover.set(DropTarget::Deck(9), true);
    hover.set(DropTarget::SamplePad(16), true);
    assert!(hover.deck(1) && hover.pad(15));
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
