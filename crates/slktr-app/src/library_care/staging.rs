//! Display-only fixtures for debug screenshots. No worker jobs or library writes.
use super::*;
use slktr_core::i18n::{TextKey, say};

impl State {
    pub(crate) fn stage_care(&mut self, page: &str) {
        self.stage_backups(page == "none");
        if !matches!(
            page,
            "health"
                | "relink"
                | "merge"
                | "blocked"
                | "restore"
                | "audit"
                | "error"
                | "clear"
                | "reset"
                | "remove"
                | "missing"
                | "bandwidth"
                | "duplicates"
                | "empty"
                | "autodj"
        ) {
            return;
        }
        let now = slktr_core::backup::local_now().unwrap_or_default();
        let today = now.split_once(' ').map_or("", |(date, _)| date);
        self.stage_results(today, page == "empty");
        self.care.last_scan = format!("{today} 14:32");
        match page {
            "missing" | "empty" => return self.care_open_list(ListKind::Missing),
            "bandwidth" => return self.care_open_list(ListKind::Audio),
            "duplicates" => return self.care_open_list(ListKind::Duplicates),
            "autodj" => {
                self.close_settings();
                self.toggle_header_popover(crate::HeaderPopover::Auto);
                self.ask(crate::PendingModal::ClearPlayed);
            }
            "clear" => self.ask(crate::PendingModal::ClearPlayed),
            "reset" => self.ask(crate::PendingModal::ResetLibrary),
            "remove" => self.ask(crate::PendingModal::RemoveFolder(
                r"G:\Music\SLKTR Stress\Dub".into(),
            )),
            "audit" => {
                self.care.auditing = true;
                self.care_status(
                    say::MessageAuditingAudioOf {
                        done: 12,
                        total: 24,
                    }
                    .say(),
                );
            }
            "error" => self.care_fault(
                TextKey::MessageBackupFailed,
                &"create backup destination: The device is not ready. (os error 21)",
            ),
            _ => {}
        }
        let row = |name: &str, detail: Text, target: Text, note: Text, selected: bool| ReviewRow {
            name: name.into(),
            detail,
            target,
            note,
            unsure: !selected,
            selected,
            enabled: true,
        };
        self.care.review = match page {
            "relink" => Review {
                kind: Kind::Relink,
                title: TextKey::MessageReviewSmartRelink.into(),
                subtitle: TextKey::MessageChooseWhichMissingTracksToReconnect.into(),
                path: r"G:\Music\SLKTR Stress".into(),
                rows: [
                    "Dub/Raw Rewind.wav",
                    "Reggae/Ragga Rollers.wav",
                    "Dubplates/Dub Session.wav",
                ]
                .into_iter()
                .enumerate()
                .map(|(i, name)| {
                    row(
                        name,
                        r"D:\Music\SLKTR Stress".into(),
                        name.into(),
                        if i == 2 {
                            TextKey::MessageLowNameMatchesDurationDiffers
                        } else {
                            TextKey::MessageHighNameAndDuration
                        }
                        .into(),
                        i != 2,
                    )
                })
                .collect(),
                summary: TextKey::MessagePathsUpdateForSelectedTracksCrates.into(),
                footer: TextKey::Message1TrackStaysMissing.into(),
                apply: say::MessageRelinkManyTracks { count: 2 }.say(),
                enabled: true,
                ..Default::default()
            },
            "merge" => Review {
                kind: Kind::Merge,
                title: TextKey::MessageReviewDuplicateMerge.into(),
                subtitle: TextKey::LibraryHealthKeepBoth.into(),
                path: "KING TUBBY — DUB SESSION".into(),
                detail: "04:18".into(),
                rows: vec![
                    row(
                        "Dub/Dub Session.wav",
                        TextKey::LibraryHealthSampleWav2Crates3TagsHot.say(),
                        "".into(),
                        "".into(),
                        true,
                    ),
                    row(
                        "Dubplates/Dub Session.wav",
                        TextKey::LibraryHealthSampleWav1Crate2TagsHot.say(),
                        "".into(),
                        "".into(),
                        false,
                    ),
                ],
                summary: TextKey::LibraryHealthSample3CrateMemberships4UniqueTags.say(),
                warning: say::LibraryHealthCueMovesOne { from: 2, to: 3 }.say(),
                footer: TextKey::Message1DuplicateLibraryEntryWillBe.into(),
                apply: say::LibraryHealthMergeDuplicates { count: 1 }.say(),
                enabled: true,
            },
            "blocked" => Review {
                kind: Kind::Merge,
                title: TextKey::MessageReviewDuplicateMerge.into(),
                subtitle: TextKey::LibraryHealthKeepBoth.into(),
                path: "KING TUBBY — DUB SESSION".into(),
                detail: "04:18".into(),
                rows: vec![
                    row(
                        "Dub/Dub Session.wav",
                        TextKey::LibraryHealthSampleWav2Crates3TagsHot.say(),
                        "".into(),
                        "".into(),
                        true,
                    ),
                    row(
                        "Dubplates/Dub Session.wav",
                        TextKey::LibraryHealthSampleWav1Crate2TagsHot.say(),
                        "".into(),
                        "".into(),
                        false,
                    ),
                ],
                summary: TextKey::MessageNothingChangesUntilTheEntriesMatch.into(),
                warning: say::MessageTheseEntriesDifferInMakeThem {
                    fields: TextKey::LibraryHealthSampleGenreAndTitle.say(),
                }
                .say(),
                footer: Text::default(),
                apply: say::LibraryHealthMergeDuplicates { count: 1 }.say(),
                enabled: false,
            },
            "restore" => Review {
                kind: Kind::Restore,
                title: TextKey::MessageReviewBackupRestore.into(),
                subtitle: TextKey::MessageCheckTheBackupAndWhatIt.into(),
                path: r"G:\SLKTR Backups\SLKTR-backup-2026-12-31-140000.zip".into(),
                detail: format!("{today} 14:00"),
                rows: vec![
                    ReviewRow {
                        name: TextKey::MessageLibraryDatabase.into(),
                        target: TextKey::LibraryHealthSample24Tracks4Folders.say(),
                        ..Default::default()
                    },
                    ReviewRow {
                        name: TextKey::MessageAppSettingsAndCustomKeybinds.into(),
                        target: TextKey::LibraryHealthIncluded.into(),
                        ..Default::default()
                    },
                ],
                warning: TextKey::MessageReplacesYourCurrentLibraryAppSettings.into(),
                footer: TextKey::MessageAudioFilesStayOnDisk.into(),
                apply: TextKey::MessageRestoreBackup.into(),
                enabled: true,
                ..Default::default()
            },
            _ => return,
        };
        self.open_editor(Editor::LibraryCare);
    }

    /// Marked as open already, so the real lookup does not replace the sample.
    fn stage_backups(&mut self, none: bool) {
        self.care.backup_page_open = self.settings_showing(SettingsTab::Backup);
        let now = slktr_core::backup::local_now().unwrap_or_default();
        let today = now.split_once(' ').map_or("", |(date, _)| date);
        let samples = [
            (today, "14:32", None, false, 4_200_000),
            (today, "14:00", Some(r"G:\SLKTR Backups"), true, 4_300_000),
            ("2026-12-30", "23:10", None, false, 4_100_000),
            ("2026-12-28", "19:45", None, false, 3_900_000),
            (
                "2026-12-24",
                "11:05",
                Some(r"D:\Gigs\Backups"),
                false,
                3_800_000,
            ),
        ];
        let files = samples.map(|(date, time, folder, zipped, size)| BackupFile {
            path: PathBuf::from(folder.unwrap_or("backups")).join(format!("{date} {time}")),
            made_at: format!("{date} {time}"),
            automatic: folder.is_none(),
            zipped,
            size,
        });
        self.care.backups = Some(if none { Vec::new() } else { files.into() });
    }

    /// `gone` stages missing tracks that left the library after the scan.
    fn stage_results(&mut self, today: &str, gone: bool) {
        use super::list::{AuditResults, Finding, ScanResults, cutoff_reason};
        let find = |path: &str, reason: Text| Finding::new(path.into(), reason);
        let mut missing: Vec<_> = [
            r"D:\Music\SLKTR Stress\Dub\Raw Rewind.wav",
            r"D:\Music\SLKTR Stress\Reggae\Ragga Rollers.wav",
            r"D:\Music\SLKTR Stress\Dubplates\Dub Session.wav",
        ]
        .map(|path| find(path, TextKey::MessageFileNotFound.into()))
        .into();
        missing.extend(
            [
                "Steppers Version Dub",
                "Dread Ting",
                "Echo Thunder",
                "Revelation Flame",
                "Zion Sound",
                "King Roots",
                "Lion Step",
                "Warrior Style",
                "Night Shift Dub",
                "Bassline Culture",
                "Roots Radical",
            ]
            .map(|name| {
                find(
                    &format!(r"F:\Gig Drive\Dub\{name}.wav"),
                    TextKey::MessageDriveIsNotConnected.into(),
                )
            }),
        );
        for finding in &mut missing {
            finding.in_library = gone;
        }
        self.care.scan = Some(ScanResults {
            findings: [
                missing,
                vec![find(
                    r"D:\Music\SLKTR Stress\Dub\Take 3.wav",
                    TextKey::MessageFileIsEmpty.into(),
                )],
                vec![
                    find(
                        r"D:\Music\SLKTR Stress\Dub\Dub Session.wav",
                        say::MessageIdenticalFilesGroup { number: 1 }.say(),
                    ),
                    find(
                        r"D:\Music\SLKTR Stress\Dubplates\Dub Session.wav",
                        say::MessageIdenticalFilesGroup { number: 1 }.say(),
                    ),
                ],
                Vec::new(),
                ["a41f.jpg", "c07b.png"]
                    .map(|name| find(name, TextKey::MessagePictureIsEmptyOrDamaged.into()))
                    .into(),
            ],
            groups: 1,
        });
        self.care.audit = Some(AuditResults {
            flagged: [
                (r"Dub\Echo Thunder.wav", 16_000),
                (r"Reggae\Revelation Flame.wav", 16_000),
                (r"Reggae\Zion Sound.wav", 15_000),
                (r"Dubplates\King Roots.wav", 11_000),
            ]
            .map(|(name, hz)| find(&format!(r"D:\Music\SLKTR Stress\{name}"), cutoff_reason(hz)))
            .into(),
            checked: 24,
            total: 24,
            finished_at: format!("{today} 14:40"),
        });
    }
}
