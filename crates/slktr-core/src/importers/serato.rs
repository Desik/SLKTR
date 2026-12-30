//! Serato `.crate` importer.
//!
//! Serato stores crates as a flat stream of big-endian tag-length-value records: a 4-byte ASCII
//! tag, a 4-byte big-endian payload length, then the payload. `vrsn` carries the writer version
//! and each `otrk` row wraps UTF-16BE `ptrk` paths. A `%%` inside a path is a virtual subcrate
//! separator (`House%%Deep%%Music/track.mp3`).
//!
//! The reader bounds-checks every length and turns truncated records or odd UTF-16 payloads into
//! warnings, so a damaged crate imports the readable prefix instead of failing or panicking. It
//! performs filesystem checks (`is_file`, fingerprints) and belongs on the import worker.

use crate::track_meta::{
    AnalysisSource, FileFingerprint, ImportSource, ImportedCrate, ImportedPlaylist, ImportedTrack,
};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Parses one Serato `.crate` file.
///
/// The crate is named after the file stem and gets a single root playlist with that name.
/// Subcrate hierarchy from `%%` becomes nested playlists; exact duplicate paths are dropped.
/// Tracks inherit `missing`, fingerprint and [`AnalysisSource::Import`] from the filesystem;
/// BPM and key stay empty because this reader does not decode audio.
pub fn parse_serato_crate(path: &Path) -> Result<ImportedCrate, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("Could not read Serato crate: {error}"))?;

    let name = path
        .file_stem()
        .and_then(OsStr::to_str)
        .filter(|stem| !stem.is_empty())
        .map_or_else(|| "Serato".to_owned(), str::to_owned);

    let mut version: Option<String> = None;
    let mut ptrks: Vec<&[u8]> = Vec::new();
    let mut malformed = false;
    walk_records(&bytes, 0, &mut version, &mut ptrks, &mut malformed);
    // `vrsn` is decoded (and its bounds validated) even though the crate tree does not show it.
    let _version = version;

    let mut warnings = Vec::new();
    if malformed {
        warnings.push("Serato crate is truncated; imported the readable part.".to_owned());
    }

    let mut root = ImportedPlaylist::new(name.clone());
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut invalid_paths = 0usize;

    for ptrk in ptrks {
        let text = match decode_ptrk(ptrk) {
            Ok(text) => text,
            Err(()) => {
                invalid_paths += 1;
                continue;
            }
        };
        let components: Vec<&str> = text.split("%%").collect();
        let (folders, file_parts) = components.split_at(components.len() - 1);
        let file = file_parts.first().copied().unwrap_or_default();
        if file.trim().is_empty() {
            invalid_paths += 1;
            continue;
        }

        let resolved = serato_ptrk_to_path(path, file);
        if !seen.insert(resolved.to_string_lossy().into_owned()) {
            continue;
        }

        let mut track = ImportedTrack::new(resolved.clone());
        track.missing = !resolved.is_file();
        if !track.missing {
            track.analysis.fingerprint = FileFingerprint::from_path(&resolved).unwrap_or_default();
        }
        track.analysis.source = AnalysisSource::Import;

        add_track(&mut root, folders, track);
    }

    if invalid_paths > 0 {
        warnings.push(format!(
            "Skipped {invalid_paths} Serato path(s) with invalid or empty UTF-16 data."
        ));
    }

    let mut imported = ImportedCrate::new(name, ImportSource::Serato);
    imported.origin = Some(path.to_path_buf());
    imported.playlists.push(root);
    imported.warnings = warnings;
    Ok(imported)
}

/// Walks a Serato TLV stream, collecting `vrsn` and every `ptrk` (including those wrapped in
/// `otrk` rows). Malformed lengths stop the current record list and set `malformed`.
fn walk_records<'a>(
    payload: &'a [u8],
    depth: u8,
    version: &mut Option<String>,
    paths: &mut Vec<&'a [u8]>,
    malformed: &mut bool,
) {
    let mut offset = 0usize;
    while offset + 8 <= payload.len() {
        let tag = &payload[offset..offset + 4];
        let length = u32::from_be_bytes([
            payload[offset + 4],
            payload[offset + 5],
            payload[offset + 6],
            payload[offset + 7],
        ]) as usize;
        offset += 8;

        let Some(end) = offset.checked_add(length) else {
            *malformed = true;
            return;
        };
        if end > payload.len() {
            *malformed = true;
            return;
        }
        let data = &payload[offset..end];
        offset = end;

        match tag {
            b"vrsn" => {
                *version = Some(
                    String::from_utf8_lossy(data)
                        .trim_end_matches('\0')
                        .trim()
                        .to_owned(),
                );
            }
            b"ptrk" => paths.push(data),
            b"otrk" if depth < 4 => walk_records(data, depth + 1, version, paths, malformed),
            _ => {}
        }
    }

    if offset < payload.len() {
        *malformed = true;
    }
}

/// Decodes a `ptrk` payload as UTF-16BE. Trailing NUL padding is dropped; odd lengths and empty
/// paths are rejected.
fn decode_ptrk(payload: &[u8]) -> Result<String, ()> {
    if payload.is_empty() || !payload.len().is_multiple_of(2) {
        return Err(());
    }
    let units: Vec<u16> = payload
        .as_chunks::<2>()
        .0
        .iter()
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
        .collect();
    let text = String::from_utf16_lossy(&units);
    let text = text.trim_end_matches('\0');
    if text.trim().is_empty() {
        Err(())
    } else {
        Ok(text.to_owned())
    }
}

/// Creates (or reuses) the `%%` folder chain and appends the track at the end.
fn add_track(root: &mut ImportedPlaylist, folders: &[&str], track: ImportedTrack) {
    if folders.is_empty() {
        root.tracks.push(track);
        return;
    }

    let folder_name = folders[0].trim();
    if folder_name.is_empty() {
        // An empty `%%` component is malformed; keep the track below the current node.
        add_track(root, &folders[1..], track);
        return;
    }

    let position = match root
        .children
        .iter()
        .position(|child| child.name == folder_name)
    {
        Some(position) => position,
        None => {
            root.children.push(ImportedPlaylist::new(folder_name));
            root.children.len() - 1
        }
    };
    add_track(&mut root.children[position], &folders[1..], track);
}

/// Resolves a Serato `ptrk` string against the volume that holds the crate.
///
/// Absolute paths (a Windows drive or a leading `/`) are used as-is. Relative paths lose their
/// leading separators and are joined to the volume root of the `_Serato_` ancestor, or of the
/// crate file itself when no `_Serato_` folder is present. Separators are normalized through
/// [`PathBuf`].
pub fn serato_ptrk_to_path(crate_path: &Path, ptrk: &str) -> PathBuf {
    let text = ptrk.trim();
    if text.is_empty() {
        return PathBuf::new();
    }

    let normalized = text.replace('\\', "/");
    if is_absolute_ptrk(&normalized) {
        return platform_path(&normalized);
    }

    let mut resolved = volume_root(crate_path);
    for component in normalized.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                resolved.pop();
            }
            component => resolved.push(component),
        }
    }
    resolved
}

fn is_absolute_ptrk(text: &str) -> bool {
    let bytes = text.as_bytes();
    let drive =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/';
    drive || text.starts_with('/')
}

fn volume_root(crate_path: &Path) -> PathBuf {
    let absolute = if crate_path.is_absolute() {
        crate_path.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(
            |_| crate_path.to_path_buf(),
            |current| current.join(crate_path),
        )
    };
    let anchor = absolute
        .ancestors()
        .find(|ancestor| {
            ancestor
                .file_name()
                .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("_Serato_"))
        })
        .unwrap_or(absolute.as_path());
    platform_root(anchor)
}

#[cfg(windows)]
fn platform_root(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        if ancestor.parent().is_none() && !ancestor.as_os_str().is_empty() {
            return ancestor.to_path_buf();
        }
    }
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("C:\\"), Path::to_path_buf)
}

#[cfg(not(windows))]
fn platform_root(_path: &Path) -> PathBuf {
    PathBuf::from("/")
}

#[cfg(windows)]
fn platform_path(normalized: &str) -> PathBuf {
    PathBuf::from(normalized.replace('/', "\\"))
}

#[cfg(not(windows))]
fn platform_path(normalized: &str) -> PathBuf {
    PathBuf::from(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(8 + payload.len());
        bytes.extend_from_slice(tag);
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    fn utf16be(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<u8>>()
    }

    fn otrk(text: &str) -> Vec<u8> {
        record(b"otrk", &record(b"ptrk", &utf16be(text)))
    }

    fn write_crate(name: &str, bytes: &[u8]) -> PathBuf {
        let directory = super::super::temp_test_dir("serato");
        let path = directory.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn serato_crates_parse_resolve_and_tolerate_damage() {
        {
            // Serato crate parses utf16 paths and double percent folders.
            let mut bytes = record(b"vrsn", b"1.0/Serato ScratchLive Crate");
            bytes.extend(otrk("House%%Deep%%Music/track-one.mp3"));
            bytes.extend(otrk("Music/track-two.mp3"));
            bytes.extend(otrk("House%%Deep%%Music/track-one.mp3"));
            bytes.extend(otrk("House%%Deep%%Music/track-three.mp3\0"));
            let path = write_crate("House.crate", &bytes);

            let imported = parse_serato_crate(&path).unwrap();
            assert_eq!(imported.name, "House");
            assert_eq!(imported.source, ImportSource::Serato);
            assert_eq!(imported.origin.as_deref(), Some(path.as_path()));
            assert_eq!(imported.playlists.len(), 1);

            let root = &imported.playlists[0];
            assert_eq!(root.name, "House");
            assert_eq!(root.tracks.len(), 1);
            assert_eq!(root.tracks[0].title, "track-two");
            assert!(root.tracks[0].missing);
            assert_eq!(root.tracks[0].analysis.source, AnalysisSource::Import);
            assert_eq!(root.children.len(), 1);

            let house = &root.children[0];
            assert_eq!(house.name, "House");
            assert_eq!(house.children.len(), 1);
            let deep = &house.children[0];
            assert_eq!(deep.name, "Deep");
            assert_eq!(deep.tracks.len(), 2);
            assert_eq!(deep.tracks[0].title, "track-one");
            assert!(
                !deep.tracks[0].path.to_string_lossy().contains("%%"),
                "{:?}",
                deep.tracks[0].path
            );
            assert!(
                deep.tracks[0]
                    .path
                    .ends_with(Path::new("Music/track-one.mp3"))
            );
            assert_eq!(deep.tracks[1].title, "track-three");
            assert_eq!(imported.track_count(), 3);
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
        {
            // Serato truncated records odd utf16 and short footer are warned.
            let mut bytes = record(b"vrsn", b"1.0");
            bytes.extend(otrk("A/good-one.mp3"));
            bytes.extend(record(b"otrk", &record(b"ptrk", &[0x00, 0x41, 0x00])));
            bytes.extend_from_slice(b"otrk");
            bytes.extend_from_slice(&9_000u32.to_be_bytes());
            bytes.extend_from_slice(b"junk");
            let path = write_crate("Broken.crate", &bytes);

            let imported = parse_serato_crate(&path).unwrap();
            assert_eq!(
                imported.track_count(),
                1,
                "truncated records should still yield the valid track"
            );
            assert_eq!(
                imported.playlists[0].tracks[0].title, "good-one",
                "valid track before truncation should be preserved"
            );
            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("truncated")),
                "truncated record warning missing: {:?}",
                imported.warnings
            );
            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("UTF-16")),
                "odd UTF-16 warning missing: {:?}",
                imported.warnings
            );
            let _ = std::fs::remove_dir_all(path.parent().unwrap());

            let mut bytes = record(b"vrsn", b"1.0");
            bytes.extend(otrk("Track.mp3"));
            bytes.extend_from_slice(b"otr");
            let path = write_crate("Tail.crate", &bytes);

            let imported = parse_serato_crate(&path).unwrap();
            assert_eq!(
                imported.track_count(),
                1,
                "valid track before short footer should be preserved"
            );
            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("truncated")),
                "short-footer warning missing: {:?}",
                imported.warnings
            );
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
        {
            // Serato resolves relative paths against drive or volume root.
            #[cfg(windows)]
            {
                let crate_path = Path::new(r"C:\Users\test\_Serato_\Subcrates\House.crate");
                assert_eq!(
                    serato_ptrk_to_path(crate_path, "Music/Deep/a.mp3"),
                    PathBuf::from(r"C:\Music\Deep\a.mp3"),
                    "relative path should resolve against the drive root"
                );
                assert_eq!(
                    serato_ptrk_to_path(crate_path, r"D:\Music\a.mp3"),
                    PathBuf::from(r"D:\Music\a.mp3"),
                    "absolute drive path should pass through"
                );
                // A crate outside `_Serato_` still resolves against its own drive.
                assert_eq!(
                    serato_ptrk_to_path(Path::new(r"E:\Temp\House.crate"), "Music/a.mp3"),
                    PathBuf::from(r"E:\Music\a.mp3"),
                    "crate outside _Serato_ should use its own drive root"
                );
            }
            #[cfg(unix)]
            {
                let crate_path = Path::new("/Users/test/_Serato_/Subcrates/House.crate");
                assert_eq!(
                    serato_ptrk_to_path(crate_path, "Music/Deep/a.mp3"),
                    PathBuf::from("/Music/Deep/a.mp3"),
                    "relative path should resolve against the volume root"
                );
                assert_eq!(
                    serato_ptrk_to_path(crate_path, "/Volumes/Music/a.mp3"),
                    PathBuf::from("/Volumes/Music/a.mp3"),
                    "absolute volume path should pass through"
                );
                assert_eq!(
                    serato_ptrk_to_path(Path::new("/tmp/House.crate"), "Music/a.mp3"),
                    PathBuf::from("/Music/a.mp3"),
                    "crate outside _Serato_ should use its own volume root"
                );
            }
        }
        {
            // Empty and nul only paths are ignored.
            let mut bytes = record(b"vrsn", b"1.0");
            bytes.extend(otrk("\0\0"));
            let path = write_crate("Empty.crate", &bytes);

            let imported = parse_serato_crate(&path).unwrap();
            assert_eq!(imported.track_count(), 0);
            assert_eq!(imported.playlists.len(), 1);
            assert_eq!(imported.playlists[0].name, "Empty");
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
    }
}
