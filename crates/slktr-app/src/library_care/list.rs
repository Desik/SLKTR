//! The tracks behind each scan and audit result.
use super::*;
use slktr_core::health::HealthIssue;
use slktr_core::i18n::{Text, TextKey, say};
use slktr_core::relink::DuplicateGroup;
use slktr_core::track_meta::path_cache_key;
use std::collections::HashMap;

/// One result on the Library page. The first five are in the order the scan counts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListKind {
    Missing,
    Unreadable,
    Duplicates,
    Orphans,
    Artwork,
    Audio,
}

pub(super) struct Finding {
    pub path: PathBuf,
    pub reason: Text,
    /// Was in the library when it was found. It leaves the list when it leaves the library.
    pub in_library: bool,
}

impl Finding {
    pub fn new(path: PathBuf, reason: impl Into<Text>) -> Self {
        Self {
            path,
            reason: reason.into(),
            in_library: false,
        }
    }
}

#[derive(Default)]
pub(super) struct ScanResults {
    pub findings: [Vec<Finding>; 5],
    pub groups: usize,
}

impl ScanResults {
    /// Blocks: it checks whether the drive of each missing file is there.
    pub fn new(issues: Vec<HealthIssue>, groups: Vec<DuplicateGroup>) -> Self {
        let mut results = Self {
            groups: groups.len(),
            ..Self::default()
        };
        let mut drives = HashMap::new();
        for issue in issues {
            let (kind, path, reason) = match issue {
                HealthIssue::MissingFile(path) => {
                    let root = path.ancestors().last().unwrap_or(&path).to_path_buf();
                    let connected = !path.is_absolute()
                        || *drives
                            .entry(root)
                            .or_insert_with_key(|root: &PathBuf| root.exists());
                    let reason = if connected {
                        TextKey::MessageFileNotFound
                    } else {
                        TextKey::MessageDriveIsNotConnected
                    };
                    (ListKind::Missing, path, reason)
                }
                HealthIssue::EmptyFile(path) => {
                    (ListKind::Unreadable, path, TextKey::MessageFileIsEmpty)
                }
                HealthIssue::UnreadableHeader(path) => {
                    (ListKind::Unreadable, path, TextKey::MessageFileCannotBeRead)
                }
                HealthIssue::OrphanedReference {
                    table, path_key, ..
                } => {
                    let reason = match table.as_str() {
                        "track_tags" => TextKey::MessageTagsWithoutALibraryTrack,
                        "crate_tracks" => TextKey::MessageCrateEntryWithoutALibraryTrack,
                        "prepare_tracks" => TextKey::MessageQueueEntryWithoutALibraryTrack,
                        "deck_tracks" => TextKey::MessageDeckListEntryWithoutALibrary,
                        _ => TextKey::MessageDeckTrackThatIsNotIn,
                    };
                    (ListKind::Orphans, path_key.into(), reason)
                }
                HealthIssue::DeadArtEntry(path) => (
                    ListKind::Artwork,
                    path,
                    TextKey::MessagePictureIsEmptyOrDamaged,
                ),
            };
            results.findings[kind as usize].push(Finding::new(path, reason));
        }
        for (index, group) in groups.into_iter().enumerate() {
            let reason = say::MessageIdenticalFilesGroup { number: index + 1 }.say();
            results.findings[ListKind::Duplicates as usize].extend(
                group
                    .paths
                    .into_iter()
                    .map(|path| Finding::new(path, reason.clone())),
            );
        }
        results
    }
}

/// What the last audio audit found.
#[derive(Default)]
pub(super) struct AuditResults {
    pub flagged: Vec<Finding>,
    pub checked: usize,
    pub total: usize,
    pub finished_at: String,
}

/// `16 kHz`, or `15.5 kHz` when the audit was that precise.
pub(super) fn cutoff_reason(cutoff_hz: u32) -> Text {
    let tenths = (cutoff_hz + 50) / 100;
    let khz = match tenths % 10 {
        0 => (tenths / 10).to_string(),
        rest => format!("{}.{rest}", tenths / 10),
    };
    say::MessageLittleSoundAboveKhz { khz: &khz }.say()
}

impl State {
    /// How many results of one kind there are. `None` until it was checked.
    pub(crate) fn care_count(&self, kind: ListKind) -> Option<usize> {
        match kind {
            ListKind::Audio => Some(self.care.audit.as_ref()?.flagged.len()),
            ListKind::Duplicates => Some(self.care.scan.as_ref()?.groups),
            _ => Some(self.care.scan.as_ref()?.findings[kind as usize].len()),
        }
    }

    pub(crate) fn last_audit(&self) -> Option<&str> {
        Some(self.care.audit.as_ref()?.finished_at.as_str())
    }

    pub(super) fn mark_in_library(&self, findings: &mut [Finding]) {
        if findings.is_empty() {
            return;
        }
        let known = self.library_titles();
        for finding in findings {
            finding.in_library = known.contains_key(&path_cache_key(&finding.path));
        }
    }

    fn library_titles(&self) -> HashMap<String, &str> {
        self.library
            .entries
            .iter()
            .map(|entry| (path_cache_key(&entry.path), entry.title.as_str()))
            .collect()
    }

    pub(crate) fn care_open_list(&mut self, kind: ListKind) {
        if !self.settings_showing(SettingsTab::Library) || self.confirmation().is_some() {
            return;
        }
        let findings = match kind {
            ListKind::Audio => self.care.audit.as_ref().map(|audit| &audit.flagged),
            _ => self
                .care
                .scan
                .as_ref()
                .map(|scan| &scan.findings[kind as usize]),
        };
        let Some(findings) = findings else {
            return;
        };
        let titles = self.library_titles();
        let rows: Vec<_> = findings
            .iter()
            .filter_map(|finding| {
                let title = titles.get(&path_cache_key(&finding.path));
                if finding.in_library && title.is_none() {
                    return None;
                }
                // Keys and paths from another system can use either separator.
                let path = finding.path.to_string_lossy();
                let (folder, file) = path.rsplit_once(['/', '\\']).unwrap_or(("", &path));
                Some(ReviewRow {
                    name: title
                        .filter(|title| !title.is_empty())
                        .map_or(file, |title| title)
                        .into(),
                    detail: folder.into(),
                    note: finding.reason.clone(),
                    ..ReviewRow::default()
                })
            })
            .collect();
        self.care.action = None;
        self.care.review = self.list_review(kind, rows);
        self.open_editor(Editor::LibraryCare);
    }

    fn list_review(&self, kind: ListKind, rows: Vec<ReviewRow>) -> Review {
        let count = rows.len();
        let last_scan = || {
            say::LibraryHealthLastScan {
                time: Text::each(|locale| day_and_time(locale, &self.care.last_scan)),
            }
            .say()
        };
        let (title, subtitle, footer, apply) = match kind {
            ListKind::Missing => (
                TextKey::TransferMissingFiles3,
                match count {
                    0 => TextKey::MessageTracksThatPointToAFile.into(),
                    1 => TextKey::Message1TrackPointsToAFile.into(),
                    _ => say::MessageTracksPointToAFileSlktr { count: &count }.say(),
                },
                TextKey::MessageTagsCratesAndHotCuesAre.into(),
                Some(TextKey::LibrarySmartRelink),
            ),
            ListKind::Unreadable => (
                TextKey::MessageEmptyOrUnreadableFiles,
                TextKey::MessageSlktrCannotReadTheAudioIn.into(),
                TextKey::MessageTryThemInAnotherPlayerOr.into(),
                None,
            ),
            ListKind::Duplicates => (
                TextKey::MessageDuplicateFiles,
                TextKey::MessageLibraryEntriesWhoseFilesAreIdentical.into(),
                TextKey::MessageYouReviewEachGroupBeforeAnything.into(),
                Some(TextKey::LibraryMergeDuplicates),
            ),
            ListKind::Orphans => (
                TextKey::MessageOrphanedRecords,
                TextKey::MessageLibraryRecordsThatHaveLostTheir.into(),
                last_scan(),
                None,
            ),
            ListKind::Artwork => (
                TextKey::MessageStaleArtworkEntries,
                TextKey::MessageSavedCoverPicturesThatSlktrCannot.into(),
                TextKey::MessageYourMusicFilesAreNotAffected.into(),
                None,
            ),
            ListKind::Audio => {
                let (checked, total) = self
                    .care
                    .audit
                    .as_ref()
                    .map_or((0, 0), |audit| (audit.checked, audit.total));
                (
                    TextKey::MessagePossibleBandwidthLimits,
                    TextKey::MessageTheseTracksHaveLittleSoundAbove.into(),
                    say::MessageCheckedOfTracks {
                        checked: &checked,
                        total: &total,
                    }
                    .say(),
                    None,
                )
            }
        };
        let empty = rows.is_empty();
        Review {
            kind: Kind::List(kind),
            title: title.into(),
            subtitle,
            summary: match kind {
                ListKind::Audio if !empty => TextKey::MessageThisCanBeNormalForOld.into(),
                _ => Text::default(),
            },
            footer: if empty && kind != ListKind::Audio {
                last_scan()
            } else {
                footer
            },
            enabled: !empty && apply.is_some(),
            apply: apply
                .filter(|_| !empty)
                .map_or_else(Text::default, Text::from),
            rows,
            ..Review::default()
        }
    }

    /// Leaves the list for the tool that fixes what it shows.
    pub(crate) fn care_fix_list(&mut self, tx: &mut rune::Tx) {
        let Some(Kind::List(kind)) = self.care_review().map(|review| review.kind) else {
            return;
        };
        if self.library_job_busy() {
            return;
        }
        self.close_editor();
        match kind {
            ListKind::Missing => self.care_relink(tx),
            ListKind::Duplicates => self.care_merge(),
            _ => {}
        }
    }
}
