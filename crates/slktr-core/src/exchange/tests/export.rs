//! The plan of an export, the agreement to replace files, and recognizing a chosen file.

use super::super::*;
use super::{TempDir, contents};
use std::path::PathBuf;

fn library(temp: &TempDir) -> LibraryExchange {
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "SLKTR");
    for name in ["one.mp3", "two.wav", "three.mp3"] {
        exchange.tracks.push(ExchangeTrack {
            path: temp.write(name, name),
            title: Some(name.to_owned()),
            cues: vec![ExchangeCue {
                slot: Some(0),
                position: 1.0,
                ..ExchangeCue::default()
            }],
            ..ExchangeTrack::default()
        });
    }
    let mut roots = ExchangePlaylist::new("Roots");
    roots.tracks = vec![0, 1];
    let mut again = ExchangePlaylist::new("roots");
    again.tracks = vec![0];
    exchange.playlists = vec![
        roots,
        again,
        ExchangePlaylist::folder(
            "Rekordbox",
            vec![
                ExchangePlaylist {
                    tracks: vec![1],
                    ..ExchangePlaylist::new("A/B")
                },
                ExchangePlaylist::folder("Empty", vec![]),
            ],
        ),
    ];
    exchange
}

fn target(format: ExchangeFormat, path: PathBuf) -> ExportTarget {
    ExportTarget {
        format,
        path,
        relative: true,
    }
}

#[test]
fn a_plan_writes_nothing_and_tells_what_the_export_does() {
    let temp = TempDir::new();
    let exchange = library(&temp);
    let backups = temp.0.join("backups");
    for (format, name) in [
        (ExchangeFormat::Rekordbox, "out/rekordbox.xml"),
        (ExchangeFormat::Serato, "out/_Serato_"),
        (ExchangeFormat::Traktor, "out/collection.nml"),
        (ExchangeFormat::M3u8, "out/lists"),
    ] {
        let target = target(format, temp.0.join(name));
        let before = contents(&temp.0);
        let plan = plan_export(&exchange, &target).unwrap();
        assert_eq!(contents(&temp.0), before, "{format:?}");
        assert!(plan.replaces.is_empty(), "{format:?}");
        let report = run_export(&exchange, &target, &[], &backups).unwrap();
        assert_eq!(report, plan.report, "{format:?}");
        assert_eq!(
            report.playlists,
            if format == ExchangeFormat::Serato {
                5
            } else {
                3
            }
        );
        if format == ExchangeFormat::Serato {
            assert_eq!(plan.crate_tracks, [0, 1]);
        }
        // What an export wrote is recognized again.
        assert_eq!(
            recognize(&target.path).map(|(format, _)| format).ok(),
            (format != ExchangeFormat::M3u8).then_some(format)
        );
    }
    let lists = temp.0.join("out/lists");
    let mut names: Vec<_> = std::fs::read_dir(&lists)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["Rekordbox - A-B.m3u8", "Roots.m3u8", "roots (2).m3u8"]
    );
    let roots = lists.join("Roots.m3u8");
    assert_eq!(recognize(&roots).unwrap().0, ExchangeFormat::M3u8);
    assert_eq!(m3u8::read(&roots).unwrap().tracks.len(), 2);
}

#[test]
fn only_the_files_the_user_agreed_to_are_replaced() {
    let temp = TempDir::new();
    let exchange = library(&temp);
    let backups = temp.0.join("backups");
    let lists = target(ExchangeFormat::M3u8, temp.0.join("lists"));
    // The same export again has nothing in its way.
    run_export(&exchange, &lists, &[], &backups).unwrap();
    assert!(plan_export(&exchange, &lists).unwrap().replaces.is_empty());
    let mine = temp.write("lists/Roots.m3u8", "mine");
    let xml = temp.write("rekordbox.xml", "mine");
    let krate = temp.write("_Serato_/Subcrates/Roots.crate", "mine");
    for (target, file, name) in [
        (lists, mine, "Roots.m3u8"),
        (
            target(ExchangeFormat::Rekordbox, xml.clone()),
            xml,
            "rekordbox.xml",
        ),
        (
            target(ExchangeFormat::Serato, temp.0.join("_Serato_")),
            krate,
            "Roots",
        ),
    ] {
        let plan = plan_export(&exchange, &target).unwrap();
        assert_eq!(plan.replaces, [name]);
        let before = contents(&temp.0);
        let error = run_export(&exchange, &target, &["Other".into()], &backups).unwrap_err();
        assert!(error.contains(name), "{error}");
        assert_eq!(contents(&temp.0), before);
        let report = run_export(&exchange, &target, &plan.replaces, &backups).unwrap();
        assert_ne!(std::fs::read(&file).unwrap(), b"mine");
        // Only crates can hold work of the DJ, so only they are copied.
        assert_eq!(report.copies.is_some(), name == "Roots");
        if let Some(copies) = report.copies {
            assert_eq!(std::fs::read(copies.join("Roots.crate")).unwrap(), b"mine");
        }
    }
}

#[test]
fn files_that_can_get_cues_are_counted_without_opening_them() {
    let temp = TempDir::new();
    let mut exchange = library(&temp);
    exchange.tracks[2].cues[0].slot = None;
    exchange.tracks.push(ExchangeTrack {
        path: temp.0.join("gone.flac"),
        ..exchange.tracks[0].clone()
    });
    let all = [0, 0, 1, 2, 3];
    let plan = plan_marks(&exchange, &all, &[]);
    assert_eq!(plan.ready.len(), 1, "the memory cue does not count");
    assert_eq!(plan.unsupported.get("WAV"), Some(&1));
    assert_eq!((plan.missing, plan.on_deck), (1, 0));
    let plan = plan_marks(&exchange, &all, &[exchange.tracks[0].path.clone()]);
    assert_eq!((plan.ready.len(), plan.on_deck), (0, 1));
}

#[test]
fn a_chosen_file_or_folder_is_recognized() {
    let temp = TempDir::new();
    temp.write("drive/_Serato_/database V2", "x");
    temp.write("engine/Engine Library/Database2/m.db", "x");
    temp.write(
        "vdj/database.xml",
        "<?xml version=\"1.0\"?>\n<VirtualDJ_Database>",
    );
    temp.write("other/database.xml", "<settings/>");
    let apple = temp.write("Library.xml", "<!DOCTYPE plist>\n<plist version=\"1.0\">");
    let ok = |path: PathBuf| recognize(&path).map(|(format, _)| format).ok();
    assert_eq!(ok(temp.0.join("drive")), Some(ExchangeFormat::Serato));
    assert_eq!(
        ok(temp.0.join("drive/_Serato_/database V2")),
        Some(ExchangeFormat::Serato)
    );
    assert_eq!(ok(temp.0.join("engine")), Some(ExchangeFormat::EngineDj));
    assert_eq!(ok(temp.0.join("vdj")), Some(ExchangeFormat::VirtualDj));
    assert_eq!(ok(apple), Some(ExchangeFormat::AppleMusic));
    for other in [
        "other",
        "other/database.xml",
        "gone.xml",
        "drive/_Serato_/x.txt",
    ] {
        assert_eq!(ok(temp.0.join(other)), None, "{other}");
    }
}
