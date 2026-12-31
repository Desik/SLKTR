use super::files::{Context, copy_file, copy_input, create_file, plain_file};
use super::{DATABASE, DB_LIMIT, JSON_LIMIT, PORTABLE_SETTINGS, SETTINGS};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use zip::read::{ArchiveOffset, Config};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

fn entry(name: &[u8]) -> Result<(&'static str, u64), String> {
    match name {
        b"library.db" => Ok((DATABASE, DB_LIMIT)),
        b"settings.json" => Ok((SETTINGS, JSON_LIMIT)),
        b"slktr-settings.json" => Ok((PORTABLE_SETTINGS, JSON_LIMIT)),
        _ => Err("Backup contains an unexpected file name".into()),
    }
}

fn check_payload(dir: &Path) -> Result<(), String> {
    if plain_file(&dir.join(DATABASE))?.is_none() {
        return Err("Backup is missing library.db".into());
    }
    if plain_file(&dir.join(SETTINGS))?.is_some()
        && plain_file(&dir.join(PORTABLE_SETTINGS))?.is_some()
    {
        return Err("Backup contains two settings files".into());
    }
    Ok(())
}

pub(super) fn stage_folder(source: &Path, staging: &Path) -> Result<(), String> {
    for item in fs::read_dir(source).context("read backup folder")? {
        let item = item.context("read backup folder entry")?;
        let file_name = item.file_name();
        let (name, limit) = entry(file_name.as_encoded_bytes())?;
        copy_file(&item.path(), &staging.join(name), limit)?;
    }
    check_payload(staging)
}

pub(super) fn stage_zip(source: &Path, staging: &Path) -> Result<(), String> {
    plain_file(source)?.ok_or("Backup ZIP is missing")?;
    let mut file = File::open(source).context("open backup ZIP")?;
    check_zip_footer(&mut file)?;
    let config = Config {
        archive_offset: ArchiveOffset::Known(0),
    };
    let mut zip = ZipArchive::with_config(config, file).context("read backup ZIP")?;
    if !(1..=2).contains(&zip.len()) {
        return Err("Backup ZIP must contain a library and at most one settings file".into());
    }
    zip.validate_header_consistency()
        .context("validate backup ZIP headers")?;
    for index in 0..zip.len() {
        let file = zip.by_index(index).context("open backup ZIP entry")?;
        let (name, limit) = entry(file.name_raw())?;
        if !file.name().is_ok_and(|decoded| decoded == name)
            || !file.is_file()
            || file
                .unix_mode()
                .is_some_and(|mode| !matches!(mode & 0o170000, 0 | 0o100000))
            || file.encrypted()
            || file.compression() != CompressionMethod::Stored
            || file.compressed_size() != file.size()
        {
            return Err(format!("Invalid backup ZIP entry {name}"));
        }
        let size = file.size();
        copy_input(file, &staging.join(name), size, limit)?;
    }
    check_payload(staging)
}

// The writer emits an ordinary single-disk ZIP with no comment. Check these limits before the
// library allocates an index from an untrusted central directory.
fn check_zip_footer(file: &mut File) -> Result<(), String> {
    const MAX_DIRECTORY: u64 = 128 * 1024;
    const MAX_ARCHIVE: u64 = DB_LIMIT + JSON_LIMIT + 2 * MAX_DIRECTORY;
    let size = file.metadata().context("read backup ZIP size")?.len();
    if !(22..=MAX_ARCHIVE).contains(&size) {
        return Err("Backup ZIP has an invalid size".into());
    }
    let mut footer = [0; 22];
    file.seek(SeekFrom::End(-22))
        .context("seek to backup ZIP footer")?;
    file.read_exact(&mut footer)
        .context("read backup ZIP footer")?;
    let entries = u16::from_le_bytes([footer[10], footer[11]]);
    let directory_size = u64::from(u32::from_le_bytes(footer[12..16].try_into().unwrap()));
    let directory_start = u64::from(u32::from_le_bytes(footer[16..20].try_into().unwrap()));
    if &footer[..8] != b"PK\x05\x06\0\0\0\0"
        || footer[8..10] != footer[10..12]
        || !(1..=2).contains(&entries)
        || !(46 * u64::from(entries)..=MAX_DIRECTORY).contains(&directory_size)
        || directory_start + directory_size != size - 22
        || footer[20..] != [0, 0]
    {
        return Err("Invalid backup ZIP footer".into());
    }
    file.rewind().context("rewind backup ZIP")
}

pub(super) fn write(payload: &Path, output: &Path) -> Result<(), String> {
    let mut zip = ZipWriter::new(create_file(output)?);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for name in [DATABASE, SETTINGS, PORTABLE_SETTINGS] {
        let path = payload.join(name);
        if plain_file(&path)?.is_some() {
            zip.start_file(name, options)
                .context("write backup ZIP header")?;
            let mut file = File::open(&path).context("open snapshot file")?;
            io::copy(&mut file, &mut zip).context("write backup ZIP entry")?;
        }
    }
    let file = zip.finish().context("finish backup ZIP")?;
    file.sync_all().context("sync backup ZIP")
}
