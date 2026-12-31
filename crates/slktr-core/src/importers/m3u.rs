//! M3U and M3U8 playlists for the import buttons. [`crate::exchange::m3u8`] does the reading.

use crate::exchange::{imported_crate, m3u8};
use crate::track_meta::ImportedCrate;
use std::path::Path;

/// Reads a playlist into a crate with one playlist, both named after the file.
///
/// Files that do not exist stay in it with `missing = true`, so that RELINK can find them later.
/// Looks up every file, so it belongs on the import worker.
pub fn parse_m3u(path: &Path) -> Result<ImportedCrate, String> {
    m3u8::read(path).map(|exchange| imported_crate(exchange, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::{AnalysisSource, ImportSource};
    use std::path::PathBuf;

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
