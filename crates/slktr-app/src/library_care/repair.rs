use super::*;
use slktr_core::db::LibraryDb;
use slktr_core::i18n::{TextKey, reason, say};
use slktr_core::relink::{
    DuplicateMergePreview, RelinkIssue, RelinkPreview, RelinkRow, apply_duplicate_merge,
    apply_relink, detect_duplicates, preview_duplicate_merge, preview_smart_relink,
};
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
            TextKey::MessageFindingDuplicates,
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
                Ok(None) => state.care_status(TextKey::MessageNoDuplicateTracksFound),
                Err(error) => state.care_fault(TextKey::MessageCouldNotReviewDuplicates, &error),
            },
        );
        if let Err(error) = result {
            self.care_fault(TextKey::MessageCouldNotReviewDuplicates, &error);
        }
    }

    pub(crate) fn care_relink(&mut self, tx: &mut rune::Tx) {
        if self.library_job_busy() {
            self.care_status(TextKey::MessageWaitForTheCurrentLibraryJob);
            return;
        }
        let options = rune::FileDialogOptions {
            title: TextKey::MessageChooseAFolderToSearchFor
                .text(self.settings.locale)
                .into(),
            ..Default::default()
        };
        tx.open_folder(options, |state: &mut State, result, _| match result {
            Ok(Some(folder)) => {
                let display_path = folder.display().to_string();
                let result = state.start_library_read(
                    TextKey::MessageFindingMissingTracks,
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
                                title: TextKey::MessageReviewSmartRelink.into(),
                                subtitle: TextKey::MessageChooseWhichMissingTracksToReconnect
                                    .into(),
                                path: display_path,
                                rows,
                                summary: TextKey::MessagePathsUpdateForSelectedTracksCrates.into(),
                                ..Review::default()
                            };
                            update_relink_review(&mut review);
                            state.show_review(review, Action::Repair(Repair::Relink(preview)));
                        }
                        Err(error) => {
                            state.care_fault(TextKey::MessageCouldNotFindMissingTracks, &error)
                        }
                    },
                );
                if let Err(error) = result {
                    state.care_fault(TextKey::MessageCouldNotFindMissingTracks, &error);
                }
            }
            Ok(None) => {}
            Err(error) => state.care_fault(TextKey::MessageCouldNotOpenTheFolderPicker, &error),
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
                    self.care_fault(TextKey::MessageCouldNotRelinkTracks, &error);
                    return;
                }
                let result = self.start_library_mutation(
                    TextKey::MessageRelinkingTracks,
                    move |db| apply_relink(db, &preview),
                    |state, result| match result {
                        Ok(1) => state.care_status(TextKey::MessageRelinked1Track),
                        Ok(count) => {
                            state.care_status(say::MessageRelinkedTracks { count: &count }.say())
                        }
                        Err(error) => {
                            state.care_fault(TextKey::MessageCouldNotRelinkTracks, &error)
                        }
                    },
                );
                if let Err(error) = result {
                    self.care_fault(TextKey::MessageCouldNotRelinkTracks, &error);
                }
            }
            Repair::Merge { preview, .. } => {
                if !review.enabled {
                    return;
                }
                let result = self.start_library_mutation(
                    TextKey::MessageMergingDuplicates,
                    // The Apply button accepts the cue moves shown in this preview.
                    move |db| apply_duplicate_merge(db, &preview, true),
                    |state, result| match result {
                        Ok(1) => state.care_status(TextKey::MessageMerged1DuplicateEntryBothAudio),
                        Ok(count) => state.care_status(
                            say::MessageMergedDuplicateEntriesTheAudioFiles { count: &count }.say(),
                        ),
                        Err(error) => {
                            state.care_fault(TextKey::MessageCouldNotMergeDuplicates, &error)
                        }
                    },
                );
                if let Err(error) = result {
                    self.care_fault(TextKey::MessageCouldNotMergeDuplicates, &error);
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
                    TextKey::MessageUpdatingDuplicateReview,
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
                                    TextKey::MessageCouldNotUpdateThePreviewRun.into();
                                state.log_library_fault(
                                    TextKey::MessageCouldNotUpdateThePreview,
                                    &error,
                                );
                            }
                        }
                    },
                );
                if let Err(error) = result {
                    self.care_fault(TextKey::MessageCouldNotUpdateTheDuplicateReview, &error);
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
                        say::LibraryHealthCrates {
                            count: in_crates.len(),
                        }
                        .say(),
                        say::LibraryHealthTags {
                            count: own_tags.len(),
                        }
                        .say(),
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
            say::MessageTheseEntriesDifferInMakeThem {
                fields: joined(&fields),
            }
            .say()
        } else {
            preview
                .cue_moves()
                .iter()
                .fold(Text::default(), |mut moves, cue| {
                    if !moves.is_empty() {
                        moves.push(" ");
                    }
                    moves.push(if duplicates == 1 {
                        say::LibraryHealthCueMovesOne {
                            from: cue.from + 1,
                            to: cue.to + 1,
                        }
                        .say()
                    } else {
                        say::LibraryHealthCueMovesIn {
                            from: cue.from + 1,
                            path: short_path(&cue.source),
                            to: cue.to + 1,
                        }
                        .say()
                    });
                    moves
                })
        };
        Review {
            kind: Kind::Merge,
            title: TextKey::MessageReviewDuplicateMerge.into(),
            subtitle: if duplicates == 1 {
                TextKey::LibraryHealthKeepBoth
            } else {
                TextKey::LibraryHealthKeepAll
            }
            .into(),
            path: heading.unwrap_or_else(|| short_path(preview.kept())),
            detail: length,
            rows,
            summary: if blocked {
                TextKey::MessageNothingChangesUntilTheEntriesMatch.into()
            } else {
                say::MessageAnd {
                    list: say::LibraryHealthMemberships {
                        count: crates.len(),
                    }
                    .say(),
                    last: say::LibraryHealthUniqueTags { count: tags.len() }.say(),
                    cues: cue_list(&cues),
                }
                .say()
            },
            warning,
            footer: if blocked {
                Text::default()
            } else if duplicates == 1 {
                TextKey::Message1DuplicateLibraryEntryWillBe.into()
            } else {
                say::MessageDuplicateLibraryEntriesWillBeRemoved { count: &duplicates }.say()
            },
            apply: say::LibraryHealthMergeDuplicates { count: duplicates }.say(),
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
        say::RecordingExportListAnd { list, last }.say()
    }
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
        0 => TextKey::MessageNoHotCues.into(),
        1 => say::MessageHotCue { slots: &runs[0] }.say(),
        _ => say::MessageHotCues {
            slots: runs.join(", "),
        }
        .say(),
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
        "saved_loops_json" => TextKey::MessageSavedLoops,
        "track_color" => TextKey::LibraryHealthFieldColor,
        "musical_key" => TextKey::LibraryHealthFieldKey,
        "duration_secs" => TextKey::LibraryHealthFieldLength,
        "art_hash" => TextKey::MessageCoverArt,
        "bpm" | "bpm_multiplier" => return "BPM".into(),
        "beat_grid" | "downbeat_offset" => TextKey::MessageBeatGrid,
        "bpm_confidence" | "key_confidence" | "source" => TextKey::LibraryHealthFieldAnalysis,
        "title" => TextKey::LibraryHealthFieldTitle,
        "artist" => TextKey::LibraryHealthFieldArtist,
        "album" => TextKey::LibraryHealthFieldAlbum,
        "genre" => TextKey::LibraryHealthFieldGenre,
        "year" => TextKey::LibraryHealthFieldYear,
        "comment" | "comments" => TextKey::LibraryHealthFieldComment,
        "rating" => TextKey::LibraryHealthFieldRating,
        "tags" => TextKey::LibraryHealthFieldTags,
        other => return reason(other),
    }
    .into()
}

fn relink_row(row: &RelinkRow, folder: &Path) -> ReviewRow {
    let old = row.old.to_string_lossy();
    let (detail, name) = old.rsplit_once(['/', '\\']).unwrap_or(("", old.as_ref()));
    let candidate = row.candidates.first();
    let note = match row.issue {
        None => TextKey::MessageHighNameAndDuration,
        Some(RelinkIssue::NoCandidate) if candidate.is_some() => {
            TextKey::MessageLowNameMatchesDurationDiffers
        }
        Some(RelinkIssue::NoCandidate) => TextKey::MessageNoMatchFound,
        Some(RelinkIssue::UnavailableDestination) => TextKey::MessageProposedFileIsUnavailable,
        Some(RelinkIssue::UnconfirmedDuration) => TextKey::MessageLowDurationCouldNotBeConfirmed,
        Some(RelinkIssue::Ambiguous) => TextKey::MessageTheSearchDidNotFindA,
        Some(RelinkIssue::DestinationOccupied) => TextKey::MessageProposedFileIsAlreadyInThe,
        Some(RelinkIssue::IncompleteSearch) => TextKey::MessageSomeFilesCouldNotBeChecked,
        Some(RelinkIssue::UnresolvedTracks) => TextKey::MessageSomeTracksStillNeedAMatch,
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
        0 => TextKey::MessageRelinkTracks.into(),
        1 => TextKey::MessageRelink1Track.into(),
        count => say::MessageRelinkManyTracks { count: &count }.say(),
    };
    review.enabled = selected > 0;
    review.footer = match review.rows.len() - selected {
        0 if review.rows.is_empty() => TextKey::MessageNoMissingTracksFound.into(),
        0 => TextKey::MessageAllMissingTracksAreSelected.into(),
        1 => TextKey::Message1TrackStaysMissing.into(),
        count => say::MessageTracksStayMissing { count: &count }.say(),
    };
}
