//! `library tag`.

use super::OpResult;
use super::catalog::Catalog;
use super::report::TagReport;
use crate::db::{LibraryDb, LibrarySnapshot, TrackTags};
use crate::track_meta::TrackAnalysisCache;
use std::path::Path;

/// Edits to one track. `None` leaves a field alone and a blank value clears it.
#[derive(Clone, Debug, Default)]
pub struct TagArgs {
    /// Path key, or relative or absolute file path.
    pub track: String,
    pub genre: Option<String>,
    pub riddim: Option<String>,
    pub add_tags: Vec<String>,
    pub remove_tags: Vec<String>,
    /// Replaces all tags before the other edits.
    pub set_tags: Option<Vec<String>>,
}

/// Removal happens before addition, so one call can replace a tag.
fn apply(edit: &mut TrackTags, args: &TagArgs) {
    if let Some(genre) = &args.genre {
        edit.genre = Some(genre.clone());
    }
    if let Some(riddim) = &args.riddim {
        edit.riddim = Some(riddim.clone());
    }
    if let Some(tags) = &args.set_tags {
        edit.tags.clone_from(tags);
    }
    let fold = |tag: &str| tag.trim().to_lowercase();
    edit.tags
        .retain(|tag| !args.remove_tags.iter().any(|gone| fold(gone) == fold(tag)));
    for added in &args.add_tags {
        if !edit.tags.iter().any(|tag| fold(tag) == fold(added)) {
            edit.tags.push(added.clone());
        }
    }
}

/// The form the database stores.
fn normalized(path: &Path, tags: TrackTags) -> TrackTags {
    let mut cache = TrackAnalysisCache::new();
    cache.set_track_tags(path, tags.genre, tags.riddim, tags.tags);
    cache
        .get(path)
        .map_or_else(TrackTags::default, |a| TrackTags {
            genre: a.genre.clone(),
            riddim: a.riddim.clone(),
            tags: a.tags.clone(),
        })
}

/// Applies `args` in one transaction, so concurrent edits by other processes are kept.
pub fn run(db: &mut LibraryDb, snapshot: &LibrarySnapshot, args: &TagArgs) -> OpResult<TagReport> {
    let catalog = Catalog::new(snapshot);
    let key = catalog.resolve(&args.track)?;
    let changed = edit(db, &catalog, &key, args)?;
    let after = db.load()?;
    Ok(TagReport {
        track: Catalog::new(&after).info(&key),
        changed,
    })
}

/// Returns whether genre, riddim or tags changed.
fn edit(db: &mut LibraryDb, catalog: &Catalog<'_>, key: &str, args: &TagArgs) -> OpResult<bool> {
    let path = catalog.path(key);
    let current = normalized(&path, catalog.tags(key));
    let mut preview = current.clone();
    apply(&mut preview, args);
    let preview = normalized(&path, preview);

    if let Some(seed) = catalog.seed(key) {
        if preview == current {
            return Ok(false);
        }
        db.merge_analysis(&path, seed.fingerprint, seed)?;
    }
    let mut before = TrackTags::default();
    let after = db.edit_track_tags(&path, |tags| {
        before = tags.clone();
        apply(tags, args);
    })?;
    if let Some(after) = after {
        return Ok(before != after);
    }
    // Known only from an imported crate: there is no row to edit yet.
    if preview == current {
        return Ok(false);
    }
    db.set_track_tags(
        &path,
        preview.genre.as_deref(),
        preview.riddim.as_deref(),
        &preview.tags,
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_edits_remove_before_adding_and_ignore_case() {
        let args = TagArgs {
            track: String::new(),
            genre: Some("  ".into()),
            riddim: None,
            add_tags: vec!["Heavy".into(), "ROOTS".into(), "dub".into()],
            remove_tags: vec!["DUB".into()],
            set_tags: None,
        };
        let mut tags = TrackTags {
            genre: Some("Reggae".into()),
            riddim: Some("Sleng Teng".into()),
            tags: vec!["Dub".into(), "Roots".into()],
        };
        apply(&mut tags, &args);
        let tags = normalized(Path::new("a.wav"), tags);
        assert_eq!(tags.genre, None);
        assert_eq!(tags.riddim.as_deref(), Some("Sleng Teng"));
        assert_eq!(tags.tags, ["Roots", "Heavy", "dub"]);
    }
}
