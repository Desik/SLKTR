//! The tables of `export.pdb`, the database that Rekordbox writes for CDJ and XDJ players.
//!
//! The file is a list of pages of equal size. Each table is a chain of pages. Every number in it
//! is checked before it is used, and no page is read twice, so no chain can go in circles.

use std::collections::{HashMap, HashSet};

/// Rows start behind this. Their offsets count from here too.
const PAGE_HEADER: usize = 0x28;
/// Offsets of 16 rows, one bit for each row that is there, and 16 bits without a use here.
const GROUP: usize = 0x24;
const TABLES: usize = 0x1C;
const MAX_TABLES: usize = 64;
/// Rows of one table. They can overlap in a hostile file, so its size alone is no limit.
const MAX_ROWS: usize = 2_000_000;
const MAX_ENTRIES: usize = 10_000_000;

const TOO_LARGE: &str = "The database of this USB drive is too large.";
const NOT_ONE: &str = "This export.pdb is damaged, or not from Rekordbox.";
const CUT_OFF: &str = "This export.pdb is cut off.";

pub(in crate::exchange) type Names = HashMap<u32, Text>;

#[derive(Debug, Default)]
pub(in crate::exchange) struct Database {
    pub tracks: Vec<Track>,
    pub artists: Names,
    pub albums: Names,
    pub genres: Names,
    pub keys: Names,
    pub playlists: Vec<Playlist>,
    pub entries: Vec<Entry>,
    /// The tables that lack a page or a row, once for each time.
    pub damaged: Vec<&'static str>,
}

#[derive(Debug)]
pub(in crate::exchange) struct Track {
    pub id: u32,
    pub artist: u32,
    pub album: u32,
    pub genre: u32,
    pub key: u32,
    pub color: u8,
    pub rating: u8,
    /// Hundredths of a BPM.
    pub tempo: u32,
    pub seconds: u16,
    pub title: Text,
    pub comment: Text,
    pub path: Text,
    pub analysis: Text,
    /// What SLKTR has no field for and this track has.
    pub no_field: Vec<&'static str>,
}

#[derive(Debug)]
pub(in crate::exchange) struct Playlist {
    pub id: u32,
    pub parent: u32,
    pub order: u32,
    pub is_folder: bool,
    pub name: Text,
}

#[derive(Debug)]
pub(in crate::exchange) struct Entry {
    pub playlist: u32,
    pub order: u32,
    pub track: u32,
}

/// `Err` for text that is not readable.
pub(in crate::exchange) type Text = Result<String, Damaged>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::exchange) struct Damaged;

/// The tables that are read, with their numbers in the file.
const READ: [(u32, &str); 7] = [
    (0, "tracks"),
    (1, "genres"),
    (2, "artists"),
    (3, "albums"),
    (5, "keys"),
    (7, "playlists"),
    (8, "playlist entries"),
];

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let bytes = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// Reads all tables, or tells why this is no such database.
pub(in crate::exchange) fn parse(
    file: &[u8],
    cancelled: &dyn Fn() -> bool,
) -> Result<Database, String> {
    let size = u32_at(file, 4).ok_or(NOT_ONE)? as usize;
    let count = u32_at(file, 8).ok_or(NOT_ONE)? as usize;
    if u32_at(file, 0) != Some(0)
        || !(512..=1 << 20).contains(&size)
        || !size.is_power_of_two()
        || !(1..=MAX_TABLES).contains(&count)
        || TABLES + count * 16 > size
    {
        return Err(NOT_ONE.into());
    }
    if !file.len().is_multiple_of(size) {
        return Err(CUT_OFF.into());
    }
    let mut reader = Reader {
        file,
        size,
        seen: vec![false; file.len() / size],
        // Each text of a sound file is counted once. Only made-up rows share their bytes.
        text_left: file.len().saturating_mul(4),
        database: Database::default(),
    };
    let mut tables = HashMap::new();
    for table in 0..count {
        let at = |field: usize| u32_at(file, TABLES + table * 16 + field).ok_or(NOT_ONE);
        if tables.insert(at(0)?, (at(8)?, at(12)?)).is_some() {
            return Err(NOT_ONE.into());
        }
    }
    for (kind, name) in READ {
        let Some(&(first, last)) = tables.get(&kind) else {
            return Err(NOT_ONE.into());
        };
        reader.table(kind, name, first, last, cancelled)?;
    }
    Ok(reader.database)
}

struct Reader<'a> {
    file: &'a [u8],
    /// Of a page.
    size: usize,
    seen: Vec<bool>,
    text_left: usize,
    database: Database,
}

impl Reader<'_> {
    fn table(
        &mut self,
        kind: u32,
        name: &'static str,
        first: u32,
        last: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let mut next = first;
        let mut rows = 0;
        loop {
            if cancelled() {
                return Err(super::CANCELLED.into());
            }
            let index = next as usize;
            let is_new = self
                .seen
                .get_mut(index)
                .map(|seen| !std::mem::replace(seen, true));
            if is_new != Some(true) {
                // A page that is not in the file, or a circle.
                self.database.damaged.push(name);
                return Ok(());
            }
            let page = &self.file[index * self.size..][..self.size];
            if u32_at(page, 4) != Some(next) || u32_at(page, 8) != Some(kind) {
                self.database.damaged.push(name);
                return Ok(());
            }
            // Pages with this bit hold an index of the table, not rows.
            if page[0x1B] & 0x40 == 0 {
                self.page(kind, name, page, &mut rows)?;
            }
            if next == last {
                return Ok(());
            }
            next = u32_at(page, 0x0C).unwrap_or(u32::MAX);
        }
    }

    fn page(
        &mut self,
        kind: u32,
        name: &'static str,
        page: &[u8],
        rows: &mut usize,
    ) -> Result<(), String> {
        let counts = u32::from_le_bytes([page[0x18], page[0x19], page[0x1A], 0]);
        // Offsets that were ever used, and rows that are there now.
        let (offsets, present) = ((counts & 0x1FFF) as usize, (counts >> 13) as usize);
        let groups = offsets.div_ceil(16);
        // The last group can be shorter, but never lacks its bits.
        let index = groups.saturating_sub(1) * GROUP
            + if groups == 0 {
                0
            } else {
                4 + 2 * (offsets - (groups - 1) * 16)
            };
        let Some(heap_end) = self
            .size
            .checked_sub(index)
            .filter(|end| *end >= PAGE_HEADER)
        else {
            self.database.damaged.push(name);
            return Ok(());
        };
        let mut found = 0;
        let mut starts = HashSet::new();
        for row in 0..offsets {
            let base = self.size - row / 16 * GROUP;
            let bits = u16_at(page, base - 4).unwrap_or_default();
            if bits >> (row % 16) & 1 == 0 {
                continue;
            }
            found += 1;
            *rows += 1;
            let limit = if kind == 8 { MAX_ENTRIES } else { MAX_ROWS };
            if *rows > limit {
                return Err(TOO_LARGE.into());
            }
            let offset = u16_at(page, base - 6 - 2 * (row % 16)).unwrap_or_default();
            let bytes = page[..heap_end]
                .get(PAGE_HEADER + usize::from(offset)..)
                .filter(|_| starts.insert(offset));
            if bytes.and_then(|bytes| self.row(kind, bytes)).is_none() {
                self.database.damaged.push(name);
            }
            if self.text_left == 0 {
                return Err(TOO_LARGE.into());
            }
        }
        // The page says how many rows it has, so one that lost its bit is noticed.
        if found < present {
            self.database.damaged.push(name);
        }
        Ok(())
    }

    /// `None` when the row does not fit.
    fn row(&mut self, kind: u32, row: &[u8]) -> Option<()> {
        match kind {
            0 => {
                let track = self.track(row)?;
                self.database.tracks.push(track);
            }
            1 => {
                let name = self.text(row, 4);
                self.database.genres.insert(u32_at(row, 0)?, name);
            }
            2 | 3 => {
                let (id_at, offset_at) = if kind == 2 { (4, 8) } else { (12, 20) };
                // One bit tells whether the offset of the name has one byte or two.
                let offset = if u16_at(row, 0)? & 4 == 0 {
                    usize::from(*row.get(offset_at + 1)?)
                } else {
                    usize::from(u16_at(row, offset_at + 2)?)
                };
                let (id, name) = (u32_at(row, id_at)?, self.text(row, offset));
                let names = if kind == 2 {
                    &mut self.database.artists
                } else {
                    &mut self.database.albums
                };
                names.insert(id, name);
            }
            5 => {
                let name = self.text(row, 8);
                self.database.keys.insert(u32_at(row, 0)?, name);
            }
            7 => {
                let playlist = Playlist {
                    parent: u32_at(row, 0)?,
                    order: u32_at(row, 8)?,
                    id: u32_at(row, 12)?,
                    is_folder: u32_at(row, 16)? != 0,
                    name: self.text(row, 20),
                };
                self.database.playlists.push(playlist);
            }
            _ => self.database.entries.push(Entry {
                order: u32_at(row, 0)?,
                track: u32_at(row, 4)?,
                playlist: u32_at(row, 8)?,
            }),
        }
        Some(())
    }

    fn track(&mut self, row: &[u8]) -> Option<Track> {
        let number = |at| u32_at(row, at);
        let mut text = |index: usize| {
            let offset = u16_at(row, 0x5E + 2 * index)?;
            Some(self.text(row, usize::from(offset)))
        };
        let (analysis, comment, title, path) = (text(14)?, text(16)?, text(17)?, text(20)?);
        let mut no_field = Vec::new();
        for (name, at) in [
            ("composer", 0x0C),
            ("original artist", 0x24),
            ("label", 0x28),
            ("remixer", 0x2C),
        ] {
            if number(at)? != 0 {
                no_field.push(name);
            }
        }
        if u16_at(row, 0x50)? != 0 {
            no_field.push("year");
        }
        Some(Track {
            id: number(0x48)?,
            artist: number(0x44)?,
            album: number(0x40)?,
            genre: number(0x3C)?,
            key: number(0x20)?,
            tempo: number(0x38)?,
            seconds: u16_at(row, 0x54)?,
            color: *row.get(0x58)?,
            rating: *row.get(0x59)?,
            title,
            comment,
            path,
            analysis,
            no_field,
        })
    }

    /// The text at `offset` of a row.
    fn text(&mut self, row: &[u8], offset: usize) -> Text {
        let bytes = row.get(offset..).ok_or(Damaged)?;
        let kind = *bytes.first().ok_or(Damaged)?;
        let (kind, text) = if kind & 1 == 1 {
            // Short ASCII. The other bits are the length with this byte.
            (0x40, bytes.get(1..usize::from(kind >> 1)))
        } else {
            let length = usize::from(u16_at(bytes, 1).ok_or(Damaged)?);
            (kind, bytes.get(4..length))
        };
        let text = text.ok_or(Damaged)?;
        self.text_left = self.text_left.saturating_sub(text.len());
        let text = match kind & 0x70 {
            // UTF-8 also reads ASCII.
            0x40 | 0x20 => std::str::from_utf8(text).map_err(|_| Damaged)?.to_owned(),
            0x10 => {
                let (pairs, []) = text.as_chunks::<2>() else {
                    return Err(Damaged);
                };
                let unit = if kind & 0x80 == 0 {
                    u16::from_be_bytes
                } else {
                    u16::from_le_bytes
                };
                let units: Vec<u16> = pairs.iter().map(|pair| unit(*pair)).collect();
                String::from_utf16(&units).map_err(|_| Damaged)?
            }
            _ => return Err(Damaged),
        };
        Ok(text.trim_matches(['\0', ' ']).to_owned())
    }
}
