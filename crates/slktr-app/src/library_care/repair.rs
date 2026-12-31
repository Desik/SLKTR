use super::*;
use slktr_core::db::LibraryDb;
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
            "Finding duplicates",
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
                Ok(None) => state.care_status("No duplicate tracks found."),
                Err(error) => state.care_fault("Could not review duplicates", &error),
            },
        );
        if let Err(error) = result {
            self.care_fault("Could not review duplicates", &error);
        }
    }

    pub(crate) fn care_relink(&mut self, tx: &mut rune::Tx) {
        if self.library_job_busy() {
            self.care_status("Wait for the current library job to finish.");
            return;
        }
        let options = rune::FileDialogOptions {
            title: "Choose a folder to search for missing tracks".into(),
            ..Default::default()
        };
        tx.open_folder(options, |state: &mut State, result, _| match result {
            Ok(Some(folder)) => {
                let display_path = folder.display().to_string();
                let result = state.start_library_read(
                    "Finding missing tracks",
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
                                title: "Review Smart Relink".into(),
                                subtitle: "Choose which missing tracks to reconnect.".into(),
                                path: display_path,
                                rows,
                                summary: "Paths update for selected tracks. Crates, tags and hot cues stay.".into(),
                                ..Review::default()
                            };
                            update_relink_review(&mut review);
                            state.show_review(review, Action::Repair(Repair::Relink(preview)));
                        }
                        Err(error) => state.care_fault("Could not find missing tracks", &error),
                    },
                );
                if let Err(error) = result {
                    state.care_fault("Could not find missing tracks", &error);
                }
            }
            Ok(None) => {}
            Err(error) => state.care_fault("Could not open the folder picker", &error),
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
                    self.care_fault("Could not relink tracks", &error);
                    return;
                }
                let result = self.start_library_mutation(
                    "Relinking tracks",
                    move |db| apply_relink(db, &preview),
                    |state, result| match result {
                        Ok(1) => state.care_status("Relinked 1 track."),
                        Ok(count) => state.care_status(format!("Relinked {count} tracks.")),
                        Err(error) => state.care_fault("Could not relink tracks", &error),
                    },
                );
                if let Err(error) = result {
                    self.care_fault("Could not relink tracks", &error);
                }
            }
            Repair::Merge { preview, .. } => {
                if !review.enabled {
                    return;
                }
                let result = self.start_library_mutation(
                    "Merging duplicates",
                    // The Apply button accepts the cue moves shown in this preview.
                    move |db| apply_duplicate_merge(db, &preview, true),
                    |state, result| match result {
                        Ok(1) => state.care_status(
                            "Merged 1 duplicate entry. Both audio files are still on disk.",
                        ),
                        Ok(count) => state.care_status(format!(
                            "Merged {count} duplicate entries. The audio files are still on disk."
                        )),
                        Err(error) => state.care_fault("Could not merge duplicates", &error),
                    },
                );
                if let Err(error) = result {
                    self.care_fault("Could not merge duplicates", &error);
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
                    "Updating duplicate review",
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
                                    "Could not update the preview. Run Merge Duplicates again."
                                        .into();
                                state.log_library_fault("Could not update the preview", &error);
                            }
                        }
                    },
                );
                if let Err(error) = result {
                    self.care_fault("Could not update the duplicate review", &error);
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
                name: short_path(path),
                detail: format!(
                    "{format} · {} · {} · {}",
                    counted(in_crates.len(), "crate", "crates"),
                    counted(own_tags.len(), "tag", "tags"),
                    cue_list(&own_cues),
                ),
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
            let fields: BTreeSet<_> = preview
                .conflicts()
                .iter()
                .map(|conflict| conflict_name(&conflict.field))
                .collect();
            format!(
                "These entries differ in {}. Make them match, then run Merge Duplicates again.",
                joined(&fields.into_iter().collect::<Vec<_>>())
            )
        } else {
            preview
                .cue_moves()
                .iter()
                .map(|cue| {
                    let from = cue.from + 1;
                    let source = if duplicates == 1 {
                        "The duplicate’s".to_owned()
                    } else {
                        format!("In {}, the", short_path(&cue.source))
                    };
                    format!(
                        "Cue {from} differs. {source} cue {from} moves to free slot {}.",
                        cue.to + 1
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        Review {
            kind: Kind::Merge,
            title: "Review Duplicate Merge".into(),
            subtitle: format!(
                "Choose the library entry to keep. {} audio files stay on disk.",
                if duplicates == 1 { "Both" } else { "All" }
            ),
            path: heading.unwrap_or_else(|| short_path(preview.kept())),
            detail: length,
            rows,
            summary: if blocked {
                "Nothing changes until the entries match.".into()
            } else {
                format!(
                    "{}, {} and {}.",
                    counted(crates.len(), "crate membership", "crate memberships"),
                    counted(tags.len(), "unique tag", "unique tags"),
                    cue_list(&cues),
                )
            },
            warning,
            footer: if blocked {
                String::new()
            } else if duplicates == 1 {
                "1 duplicate library entry will be removed.".into()
            } else {
                format!("{duplicates} duplicate library entries will be removed.")
            },
            apply: format!("Merge {}", counted(duplicates, "Duplicate", "Duplicates")),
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
    let kept = paths.get(keep).ok_or("Choose an entry to keep.")?;
    let others: Vec<_> = paths
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != keep)
        .map(|(_, path)| path.clone())
        .collect();
    preview_duplicate_merge(db, kept, &others)
}

fn joined(words: &[String]) -> String {
    match words {
        [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        _ => words.concat(),
    }
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Hot cue slots as the pads number them, from 1. Runs of three or more are shortened.
fn cue_list(slots: &BTreeSet<u8>) -> String {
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
        0 => "no hot cues".into(),
        1 => format!("hot cue {}", runs[0]),
        _ => format!("hot cues {}", runs.join(", ")),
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

fn conflict_name(field: &str) -> String {
    match field.strip_prefix("analysis.").unwrap_or(field) {
        "saved_loops_json" => "saved loops",
        "track_color" => "color",
        "musical_key" => "key",
        "duration_secs" => "length",
        "art_hash" => "cover art",
        "bpm" | "bpm_multiplier" => "BPM",
        "beat_grid" | "downbeat_offset" => "beat grid",
        "bpm_confidence" | "key_confidence" | "source" => "analysis",
        other => other,
    }
    .to_owned()
}

fn relink_row(row: &RelinkRow, folder: &Path) -> ReviewRow {
    let old = row.old.to_string_lossy();
    let (detail, name) = old.rsplit_once(['/', '\\']).unwrap_or(("", old.as_ref()));
    let candidate = row.candidates.first();
    let note = match row.issue {
        None => "High · name and duration",
        Some(RelinkIssue::NoCandidate) if candidate.is_some() => {
            "Low · name matches, duration differs"
        }
        Some(RelinkIssue::NoCandidate) => "No match found",
        Some(RelinkIssue::UnavailableDestination) => "Proposed file is unavailable",
        Some(RelinkIssue::UnconfirmedDuration) => "Low · duration could not be confirmed",
        Some(RelinkIssue::Ambiguous) => "The search did not find a unique match",
        Some(RelinkIssue::DestinationOccupied) => "Proposed file is already in the library",
        Some(RelinkIssue::IncompleteSearch) => "Some files could not be checked",
        Some(RelinkIssue::UnresolvedTracks) => "Some tracks still need a match",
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
            },
        ),
        note: note.into(),
        selected: enabled,
        enabled,
    }
}

fn update_relink_review(review: &mut Review) {
    let selected = review.rows.iter().filter(|row| row.selected).count();
    review.apply = match selected {
        0 => "Relink Tracks".into(),
        1 => "Relink 1 Track".into(),
        count => format!("Relink {count} Tracks"),
    };
    review.enabled = selected > 0;
    review.footer = match review.rows.len() - selected {
        0 if review.rows.is_empty() => "No missing tracks found.".into(),
        0 => "All missing tracks are selected.".into(),
        1 => "1 track stays missing.".into(),
        count => format!("{count} tracks stay missing."),
    };
}
