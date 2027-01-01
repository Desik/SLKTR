//! SLKTR's own library as an exchange, ready to write.

use super::details::{Details, StoredTrack, same_tempo};
use super::model::{
    CueKind, ExchangeCue, ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange,
    TempoMarker, file_title, markers_from_grid,
};
use super::warning::{WarningKind, Warnings};
use crate::db::{LibraryDb, query, query_params};
use crate::track_meta::{ImportedPlaylist, is_valid_bpm, path_cache_key};
use rusqlite::{Connection, OptionalExtension};
use std::collections::HashMap;

/// What to export.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ExportSelection {
    /// The collection with all crates and imported playlists.
    #[default]
    Everything,
    /// Some crates, by name, and some imported libraries, by ID, with the tracks in them.
    Crates {
        crates: Vec<String>,
        imported: Vec<String>,
    },
}

/// Collects the library, or a part of it. Writes nothing and opens no audio file.
pub fn export_library(
    db: &LibraryDb,
    name: &str,
    selection: &ExportSelection,
    cancelled: &dyn Fn() -> bool,
) -> Result<LibraryExchange, String> {
    // One read transaction, so that crates and tracks are from the same moment.
    let conn = db
        .conn
        .unchecked_transaction()
        .map_err(|error| format!("library.db: {error}"))?;
    let mut export = Export {
        conn: &conn,
        exchange: LibraryExchange::new(ExchangeFormat::Slktr, name),
        known: HashMap::new(),
        cancelled,
    };
    if *selection == ExportSelection::Everything {
        let keys = query(
            &conn,
            "SELECT path_key FROM tracks WHERE in_library = 1 AND media_kind = 'audio' ORDER BY rowid",
            |row| row.get::<_, String>(0),
        )?;
        for key in keys {
            export.track(&key)?;
        }
        let smart = query(
            &conn,
            "SELECT name FROM smart_crates ORDER BY sort_order",
            |row| row.get::<_, String>(0),
        )?;
        for name in smart {
            export.exchange.warnings.add(WarningKind::SmartCrate, name);
        }
    }
    export.crates(selection)?;
    export.imported(selection)?;
    Ok(export.exchange)
}

struct Export<'a> {
    conn: &'a Connection,
    exchange: LibraryExchange,
    known: HashMap<String, Option<usize>>,
    cancelled: &'a dyn Fn() -> bool,
}

impl Export<'_> {
    fn crates(&mut self, selection: &ExportSelection) -> Result<(), String> {
        let rows = query(
            self.conn,
            "SELECT id, name FROM crates ORDER BY sort_order, id",
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )?;
        if let ExportSelection::Crates { crates, .. } = selection
            && let Some(gone) = crates
                .iter()
                .find(|name| !rows.iter().any(|row| row.1 == **name))
        {
            return Err(format!("The crate {gone} no longer exists."));
        }
        for (id, name) in rows {
            if matches!(selection, ExportSelection::Crates { crates, .. } if !crates.contains(&name))
            {
                continue;
            }
            let keys = query_params(
                self.conn,
                "SELECT path_key FROM crate_tracks WHERE crate_id = ?1 ORDER BY position",
                [id],
                |row| row.get::<_, String>(0),
            )?;
            let mut playlist = ExchangePlaylist::new(name);
            for key in keys {
                playlist.tracks.extend(self.track(&key)?);
            }
            self.exchange.playlists.push(playlist);
        }
        Ok(())
    }

    fn imported(&mut self, selection: &ExportSelection) -> Result<(), String> {
        let rows = query(
            self.conn,
            "SELECT id, name, playlists_json FROM imported_crates WHERE scope = 'library'
             ORDER BY sort_order, id",
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )?;
        if let ExportSelection::Crates { imported, .. } = selection
            && let Some(gone) = imported
                .iter()
                .find(|id| !rows.iter().any(|row| row.0 == **id))
        {
            return Err(format!("The imported library {gone} no longer exists."));
        }
        for (id, name, json) in rows {
            if matches!(selection, ExportSelection::Crates { imported, .. } if !imported.contains(&id))
            {
                continue;
            }
            let playlists: Vec<ImportedPlaylist> = serde_json::from_str(&json)
                .map_err(|error| format!("Imported playlists {name} are damaged: {error}"))?;
            let children = self.playlists(&playlists)?;
            self.exchange
                .playlists
                .push(ExchangePlaylist::folder(name, children));
        }
        Ok(())
    }

    fn playlists(&mut self, stored: &[ImportedPlaylist]) -> Result<Vec<ExchangePlaylist>, String> {
        let mut out = Vec::with_capacity(stored.len());
        for playlist in stored {
            let mut list = ExchangePlaylist::new(playlist.name.clone());
            for track in &playlist.tracks {
                let index = match self.track(&path_cache_key(&track.path))? {
                    Some(index) => index,
                    // The older import buttons keep tracks in the tree only.
                    None => self.tree_track(track),
                };
                list.tracks.push(index);
            }
            if playlist.children.is_empty() {
                out.push(list);
                continue;
            }
            // Other programs have folders or playlists, not both in one. The tracks go into a
            // playlist of the same name inside the folder.
            let mut children = Vec::new();
            if !list.tracks.is_empty() {
                children.push(list);
            }
            children.extend(self.playlists(&playlist.children)?);
            out.push(ExchangePlaylist::folder(playlist.name.clone(), children));
        }
        Ok(out)
    }

    /// The position of a library track in the export, added on first use.
    fn track(&mut self, key: &str) -> Result<Option<usize>, String> {
        if let Some(index) = self.known.get(key) {
            return Ok(*index);
        }
        if (self.cancelled)() {
            return Err("Export cancelled".into());
        }
        let index = match StoredTrack::read(self.conn, key)? {
            Some(stored) => {
                let source = self.source_track(key)?;
                let track = exchange_track(stored, source, &mut self.exchange.warnings);
                self.exchange.tracks.push(track);
                Some(self.exchange.tracks.len() - 1)
            }
            None => None,
        };
        self.known.insert(key.to_owned(), index);
        Ok(index)
    }

    fn tree_track(&mut self, track: &crate::track_meta::ImportedTrack) -> usize {
        let analysis = &track.analysis;
        let markers = analysis.beat_grid.as_ref().map(markers_from_grid);
        let mut slktr_only = Vec::new();
        if !analysis.tags.is_empty() {
            slktr_only.push("tags");
        }
        if analysis.riddim.is_some() {
            slktr_only.push("riddim");
        }
        self.exchange.tracks.push(ExchangeTrack {
            path: track.path.clone(),
            title: Some(track.title.clone()),
            artist: Some(track.artist.clone()).filter(|artist| !artist.is_empty()),
            duration: track.duration,
            bpm: analysis.bpm,
            tempo: markers.unwrap_or_default(),
            key: analysis.key,
            cues: analysis
                .hot_cues
                .iter()
                .map(ExchangeCue::from_hot_cue)
                .collect(),
            slktr_only,
            ..ExchangeTrack::default()
        });
        let index = self.exchange.tracks.len() - 1;
        self.known.insert(path_cache_key(&track.path), Some(index));
        index
    }

    /// The track as a DJ program last described it, for the parts SLKTR has no place for.
    fn source_track(&self, key: &str) -> Result<Option<ExchangeTrack>, String> {
        self.conn
            .prepare_cached(
                "SELECT i.source_json FROM import_tracks i JOIN import_sources s ON s.id = i.source_id
                 WHERE i.path_key = ?1 AND s.format != 'm3u8' ORDER BY s.last_sync_at DESC LIMIT 1",
            )
            .and_then(|mut statement| {
                statement
                    .query_row([key], |row| row.get::<_, String>(0))
                    .optional()
            })
            .map(|json| json.and_then(|json| serde_json::from_str(&json).ok()))
            .map_err(|error| format!("Read import record: {error}"))
    }
}

fn exchange_track(
    stored: StoredTrack,
    source: Option<ExchangeTrack>,
    warnings: &mut Warnings,
) -> ExchangeTrack {
    let details = stored.details;
    let title = details
        .title
        .clone()
        .unwrap_or_else(|| file_title(&stored.path, "Track"));
    if stored.foreign_loops {
        warnings.add(WarningKind::UnreadableLoops, title.clone());
    }
    let mut cues: Vec<_> = details.cues.iter().map(ExchangeCue::from_hot_cue).collect();
    let mut tempo = details
        .grid
        .as_ref()
        .map(markers_from_grid)
        .unwrap_or_default();
    if let Some(source) = source {
        // Rebuilding markers from beats rounds a little. The original ones are exact.
        if same_tempo(&details, &Details::of(&source)) {
            tempo = source.tempo;
        }
        cues.extend(
            source
                .cues
                .into_iter()
                .filter(|cue| cue.slot.is_none() || cue.kind != CueKind::Cue),
        );
    }
    // The deck plays the grid at the tempo the DJ chose with the BPM button.
    let factor = stored.multiplier.factor();
    let mut bpm = details.bpm;
    if factor != 1.0
        && bpm.is_none_or(|bpm| is_valid_bpm(bpm * factor))
        && tempo.iter().all(|marker| is_valid_bpm(marker.bpm * factor))
    {
        bpm = bpm.map(|bpm| bpm * factor);
        for marker in &mut tempo {
            *marker = TempoMarker {
                bpm: marker.bpm * factor,
                beat_in_bar: scaled_beat(*marker, factor),
                ..*marker
            };
        }
    }
    // No format has a time before the start of the file. Readers refuse it, and so does the check
    // of the finished export.
    for cue in &mut cues {
        cue.position = cue.position.max(0.0);
    }
    let mut loops = details.loops;
    loops.retain(|stored| stored.end > 0.0);
    for stored in &mut loops {
        stored.start = stored.start.max(0.0);
    }
    ExchangeTrack {
        external_id: None,
        path: stored.path,
        title: Some(title),
        artist: details.artist,
        album: details.album,
        genre: details.genre,
        comments: details.comments,
        duration: stored.duration,
        bpm,
        tempo,
        key: details.key,
        rating: details.rating,
        color: details.color,
        cues,
        loops,
        marks_unread: false,
        grid_unread: false,
        details_unread: false,
        slktr_only: stored.slktr_only,
        plays: stored.plays,
    }
}

/// Which beat of the bar a marker is on when the bar is counted twice or half as fast.
fn scaled_beat(marker: TempoMarker, factor: f64) -> u8 {
    let passed = f64::from(marker.beat_in_bar.max(1) - 1) * factor;
    (passed as u8) % marker.beats_per_bar.max(1) + 1
}
