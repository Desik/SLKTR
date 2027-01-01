use super::*;
use slktr_core::db::LibraryDb;
use slktr_core::i18n::{TextKey, reason};
use slktr_core::relink::{
    DuplicateMergePreview, RelinkIssue, RelinkPreview, RelinkRow, apply_duplicate_merge,
    apply_relink, detect_duplicates, preview_duplicate_merge, preview_smart_relink,
};
use slktr_core::say;
use slktr_core::track_meta::path_cache_key;
use std::collections::BTreeSet;
use std::path::Path;

pub(super) enum Repair {
    Relink(RelinkPreview),
    Merge {
        paths: Vec<PathBuf>,
        preview: Box<DuplicateMergePreview>,
    },
}

impl State {
    pub(crate) fn care_merge(&mut self) {
        let cancel = self.care_cancel_flag();
        let result = self.start_library_read(
            TextKey::SayFindingDuplicates,
            move |db| {
                let scan = detect_duplicates(db, &|| cancel.load(Ordering::Relaxed))?;
                let mut blocked = None;
                let mut error = None;
                for group in scan.groups {
                    match merge_preview(db, &group.paths, 0) {
                        Ok(preview) if preview.conflicts().is_empty() => {
                            return Ok(Some((group.paths, preview)));
                        }
                        Ok(preview) => {
                            blocked.get_or_insert((group.paths, preview));
                        }
                        Err(fault) => {
                            error.get_or_insert(fault);
                        }
                    }
                }
                if blocked.is_some() {
                    Ok(blocked)
                } else if let Some(error) = error {
                    Err(error)
                } else if scan.unreadable.is_empty() {
                    Ok(None)
                } else {
                    Err("Some audio files could not be read.".into())
                }
            },
            |state, result| match result {
                Ok(Some((paths, preview))) => state.load_merge_review(paths, preview),
                Ok(None) => state.care_status(TextKey::SayNoDuplicateTracksFound),
                Err(error) => state.care_fault(TextKey::SayCouldNotReviewDuplicates, &error),
            },
        );
        if let Err(error) = result {
            self.care_fault(TextKey::SayCouldNotReviewDuplicates, &error);
        }
    }

    pub(crate) fn care_relink(&mut self, tx: &mut rune::Tx) {
        if self.library_job_busy() {
            self.care_status(TextKey::SayWaitForTheCurrentLibraryJob);
            return;
        }
        let options = rune::FileDialogOptions {
            title: TextKey::SayChooseAFolderToSearchFor
                .text(self.settings.locale)
                .into(),
            ..Default::default()
        };
        tx.open_folder(options, |state: &mut State, result, _| match result {
            Ok(Some(folder)) => {
                let display_path = folder.display().to_string();
                let result = state.start_library_read(
                    TextKey::SayFindingMissingTracks,
                    move |db| {
                        let preview = preview_smart_relink(db, &folder)?;
                        let rows = preview
                            .rows()
                            .iter()
                            .map(|row| relink_row(row, &folder))
                            .collect();
                        Ok((preview, rows))
                    },
                    move |state, result| match result {
                        Ok((preview, rows)) => {
                            let mut review = Review {
                                kind: Kind::Relink,
                                title: TextKey::SayReviewSmartRelink.into(),
                                subtitle: TextKey::SayChooseWhichMissingTracksToReconnect.into(),
                                path: display_path,
                                rows,
                                summary: TextKey::SayPathsUpdateForSelectedTracksCrates.into(),
                                ..Review::default()
                            };
                            update_relink_review(&mut review);
                            state.show_review(review, Action::Repair(Repair::Relink(preview)));
                        }
                        Err(error) => {
                            state.care_fault(TextKey::SayCouldNotFindMissingTracks, &error)
                        }
                    },
                );
                if let Err(error) = result {
                    state.care_fault(TextKey::SayCouldNotFindMissingTracks, &error);
                }
            }
            Ok(None) => {}
            Err(error) => state.care_fault(TextKey::SayCouldNotOpenTheFolderPicker, &error),
        });
    }

    pub(super) fn apply_repair(&mut self, repair: Repair, review: Review) {
        match repair {
            Repair::Relink(mut preview) => {
                let selected: Vec<_> = review.rows.iter().map(|row| row.selected).collect();
                if !selected.contains(&true) {
                    return;
                }
                if let Err(error) = preview.retain_selected(&selected) {
                    self.care_fault(TextKey::SayCouldNotRelinkTracks, &error);
                    return;
                }
                let result = self.start_library_mutation(
                    TextKey::SayRelinkingTracks,
                    move |db| apply_relink(db, &preview),
                    |state, result| match result {
                        Ok(1) => state.care_status(TextKey::SayRelinked1Track),
                        Ok(count) => state.care_status(say!(TextKey::SayRelinkedTracks, &count)),
                        Err(error) => state.care_fault(TextKey::SayCouldNotRelinkTracks, &error),
                    },
                );
                if let Err(error) = result {
                    self.care_fault(TextKey::SayCouldNotRelinkTracks, &error);
                }
            }
            Repair::Merge { preview, .. } => {
                if !review.enabled {
                    return;
                }
                let result = self.start_library_mutation(
                    TextKey::SayMergingDuplicates,
                    // The Apply button accepts the cue moves shown in this preview.
                    move |db| apply_duplicate_merge(db, &preview, true),
                    |state, result| match result {
                        Ok(1) => state.care_status(TextKey::SayMerged1DuplicateEntryBothAudio),
                        Ok(count) => state.care_status(say!(
                            TextKey::SayMergedDuplicateEntriesTheAudioFiles,
                            &count
                        )),
                        Err(error) => state.care_fault(TextKey::SayCouldNotMergeDuplicates, &error),
                    },
                );
                if let Err(error) = result {
                    self.care_fault(TextKey::SayCouldNotMergeDuplicates, &error);
                }
            }
        }
    }

    pub(super) fn select_repair(&mut self, index: usize) {
        if self.library_job_busy()
            || !self
                .care
                .review
                .rows
                .get(index)
                .is_some_and(|row| row.enabled)
        {
            return;
        }
        match &self.care.action {
            Some(Action::Repair(Repair::Relink(_))) => {
                let row = &mut self.care.review.rows[index];
                row.selected = !row.selected;
                update_relink_review(&mut self.care.review);
            }
            Some(Action::Repair(Repair::Merge { paths, .. }))
                if index < paths.len() && !self.care.review.rows[index].selected =>
            {
                let paths = paths.clone();
                let result = self.start_library_read(
                    TextKey::SayUpdatingDuplicateReview,
                    move |db| {
                        let preview = merge_preview(db, &paths, index)?;
                        Ok((paths, preview))
                    },
                    |state, result| {
                        if !matches!(
                            &state.care.action,
                            Some(Action::Repair(Repair::Merge { .. }))
                        ) {
                            return;
                        }
                        match result {
                            Ok((paths, preview)) => state.load_merge_review(paths, preview),
                            Err(error) => {
                                state.care.review.enabled = false;
                                state.care.review.warning =
                                    TextKey::SayCouldNotUpdateThePreviewRun.into();
                                state.log_library_fault(
                                    TextKey::SayCouldNotUpdateThePreview,
                                    &error,
                                );
                            }
                        }
                    },
                );
                if let Err(error) = result {
                    self.care_fault(TextKey::SayCouldNotUpdateTheDuplicateReview, &error);
                }
            }
            _ => {}
        }
    }

    fn load_merge_review(&mut self, paths: Vec<PathBuf>, preview: DuplicateMergePreview) {
        let review = self.merge_review(&paths, &preview);
        self.show_review(
            review,
            Action::Repair(Repair::Merge {
                paths,
                preview: Box::new(preview),
            }),
        );
    }

    fn merge_review(&self, paths: &[PathBuf], preview: &DuplicateMergePreview) -> Review {
        let kept = path_cache_key(preview.kept());
        let mut crates = BTreeSet::new();
        let mut tags = BTreeSet::new();
        let mut cues = BTreeSet::new();
        let mut heading = None;
        let mut length = String::new();
        let mut rows = Vec::new();
        for path in paths {
            let key = path_cache_key(path);
            let selected = key == kept;
            let entry = self
                .library
                .entries
                .iter()
                .find(|entry| path_cache_key(&entry.path) == key);
            if selected || heading.is_none() {
                length =
                    entry
                        .and_then(|entry| entry.duration)
                        .map_or_else(String::new, |seconds| {
                            let seconds = seconds.max(0.0).round() as u64;
                            format!("{:02}:{:02}", seconds / 60, seconds % 60)
                        });
                heading = entry.map(|entry| match &entry.artist {
                    Some(artist) if !artist.is_empty() => format!("{artist} — {}", entry.title),
                    _ => entry.title.clone(),
                });
            }
            let in_crates: Vec<_> = self
                .library
                .custom_crates
                .iter()
                .filter(|list| list.tracks.iter().any(|track| path_cache_key(track) == key))
                .map(|list| list.name.clone())
                .collect();
            let analysis = self.analysis_cache.get(path);
            let own_tags = analysis.map_or(&[][..], |analysis| &analysis.tags);
            let own_cues: BTreeSet<_> = analysis
                .into_iter()
                .flat_map(|analysis| &analysis.hot_cues)
                .map(|cue| cue.index)
                .collect();
            let format = path
                .extension()
                .map(|extension| extension.to_string_lossy().to_uppercase())
                .unwrap_or_default();
            rows.push(ReviewRow {
                name: short_path(path).into(),
                detail: {
                    let mut detail = Text::from(&format);
                    for part in [
                        counted(
                            in_crates.len() as u64,
                            TextKey::CareCrateOne,
                            TextKey::CareCrateMany,
                        ),
                        counted(
                            own_tags.len() as u64,
                            TextKey::CareTagOne,
                            TextKey::CareTagMany,
                        ),
                        cue_list(&own_cues),
                    ] {
                        detail.push(" · ");
                        detail.push(part);
                    }
                    detail
                },
                selected,
                enabled: true,
                ..Default::default()
            });
            crates.extend(in_crates);
            tags.extend(own_tags.iter().cloned());
            cues.extend(own_cues);
        }
        cues.extend(preview.cue_moves().iter().map(|cue| cue.to));

        let duplicates = paths.len() - 1;
        let blocked = !preview.conflicts().is_empty();
        let warning = if blocked {
            let mut fields: Vec<Text> = Vec::new();
            for conflict in preview.conflicts() {
                let field = conflict_name(&conflict.field);
                if !fields.contains(&field) {
                    fields.push(field);
                }
            }
            fields.sort_by(|a, b| a.en().cmp(b.en()));
            say!(TextKey::SayTheseEntriesDifferInMakeThem, joined(&fields))
        } else {
            preview
                .cue_moves()
                .iter()
                .fold(Text::default(), |mut moves, cue| {
                    if !moves.is_empty() {
                        moves.push(" ");
                    }
                    moves.push(if duplicates == 1 {
                        say!(TextKey::CareCueMovesOne, cue.from + 1, cue.to + 1)
                    } else {
                        say!(
                            TextKey::CareCueMovesIn,
                            cue.from + 1,
                            short_path(&cue.source),
                            cue.to + 1
                        )
                    });
                    moves
                })
        };
        Review {
            kind: Kind::Merge,
            title: TextKey::SayReviewDuplicateMerge.into(),
            subtitle: if duplicates == 1 {
                TextKey::CareKeepBoth
            } else {
                TextKey::CareKeepAll
            }
            .into(),
            path: heading.unwrap_or_else(|| short_path(preview.kept())),
            detail: length,
            rows,
            summary: if blocked {
                TextKey::SayNothingChangesUntilTheEntriesMatch.into()
            } else {
                say!(
                    TextKey::SayAnd,
                    counted(
                        crates.len() as u64,
                        TextKey::CareMembershipOne,
                        TextKey::CareMembershipMany
                    ),
                    counted(
                        tags.len() as u64,
                        TextKey::CareUniqueTagOne,
                        TextKey::CareUniqueTagMany
                    ),
                    cue_list(&cues)
                )
            },
            warning,
            footer: if blocked {
                Text::default()
            } else if duplicates == 1 {
                TextKey::Say1DuplicateLibraryEntryWillBe.into()
            } else {
                say!(
                    TextKey::SayDuplicateLibraryEntriesWillBeRemoved,
                    &duplicates
                )
            },
            apply: counted(
                duplicates as u64,
                TextKey::CareMergeOne,
                TextKey::CareMergeMany,
            ),
            enabled: !blocked,
        }
    }
}

/// Previews keeping the entry at `keep` and merging the rest of the group into it.
fn merge_preview(
    db: &LibraryDb,
    paths: &[PathBuf],
    keep: usize,
) -> Result<DuplicateMergePreview, String> {
    let kept = paths.get(keep).ok_or("Choose an entry to keep")?;
    let others: Vec<_> = paths
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != keep)
        .map(|(_, path)| path.clone())
        .collect();
    preview_duplicate_merge(db, kept, &others)
}

fn joined(words: &[Text]) -> Text {
    let Some((last, first)) = words.split_last() else {
        return Text::default();
    };
    let mut list = Text::default();
    for word in first {
        if !list.is_empty() {
            list.push(", ");
        }
        list.push(word);
    }
    if list.is_empty() {
        last.clone()
    } else {
        say!(TextKey::ExportListAnd, list, last)
    }
}

pub(super) fn counted(count: u64, one: TextKey, many: TextKey) -> Text {
    say!(if count == 1 { one } else { many }, count)
}

/// Hot cue slots as the pads number them, from 1. Runs of three or more are shortened.
fn cue_list(slots: &BTreeSet<u8>) -> Text {
    let mut runs: Vec<(u8, u8)> = Vec::new();
    for slot in slots.iter().map(|slot| slot + 1) {
        match runs.last_mut() {
            Some((_, end)) if *end + 1 == slot => *end = slot,
            _ => runs.push((slot, slot)),
        }
    }
    let runs: Vec<_> = runs
        .into_iter()
        .map(|(start, end)| match end - start {
            0 => start.to_string(),
            1 => format!("{start}, {end}"),
            _ => format!("{start}–{end}"),
        })
        .collect();
    match slots.len() {
        0 => TextKey::SayNoHotCues.into(),
        1 => say!(TextKey::SayHotCue, &runs[0]),
        _ => say!(TextKey::SayHotCues, runs.join(", ")),
    }
}

/// The file with its folder, enough to tell copies apart in a narrow row.
fn short_path(path: &Path) -> String {
    let file = path.file_name().unwrap_or(path.as_os_str());
    path.parent()
        .and_then(Path::file_name)
        .map_or_else(|| file.into(), |folder| Path::new(folder).join(file))
        .display()
        .to_string()
}

fn conflict_name(field: &str) -> Text {
    match field.strip_prefix("analysis.").unwrap_or(field) {
        "saved_loops_json" => TextKey::SaySavedLoops,
        "track_color" => TextKey::CareFieldColor,
        "musical_key" => TextKey::CareFieldKey,
        "duration_secs" => TextKey::CareFieldLength,
        "art_hash" => TextKey::SayCoverArt,
        "bpm" | "bpm_multiplier" => return "BPM".into(),
        "beat_grid" | "downbeat_offset" => TextKey::SayBeatGrid,
        "bpm_confidence" | "key_confidence" | "source" => TextKey::CareFieldAnalysis,
        "title" => TextKey::CareFieldTitle,
        "artist" => TextKey::CareFieldArtist,
        "album" => TextKey::CareFieldAlbum,
        "genre" => TextKey::CareFieldGenre,
        "year" => TextKey::CareFieldYear,
        "comment" | "comments" => TextKey::CareFieldComment,
        "rating" => TextKey::CareFieldRating,
        "tags" => TextKey::CareFieldTags,
        other => return reason(other),
    }
    .into()
}

fn relink_row(row: &RelinkRow, folder: &Path) -> ReviewRow {
    let old = row.old.to_string_lossy();
    let (detail, name) = old.rsplit_once(['/', '\\']).unwrap_or(("", old.as_ref()));
    let candidate = row.candidates.first();
    let note = match row.issue {
        None => TextKey::SayHighNameAndDuration,
        Some(RelinkIssue::NoCandidate) if candidate.is_some() => {
            TextKey::SayLowNameMatchesDurationDiffers
        }
        Some(RelinkIssue::NoCandidate) => TextKey::SayNoMatchFound,
        Some(RelinkIssue::UnavailableDestination) => TextKey::SayProposedFileIsUnavailable,
        Some(RelinkIssue::UnconfirmedDuration) => TextKey::SayLowDurationCouldNotBeConfirmed,
        Some(RelinkIssue::Ambiguous) => TextKey::SayTheSearchDidNotFindA,
        Some(RelinkIssue::DestinationOccupied) => TextKey::SayProposedFileIsAlreadyInThe,
        Some(RelinkIssue::IncompleteSearch) => TextKey::SaySomeFilesCouldNotBeChecked,
        Some(RelinkIssue::UnresolvedTracks) => TextKey::SaySomeTracksStillNeedAMatch,
    };
    let enabled = row.issue.is_none() && candidate.is_some();
    ReviewRow {
        name: name.into(),
        detail: detail.into(),
        target: candidate.map_or_else(
            || "—".into(),
            |candidate| {
                candidate
                    .path
                    .strip_prefix(folder)
                    .unwrap_or(&candidate.path)
                    .display()
                    .to_string()
                    .into()
            },
        ),
        note: note.into(),
        unsure: !enabled,
        selected: enabled,
        enabled,
    }
}

fn update_relink_review(review: &mut Review) {
    let selected = review.rows.iter().filter(|row| row.selected).count();
    review.apply = match selected {
        0 => TextKey::SayRelinkTracks.into(),
        1 => TextKey::SayRelink1Track.into(),
        count => say!(TextKey::SayRelinkManyTracks, &count),
    };
    review.enabled = selected > 0;
    review.footer = match review.rows.len() - selected {
        0 if review.rows.is_empty() => TextKey::SayNoMissingTracksFound.into(),
        0 => TextKey::SayAllMissingTracksAreSelected.into(),
        1 => TextKey::Say1TrackStaysMissing.into(),
        count => say!(TextKey::SayTracksStayMissing, &count),
    };
}
