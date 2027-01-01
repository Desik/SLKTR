//! The plan of an export, the agreement to replace files, and recognizing a chosen file.

use super::super::*;
use super::import::Lab;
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

/// A library with one track that has a value in every field, and one that is in no playlist.
#[test]
fn an_export_names_everything_that_it_leaves_out() {
    let mut lab = Lab::new();
    let mut source = lab.songs("a.xml", &["one.mp3", "two.mp3"]);
    source.playlists[0].tracks = vec![0];
    lab.merge(&source);
    let left_out = |lab: &Lab, format| {
        let everything = ExportSelection::Everything;
        let exchange = export_library(&lab.db, "SLKTR", &everything, &|| false).unwrap();
        let target = target(format, lab.dir.0.join("out"));
        let plan = plan_export(&exchange, &target).unwrap();
        (exchange, plan)
    };
    let names = |plan: &ExportPlan| -> String {
        let warnings = plan.report.warnings.iter();
        let mut found = warnings.filter(|warning| warning.kind == WarningKind::NotInFormat);
        found
            .next()
            .map_or(String::new(), |w| w.examples.join(", "))
    };
    let (_, plan) = left_out(&lab, ExchangeFormat::Rekordbox);
    assert_eq!(names(&plan), "", "nothing is named that is not there");

    lab.run(
        "UPDATE tracks SET riddim = 'Stalag', play_count = 3, last_played_at = 1700000000;
         INSERT INTO track_tags (path_key, tag, position) SELECT path_key, 'heavy', 0 FROM tracks;",
    );
    for (format, expected) in [
        (ExchangeFormat::Rekordbox, "tags, riddim, last played date"),
        (
            ExchangeFormat::Traktor,
            "tags, riddim, last played date, exact track color",
        ),
        (
            ExchangeFormat::M3u8,
            "cues, loops, beat grid, BPM, key, rating, color, tags, riddim, play history, \
             comments, genre, album",
        ),
        (
            ExchangeFormat::Serato,
            "memory cues, beat grid, BPM, key, rating, color, tags, riddim, play history, \
             comments, genre, album, title, artist",
        ),
    ] {
        let (_, plan) = left_out(&lab, format);
        assert_eq!(names(&plan), expected, "{format:?}");
        let lists = matches!(format, ExchangeFormat::M3u8 | ExchangeFormat::Serato);
        let unlisted = plan.report.warnings.count(WarningKind::UnlistedTrack);
        assert_eq!(unlisted, usize::from(lists), "{format:?}");
        let text = plan.report.warnings.iter().map(Warning::text);
        assert!(text.collect::<String>().contains(expected), "{format:?}");
    }

    // Without cues in the music files, the crates lose them. With them, only refused files count.
    let (exchange, plan) = left_out(&lab, ExchangeFormat::Serato);
    let count = |plan: &ExportPlan, kind| plan.report.warnings.count(kind);
    assert_eq!(count(&plan, WarningKind::MarksNotWritten), 1);
    let marks = plan_marks(&exchange, &plan.crate_tracks, &[]);
    let written = plan.clone().with_marks(&marks);
    assert_eq!(count(&written, WarningKind::MarksNotWritten), 0);
    assert_eq!(count(&written, WarningKind::MarksRefused), 0);
    let marks = MarkPlan {
        unsupported: [("M4A".to_owned(), 9), ("WAV".to_owned(), 20)].into(),
        on_deck: 2,
        missing: 1,
        ..marks
    };
    let refused = plan.with_marks(&marks);
    assert_eq!(count(&refused, WarningKind::MarksRefused), 32);
    let text = refused.report.warnings.iter().map(Warning::text);
    assert!(
        text.collect::<String>()
            .contains("32 music file(s): 9 M4A, 20 WAV, 2 on a deck, 1 not found.")
    );
}

/// The programs that count plays get the count. An export that comes back must not add to it.
#[test]
fn a_play_count_goes_out_and_never_comes_back() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["one.mp3", "two.mp3"]));
    let key = crate::track_meta::path_cache_key(&lab.song("one.mp3"));
    let plays = [(key.clone(), 1_700_000_000), (key, 1_700_000_900)];
    assert_eq!(lab.db.record_plays(&plays).unwrap(), 2);
    let history = "SELECT group_concat(play_count || ':' || coalesce(last_played_at, '-')) \
                   FROM (SELECT * FROM tracks ORDER BY path_key)";
    assert_eq!(lab.value::<String>(history), "2:1700000900,0:-");

    for (format, file, attribute) in [
        (ExchangeFormat::Rekordbox, "out.xml", "PlayCount=\"2\""),
        (ExchangeFormat::Traktor, "out.nml", "PLAYCOUNT=\"2\""),
    ] {
        let everything = ExportSelection::Everything;
        let exchange = export_library(&lab.db, "SLKTR", &everything, &|| false).unwrap();
        let path = lab.dir.0.join(file);
        let target = target(format, path.clone());
        run_export(&exchange, &target, &[], &lab.dir.0.join("backups")).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(attribute).count(), 1, "{format:?}");
        assert_eq!(
            text.to_lowercase().matches("playcount=").count(),
            1,
            "a track that was never played has no count"
        );
        let back = match format {
            ExchangeFormat::Rekordbox => rekordbox::read(&path),
            _ => traktor::read(&path),
        };
        let back = back.unwrap();
        for mode in [ImportMode::Merge, ImportMode::Merge, ImportMode::Mirror] {
            lab.import(&back, mode);
            assert_eq!(lab.value::<String>(history), "2:1700000900,0:-");
        }
    }
}

/// SLKTR makes no such cue, but a library can hold one. It must not stop the export.
#[test]
fn a_cue_before_the_start_moves_to_the_start() {
    let mut lab = Lab::new();
    lab.merge(&lab.songs("a.xml", &["one.mp3"]));
    let path = lab.song("one.mp3");
    let mut cache = lab.db.load().unwrap().analysis;
    let mut analysis = cache.get(&path).unwrap().clone();
    analysis.hot_cues[0].position_seconds = -0.25;
    cache.insert_analysis(path, analysis);
    let mut next = lab.db.load().unwrap();
    let before = next.clone();
    next.analysis = cache;
    lab.db.sync(&before, &next).unwrap();
    lab.run(
        "UPDATE tracks SET saved_loops_json =
         replace(saved_loops_json, '\"start\":', '\"start\":-')",
    );
    for (format, file) in [
        (ExchangeFormat::Rekordbox, "out.xml"),
        (ExchangeFormat::Traktor, "out.nml"),
    ] {
        let everything = ExportSelection::Everything;
        let exchange = export_library(&lab.db, "SLKTR", &everything, &|| false).unwrap();
        assert_eq!(exchange.tracks[0].cues[0].position, 0.0);
        assert_eq!(exchange.tracks[0].loops[0].start, 0.0);
        let target = target(format, lab.dir.0.join(file));
        run_export(&exchange, &target, &[], &lab.dir.0.join("backups")).unwrap();
    }
}

/// Greek has two small letters for one capital. On Windows `σασ` and `ΣΑΣ` are one file, and the
/// second playlist used to take the place of the first.
#[test]
fn playlists_with_equal_names_each_get_a_file() {
    let dir = TempDir::new();
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "Names");
    exchange.tracks.push(ExchangeTrack {
        path: dir.0.join("a.mp3"),
        ..ExchangeTrack::default()
    });
    for name in ["ΣΑΣ", "σας", "σασ"] {
        let mut playlist = ExchangePlaylist::new(name);
        playlist.tracks = vec![0];
        exchange.playlists.push(playlist);
    }
    let out = dir.0.join("out");
    std::fs::create_dir(&out).unwrap();
    let serato = out.join("_Serato_");
    for (format, path, folder) in [
        (ExchangeFormat::M3u8, &out, out.clone()),
        (ExchangeFormat::Serato, &serato, serato.join("Subcrates")),
    ] {
        let target = ExportTarget {
            format,
            path: path.clone(),
            relative: false,
        };
        run_export(&exchange, &target, &[], &dir.0.join("backups")).unwrap();
        let files = std::fs::read_dir(&folder).unwrap();
        let files = files.filter(|entry| entry.as_ref().unwrap().path().is_file());
        assert_eq!(files.count(), 3, "{format:?}");
    }
}
