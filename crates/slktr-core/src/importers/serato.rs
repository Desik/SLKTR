//! Serato crates for the import buttons. [`crate::exchange::serato`] does the reading.

use crate::exchange::{imported_crate, serato};
use crate::track_meta::ImportedCrate;
use std::path::Path;

/// Reads one `.crate` file into a crate named after the file. `%%` in the file name makes folders.
///
/// A file that is not a crate is an error. Broken entries only add warnings. Looks up every file,
/// so it belongs on the import worker.
pub fn parse_serato_crate(path: &Path) -> Result<ImportedCrate, String> {
    serato::read_crate(path).map(|exchange| imported_crate(exchange, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::{AnalysisSource, ImportSource};

    fn record(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut bytes = tag.to_vec();
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    fn utf16be(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    fn otrk(text: &str) -> Vec<u8> {
        record(b"otrk", &record(b"ptrk", &utf16be(text)))
    }

    #[test]
    fn a_crate_file_becomes_the_import_tree() {
        let directory = super::super::temp_test_dir("serato");
        let path = directory.join("House%%Deep.crate");
        let mut bytes = record(b"vrsn", &utf16be("1.0/Serato ScratchLive Crate"));
        bytes.extend(otrk("Music%%Sets/one.mp3"));
        bytes.extend(otrk("Music/two.mp3"));
        bytes.extend(otrk("Music%%Sets/one.mp3"));
        // Cut off.
        bytes.extend_from_slice(b"otrk\0\0\x23\x28junk");
        std::fs::write(&path, bytes).unwrap();

        let imported = parse_serato_crate(&path).unwrap();
        assert_eq!(imported.name, "House%%Deep");
        assert_eq!(imported.source, ImportSource::Serato);
        assert_eq!(imported.origin.as_deref(), Some(path.as_path()));
        assert_eq!(imported.playlists.len(), 1);
        assert_eq!(imported.playlists[0].name, "House");
        let deep = &imported.playlists[0].children[0];
        assert_eq!(deep.name, "Deep");
        let titles: Vec<&str> = deep.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["one", "two", "one"]);
        assert!(deep.tracks[0].missing);
        assert_eq!(deep.tracks[0].analysis.source, AnalysisSource::Import);
        assert!(
            deep.tracks[0]
                .path
                .to_string_lossy()
                .contains("Music%%Sets")
        );
        assert!(
            imported.warnings.iter().any(|w| w.contains("damaged")),
            "{:?}",
            imported.warnings
        );

        std::fs::write(&path, b"not a crate").unwrap();
        assert!(parse_serato_crate(&path).is_err());
        let _ = std::fs::remove_dir_all(directory);
    }
}
