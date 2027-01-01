//! Display-only fixtures for debug screenshots. No threads, no library writes and no look at the
//! folders of this computer.

use super::usb::{
    UsbLists, UsbMissingRow, UsbNameRow, UsbNewerRow, UsbPage, UsbReady, UsbRow, UsbShown,
};
use super::*;
use slktr_core::exchange::detect::Found as Library;
use slktr_core::exchange::{Blocked, Field, KeepReason, WarningKind};
use slktr_core::usb_export::{
    LeftOut, Missing, PlayerNote, RenameReason, UsbDrive, UsbList as CoreList, UsbProgress,
    UsbStep, UsbStop,
};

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

fn made_drive(root: &str, label: &str, format: &str, free: u64, size: u64) -> UsbDrive {
    UsbDrive {
        root: PathBuf::from(root),
        id: "made-up-drive".into(),
        label: label.into(),
        format: format.into(),
        free,
        size,
        removable: true,
    }
}

fn listed(titles: &[&str]) -> Vec<UsbRow> {
    titles
        .iter()
        .map(|title| UsbRow {
            title: (*title).into(),
            file: format!("{title}.mp3"),
        })
        .collect()
}

fn sample_names() -> Vec<UsbNameRow> {
    vec![
        UsbNameRow {
            title: "What Is Dub?".into(),
            file: "What Is Dub_.mp3".into(),
            reason: RenameReason::Characters,
        },
        UsbNameRow {
            title: "CON".into(),
            file: "CON_.mp3".into(),
            reason: RenameReason::ReservedName,
        },
        UsbNameRow {
            title: "Version".into(),
            file: "Version (2).flac".into(),
            reason: RenameReason::Duplicate,
        },
        UsbNameRow {
            title: "A very long live recording from the yard".into(),
            file: "A very long live reco.mp3".into(),
            reason: RenameReason::TooLong,
        },
    ]
}

fn sample_newer() -> Vec<UsbNewerRow> {
    let note = |format: Option<&'static str>, sample_rate: Option<u32>| PlayerNote {
        format,
        sample_rate,
        bits: None,
    };
    vec![
        UsbNewerRow {
            title: "Dread Ting".into(),
            file: "Dread Ting.flac".into(),
            note: note(Some("FLAC"), None),
        },
        UsbNewerRow {
            title: "Zion Sound".into(),
            file: "Zion Sound.opus".into(),
            note: note(Some("Opus"), None),
        },
        UsbNewerRow {
            title: "King Roots".into(),
            file: "King Roots.wav".into(),
            note: note(None, Some(96_000)),
        },
        UsbNewerRow {
            title: "Echo Thunder".into(),
            file: "Echo Thunder.flac".into(),
            note: note(Some("FLAC"), Some(88_200)),
        },
        UsbNewerRow {
            title: "Raw Rewind".into(),
            file: "Raw Rewind.ogg".into(),
            note: note(Some("Ogg"), None),
        },
    ]
}

fn sample_missing() -> Vec<UsbMissingRow> {
    vec![
        UsbMissingRow {
            title: "Dub Session".into(),
            file: "Dub Session.mp3".into(),
            reason: Missing::NotFound,
        },
        UsbMissingRow {
            title: "Raw Cut".into(),
            file: "Raw Cut.wav".into(),
            reason: Missing::TooLarge,
        },
    ]
}

fn sample_shown(drive: &UsbDrive, lists: UsbLists) -> UsbShown {
    UsbShown {
        drive: drive.clone(),
        drive_id: "made-up-drive".into(),
        free: drive.free,
        new: 118,
        unchanged: 114,
        changed: 0,
        renamed: 4,
        newer: 37,
        missing: 2,
        too_large: 0,
        ready: 232,
        total: 640,
        playlists: 3,
        changed_lists: Vec::new(),
        left_out: Vec::new(),
        has_pioneer: false,
        earlier: 14,
        needed: 3_100_000_000,
        fits: true,
        warnings: Warnings::default(),
        rows_new: listed(&[
            "Dread Ting",
            "Zion Sound",
            "King Roots",
            "Echo Thunder",
            "Raw Rewind",
        ]),
        rows_unchanged: listed(&["Ragga Rollers", "Dub Session"]),
        rows_changed: Vec::new(),
        rows_names: sample_names(),
        rows_newer: sample_newer(),
        rows_missing: sample_missing(),
        lists,
    }
}

impl State {
    pub(crate) fn stage_transfer(&mut self, stage: &str) {
        recording::local_time::stage(0);
        if stage.starts_with("usb") {
            self.stage_usb(stage);
            return;
        }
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
                    (WarningKind::NotInFormat, 1, "last played date"),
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
                    (WarningKind::NotInFormat, 1, "last played date"),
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

    /// Display-only fixtures for the USB DRIVE page of the EXPORT tab.
    fn stage_usb(&mut self, stage: &str) {
        let names = [
            ("Friday warm-up", 42),
            ("Dubplates", 118),
            ("Jungle classics", 76),
            ("Steppers", 64),
            ("Lovers rock", 51),
            ("Sunday", 38),
        ];
        let mut crates: Vec<slktr_core::library::CustomCrate> = names
            .iter()
            .map(|(name, count)| slktr_core::library::CustomCrate {
                name: (*name).into(),
                tracks: vec![PathBuf::new(); *count],
            })
            .collect();
        for index in 7..=31 {
            crates.push(slktr_core::library::CustomCrate {
                name: format!("Crate {index:02}"),
                tracks: vec![PathBuf::new(); 20],
            });
        }
        self.library.custom_crates = crates;

        let stick = made_drive(r"E:\", "DJ STICK", "exFAT", 41_200_000_000, 60_000_000_000);
        let backup = made_drive(r"F:\", "BACKUP", "exFAT", 30_000_000_000, 64_000_000_000);
        let club = made_drive(
            r"F:\\",
            "CLUB USB",
            "FAT32",
            88_000_000_000,
            110_000_000_000,
        );
        let small = made_drive(r"E:\", "DJ STICK", "exFAT", 7_200_000_000, 60_000_000_000);
        let everything = matches!(stage, "usb-other" | "usb-nospace");

        let transfer = &mut self.transfer;
        transfer.tab = Tab::Export;
        transfer.export.to = ExportTo::Usb;
        transfer.export.everything = everything;
        transfer.export.chosen.clear();
        if !everything {
            for name in ["Friday warm-up", "Dubplates", "Jungle classics"] {
                transfer.export.chosen.insert(CrateId::Crate(name.into()));
            }
        }
        let usb = &mut transfer.usb;
        usb.searched = true;
        usb.page = UsbPage::Main;
        usb.notice = None;
        usb.done = None;
        usb.stopped = None;
        usb.resume = false;
        usb.replace_lists = false;
        usb.replace_tracks = false;
        usb.lists = UsbLists::DEFAULT;
        usb.drives = DriveList::Ready(vec![stick.clone(), backup.clone()]);
        usb.drive = Some(stick.root.clone());
        let mut shown = sample_shown(&stick, usb.lists);
        usb.plan = UsbPlanState::Ready(Box::new(UsbReady {
            shown: shown.clone(),
            plan: None,
            staged: true,
        }));
        let mut view = View::Page;
        let mut ask = None;

        match stage {
            "usb-other" => {
                usb.lists.serato = true;
                usb.drives = DriveList::Ready(vec![club.clone(), stick.clone()]);
                usb.drive = Some(club.root.clone());
                shown = sample_shown(&club, usb.lists);
                shown.lists.serato = false;
                shown.left_out = vec![
                    (CoreList::Serato, LeftOut::OtherLibrary),
                    (CoreList::EngineDj, LeftOut::OtherLibrary),
                ];
                shown.has_pioneer = true;
                shown.new = 640;
                shown.unchanged = 0;
                shown.renamed = 9;
                shown.newer = 81;
                shown.missing = 0;
                shown.too_large = 0;
                shown.ready = 640;
                shown.total = 640;
                shown.playlists = 31;
                shown.earlier = 0;
                shown.needed = 19_600_000_000;
                shown.rows_new = listed(&["Dread Ting", "Zion Sound"]);
                shown.rows_names = sample_names();
                shown.rows_newer = sample_newer();
                shown.rows_missing.clear();
                usb.plan = UsbPlanState::Ready(Box::new(UsbReady {
                    shown: shown.clone(),
                    plan: None,
                    staged: true,
                }));
            }
            "usb-both" => {
                usb.lists.serato = true;
                if let UsbPlanState::Ready(r) = &mut usb.plan {
                    r.shown.lists = usb.lists;
                }
            }
            "usb-engine" => {
                usb.lists.engine_dj = true;
                if let UsbPlanState::Ready(r) = &mut usb.plan {
                    r.shown.lists = usb.lists;
                }
            }
            "usb-changed" | "usb-changed-ask" => {
                usb.lists.serato = true;
                shown = sample_shown(&stick, usb.lists);
                shown.new = 118;
                shown.unchanged = 111;
                shown.changed = 3;
                shown.renamed = 0;
                shown.newer = 0;
                shown.missing = 0;
                shown.rows_changed =
                    listed(&["Ragga Rollers", "Steppers Version Dub", "King Roots"]);
                shown.changed_lists = vec![
                    "_Serato_/Subcrates/Friday warm-up.crate".into(),
                    "_Serato_/Subcrates/Dubplates.crate".into(),
                ];
                if stage == "usb-changed-ask" {
                    usb.replace_lists = true;
                    ask = Some(PendingModal::ReplaceUsbLists);
                }
                usb.plan = UsbPlanState::Ready(Box::new(UsbReady {
                    shown: shown.clone(),
                    plan: None,
                    staged: true,
                }));
            }
            "usb-nospace" => {
                usb.drives = DriveList::Ready(vec![small.clone(), backup.clone()]);
                usb.drive = Some(small.root.clone());
                shown = sample_shown(&small, usb.lists);
                shown.new = 640;
                shown.unchanged = 0;
                shown.renamed = 9;
                shown.newer = 81;
                shown.missing = 0;
                shown.ready = 640;
                shown.total = 640;
                shown.playlists = 31;
                shown.needed = 19_600_000_000;
                shown.fits = false;
                shown.earlier = 0;
                usb.plan = UsbPlanState::Ready(Box::new(UsbReady {
                    shown: shown.clone(),
                    plan: None,
                    staged: true,
                }));
            }
            "usb-nodrive" => {
                usb.drives = DriveList::Ready(Vec::new());
                usb.drive = None;
                usb.plan = UsbPlanState::Waiting;
            }
            "usb-newer" => view = View::UsbList(UsbPage::Newer),
            "usb-names" => view = View::UsbList(UsbPage::Names),
            "usb-copying" => {
                transfer.usb_live.apply(&UsbProgress {
                    step: UsbStep::Music,
                    done: 54,
                    total: 118,
                    bytes: 1_430_000_000,
                    all_bytes: 3_100_000_000,
                    name: "Dread Ting.flac".into(),
                });
                view = View::UsbCopying;
            }
            "usb-done" => {
                let done = UsbDone {
                    drive: stick.clone(),
                    tracks: 232,
                    crates: 3,
                    copied: 118,
                    unchanged: 114,
                    kept: 0,
                    failed: Vec::new(),
                    missing: 2,
                    m3u8: 3,
                    list_kinds: vec![CoreList::Rekordbox],
                    kept_lists: Vec::new(),
                    copies: None,
                    warnings: Warnings::default(),
                    earlier: 14,
                };
                usb.done = Some(done.clone());
                view = View::UsbDone(Box::new(done));
            }
            "usb-cancelled" | "usb-removed" | "usb-otherdrive" | "usb-full" => {
                let stop = match stage {
                    "usb-cancelled" => UsbStop::Cancelled,
                    "usb-removed" => UsbStop::Removed,
                    "usb-otherdrive" => UsbStop::OtherDrive,
                    _ => UsbStop::Full,
                };
                let stopped = UsbStopped {
                    drive: stick.clone(),
                    stop,
                    copied: 54,
                    total: 118,
                };
                usb.stopped = Some(stopped.clone());
                view = View::UsbStopped(Box::new(stopped));
            }
            _ => {}
        }
        transfer.view = view;
        transfer.new_run();
        self.open_editor(Editor::Transfer);
        if let Some(modal) = ask {
            self.ask(modal);
        }
    }
}
