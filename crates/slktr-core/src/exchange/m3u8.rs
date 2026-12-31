//! M3U and M3U8 playlists.
//!
//! A playlist lists files in order, with a length, an artist and a title for each. It has no
//! place for anything else. [`write()`] says what it left out.

use super::file::{read_limited, replace_checked};
use super::location::{LocationError, parse_entry, relative_to};
use super::model::{ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange, file_title};
use super::warning::{WarningKind, Warnings};
use super::{ExportReport, source_info};
use crate::track_meta::path_cache_key;
use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

/// About half a million tracks.
const MAX_FILE: u64 = 64_000_000;
/// Short lines would otherwise take many times the size of the file in memory.
const MAX_ENTRIES: usize = 1_000_000;

/// How a playlist names its files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PathMode {
    /// From the playlist's own folder. Survives moving both together, for example to a USB drive.
    Relative,
    #[default]
    Absolute,
}

/// Reads a playlist. Missing files stay in it. This does not look for the files.
pub fn read(path: &Path) -> Result<LibraryExchange, String> {
    let bytes = read_limited(path, MAX_FILE)
        .map_err(|error| format!("Could not read M3U playlist: {error}"))?;
    let name = file_title(path, "Playlist");
    let mut exchange = LibraryExchange::new(ExchangeFormat::M3u8, name.clone());
    exchange.source = source_info(ExchangeFormat::M3u8, path);
    let text = decode(&bytes, &mut exchange);
    let base = path.parent().unwrap_or_else(|| Path::new(""));

    let mut playlist = ExchangePlaylist::new(name);
    let mut known: HashMap<String, usize> = HashMap::new();
    let mut info = None;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some(rest) = directive(line, "#EXTINF:") {
            info = Some(rest);
            continue;
        }
        if directive(line, "#EXT-X-TARGETDURATION").is_some()
            || directive(line, "#EXT-X-STREAM-INF").is_some()
        {
            return Err("This is an internet stream, not a playlist of files.".into());
        }
        if line.starts_with('#') {
            continue;
        }
        let info = info.take();
        let path = match parse_entry(line, base) {
            Ok(path) => path,
            Err(error) => {
                let kind = match error {
                    LocationError::Stream => WarningKind::Stream,
                    LocationError::Unsupported => WarningKind::UnsupportedLocation,
                };
                exchange.warnings.add(kind, line);
                // A stream was never going to be a track. A damaged line might be one.
                exchange.complete &= error == LocationError::Stream;
                continue;
            }
        };
        let index = *known.entry(path_cache_key(&path)).or_insert_with(|| {
            let mut track = ExchangeTrack {
                path,
                ..ExchangeTrack::default()
            };
            if let Some(info) = info {
                read_info(info, &mut track);
            }
            exchange.tracks.push(track);
            exchange.tracks.len() - 1
        });
        playlist.tracks.push(index);
        if playlist.tracks.len() > MAX_ENTRIES {
            return Err("The playlist has too many entries.".into());
        }
    }
    exchange.playlists.push(playlist);
    Ok(exchange)
}

fn decode<'a>(bytes: &'a [u8], exchange: &mut LibraryExchange) -> Cow<'a, str> {
    let utf16 = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes.as_chunks().0.iter().map(|b| unit(*b)).collect();
        String::from_utf16_lossy(&units)
    };
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => Cow::Owned(utf16(rest, u16::from_le_bytes)),
        [0xFE, 0xFF, rest @ ..] => Cow::Owned(utf16(rest, u16::from_be_bytes)),
        [0xEF, 0xBB, 0xBF, rest @ ..] | rest => match std::str::from_utf8(rest) {
            Ok(text) => Cow::Borrowed(text),
            Err(_) => {
                exchange.warnings.add(WarningKind::GuessedEncoding, "");
                exchange.complete = false;
                Cow::Owned(rest.iter().map(|byte| char::from(*byte)).collect())
            }
        },
    };
    if text.contains('\u{FFFD}') {
        exchange.warnings.add(WarningKind::DamagedText, "");
        exchange.complete = false;
    }
    text
}

fn directive<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.get(..name.len())
        .filter(|start| start.eq_ignore_ascii_case(name))
        .map(|_| &line[name.len()..])
}

/// `123,Artist - Title`. Some programs put attributes after the length.
fn read_info(info: &str, track: &mut ExchangeTrack) {
    let (length, name) = info.split_once(',').unwrap_or((info, ""));
    track.duration = length
        .split_whitespace()
        .next()
        .and_then(|seconds| seconds.parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0);
    let name = name.trim();
    let (artist, title) = match name.split_once(" - ") {
        Some((artist, title)) if !artist.trim().is_empty() && !title.trim().is_empty() => {
            (Some(artist.trim().to_owned()), title.trim())
        }
        _ => (None, name),
    };
    track.artist = artist;
    track.title = (!title.is_empty()).then(|| title.to_owned());
}

/// Writes one playlist of `exchange` as UTF-8 M3U8. `playlist` is any playlist or folder in it. A
/// folder becomes one long list. The file is read back and compared before it replaces `target`.
pub fn write(
    exchange: &LibraryExchange,
    playlist: &ExchangePlaylist,
    target: &Path,
    mode: PathMode,
) -> Result<ExportReport, String> {
    let list = render(exchange, playlist, target, mode)?;
    save(&list, target)?;
    Ok(ExportReport {
        path: target.to_owned(),
        tracks: list.written.len(),
        playlists: 1,
        warnings: list.warnings,
        copies: None,
    })
}

/// A playlist file that is ready to be written.
pub(super) struct Rendered {
    pub text: String,
    /// The path key of each entry.
    pub written: Vec<String>,
    pub warnings: Warnings,
}

/// Writes nothing.
pub(super) fn render(
    exchange: &LibraryExchange,
    playlist: &ExchangePlaylist,
    target: &Path,
    mode: PathMode,
) -> Result<Rendered, String> {
    let mut warnings = Warnings::default();
    let mut order = Vec::new();
    let mut stack = vec![playlist];
    while let Some(playlist) = stack.pop() {
        order.extend_from_slice(&playlist.tracks);
        stack.extend(playlist.children.iter().rev());
        if !playlist.children.is_empty() {
            warnings.add_many(WarningKind::NotInFormat, playlist.children.len(), "folders");
        }
    }
    let base = target.parent().unwrap_or_else(|| Path::new(""));
    let mut text = String::from("#EXTM3U\n");
    let mut written = Vec::new();
    let mut described = std::collections::HashSet::new();
    for index in order {
        let track = exchange
            .tracks
            .get(index)
            .ok_or("A playlist refers to a track that is not in the export")?;
        if described.insert(index) {
            warn_left_out(track, &mut warnings);
        }
        let Some(line) = entry_line(&track.path, base, mode, &mut warnings) else {
            warnings.add(
                WarningKind::UnwritablePath,
                track.path.display().to_string(),
            );
            continue;
        };
        let name = [track.artist.as_deref(), track.title.as_deref()]
            .into_iter()
            .flatten()
            .filter(|part| !part.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" - ");
        let clean: String = name
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        if clean != name {
            warnings.add(WarningKind::RemovedCharacters, clean.clone());
        }
        let seconds = track
            .duration
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .map_or(-1, |seconds| seconds.round() as i64);
        text.push_str(&format!("#EXTINF:{seconds},{clean}\n{line}\n"));
        written.push(path_cache_key(&track.path));
    }
    Ok(Rendered {
        text,
        written,
        warnings,
    })
}

pub(super) fn save(list: &Rendered, target: &Path) -> Result<(), String> {
    replace_checked(
        target,
        |file| file.write_all(list.text.as_bytes()),
        |partial| {
            let back = read(partial)?;
            let found: Vec<_> = back.playlists[0]
                .tracks
                .iter()
                .map(|&index| path_cache_key(&back.tracks[index].path))
                .collect();
            if back.complete && found == list.written {
                Ok(())
            } else {
                Err("the playlist reads back differently".into())
            }
        },
    )
}

fn entry_line(path: &Path, base: &Path, mode: PathMode, warnings: &mut Warnings) -> Option<String> {
    let full = path.to_str()?;
    if full.chars().any(char::is_control) || full != full.trim_end() {
        return None;
    }
    if mode == PathMode::Relative {
        if let Some(relative) = relative_to(path, base) {
            // A name like `#1.mp3` would read as a comment, and ` a.mp3` would lose its space.
            let plain = relative.starts_with(|c: char| c.is_alphanumeric() || c == '.');
            return Some(if plain {
                relative
            } else {
                format!("./{relative}")
            });
        }
        warnings.add(WarningKind::AbsolutePath, full);
    }
    Some(full.to_owned())
}

fn warn_left_out(track: &ExchangeTrack, warnings: &mut Warnings) {
    for (present, name) in [
        (track.album.is_some(), "album"),
        (track.genre.is_some(), "genre"),
        (track.comments.is_some(), "comments"),
        (track.bpm.is_some(), "BPM"),
        (!track.tempo.is_empty(), "beat grid"),
        (track.key.is_some(), "key"),
        (track.rating.is_some(), "rating"),
        (track.color.is_some(), "color"),
        (!track.cues.is_empty(), "cues"),
        (!track.loops.is_empty(), "loops"),
    ] {
        if present {
            warnings.add(WarningKind::NotInFormat, name);
        }
    }
    track.warn_slktr_only(warnings);
}
