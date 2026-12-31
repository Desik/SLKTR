//! Tells which program a file or folder that the user chose belongs to.

use super::model::{Blocked, ExchangeFormat};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The first element of an XML library is near its start.
const HEAD: u64 = 64 * 1024;

/// The format and what [`super::read_source`] takes for it. Reads only the start of a file.
pub fn recognize(path: &Path) -> Result<(ExchangeFormat, PathBuf), String> {
    use ExchangeFormat::*;
    let known = |format| Ok((format, path.to_owned()));
    if path.is_dir() {
        // The folder itself, or the one or drive it is in.
        if named(path, "_Serato_") {
            return known(Serato);
        }
        for (format, inside) in [
            (Serato, "_Serato_"),
            (EngineDj, "Engine Library/Database2/m.db"),
            (EngineDj, "Database2/m.db"),
            (EngineDj, "m.db"),
            (VirtualDj, "database.xml"),
            (VirtualDj, "VirtualDJ/database.xml"),
            (Traktor, "collection.nml"),
            (Mixxx, "mixxxdb.sqlite"),
            (PioneerUsb, "PIONEER/rekordbox/export.pdb"),
            (PioneerUsb, ".PIONEER/rekordbox/export.pdb"),
            (PioneerUsb, "rekordbox/export.pdb"),
            (PioneerUsb, "export.pdb"),
        ] {
            let inside: PathBuf = path.join(inside).components().collect();
            if inside.exists() && (format != VirtualDj || xml_format(&inside) == Some(VirtualDj)) {
                return Ok((format, inside));
            }
        }
        let newer = [
            "PIONEER/rekordbox/exportLibrary.db",
            ".PIONEER/rekordbox/exportLibrary.db",
            "rekordbox/exportLibrary.db",
            "exportLibrary.db",
        ];
        if newer.iter().any(|inside| path.join(inside).is_file()) {
            return Err(Blocked::OneLibrary.message().into());
        }
        return Err("There is no DJ library in this folder.".into());
    }
    if named(path, "master.sqlite") {
        return known(SeratoSqlite);
    }
    if named(path, "m.db") {
        return known(EngineDj);
    }
    if named(path, "mixxxdb.sqlite") {
        return known(Mixxx);
    }
    if named(path, "export.pdb") {
        return known(PioneerUsb);
    }
    if named(path, "exportLibrary.db") {
        // A drive for all players has the older library beside it.
        let older = path.with_file_name("export.pdb");
        return if older.is_file() {
            Ok((PioneerUsb, older))
        } else {
            Err(Blocked::OneLibrary.message().into())
        };
    }
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    match extension.to_ascii_lowercase().as_str() {
        "m3u" | "m3u8" => known(M3u8),
        "crate" => known(Serato),
        "nml" => known(Traktor),
        "xml" => match xml_format(path) {
            Some(format) => known(format),
            None => Err("This XML file is not a library that SLKTR can read.".into()),
        },
        _ if named(path, "database V2") => {
            Ok((Serato, path.parent().unwrap_or(Path::new("")).to_owned()))
        }
        _ => Err("This file is not a library that SLKTR can read.".into()),
    }
}

fn named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|found| found.eq_ignore_ascii_case(name))
}

fn xml_format(path: &Path) -> Option<ExchangeFormat> {
    let mut head = Vec::new();
    File::open(path)
        .ok()?
        .take(HEAD)
        .read_to_end(&mut head)
        .ok()?;
    // Also finds the names in a file with two bytes for each letter.
    head.retain(|byte| *byte != 0);
    let head = String::from_utf8_lossy(&head);
    [
        ("<DJ_PLAYLISTS", ExchangeFormat::Rekordbox),
        ("<VirtualDJ_Database", ExchangeFormat::VirtualDj),
        ("<plist", ExchangeFormat::AppleMusic),
        ("<NML", ExchangeFormat::Traktor),
    ]
    .into_iter()
    .find_map(|(root, format)| head.contains(root).then_some(format))
}
