//! Rekordbox XML for the import buttons. [`crate::exchange::rekordbox`] does the reading.

use crate::exchange::{imported_crate, rekordbox};
use crate::track_meta::ImportedCrate;
use std::path::Path;

/// Reads a Rekordbox XML export into a crate named after the file.
///
/// Damaged XML is an error. Broken tracks, cues and references only add warnings. Looks up every
/// file, so it belongs on the import worker.
pub fn parse_rekordbox_xml(path: &Path) -> Result<ImportedCrate, String> {
    rekordbox::read(path).map(|exchange| imported_crate(exchange, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::{AnalysisSource, BeatGridKind, ImportSource, MusicalKey};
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

    fn write_xml(name: &str, contents: &str) -> PathBuf {
        let directory = super::super::temp_test_dir("rekordbox-xml");
        let path = directory.join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn rekordbox_imports_locations_grids_and_playlists() {
        {
            // Rekordbox imports tags cues nested playlists and missing tracks.
            let directory = super::super::temp_test_dir("rekordbox-import");
            let alpha = directory.join("alpha.wav");
            std::fs::write(&alpha, b"RIFFalpha").unwrap();
            let missing = directory.join("missing-beta.flac");

            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<DJ_PLAYLISTS Version="1.0.0">
  <PRODUCT Name="rekordbox" Version="6.8.1"/>
  <COLLECTION Entries="3">
    <TRACK TrackID="1" Name="Alpha" Artist="Tester" Location="{alpha}" AverageBpm="128.5" Tonality="8A" TotalTime="245">
      <TEMPO Inizio="0.250" Bpm="128.5" Metro="4"/>
      <POSITION_MARK Name="Intro" Start="1.5" Num="2" Type="0" Red="255" Green="128" Blue="0"/>
      <POSITION_MARK Name="Broken" Start="oops" Num="3" Type="0" Red="0" Green="0" Blue="0"/>
    </TRACK>
    <TRACK TrackID="2" Name="Beta" Artist="Other" Location="{missing}" TotalTime="180"/>
    <TRACK TrackID="3" Name="Stream" Location="https://example.com/track.flac"/>
  </COLLECTION>
  <PLAYLISTS>
    <NODE Type="0" Name="ROOT" Count="2">
      <NODE Name="House" Type="0">
        <NODE Name="Deep" Type="1" Key="House/Deep" Entries="3">
          <TRACK Key="1"/>
          <TRACK Key="999"/>
          <TRACK Key="2"/>
        </NODE>
      </NODE>
      <NODE Name="Empty" Type="1"/>
    </NODE>
  </PLAYLISTS>
</DJ_PLAYLISTS>"#,
                alpha = file_uri(&alpha),
                missing = file_uri(&missing),
            );
            let path = write_xml("library.xml", &xml);

            let imported = parse_rekordbox_xml(&path).unwrap();
            assert_eq!(imported.name, "library");
            assert_eq!(imported.source, ImportSource::Rekordbox);
            assert_eq!(imported.origin.as_deref(), Some(path.as_path()));
            assert_eq!(imported.playlists.len(), 2);
            assert_eq!(imported.playlists[0].name, "House");
            assert_eq!(imported.playlists[1].name, "Empty");
            assert!(imported.playlists[1].tracks.is_empty());

            let deep = &imported.playlists[0].children[0];
            assert_eq!(deep.name, "Deep");
            assert_eq!(deep.tracks.len(), 2, "unknown TrackID is skipped");

            let alpha = &deep.tracks[0];
            assert_eq!(alpha.title, "Alpha");
            assert_eq!(alpha.artist, "Tester");
            assert_eq!(alpha.duration, Some(245.0));
            assert!(!alpha.missing);
            assert_eq!(alpha.analysis.bpm, Some(128.5));
            assert_eq!(alpha.analysis.key, MusicalKey::parse("8A"));
            assert_eq!(alpha.analysis.source, AnalysisSource::Import);
            assert!(!alpha.analysis.fingerprint.is_empty());
            assert_eq!(alpha.analysis.hot_cues.len(), 1);
            assert_eq!(alpha.analysis.hot_cues[0].index, 2);
            assert_eq!(alpha.analysis.hot_cues[0].position_seconds, 1.5);
            assert_eq!(alpha.analysis.hot_cues[0].label.as_deref(), Some("Intro"));
            assert_eq!(alpha.analysis.hot_cues[0].color, Some(0x00FF8000));
            let grid = alpha.analysis.beat_grid.as_ref().unwrap();
            assert_eq!(grid.kind, BeatGridKind::Constant);
            assert_eq!(grid.bpm, 128.5);
            assert_eq!(grid.first_beat_seconds, 0.25);
            assert_eq!(alpha.analysis.downbeat_offset, 0.25);

            let beta = &deep.tracks[1];
            assert_eq!(beta.title, "Beta");
            assert!(beta.missing);
            assert!(beta.analysis.fingerprint.is_empty());
            assert_eq!(beta.analysis.source, AnalysisSource::Import);

            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("unknown track IDs")),
                "{:?}",
                imported.warnings
            );
            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("internet stream")),
                "{:?}",
                imported.warnings
            );
            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("invalid start times")),
                "{:?}",
                imported.warnings
            );
            let _ = std::fs::remove_dir_all(directory);
        }
        {
            // Multiple tempo markers build a variable grid and agreeing bpms stay constant.
            let directory = super::super::temp_test_dir("rekordbox-tempo");
            let first = directory.join("variable.wav");
            let second = directory.join("steady.wav");
            std::fs::write(&first, b"RIFF").unwrap();
            std::fs::write(&second, b"RIFF").unwrap();

            let xml = format!(
                r#"<DJ_PLAYLISTS>
  <COLLECTION>
    <TRACK TrackID="10" Name="Variable" Location="{first}" TotalTime="30">
      <TEMPO Inizio="0" Bpm="120" Metro="4"/>
      <TEMPO Inizio="10" Bpm="128" Metro="4"/>
      <TEMPO Inizio="20" Bpm="140" Metro="4"/>
    </TRACK>
    <TRACK TrackID="11" Name="Steady" Location="{second}" AverageBpm="126" TotalTime="20">
      <TEMPO Inizio="0.5" Bpm="124" Metro="4"/>
      <TEMPO Inizio="9.5" Bpm="124" Metro="4"/>
    </TRACK>
  </COLLECTION>
  <PLAYLISTS><NODE Type="0" Name="ROOT"><NODE Type="1" Name="All"><TRACK Key="10"/><TRACK Key="11"/></NODE></NODE></PLAYLISTS>
</DJ_PLAYLISTS>"#,
                first = file_uri(&first),
                second = file_uri(&second),
            );
            let path = write_xml("tempo.xml", &xml);

            let imported = parse_rekordbox_xml(&path).unwrap();
            let tracks = imported.playlists[0].all_tracks();
            assert_eq!(tracks.len(), 2);

            let variable = tracks[0].analysis.beat_grid.as_ref().unwrap();
            assert_eq!(variable.kind, BeatGridKind::Variable);
            assert!(variable.beats.len() > 40, "{}", variable.beats.len());
            assert_eq!(variable.beats.first(), Some(&0.0));
            assert!(
                variable
                    .beats
                    .iter()
                    .any(|beat| (beat - 10.0).abs() < 1.0e-6)
            );
            assert!(!variable.downbeats.is_empty());
            assert!(!variable.bars.is_empty());
            assert_eq!(tracks[0].analysis.bpm, Some(120.0));
            assert_eq!(tracks[0].analysis.downbeat_offset, 0.0);

            let steady = tracks[1].analysis.beat_grid.as_ref().unwrap();
            assert_eq!(steady.kind, BeatGridKind::Constant);
            assert_eq!(steady.bpm, 124.0);
            assert_eq!(steady.first_beat_seconds, 0.5);
            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("variable-tempo")),
                "{:?}",
                imported.warnings
            );
            let _ = std::fs::remove_dir_all(directory);
        }
    }

    #[test]
    fn rekordbox_parser_handles_malformed_xml_and_empty_playlists() {
        let path = write_xml(
            "broken.xml",
            "<DJ_PLAYLISTS><COLLECTION></PLAYLISTS></COLLECTION>",
        );
        let error = parse_rekordbox_xml(&path).unwrap_err();
        assert!(
            error.contains("Malformed Rekordbox XML"),
            "malformed XML should return an error, got: {error}"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());

        let xml = r#"<DJ_PLAYLISTS>
  <COLLECTION/>
  <PLAYLISTS><NODE Type="0" Name="ROOT"><NODE Type="1" Name="Empty Set"/></NODE></PLAYLISTS>
</DJ_PLAYLISTS>"#;
        let path = write_xml("empty.xml", xml);
        let imported = parse_rekordbox_xml(&path).unwrap();
        assert_eq!(imported.playlists.len(), 1, "empty playlist should be kept");
        assert_eq!(
            imported.playlists[0].name, "Empty Set",
            "empty playlist name should be preserved"
        );
        assert!(
            imported.playlists[0].tracks.is_empty(),
            "empty playlist should have no tracks"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
