//! The dry run: works out everything an import would do, and writes nothing.

use super::details::{Details, Field, StoredTrack};
use super::location::network_host;
use super::model::{ExchangePlaylist, ExchangeTrack, LibraryExchange};
use super::moves::Moves;
use super::volume::KEY;
use super::warning::{WarningKind, Warnings};
use crate::crate_list::is_supported_audio;
use crate::db::{LibraryDb, query, query_params};
use crate::relink::Revision;
use crate::track_meta::{
    AnalysisSource, BpmMultiplier, FileFingerprint, ImportedPlaylist, ImportedTrack, TrackAnalysis,
    normalize_tag_text, path_cache_key,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImportMode {
    /// Adds and updates. Removes nothing.
    #[default]
    Merge,
    /// Also removes what this source brought in earlier and no longer has.
    Mirror,
}

impl ImportMode {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Mirror => "mirror",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImportOptions {
    pub mode: ImportMode,
    /// Network computers the user agreed to open files from. Computers that the library already
    /// uses, and the one the source itself is on, need no permission.
    pub trusted_hosts: Vec<String>,
    /// Files that a Mirror import must keep, such as the ones on a deck and the ones played since
    /// the start. The library does not store those.
    pub in_use: Vec<PathBuf>,
}

/// A Mirror import that would take out much of the library or of its playlists. A shortened file
/// and a real clean-up look the same, so the user has to say which one it is. The numbers are in
/// [`ImportSummary`], next to what the source owned before.
fn is_large(summary: &ImportSummary, in_library: usize) -> bool {
    /// Below this number a removal is easy to read through, whatever part of the source it is.
    const MIN: usize = 20;
    let much = |removed: usize, before: usize| removed >= MIN && removed * 4 >= before;
    much(summary.removed, summary.owned_tracks)
        || much(summary.entries_removed, summary.owned_entries)
        || (summary.removed >= MIN && summary.removed * 2 >= in_library)
}

/// Why a Mirror import removes nothing this time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalBlock {
    /// Parts of the source could not be read.
    IncompleteSource,
    /// The source is empty now, and was not before.
    EmptySource,
}

/// Why a track stays although its source no longer has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KeepReason {
    /// It was in the library before this source brought it.
    NotFromSource,
    /// Another source has it too.
    OtherSource,
    /// It is inside a folder of the library.
    LibraryFolder,
    /// A crate, playlist, deck or the prepare list uses it, or it is in [`ImportOptions::in_use`].
    InUse,
    /// The user changed its details.
    Edited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackAction {
    Add,
    Update,
    Unchanged,
    /// The same file as an earlier track of this source.
    Duplicate,
    /// SLKTR cannot play it.
    Unsupported,
    /// On a network computer without permission. See [`ImportOptions::trusted_hosts`].
    NotOpened,
    /// Removed from the library. The audio file stays on the drive.
    Remove,
    Keep(KeepReason),
}

/// One line of the preview.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackChange {
    pub path: PathBuf,
    pub title: String,
    pub action: TrackAction,
    /// The file was not found. Its details are kept for a later relink.
    pub missing: bool,
    pub changed: Vec<Field>,
    /// Details where the library differs from the source and keeps its own version.
    pub kept: Vec<Field>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportSummary {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub duplicates: usize,
    pub missing: usize,
    pub unsupported: usize,
    pub not_opened: usize,
    pub removed: usize,
    /// Tracks where the library kept its own version of at least one detail.
    pub kept_details: usize,
    pub playlists_added: usize,
    pub playlists_changed: usize,
    pub playlists_removed: usize,
    pub entries_added: usize,
    pub entries_removed: usize,
    /// Tracks that this source had added to the library before this import, and playlist entries
    /// it had made. Only those can be removed.
    pub owned_tracks: usize,
    pub owned_entries: usize,
}

/// What an import will do. Apply it with [`super::apply_import`] through the same open database.
#[derive(Debug)]
pub struct ImportPreview {
    pub(super) exchange: LibraryExchange,
    pub(super) mode: ImportMode,
    pub(super) summary: ImportSummary,
    pub(super) changes: Vec<TrackChange>,
    pub(super) warnings: Warnings,
    pub(super) removal_block: Option<RemovalBlock>,
    pub(super) large_removal: bool,
    pub(super) network_hosts: Vec<String>,
    pub(super) tracks: Vec<PlannedTrack>,
    pub(super) removals: Vec<String>,
    /// Sources keys that a Mirror import releases.
    pub(super) released: Vec<String>,
    pub(super) tree: PlannedTree,
    /// The drive of the source got another letter.
    pub(super) moves: Option<Moves>,
    pub(super) revision: Revision,
}

impl ImportPreview {
    pub fn mode(&self) -> ImportMode {
        self.mode
    }

    pub fn exchange(&self) -> &LibraryExchange {
        &self.exchange
    }

    pub fn summary(&self) -> &ImportSummary {
        &self.summary
    }

    /// One line for each track of the source, then the ones that a Mirror import looked at.
    pub fn changes(&self) -> &[TrackChange] {
        &self.changes
    }

    /// Everything that is lost or needs attention, from reading and from fitting into SLKTR.
    pub fn warnings(&self) -> &Warnings {
        &self.warnings
    }

    pub fn removal_block(&self) -> Option<RemovalBlock> {
        self.removal_block
    }

    /// Set when the import would remove much of the library. [`super::apply_import`] refuses it
    /// until [`Self::accept_large_removal`] is called.
    pub fn large_removal(&self) -> bool {
        self.large_removal
    }

    /// Call this only after the user has seen the numbers and agreed.
    pub fn accept_large_removal(&mut self) {
        self.large_removal = false;
    }

    /// Network computers that need the user's permission first.
    pub fn network_hosts(&self) -> &[String] {
        &self.network_hosts
    }
}

#[derive(Debug)]
pub(super) struct PlannedTrack {
    pub source: usize,
    pub source_key: String,
    pub key: String,
    pub path: PathBuf,
    pub fingerprint: Option<FileFingerprint>,
    /// No row exists yet.
    pub insert: bool,
    /// This import puts the track into the collection.
    pub enters_library: bool,
    pub changed: Vec<Field>,
    pub details: Details,
    pub duration: Option<f64>,
}

#[derive(Debug, Default)]
pub(super) struct PlannedTree {
    pub id: String,
    pub playlists: Vec<ImportedPlaylist>,
    /// Playlist keys with the path keys that this source stands for.
    pub owned: BTreeMap<String, Vec<String>>,
}

/// What an earlier import recorded about one source track.
struct Prior {
    key: String,
    path: PathBuf,
    created: bool,
    last: Option<ExchangeTrack>,
}

/// Compares an exchange with the library. Checks whether files exist, so call it from a worker.
/// `cancelled` stops it with an error. Nothing is written in any case.
pub fn preview_import(
    db: &LibraryDb,
    mut exchange: LibraryExchange,
    options: &ImportOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<ImportPreview, String> {
    let revision = Revision::read(&db.conn)?;
    let conn = db
        .conn
        .unchecked_transaction()
        .map_err(|error| format!("library.db: {error}"))?;
    let source_id = find_source(&conn, &exchange)?;
    if source_id.is_none() {
        check_drive(&conn, &exchange)?;
    }
    let moves = match source_id {
        Some(id) => Moves::plan(&conn, &exchange, id, cancelled)?,
        None => None,
    };
    // The rest sees the library as if its drive had always had this letter. That is tried on a copy
    // in memory, because a change here would lock the library for as long as the files are checked.
    let moved = moves.as_ref().map(|moves| moves.try_on_copy(&conn));
    let moved = moved.transpose()?;
    let library: &Connection = moved.as_ref().unwrap_or(&conn);
    let prior = read_prior(library, source_id)?;
    let complete = exchange.complete;
    for track in &mut exchange.tracks {
        // Where nobody looked, the last known details still stand.
        let prior = prior.get(&path_cache_key(&track.path));
        if let Some(last) = prior.and_then(|prior| prior.last.as_ref()) {
            track.fill_unread(last, complete);
        }
    }
    let mut plan = Planner::new(library, &exchange, options, source_id, prior)?;
    for (index, track) in exchange.tracks.iter().enumerate() {
        if cancelled() {
            return Err("Import cancelled".into());
        }
        plan.track(index, track)?;
    }
    let removal_block = if options.mode == ImportMode::Merge {
        None
    } else if !exchange.complete {
        Some(RemovalBlock::IncompleteSource)
    } else if exchange.tracks.is_empty() && !plan.prior.is_empty() {
        Some(RemovalBlock::EmptySource)
    } else {
        None
    };
    let removing = options.mode == ImportMode::Mirror && removal_block.is_none();
    let tree = plan.tree(removing)?;
    let (removals, released) = if removing {
        plan.removals(&tree, &options.in_use, cancelled)?
    } else {
        Default::default()
    };
    if cancelled() {
        return Err("Import cancelled".into());
    }
    plan.summary.owned_tracks = plan.prior.values().filter(|prior| prior.created).count();
    let in_library: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tracks WHERE in_library = 1",
            [],
            |row| row.get(0),
        )
        .map_err(|error| format!("Count tracks: {error}"))?;
    let large_removal = is_large(&plan.summary, in_library as usize);
    let Planner {
        summary,
        changes,
        warnings,
        network_hosts,
        tracks,
        ..
    } = plan;
    drop(conn);
    revision.check(&db.conn)?;
    Ok(ImportPreview {
        exchange,
        mode: options.mode,
        summary,
        changes,
        warnings,
        removal_block,
        large_removal,
        network_hosts,
        tracks,
        removals,
        released,
        tree,
        moves,
        revision,
    })
}

fn read_prior(conn: &Connection, source_id: Option<i64>) -> Result<HashMap<String, Prior>, String> {
    let Some(id) = source_id else {
        return Ok(HashMap::new());
    };
    let rows = query_params(
        conn,
        "SELECT i.source_key, i.path_key, t.path, i.created, i.source_json
         FROM import_tracks i JOIN tracks t USING (path_key) WHERE i.source_id = ?1",
        [id],
        |row| {
            let json: String = row.get(4)?;
            Ok((
                row.get::<_, String>(0)?,
                Prior {
                    key: row.get(1)?,
                    path: PathBuf::from(row.get::<_, String>(2)?),
                    created: row.get(3)?,
                    last: serde_json::from_str(&json).ok(),
                },
            ))
        },
    )?;
    Ok(rows.into_iter().collect())
}

/// The network computers that the library uses already. They need no new permission.
pub fn library_hosts(db: &LibraryDb) -> Result<Vec<String>, String> {
    let mut hosts: Vec<String> = hosts_of(&db.conn)?.into_iter().collect();
    hosts.sort_unstable();
    Ok(hosts)
}

fn hosts_of(conn: &Connection) -> Result<HashSet<String>, String> {
    let mut hosts = HashSet::new();
    // Path keys of network files start with `//`, and `/0` is the first text after those.
    for sql in [
        "SELECT path FROM tracks WHERE path_key >= '//' AND path_key < '/0' AND in_library = 1",
        "SELECT path FROM library_roots WHERE scope = 'library'",
    ] {
        let paths = query(conn, sql, |row| row.get::<_, String>(0))?;
        hosts.extend(
            paths
                .iter()
                .filter_map(|path| network_host(Path::new(path))),
        );
    }
    Ok(hosts)
}

struct Planner<'a> {
    conn: &'a Connection,
    exchange: &'a LibraryExchange,
    source_id: Option<i64>,
    prior: HashMap<String, Prior>,
    trusted: HashSet<String>,
    summary: ImportSummary,
    changes: Vec<TrackChange>,
    warnings: Warnings,
    network_hosts: Vec<String>,
    tracks: Vec<PlannedTrack>,
    /// For each source track, its place in `tracks`, or the key it would have.
    placed: Vec<Result<usize, String>>,
    by_key: HashMap<String, usize>,
}

impl<'a> Planner<'a> {
    fn new(
        conn: &'a Connection,
        exchange: &'a LibraryExchange,
        options: &ImportOptions,
        source_id: Option<i64>,
        prior: HashMap<String, Prior>,
    ) -> Result<Self, String> {
        let mut trusted: HashSet<String> = options
            .trusted_hosts
            .iter()
            .map(|host| host.to_lowercase())
            .collect();
        trusted.extend(network_host(&exchange.source.path));
        trusted.extend(hosts_of(conn)?);
        Ok(Self {
            conn,
            exchange,
            source_id,
            prior,
            trusted,
            summary: ImportSummary::default(),
            changes: Vec::with_capacity(exchange.tracks.len()),
            warnings: exchange.warnings.clone(),
            network_hosts: Vec::new(),
            tracks: Vec::new(),
            placed: Vec::with_capacity(exchange.tracks.len()),
            by_key: HashMap::new(),
        })
    }

    fn change(&mut self, track: &ExchangeTrack, path: PathBuf, action: TrackAction) -> usize {
        self.changes.push(TrackChange {
            title: title_of(track),
            path,
            action,
            missing: false,
            changed: Vec::new(),
            kept: Vec::new(),
        });
        self.changes.len() - 1
    }

    fn track(&mut self, index: usize, track: &ExchangeTrack) -> Result<(), String> {
        let source_key = path_cache_key(&track.path);
        if !supported(&track.path) {
            self.summary.unsupported += 1;
            self.warnings.add(
                WarningKind::UnsupportedAudio,
                track.path.display().to_string(),
            );
            self.change(track, track.path.clone(), TrackAction::Unsupported);
            self.placed.push(Err(source_key));
            return Ok(());
        }
        // An earlier import knows this track, perhaps under the path where RELINK found it or
        // where a duplicate was merged.
        let prior = self.prior.get(&source_key);
        let path = prior.map_or(&track.path, |prior| &prior.path).clone();
        let key = prior.map_or(&source_key, |prior| &prior.key).clone();
        if let Some(&first) = self.by_key.get(&key) {
            self.summary.duplicates += 1;
            self.change(track, path, TrackAction::Duplicate);
            self.placed.push(Ok(first));
            return Ok(());
        }
        if cfg!(windows)
            && let Some(host) = network_host(&path).filter(|host| !self.trusted.contains(host))
        {
            self.summary.not_opened += 1;
            self.warnings.add(WarningKind::UntrustedNetwork, &host);
            if !self.network_hosts.contains(&host) {
                self.network_hosts.push(host);
            }
            self.change(track, path, TrackAction::NotOpened);
            self.placed.push(Err(key));
            return Ok(());
        }
        let fingerprint = std::fs::metadata(&path)
            .ok()
            .filter(std::fs::Metadata::is_file)
            .map(|metadata| FileFingerprint::from_metadata(&metadata));
        let last = prior.and_then(|prior| prior.last.as_ref()).map(Details::of);
        let stored = StoredTrack::read(self.conn, &key)?;
        let new = Details::of(track);
        Details::warn(track, &mut self.warnings);

        let describes = self.exchange.format.describes_tracks();
        let insert = stored.is_none();
        let was_in_library = stored.as_ref().is_some_and(|stored| stored.in_library);
        let enters_library = fingerprint.is_some() && !was_in_library;
        let (details, mut changed, kept, duration) = match stored {
            Some(stored) if describes => {
                let mut new = new;
                if stored.foreign_loops {
                    self.warnings
                        .add(WarningKind::UnreadableLoops, title_of(track));
                    new.loops = Vec::new();
                }
                let mut details = stored.details;
                let (changed, kept) = details.settle(last.as_ref(), &new);
                (details, changed, kept, stored.duration)
            }
            Some(stored) => (stored.details, Vec::new(), Vec::new(), stored.duration),
            None => (new, Vec::new(), Vec::new(), None),
        };
        // Cues this source had before that the row no longer needs are settled above. A row that
        // exists only for a crate counts as new when its file joins the collection.
        let action = if insert || enters_library {
            TrackAction::Add
        } else if changed.is_empty() {
            TrackAction::Unchanged
        } else {
            TrackAction::Update
        };
        match action {
            TrackAction::Add => self.summary.added += 1,
            TrackAction::Update => self.summary.updated += 1,
            _ => self.summary.unchanged += 1,
        }
        self.summary.missing += usize::from(fingerprint.is_none());
        self.summary.kept_details += usize::from(!kept.is_empty());
        let line = self.change(track, path.clone(), action);
        self.changes[line].missing = fingerprint.is_none();
        self.changes[line].changed.clone_from(&changed);
        self.changes[line].kept = kept;
        changed.dedup();

        self.by_key.insert(key.clone(), self.tracks.len());
        self.placed.push(Ok(self.tracks.len()));
        self.tracks.push(PlannedTrack {
            source: index,
            source_key,
            key,
            path,
            fingerprint,
            insert,
            enters_library,
            changed,
            details,
            duration: duration.or(track.duration),
        });
        Ok(())
    }

    // ── Playlists ─────────────────────────────────────────────────────────────────────────

    /// Joins the source's playlists with the tree that is stored for it. The library's own crates
    /// are never part of this.
    fn tree(&mut self, removing: bool) -> Result<PlannedTree, String> {
        let id = tree_id(self.exchange);
        let stored: Option<String> = self
            .conn
            .query_row(
                "SELECT playlists_json FROM imported_crates WHERE scope = 'library' AND id = ?1",
                [&id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| format!("Read imported playlists: {error}"))?;
        let stored: Vec<ImportedPlaylist> = match stored {
            Some(json) => serde_json::from_str(&json)
                .map_err(|error| format!("Imported playlists {id} are damaged: {error}"))?,
            None => Vec::new(),
        };
        let mut owned: BTreeMap<String, HashSet<String>> = BTreeMap::new();
        if let Some(id) = self.source_id {
            for playlist in query_params(
                self.conn,
                "SELECT playlist_key FROM import_playlists WHERE source_id = ?1",
                [id],
                |row| row.get::<_, String>(0),
            )? {
                owned.insert(playlist, HashSet::new());
            }
            for (playlist, track) in query_params(
                self.conn,
                "SELECT playlist_key, path_key FROM import_playlist_tracks WHERE source_id = ?1",
                [id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )? {
                owned.entry(playlist).or_default().insert(track);
            }
        }
        self.summary.owned_entries = owned.values().map(HashSet::len).sum();
        let mut tree = PlannedTree {
            id,
            ..PlannedTree::default()
        };
        let mut joiner = Joiner {
            planner: self,
            owned: &owned,
            removing,
            result: &mut tree.owned,
        };
        tree.playlists = joiner.level(&self_playlists(joiner.planner), stored, "");
        Ok(tree)
    }

    // ── Mirror ────────────────────────────────────────────────────────────────────────────

    /// The tracks a Mirror import takes out of the library, and the source keys it forgets.
    fn removals(
        &mut self,
        tree: &PlannedTree,
        in_use: &[PathBuf],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Vec<String>, Vec<String>), String> {
        let present: HashSet<String> = self
            .exchange
            .tracks
            .iter()
            .map(|track| path_cache_key(&track.path))
            .collect();
        let mut gone: Vec<(&String, &Prior)> = self
            .prior
            .iter()
            .filter(|(source_key, _)| !present.contains(*source_key))
            .collect();
        gone.sort_by_key(|(source_key, _)| *source_key);
        if gone.is_empty() {
            return Ok(Default::default());
        }
        let folders: Vec<String> = query(
            self.conn,
            "SELECT path_key FROM library_roots WHERE scope != 'excluded'",
            |row| row.get(0),
        )?;
        let mut used: HashSet<String> = in_use.iter().map(|path| path_cache_key(path)).collect();
        collect_keys(&tree.playlists, &mut used);
        for (scope, id, json) in query(
            self.conn,
            "SELECT scope, id, playlists_json FROM imported_crates",
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )? {
            if scope == "library" && id == tree.id {
                continue;
            }
            // Playlists that cannot be read might use anything.
            let playlists: Vec<ImportedPlaylist> = serde_json::from_str(&json)
                .map_err(|error| format!("Imported playlists {id} are damaged: {error}"))?;
            collect_keys(&playlists, &mut used);
        }
        let mut removals: Vec<String> = Vec::new();
        let mut released = Vec::new();
        let mut lines = Vec::new();
        for (source_key, prior) in gone {
            if cancelled() {
                return Err("Import cancelled".into());
            }
            released.push(source_key.clone());
            // Two source tracks can stand for one row. It counts once, and stays if one is left.
            if self.by_key.contains_key(&prior.key) || removals.contains(&prior.key) {
                continue;
            }
            let Some(stored) = StoredTrack::read(self.conn, &prior.key)? else {
                continue;
            };
            let keep = self.keep_reason(source_key, prior, &stored, &folders, &used)?;
            if keep.is_none() {
                removals.push(prior.key.clone());
            }
            lines.push(TrackChange {
                path: prior.path.clone(),
                title: prior.last.as_ref().map(title_of).unwrap_or_default(),
                action: keep.map_or(TrackAction::Remove, TrackAction::Keep),
                missing: false,
                changed: Vec::new(),
                kept: Vec::new(),
            });
        }
        self.summary.removed = removals.len();
        self.changes.extend(lines);
        Ok((removals, released))
    }

    fn keep_reason(
        &self,
        source_key: &str,
        prior: &Prior,
        stored: &StoredTrack,
        folders: &[String],
        used: &HashSet<String>,
    ) -> Result<Option<KeepReason>, String> {
        let exists = |sql: &str, id: i64| {
            self.conn
                .prepare_cached(sql)
                .and_then(|mut statement| {
                    statement.query_row(params![prior.key, id], |row| row.get::<_, bool>(0))
                })
                .map_err(|error| format!("Check track use: {error}"))
        };
        let source = self.source_id.unwrap_or_default();
        if !prior.created {
            return Ok(Some(KeepReason::NotFromSource));
        }
        if exists(
            "SELECT EXISTS (SELECT 1 FROM import_tracks WHERE path_key = ?1 AND source_id != ?2)",
            source,
        )? {
            return Ok(Some(KeepReason::OtherSource));
        }
        let inside = |folder: &String| {
            prior.key == *folder
                || prior
                    .key
                    .strip_prefix(folder.as_str())
                    .is_some_and(|rest| folder.ends_with('/') || rest.starts_with('/'))
        };
        if folders.iter().any(inside) {
            return Ok(Some(KeepReason::LibraryFolder));
        }
        // A tree can still have the path from before a move.
        if used.contains(&prior.key)
            || used.contains(source_key)
            || exists(
                "SELECT EXISTS (SELECT 1 FROM crate_tracks WHERE path_key = ?1)
                     OR EXISTS (SELECT 1 FROM prepare_tracks WHERE path_key = ?1)
                     OR EXISTS (SELECT 1 FROM deck_tracks WHERE path_key = ?1)
                     OR EXISTS (SELECT 1 FROM decks WHERE ?1 IN (selected_key, loaded_key))
                     OR ?2 IS NULL",
                source,
            )?
        {
            return Ok(Some(KeepReason::InUse));
        }
        let last_genre = prior.last.as_ref().map(Details::of).and_then(|d| d.genre);
        let own_genre =
            stored.details.genre.as_ref().is_some_and(|genre| {
                last_genre.as_ref() != Some(genre) && !file_says(genre, prior)
            });
        let edited = match &prior.last {
            Some(last) if self.exchange.format.describes_tracks() => {
                stored.details.edited_since(&Details::of(last))
            }
            // A bare list gave no details, so any that a person adds are theirs.
            Some(_) => {
                let details = &stored.details;
                details.rating.is_some()
                    || details.color.is_some()
                    || details.comments.is_some()
                    || !details.cues.is_empty()
                    || !details.loops.is_empty()
            }
            None => true,
        };
        let personal = own_genre
            || stored.personal
            || stored.foreign_loops
            || stored.multiplier != BpmMultiplier::Normal;
        Ok((edited || personal).then_some(KeepReason::Edited))
    }
}

/// Whether a genre came from the tag in the audio file, and so not from the user.
fn file_says(genre: &str, prior: &Prior) -> bool {
    crate::analysis::tags::read_tags(&prior.path)
        .ok()
        .and_then(|tags| normalize_tag_text(&tags.analysis.genre?))
        .is_some_and(|tag| tag == genre)
}

fn self_playlists<'a>(planner: &Planner<'a>) -> Vec<&'a ExchangePlaylist> {
    planner.exchange.playlists.iter().collect()
}

struct Joiner<'p, 'a> {
    planner: &'p mut Planner<'a>,
    owned: &'p BTreeMap<String, HashSet<String>>,
    removing: bool,
    result: &'p mut BTreeMap<String, Vec<String>>,
}

impl Joiner<'_, '_> {
    /// Joins the playlists of one folder. A playlist is the same one when its name, and its number
    /// among equal names, did not change.
    fn level(
        &mut self,
        new: &[&ExchangePlaylist],
        stored: Vec<ImportedPlaylist>,
        parent: &str,
    ) -> Vec<ImportedPlaylist> {
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut stored: Vec<(String, Option<ImportedPlaylist>)> = stored
            .into_iter()
            .map(|playlist| {
                let key = child_key(parent, &playlist.name, &mut counts);
                (key, Some(playlist))
            })
            .collect();
        counts.clear();
        let mut joined = Vec::with_capacity(new.len());
        for playlist in new {
            let key = child_key(parent, &playlist.name, &mut counts);
            let old = stored
                .iter_mut()
                .find(|(stored_key, _)| *stored_key == key)
                .and_then(|(_, old)| old.take());
            joined.push(self.playlist(playlist, old, key));
        }
        for (key, old) in stored {
            joined.extend(old.and_then(|old| self.leftover(old, key)));
        }
        joined
    }

    fn playlist(
        &mut self,
        new: &ExchangePlaylist,
        old: Option<ImportedPlaylist>,
        key: String,
    ) -> ImportedPlaylist {
        let is_new = old.is_none();
        let old = old.unwrap_or_default();
        let mut tracks = Vec::with_capacity(new.tracks.len());
        let mut present = HashSet::new();
        for &index in &new.tracks {
            match &self.planner.placed[index] {
                Ok(place) => {
                    let planned = &self.planner.tracks[*place];
                    present.insert(planned.key.clone());
                    tracks.push(imported_track(
                        &self.planner.exchange.tracks[planned.source],
                        planned,
                    ));
                }
                Err(key) => {
                    present.insert(key.clone());
                }
            }
        }
        let old_keys: Vec<String> = old.tracks.iter().map(|track| self.key_of(track)).collect();
        let new_keys: Vec<String> = tracks
            .iter()
            .map(|track| path_cache_key(&track.path))
            .collect();
        let known: HashSet<&String> = old_keys.iter().collect();
        self.planner.summary.entries_added +=
            new_keys.iter().filter(|key| !known.contains(key)).count();
        let mut in_order: Vec<(ImportedTrack, String)> = tracks.into_iter().zip(new_keys).collect();
        if new.unordered {
            // The source has no order, so the one from before stands. New tracks come last.
            let mut before = HashMap::new();
            for (at, key) in old_keys.iter().enumerate() {
                before.entry(key).or_insert(at);
            }
            in_order.sort_by_key(|(_, key)| before.get(key).copied().unwrap_or(usize::MAX));
        }
        let (mut tracks, new_keys): (Vec<_>, Vec<_>) = in_order.into_iter().unzip();
        let written: HashSet<&String> = new_keys.iter().collect();
        let mut kept = Vec::new();
        let mut removed = 0;
        for (track, track_key) in old.tracks.into_iter().zip(&old_keys) {
            if written.contains(track_key) {
                continue;
            }
            // A track this read could not place is still in the source.
            if self.removing && !present.contains(track_key) && self.owns(&key, track_key) {
                removed += 1;
            } else {
                kept.push(track);
            }
        }
        self.planner.summary.entries_removed += removed;
        tracks.extend(kept);
        let same = tracks.len() == old_keys.len()
            && tracks
                .iter()
                .zip(&old_keys)
                .all(|(track, key)| path_cache_key(&track.path) == *key);
        if is_new {
            self.planner.summary.playlists_added += 1;
        } else if !same {
            self.planner.summary.playlists_changed += 1;
        }
        let mut claims: Vec<String> = present.into_iter().collect();
        if let Some(before) = self.owned.get(&key) {
            // A Merge import keeps old entries, and the claim on them, for a later Mirror.
            claims.extend(
                tracks
                    .iter()
                    .map(|track| self.key_of(track))
                    .filter(|key| before.contains(key)),
            );
        }
        claims.sort();
        claims.dedup();
        self.result.insert(key.clone(), claims);
        let children: Vec<&ExchangePlaylist> = new.children.iter().collect();
        ImportedPlaylist {
            name: new.name.clone(),
            tracks,
            children: self.level(&children, old.children, &key),
        }
    }

    /// A stored playlist that the source no longer has.
    fn leftover(&mut self, mut old: ImportedPlaylist, key: String) -> Option<ImportedPlaylist> {
        let claims = self.owned.get(&key);
        if self.removing {
            let before = old.tracks.len();
            old.tracks
                .retain(|track| !self.owns(&key, &self.key_of(track)));
            self.planner.summary.entries_removed += before - old.tracks.len();
        }
        old.children = self.level(&[], old.children, &key);
        if self.removing && claims.is_some() && old.tracks.is_empty() && old.children.is_empty() {
            self.planner.summary.playlists_removed += 1;
            return None;
        }
        if let Some(claims) = claims.filter(|_| !self.removing) {
            let mut claims: Vec<String> = claims.iter().cloned().collect();
            claims.sort();
            self.result.insert(key, claims);
        }
        Some(old)
    }

    /// The library key of a stored entry. A plain move changes the library but not the path in the
    /// tree, so ask the import record first.
    fn key_of(&self, track: &ImportedTrack) -> String {
        let key = path_cache_key(&track.path);
        self.planner
            .prior
            .get(&key)
            .map_or(key, |prior| prior.key.clone())
    }

    fn owns(&self, playlist: &str, track: &str) -> bool {
        self.owned
            .get(playlist)
            .is_some_and(|tracks| tracks.contains(track))
    }
}

/// One JSON text per level, so that no name can imitate another level.
fn child_key(parent: &str, name: &str, counts: &mut HashMap<String, usize>) -> String {
    let count = counts.entry(name.to_owned()).or_insert(0);
    *count += 1;
    let level = serde_json::json!([name, count]);
    format!("{parent}{level}")
}

pub(crate) fn collect_keys(playlists: &[ImportedPlaylist], keys: &mut HashSet<String>) {
    for playlist in playlists {
        keys.extend(
            playlist
                .tracks
                .iter()
                .map(|track| path_cache_key(&track.path)),
        );
        collect_keys(&playlist.children, keys);
    }
}

pub(super) fn title_of(track: &ExchangeTrack) -> String {
    track
        .title
        .clone()
        .unwrap_or_else(|| super::model::file_title(&track.path, "Track"))
}

/// A path from another system can hold `\` that this one does not split at.
fn supported(path: &Path) -> bool {
    is_supported_audio(path)
}

/// The analysis that goes with these details.
pub(super) fn analysis_of(details: &Details, fingerprint: FileFingerprint) -> TrackAnalysis {
    let mut analysis = TrackAnalysis {
        beat_grid: details.grid.clone(),
        hot_cues: details.cues.clone(),
        downbeat_offset: details.downbeat,
        fingerprint,
        source: AnalysisSource::Import,
        artist: details.artist.clone(),
        genre: details.genre.clone(),
        ..TrackAnalysis::default()
    };
    if let Some(bpm) = details.bpm {
        analysis.set_bpm(bpm, 0.8);
    }
    if let Some(key) = details.key {
        analysis.set_key(key, 0.8);
    }
    analysis
}

fn imported_track(source: &ExchangeTrack, planned: &PlannedTrack) -> ImportedTrack {
    let fingerprint = planned.fingerprint.unwrap_or_default();
    ImportedTrack {
        path: planned.path.clone(),
        title: planned.details.title.clone().unwrap_or(title_of(source)),
        artist: planned.details.artist.clone().unwrap_or_default(),
        duration: planned.duration,
        analysis: analysis_of(&planned.details, fingerprint),
        missing: planned.fingerprint.is_none(),
    }
}

/// The name of the tree of a source in `imported_crates`, as
/// [`crate::crate_list::virtual_crate_id`] makes it.
pub(super) fn tree_id(exchange: &LibraryExchange) -> String {
    let label = exchange.format.import_source().label().to_ascii_lowercase();
    format!("{label}:{}", exchange.source.key())
}

/// A drive that did not say which one it is, in the place of one that SLKTR knows, is most likely
/// the same. As a source of its own it would bring everything a second time.
fn check_drive(conn: &Connection, exchange: &LibraryExchange) -> Result<(), String> {
    if exchange.warnings.count(WarningKind::UnknownDrive) == 0 {
        return Ok(());
    }
    let paths = query_params(
        conn,
        "SELECT source_path FROM import_sources
         WHERE format = ?1 AND substr(source_path_key, 1, length(?2)) = ?2",
        params![exchange.format.id(), KEY],
        |row| row.get::<_, String>(0),
    )?;
    let here = path_cache_key(&exchange.source.path);
    if paths
        .iter()
        .any(|path| path_cache_key(Path::new(path)) == here)
    {
        return Err(
            "The USB drive did not say which one it is. Connect it again and retry.".into(),
        );
    }
    Ok(())
}

pub(super) fn find_source(
    conn: &Connection,
    exchange: &LibraryExchange,
) -> Result<Option<i64>, String> {
    conn.query_row(
        "SELECT id FROM import_sources WHERE format = ?1 AND source_path_key = ?2",
        params![exchange.format.id(), exchange.source.key()],
        |row| row.get(0),
    )
    .optional()
    .map_err(|error| format!("Read import source: {error}"))
}
