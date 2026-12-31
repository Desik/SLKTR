//! The crate tree that the import buttons of the library and the decks use.

use super::details::Details;
use super::model::{ExchangePlaylist, ExchangeTrack, LibraryExchange};
use super::plan::{analysis_of, title_of};
use super::warning::WarningKind;
use crate::track_meta::{FileFingerprint, ImportedCrate, ImportedPlaylist, ImportedTrack};
use std::path::Path;

/// Turns an exchange into the crate tree. Looks up every file, so it belongs on a worker.
pub(crate) fn imported_crate(exchange: LibraryExchange, origin: &Path) -> ImportedCrate {
    let describes = exchange.format.describes_tracks();
    let mut warnings = exchange.warnings;
    let tracks: Vec<ImportedTrack> = exchange
        .tracks
        .iter()
        .map(|track| {
            Details::warn(track, &mut warnings);
            imported_track(track, describes)
        })
        .collect();
    ImportedCrate {
        name: exchange.name,
        source: exchange.format.import_source(),
        origin: Some(origin.to_owned()),
        playlists: exchange
            .playlists
            .iter()
            .map(|p| playlist(p, &tracks))
            .collect(),
        warnings: warnings
            .iter()
            // These need no attention from someone who presses an import button.
            .filter(|warning| {
                !matches!(
                    warning.kind,
                    WarningKind::UnsupportedField
                        | WarningKind::CueBeyondPads
                        | WarningKind::CountMismatch
                )
            })
            .map(super::Warning::text)
            .collect(),
    }
}

fn imported_track(track: &ExchangeTrack, describes: bool) -> ImportedTrack {
    let found = track.path.is_file();
    let fingerprint = found
        .then(|| FileFingerprint::from_path(&track.path))
        .flatten()
        .unwrap_or_default();
    let details = Details::of(track);
    let artist = details.artist.clone().unwrap_or_default();
    let mut analysis = analysis_of(&details, fingerprint);
    // These have never been part of this tree. The artist is on the track itself.
    analysis.artist = None;
    analysis.genre = None;
    let title = title_of(track);
    ImportedTrack {
        path: track.path.clone(),
        // A playlist file has one text for both.
        title: if describes || artist.is_empty() {
            title
        } else {
            format!("{artist} - {title}")
        },
        artist: if describes { artist } else { String::new() },
        duration: track.duration,
        analysis,
        missing: !found,
    }
}

fn playlist(source: &ExchangePlaylist, tracks: &[ImportedTrack]) -> ImportedPlaylist {
    ImportedPlaylist {
        name: source.name.clone(),
        tracks: source
            .tracks
            .iter()
            .map(|&index| tracks[index].clone())
            .collect(),
        children: source
            .children
            .iter()
            .map(|child| playlist(child, tracks))
            .collect(),
    }
}
