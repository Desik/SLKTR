//! M3U/M3U8 importer.
//!
//! Reads a UTF-8 (optionally BOM-prefixed, CRLF or LF) playlist line by line. Blank lines and
//! directives are ignored except `#EXTINF:<seconds>,<title>`, which decorates the next path.
//! Relative entries resolve against the playlist's directory; absolute POSIX, Windows drive/UNC
//! and `file:` URI entries are accepted. `C:\...` is treated as a path, never as a URL.
//!
//! Parsing performs filesystem checks (`is_file`, fingerprints) and belongs on the import worker.

use crate::track_meta::{
    AnalysisSource, FileFingerprint, ImportSource, ImportedCrate, ImportedPlaylist, ImportedTrack,
};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Duration and display title carried by one `#EXTINF` line.
struct ExtendedInfo {
    duration: Option<f64>,
    title: Option<String>,
}

/// Parses an M3U/M3U8 playlist into a single-playlist crate.
///
/// The crate and its root playlist are named after the file stem (or `Playlist`), the origin is
/// the playlist path, and entry order is preserved. Files that do not exist stay in the playlist
/// with `missing = true` so the relink helper can find them later.
pub fn parse_m3u(path: &Path) -> Result<ImportedCrate, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("Could not read M3U playlist: {error}"))?;
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    let text = String::from_utf8_lossy(bytes);

    let base = path.parent().unwrap_or_else(|| Path::new(""));
    let name = path
        .file_stem()
        .and_then(OsStr::to_str)
        .filter(|stem| !stem.is_empty())
        .map_or_else(|| "Playlist".to_owned(), str::to_owned);

    let mut playlist = ImportedPlaylist::new(name.clone());
    let mut pending: Option<ExtendedInfo> = None;
    let mut warnings: Vec<String> = Vec::new();
    let mut skipped_uris = 0usize;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = extinf_payload(line) {
            pending = Some(parse_extinf(rest));
            continue;
        }
        if line.starts_with('#') {
            continue;
        }

        let Some(resolved) = resolve_entry(line, base) else {
            skipped_uris += 1;
            pending = None;
            continue;
        };

        let mut track = ImportedTrack::new(resolved.clone());
        if let Some(info) = pending.take() {
            if let Some(duration) = info.duration {
                track.duration = Some(duration);
            }
            if let Some(title) = info.title {
                track.title = title;
            }
        }
        track.missing = !resolved.is_file();
        if !track.missing {
            track.analysis.fingerprint = FileFingerprint::from_path(&resolved).unwrap_or_default();
        }
        track.analysis.source = AnalysisSource::Import;
        playlist.tracks.push(track);
    }

    if skipped_uris > 0 {
        warnings.push(format!(
            "Skipped {skipped_uris} unsupported file:// playlist entry(ies)."
        ));
    }

    let mut imported = ImportedCrate::new(name, ImportSource::M3u);
    imported.origin = Some(path.to_path_buf());
    imported.playlists.push(playlist);
    imported.warnings = warnings;
    Ok(imported)
}

/// Returns the text after `#EXTINF:` (ASCII-case-insensitive), if this line is one.
fn extinf_payload(line: &str) -> Option<&str> {
    let prefix = line.get(..8)?;
    if prefix.eq_ignore_ascii_case("#EXTINF:") {
        Some(&line[8..])
    } else {
        None
    }
}

fn parse_extinf(rest: &str) -> ExtendedInfo {
    let (duration_text, title_text) = rest.split_once(',').unwrap_or((rest, ""));
    let duration = duration_text
        .split_whitespace()
        .next()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0);
    let title = title_text.trim();
    ExtendedInfo {
        duration,
        title: (!title.is_empty()).then(|| title.to_owned()),
    }
}

fn resolve_entry(line: &str, base: &Path) -> Option<PathBuf> {
    if line
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:"))
    {
        let decoded = super::rekordbox::rekordbox_location_to_path(line)?;
        return Some(if decoded.is_absolute() {
            decoded
        } else {
            base.join(decoded)
        });
    }

    let path = PathBuf::from(line);
    if is_absolute_entry(line) {
        Some(path)
    } else {
        Some(base.join(path))
    }
}

fn is_absolute_entry(text: &str) -> bool {
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\');
    let unc = text.starts_with("\\\\");
    drive || unc || text.starts_with('/') || Path::new(text).is_absolute()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_uri(path: &Path) -> String {
        let text = path.to_string_lossy().replace('\\', "/");
        let encoded = text
            .replace('%', "%25")
            .replace(' ', "%20")
            .replace('#', "%23");
        if encoded.starts_with('/') {
            format!("file://{encoded}")
        } else {
            format!("file:///{encoded}")
        }
    }

    #[test]
    fn m3u_parses_entries_uris_and_directives() {
        {
            // M3u parses bom crlf extinf relative and absolute entries.
            let directory = super::super::temp_test_dir("m3u-parse");
            let relative = directory.join("a.wav");
            let absolute = directory.join("b c.wav");
            std::fs::write(&relative, b"a").unwrap();
            std::fs::write(&absolute, b"b").unwrap();

            let contents = format!(
                "\u{feff}#EXTM3U\r\n#EXTINF:12,First Track\r\na.wav\r\n\r\n# a comment\r\n#EXT-X-VERSION:3\r\n#EXTINF:33.5,Second\r\n{}\r\nmissing.wav\r\n",
                absolute.to_string_lossy()
            );
            let playlist_path = directory.join("set.m3u");
            std::fs::write(&playlist_path, contents).unwrap();

            let imported = parse_m3u(&playlist_path).unwrap();
            assert_eq!(imported.name, "set");
            assert_eq!(imported.source, ImportSource::M3u);
            assert_eq!(imported.origin.as_deref(), Some(playlist_path.as_path()));
            assert_eq!(imported.playlists.len(), 1);

            let playlist = &imported.playlists[0];
            assert_eq!(playlist.name, "set");
            assert_eq!(playlist.tracks.len(), 3);

            assert_eq!(playlist.tracks[0].path, relative);
            assert_eq!(playlist.tracks[0].title, "First Track");
            assert_eq!(playlist.tracks[0].duration, Some(12.0));
            assert!(!playlist.tracks[0].missing);
            assert_eq!(playlist.tracks[0].analysis.source, AnalysisSource::Import);
            assert_eq!(playlist.tracks[0].analysis.fingerprint.size, 1);

            assert_eq!(playlist.tracks[1].path, absolute);
            assert_eq!(playlist.tracks[1].title, "Second");
            assert_eq!(playlist.tracks[1].duration, Some(33.5));
            assert!(!playlist.tracks[1].missing);

            assert_eq!(playlist.tracks[2].path, directory.join("missing.wav"));
            assert!(playlist.tracks[2].missing);
            assert_eq!(playlist.tracks[2].duration, None);
            assert_eq!(playlist.tracks[2].title, "missing");
            assert!(playlist.tracks[2].analysis.fingerprint.is_empty());
            let _ = std::fs::remove_dir_all(directory);
        }
        {
            // M3u decodes file uris and accepts unc and drive paths.
            let directory = super::super::temp_test_dir("m3u-uri");
            let spaced = directory.join("b c.wav");
            std::fs::write(&spaced, b"x").unwrap();
            let accented = directory.join("café.flac");
            std::fs::write(&accented, b"y").unwrap();

            let playlist_path = directory.join("uris.m3u8");
            std::fs::write(
                &playlist_path,
                format!("{}\n{}\n", file_uri(&spaced), file_uri(&accented)),
            )
            .unwrap();

            let imported = parse_m3u(&playlist_path).unwrap();
            let tracks = &imported.playlists[0].tracks;
            assert_eq!(tracks.len(), 2, "both file URIs should parse");
            assert_eq!(
                tracks[0].path, spaced,
                "percent-encoded space should decode"
            );
            assert_eq!(tracks[1].path, accented, "UTF-8 file URI should decode");
            assert!(!tracks[0].missing, "spaced file should exist");
            assert!(!tracks[1].missing, "accented file should exist");
            let _ = std::fs::remove_dir_all(directory);

            let directory = super::super::temp_test_dir("m3u-absolute");
            let playlist_path = directory.join("absolute.m3u");
            std::fs::write(
                &playlist_path,
                "#EXTM3U\n\\\\server\\share\\mix.wav\nD:\\Sets\\track.flac\n",
            )
            .unwrap();

            let imported = parse_m3u(&playlist_path).unwrap();
            let tracks = &imported.playlists[0].tracks;
            assert_eq!(tracks.len(), 2, "both absolute path entries should parse");
            assert_eq!(
                tracks[0].path,
                PathBuf::from(r"\\server\share\mix.wav"),
                "UNC path should not be treated as a URL"
            );
            assert_eq!(
                tracks[1].path,
                PathBuf::from(r"D:\Sets\track.flac"),
                "Windows drive path should not be treated as a URL"
            );
            assert!(tracks[0].missing, "missing UNC file should be flagged");
            assert!(tracks[1].missing, "missing drive file should be flagged");
            let _ = std::fs::remove_dir_all(directory);
        }
        {
            // M3u skips other directives and extinf does not leak to another track.
            let directory = super::super::temp_test_dir("m3u-directives");
            let first = directory.join("one.wav");
            let second = directory.join("two.wav");
            std::fs::write(&first, b"1").unwrap();
            std::fs::write(&second, b"2").unwrap();
            let playlist_path = directory.join("directives.m3u");
            std::fs::write(
            &playlist_path,
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:-1,Live\none.wav\n#EXTINF:4,Four\n#EXT-X-ENDLIST\ntwo.wav\n",
        )
        .unwrap();

            let imported = parse_m3u(&playlist_path).unwrap();
            let tracks = &imported.playlists[0].tracks;
            assert_eq!(tracks.len(), 2);
            assert_eq!(tracks[0].path, first);
            assert_eq!(tracks[0].title, "Live");
            assert_eq!(tracks[0].duration, None);
            assert_eq!(tracks[1].path, second);
            assert_eq!(tracks[1].title, "Four");
            assert_eq!(tracks[1].duration, Some(4.0));
            let _ = std::fs::remove_dir_all(directory);
        }
    }
}
