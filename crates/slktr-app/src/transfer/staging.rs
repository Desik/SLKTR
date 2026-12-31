//! Display-only fixtures for debug screenshots. No threads, no library writes and no look at the
//! folders of this computer.

use super::*;
use slktr_core::exchange::detect::Found as Library;
use slktr_core::exchange::{Blocked, Field, KeepReason, WarningKind};

/// 2026-12-31 18:20 in UTC.
const NOW: u64 = 1_798_741_200_000;
const DAY: u64 = 86_400_000;

fn change(title: &str, folder: &str, action: TrackAction) -> TrackChange {
    TrackChange {
        path: PathBuf::from(format!(r"D:\Music\{folder}\{title}.mp3")),
        title: title.into(),
        action,
        missing: false,
        changed: Vec::new(),
        kept: Vec::new(),
    }
}

fn warnings(list: &[(WarningKind, usize, &str)]) -> Warnings {
    let mut warnings = Warnings::default();
    for (kind, count, example) in list {
        warnings.add_many(*kind, *count, *example);
    }
    warnings
}

fn review(mode: ImportMode, removed: [usize; 3]) -> Review {
    use TrackAction::{Add, Keep, Remove, Update};
    let mut changes = vec![
        change("Raw Rewind", "Dub", Remove),
        change("Ragga Rollers", "Reggae", Remove),
        change("Dub Session", "Dubplates", Keep(KeepReason::InUse)),
        change("Steppers Version Dub", "Dub", Remove),
        change("Dread Ting", "Jungle", Keep(KeepReason::OtherSource)),
        change("Echo Thunder", "Dub", Remove),
        change("Zion Sound", "Reggae", Keep(KeepReason::Edited)),
        change("King Roots", "Dubplates", Keep(KeepReason::LibraryFolder)),
    ];
    for index in changes.len()..removed[0] + 19 {
        let action = if index < removed[0] + 4 {
            Remove
        } else {
            Keep(KeepReason::InUse)
        };
        changes.push(change(&format!("Version {index}"), "Dub", action));
    }
    if mode == ImportMode::Merge {
        changes.clear();
    }
    changes.push(change("Roots Radic Special", "Reggae", Add));
    let mut update = change("Warrior Charge", "Dub", Update);
    update.changed = vec![Field::Tempo, Field::Cues];
    changes.push(update);
    let large = removed[0] >= 20;
    Review {
        mode,
        summary: ImportSummary {
            added: 128,
            updated: 46,
            unchanged: 363,
            duplicates: 3,
            missing: 14,
            unsupported: 5,
            kept_details: 9,
            playlists_added: 6,
            playlists_changed: 4,
            removed: removed[0],
            entries_removed: removed[1],
            playlists_removed: removed[2],
            owned_tracks: 640,
            owned_entries: 1120,
            ..ImportSummary::default()
        },
        changes,
        warnings: warnings(&[
            (WarningKind::MemoryCue, 37, ""),
            (WarningKind::CueBeyondPads, 12, ""),
            (WarningKind::UnsupportedAudio, 5, ""),
            (WarningKind::VariableTempo, 8, ""),
        ]),
        block: None,
        large,
        hosts: Vec::new(),
        complete: true,
    }
}

/// What a playlist or crate cannot hold of a track that has everything, and `also`.
fn fields(also: &[&str]) -> Warnings {
    let mut list = Warnings::default();
    let always = [
        "beat grid",
        "BPM",
        "key",
        "rating",
        "color",
        "tags",
        "riddim",
        "play history",
        "comments",
        "genre",
        "album",
    ];
    for name in also.iter().chain(&always) {
        list.add(WarningKind::NotInFormat, *name);
    }
    list
}

impl State {
    pub(crate) fn stage_transfer(&mut self, stage: &str) {
        recording::local_time::stage(0);
        let transfer = &mut self.transfer;
        transfer.sources = [
            (
                ExchangeFormat::Rekordbox,
                r"D:\Music\rekordbox.xml",
                19,
                SourceStatus::Updated,
            ),
            (
                ExchangeFormat::Traktor,
                r"C:\Users\DJ\Documents\Native Instruments\Traktor 4.1\collection.nml",
                3,
                SourceStatus::Unchanged,
            ),
            (
                ExchangeFormat::Serato,
                r"G:\_Serato_",
                31,
                SourceStatus::NotFound,
            ),
            (
                ExchangeFormat::M3u8,
                r"\\STUDIO-NAS\Sets\Friday.m3u8",
                9,
                SourceStatus::NotChecked,
            ),
        ]
        .map(|(format, path, days, status)| Before {
            format,
            path: path.into(),
            imported: Some(NOW - days * DAY),
            status: Some(status),
            volume: None,
        })
        .into();
        let library = |format, path: &str, days| Library {
            format,
            path: path.into(),
            modified_unix_ms: Some(NOW - days * DAY),
            on_drive: false,
            blocked: None,
            volume: None,
        };
        transfer.detection = Some(Detection {
            found: vec![
                library(ExchangeFormat::Serato, r"C:\Users\DJ\Music\_Serato_", 2),
                library(
                    ExchangeFormat::EngineDj,
                    r"C:\Users\DJ\Music\Engine Library\Database2\m.db",
                    1,
                ),
                library(
                    ExchangeFormat::EngineDj,
                    r"E:\Engine Library\Database2\m.db",
                    10,
                ),
                Library {
                    on_drive: true,
                    blocked: Some(Blocked::UnknownVersion),
                    ..library(ExchangeFormat::VirtualDj, r"E:\VirtualDJ\database.xml", 40)
                },
            ],
            unanswered: vec![r"F:\".into()],
            drives_unknown: false,
        });
        if matches!(stage, "drives" | "usb") {
            transfer.sources.truncate(2);
            let usb = |format, path, blocked| Library {
                on_drive: true,
                blocked,
                ..library(format, path, 1)
            };
            transfer.detection = Some(Detection {
                found: vec![
                    library(
                        ExchangeFormat::Mixxx,
                        r"C:\Users\DJ\AppData\Local\Mixxx\mixxxdb.sqlite",
                        2,
                    ),
                    usb(
                        ExchangeFormat::PioneerUsb,
                        r"E:\PIONEER\rekordbox\export.pdb",
                        None,
                    ),
                    usb(
                        ExchangeFormat::PioneerUsb,
                        r"F:\PIONEER\rekordbox\exportLibrary.db",
                        Some(Blocked::OneLibrary),
                    ),
                ],
                ..Detection::default()
            });
        }
        let network = matches!(stage, "network");
        let (mode, removed) = match stage {
            "mirror" => (ImportMode::Mirror, [6, 11, 0]),
            "large" | "large-ask" | "gone" => (ImportMode::Mirror, [212, 388, 5]),
            _ => (ImportMode::Merge, [0, 0, 0]),
        };
        let mut found = review(mode, removed);
        if network {
            found.complete = false;
            found
                .warnings
                .add_many(WarningKind::DamagedRecord, 2, "Sets");
        }
        if stage == "usb" {
            found.warnings = warnings(&[
                (WarningKind::PlaysFromDrive, 1, ""),
                (WarningKind::MemoryCue, 37, ""),
                (WarningKind::UnsupportedField, 5, "label"),
                (WarningKind::VariableTempo, 8, ""),
            ]);
        }
        let serato = matches!(stage, "reading" | "hidden");
        let source = Source {
            format: match stage {
                _ if serato => ExchangeFormat::Serato,
                "failed" => ExchangeFormat::EngineDj,
                "usb" => ExchangeFormat::PioneerUsb,
                _ => ExchangeFormat::Rekordbox,
            },
            path: match stage {
                _ if serato => r"C:\Users\DJ\Music\_Serato_",
                "failed" => r"C:\Users\DJ\Music\Engine Library\Database2\m.db",
                "usb" => r"E:\PIONEER\rekordbox\export.pdb",
                _ => r"D:\Music\rekordbox.xml",
            }
            .into(),
            modified: Some(NOW),
        };
        transfer.import = Some(Import {
            pick: Pick::Source(source.clone()),
            source: Some(source),
            exchange: None,
            mode,
            network: network.then(|| (vec!["STUDIO-NAS".into()], 31)),
            open_network: false,
            one_click: false,
            review: Some(found.clone()),
            checking: false,
            agreed: false,
            notice: (stage == "changed").then_some(Notice::LibraryChanged),
        });
        let export = matches!(
            stage,
            "rekordbox"
                | "crates"
                | "traktor"
                | "serato"
                | "cues"
                | "cues-ask"
                | "replace"
                | "exporting"
                | "exported"
        );
        if export {
            self.stage_export(stage);
        }
        let transfer = &mut self.transfer;
        transfer.view = match stage {
            "merge" | "mirror" | "large" | "large-ask" | "network" | "changed" | "usb" => {
                View::Review
            }
            "gone" => View::Tracks(Listing {
                kind: ListKind::Gone,
                rows: (0..found.changes.len())
                    .filter(|&index| in_list(&found.changes[index], ListKind::Gone))
                    .collect(),
            }),
            "notes" => View::Notes,
            "reading" | "hidden" => {
                transfer.progress.set(1, 620);
                transfer.progress.done.store(412, Ordering::Relaxed);
                View::Reading
            }
            "importing" => View::Importing,
            "imported" => View::Imported(Box::new(Imported {
                mode,
                summary: found.summary,
                warnings: found.warnings,
                saved: local_now().unwrap_or_default(),
            })),
            "failed" => View::Failed(Failure {
                tab: Tab::Import,
                reason: "Engine DJ has this library open. Close Engine DJ and try again.".into(),
            }),
            "exporting" => {
                transfer.progress.set(1, 412);
                transfer.progress.done.store(190, Ordering::Relaxed);
                *lock(&transfer.progress.name) = "Dread Ting".into();
                View::Exporting
            }
            "exported" => {
                let result = |name: &str, result| MarkOutcome {
                    path: PathBuf::from(format!(r"D:\Music\Dub\{name}")),
                    title: name.into(),
                    result,
                };
                let written = MarkResult::Written {
                    before: FileFingerprint::default(),
                    after: FileFingerprint::default(),
                };
                let mut outcomes = vec![
                    result(
                        "Zion Sound.mp3",
                        MarkResult::NotChanged("it is read-only or not a file".into()),
                    ),
                    result("Echo Thunder.mp3", MarkResult::UpToDate),
                    result("Raw Rewind.mp3", written.clone()),
                    result("Ragga Rollers.flac", written.clone()),
                ];
                for index in 0..408 {
                    outcomes.push(result(&format!("Version {index}.mp3"), written.clone()));
                }
                let planned = transfer.export.planned().cloned().expect("staged plan");
                View::Exported(Box::new(Exported {
                    report: ExportReport {
                        copies: Some("copies".into()),
                        ..planned.report
                    },
                    format: ExchangeFormat::Serato,
                    cues: planned.cues,
                    outcomes,
                    stopped: false,
                }))
            }
            _ => View::Page,
        };
        if stage == "nothing" {
            transfer.sources.clear();
            transfer.detection = Some(Detection {
                unanswered: vec![r"E:\".into(), r"F:\".into()],
                ..Detection::default()
            });
        }
        if stage != "hidden" {
            self.open_editor(Editor::Transfer);
        }
        match stage {
            "large-ask" => self.ask(PendingModal::LargeRemoval),
            "cues-ask" => self.ask(PendingModal::ChangeMusicFiles),
            _ => {}
        }
    }

    fn stage_export(&mut self, stage: &str) {
        let names = [
            ("Friday warm-up", 42),
            ("Dubplates", 118),
            ("Jungle classics", 76),
            ("Steppers", 64),
            ("Lovers rock", 51),
            ("Sunday", 38),
        ];
        self.library.custom_crates = names
            .map(|(name, count)| slktr_core::library::CustomCrate {
                name: name.into(),
                tracks: vec![PathBuf::new(); count],
            })
            .into();
        let transfer = &mut self.transfer;
        transfer.tab = Tab::Export;
        let export = &mut transfer.export;
        let (format, path, list) = match stage {
            "rekordbox" => (
                ExchangeFormat::Rekordbox,
                r"D:\Exports\SLKTR.xml",
                warnings(&[
                    (WarningKind::SmartCrate, 2, ""),
                    (WarningKind::NotInFormat, 1, "tags"),
                    (WarningKind::NotInFormat, 1, "riddim"),
                    (WarningKind::NotInFormat, 1, "play history"),
                    (WarningKind::MovedToMemory, 4, ""),
                ]),
            ),
            "traktor" => (
                ExchangeFormat::Traktor,
                r"D:\Exports\SLKTR.nml",
                warnings(&[
                    (WarningKind::SmartCrate, 2, ""),
                    (WarningKind::NotInFormat, 1, "tags"),
                    (WarningKind::NotInFormat, 1, "riddim"),
                    (WarningKind::NotInFormat, 1, "play history"),
                    (WarningKind::NotInFormat, 1, "exact track color"),
                    (WarningKind::NotInFormat, 1, "time signature"),
                ]),
            ),
            "crates" => (
                ExchangeFormat::M3u8,
                r"D:\Exports",
                fields(&["cues", "loops"]),
            ),
            _ => (ExchangeFormat::Serato, r"D:\Music\_Serato_", {
                let mut list = warnings(&[
                    (WarningKind::SmartCrate, 2, ""),
                    (WarningKind::OtherDrive, 9, "E:"),
                ]);
                if matches!(stage, "serato" | "replace") {
                    list.add_many(WarningKind::MarksNotWritten, 445, "");
                } else {
                    for (count, what) in [(9, "M4A"), (2, "OPUS"), (20, "WAV"), (2, "on a deck")] {
                        let example = format!("{count} {what}");
                        list.add_many(WarningKind::MarksRefused, count, example);
                    }
                }
                list.extend(&fields(&["title", "artist"]));
                list
            }),
        };
        export.format = format;
        export.set_path(format, path.into());
        export.cues = matches!(stage, "cues" | "cues-ask" | "exporting" | "exported");
        export.everything = stage != "crates";
        if stage == "crates" {
            export.chosen = names[..3]
                .iter()
                .map(|(name, _)| CrateId::Crate((*name).into()))
                .collect();
        }
        let cues = CueCounts {
            files: 412,
            unsupported: [("M4A", 9), ("OPUS", 2), ("WAV", 20)]
                .map(|(kind, count)| (kind.to_owned(), count))
                .into(),
            on_deck: 2,
            missing: 0,
        };
        export.plan = Plan::Ready(Box::new(Planned {
            report: ExportReport {
                path: path.into(),
                tracks: 640,
                playlists: 31,
                warnings: list,
                copies: None,
            },
            replaces: if stage == "replace" {
                vec!["A".into(), "B".into(), "C".into()]
            } else {
                Vec::new()
            },
            cues: export.cues.then_some(cues),
        }));
    }
}
