//! Engine DJ's `Engine Library/Database2/m.db`. Read only.
//!
//! The tables, columns and packed values are those that other people have described for schema
//! versions 2.18 to 3.0. Only a private copy is opened, see [`super::sqlite`].
//!
//! Paths start at the `Engine Library` folder. Playlists and their entries are chains: each one
//! names the next, and 0 ends the chain. Cues, loops and the grid are packed values that count in
//! samples.

use super::location::{LocationError, is_stream, parse_entry};
use super::model::{
    ExchangeCue, ExchangeFormat, ExchangePlaylist, ExchangeTrack, FlatPlaylist, LibraryExchange,
    SavedLoop, TempoMarker, nest,
};
use super::source_info;
use super::sqlite::{CANCELLED, Columns, Vendor};
use super::warning::{WarningKind, Warnings};
use super::xml::label;
use crate::track_meta::{MusicalKey, is_valid_bpm};
use flate2::read::ZlibDecoder;
use rusqlite::Connection;
use rusqlite::types::ValueRef;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

const VENDOR: Vendor = Vendor("Engine DJ");
const MAX_TRACKS: usize = 2_000_000;
const MAX_ENTRIES: usize = 10_000_000;
const MAX_PLAYLISTS: usize = 200_000;

/// The most that one packed value may hold once unpacked.
const MAX_TRACK_DATA: usize = 4 * 1024;
const MAX_MARKS: usize = 64 * 1024;
const MAX_GRID: usize = 4 * 1024 * 1024;
/// The most that all packed values of one import may hold. A library of 100 000 tracks needs a
/// small part of this.
pub(super) const MAX_UNPACKED: u64 = 1_000_000_000;
/// The most tempo markers of one import, for the memory they stay in.
const MAX_MARKERS: usize = 5_000_000;
/// A packed value larger than this is not even loaded.
const MAX_PACKED: usize = 4 * 1024 * 1024;
/// Engine DJ has 8 hot cues and 8 loops.
const MAX_SLOTS: u64 = 64;

const KNOWN: [(i64, i64, i64); 10] = [
    (2, 18, 0),
    (2, 20, 1),
    (2, 20, 2),
    (2, 20, 3),
    (2, 21, 0),
    (2, 21, 1),
    (2, 21, 2),
    (3, 0, 0),
    (3, 0, 1),
    (3, 0, 2),
];

const TRACK: [&str; 18] = [
    "id",
    "path",
    "title",
    "artist",
    "album",
    "genre",
    "comment",
    "bpm",
    "bpmAnalyzed",
    "key",
    "rating",
    "length",
    "uri",
    "streamingSource",
    "originDatabaseUuid",
    "originTrackId",
    "composer",
    "label",
];
/// Columns of `Track` that SLKTR has no field for.
const NO_FIELD: [&str; 4] = ["composer", "label", "remixer", "year"];
const PACKED: [&str; 4] = ["trackData", "quickCues", "loops", "beatData"];

const INFORMATION: (&str, &[&str]) = (
    "Information",
    &[
        "uuid",
        "schemaVersionMajor",
        "schemaVersionMinor",
        "schemaVersionPatch",
    ],
);
const TABLES: [(&str, &[&str]); 4] = [
    ("Track", &TRACK),
    ("Track", &["remixer", "year"]),
    ("Playlist", &["id", "title", "parentListId", "nextListId"]),
    (
        "PlaylistEntity",
        &["id", "listId", "trackId", "databaseUuid", "nextEntityId"],
    ),
];

/// Reads an `m.db`. Missing files stay in it. This does not look for the files.
///
/// Any damage that SQLite notices is an error, never a part of the library.
pub fn read(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<LibraryExchange, String> {
    read_in(path, &std::env::temp_dir(), cancelled)
}

/// The UUID that an Engine DJ database gives itself. Reads a private copy, like [`read`], so the
/// file and its folder are never touched.
pub fn database_id(path: &Path) -> Result<String, String> {
    database_id_in(path, &std::env::temp_dir())
}

pub(super) fn database_id_in(path: &Path, temp: &Path) -> Result<String, String> {
    let copy = VENDOR.open(path, temp, &|| false)?;
    let connection = &copy.connection;
    const CHOOSE: &str = "Choose m.db in the folder Engine Library/Database2.";
    VENDOR.check_schema(connection, &[INFORMATION], CHOOSE)?;
    let fail = |error| VENDOR.sql_error(error);
    let mut statement = connection
        .prepare("SELECT uuid FROM Information")
        .map_err(fail)?;
    let mut rows = statement.query([]).map_err(fail)?;
    let mut found = Vec::new();
    while let Some(row) = rows.next().map_err(fail)? {
        if found.len() >= 16 {
            return Err("This Engine DJ database has too many rows in Information.".into());
        }
        let value = row.get_ref(0).map_err(fail)?;
        let uuid = match value {
            ValueRef::Text(bytes) if bytes.len() <= 128 => std::str::from_utf8(bytes)
                .ok()
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty()),
            _ => None,
        };
        found.push(uuid);
    }
    match found.as_slice() {
        [Some(uuid)] => Ok(uuid.clone()),
        _ => Err("This Engine DJ database does not say which one it is.".into()),
    }
}

/// [`read`] with its private copy inside `temp`.
pub(super) fn read_in(
    path: &Path,
    temp: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<LibraryExchange, String> {
    let mut exchange = LibraryExchange::new(ExchangeFormat::EngineDj, "Engine DJ Library");
    exchange.source = source_info(ExchangeFormat::EngineDj, path);
    let source = exchange.source.path.clone();
    let folder = source.parent().filter(|folder| {
        folder
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("Database2"))
    });
    // From anywhere else, every path in it would lead to another place.
    let base = folder.and_then(Path::parent).ok_or(
        "Choose m.db in the folder Engine Library/Database2. Its paths start there, so a copy \
         elsewhere cannot be read.",
    )?;
    let copy = VENDOR.open(path, temp, cancelled)?;
    let connection = &copy.connection;
    const CHOOSE: &str = "Choose m.db in the folder Engine Library/Database2.";
    VENDOR.check_schema(connection, &[INFORMATION], CHOOSE)?;

    let mut reader = Reader {
        connection,
        cancelled,
        exchange,
        unpacker: Unpacker::default(),
        own: String::new(),
    };
    let version = reader.version()?;
    let (major, minor, patch) = version;
    let text = format!("{major}.{minor}.{patch}");
    if !matches!(major, 2 | 3) {
        return Err(format!(
            "This Engine DJ database has version {text}. SLKTR reads versions 2 and 3. Update \
             Engine DJ and open the library in it once."
        ));
    }
    reader.exchange.source.vendor = Some("Engine DJ".into());
    reader.exchange.source.vendor_version = Some(text.clone());
    if !KNOWN.contains(&version) {
        reader
            .exchange
            .warnings
            .add(WarningKind::UnknownVersion, text);
    }
    VENDOR.check_schema(connection, &TABLES, CHOOSE)?;
    // Version 3 moved the packed values to a table of their own. Before that, a view has this name.
    let packed = if major == 2 {
        VENDOR.check_schema(connection, &[("Track", &PACKED)], CHOOSE)?;
        "Track AS t"
    } else {
        let columns = ["trackId", PACKED[0], PACKED[1], PACKED[2], PACKED[3]];
        VENDOR.check_schema(connection, &[("PerformanceData", &columns)], CHOOSE)?;
        "Track AS t LEFT JOIN PerformanceData AS p ON p.trackId = t.id"
    };
    let packed_in = if major == 2 { "t" } else { "p" };
    let places = reader.tracks(base, packed, packed_in)?;
    reader.playlists(&places)?;
    let mut exchange = reader.exchange;
    exchange.complete = !exchange.warnings.say_incomplete();
    Ok(exchange)
}

/// Where the tracks of the database are in the exchange. `None` for one that was skipped and
/// counted.
#[derive(Default)]
struct Places {
    by_id: HashMap<i64, Option<usize>>,
    /// The same by the database and number that a track had first, before a copy to a drive.
    by_origin: HashMap<(String, i64), Option<usize>>,
}

struct Reader<'a> {
    connection: &'a Connection,
    cancelled: &'a dyn Fn() -> bool,
    exchange: LibraryExchange,
    unpacker: Unpacker,
    /// The ID of this database.
    own: String,
}

impl Reader<'_> {
    fn rows(
        &mut self,
        sql: &str,
        limit: usize,
        mut each: impl FnMut(&mut Columns<'_, '_>, &mut Unpacker) -> Result<(), String>,
    ) -> Result<(), String> {
        let fail = |error| VENDOR.sql_error(error);
        let mut statement = self.connection.prepare(sql).map_err(fail)?;
        let mut rows = statement.query([]).map_err(fail)?;
        let mut count = 0usize;
        while let Some(row) = rows.next().map_err(fail)? {
            count += 1;
            if count > limit {
                return Err("The Engine DJ library is too large.".into());
            }
            if count % 256 == 1 && (self.cancelled)() {
                return Err(CANCELLED.into());
            }
            let mut columns = Columns {
                row,
                warnings: &mut self.exchange.warnings,
                vendor: VENDOR,
            };
            each(&mut columns, &mut self.unpacker)?;
        }
        Ok(())
    }

    fn version(&mut self) -> Result<(i64, i64, i64), String> {
        let mut found = Vec::new();
        self.rows(
            "SELECT uuid, schemaVersionMajor, schemaVersionMinor, schemaVersionPatch
             FROM Information",
            16,
            |row, _| {
                let number = |index| Ok::<_, String>(row.integer(index)?.unwrap_or(-1));
                let version = (number(1)?, number(2)?, number(3)?);
                found.push((row.text(0)?.unwrap_or_default(), version));
                Ok(())
            },
        )?;
        let [(own, version)] = &mut found[..] else {
            return Err("This Engine DJ database does not say its version.".into());
        };
        self.own = std::mem::take(own);
        Ok(*version)
    }

    fn tracks(&mut self, base: &Path, from: &str, packed: &str) -> Result<Places, String> {
        let columns: Vec<String> = TRACK[..16]
            .iter()
            .chain(&NO_FIELD)
            .map(|name| format!("t.\"{name}\""))
            .chain(PACKED.iter().map(|name| {
                // `length` does not load the value. Text stands for one that is too large.
                format!(
                    "CASE WHEN length({packed}.\"{name}\") > {MAX_PACKED} THEN 'x'
                     ELSE {packed}.\"{name}\" END"
                )
            }))
            .chain([format!(
                "{packed}.{} IS NULL",
                if packed == "p" { "trackId" } else { "id" }
            )])
            .collect();
        let sql = format!("SELECT {} FROM {from}", columns.join(", "));
        let mut places = Places::default();
        let mut tracks: Vec<ExchangeTrack> = Vec::new();
        self.rows(&sql, MAX_TRACKS, |row, unpacker| {
            let Some(id) = row.integer(0)? else {
                row.warnings.add(WarningKind::DamagedRecord, "track");
                return Ok(());
            };
            let place = read_track(row, base, unpacker)?.map(|track| {
                tracks.push(track);
                tracks.len() - 1
            });
            places.by_id.insert(id, place);
            if let (Some(origin), Some(first)) = (row.text(14)?, row.integer(15)?) {
                places.by_origin.insert((origin, first), place);
            }
            Ok(())
        })?;
        self.exchange.tracks = tracks;
        Ok(places)
    }

    fn playlists(&mut self, places: &Places) -> Result<(), String> {
        // One list after another, so that the names of its database are not kept for every entry.
        let mut entries: HashMap<i64, Vec<(i64, i64, Entry)>> = HashMap::new();
        let own = self.own.clone();
        self.rows(
            "SELECT id, listId, trackId, databaseUuid, nextEntityId FROM PlaylistEntity",
            MAX_ENTRIES,
            |row, _| {
                let (Some(id), Some(list), Some(track), Some(next)) = (
                    row.integer(0)?,
                    row.integer(1)?,
                    row.integer(2)?,
                    row.integer(4)?,
                ) else {
                    row.warnings
                        .add(WarningKind::DamagedRecord, "playlist entry");
                    return Ok(());
                };
                let database = row.text(3)?.unwrap_or_default();
                let here = database.is_empty() || database == own;
                let local = here.then(|| places.by_id.get(&track)).flatten();
                let place = local.or_else(|| places.by_origin.get(&(database, track)));
                let entry = match place {
                    Some(Some(place)) => Entry::Track(*place),
                    Some(None) => Entry::Skipped,
                    None if here => Entry::Unknown,
                    None => Entry::Elsewhere,
                };
                entries.entry(list).or_default().push((id, next, entry));
                Ok(())
            },
        )?;

        let mut lists: HashMap<i64, Vec<(i64, i64, String)>> = HashMap::new();
        self.rows(
            "SELECT id, title, parentListId, nextListId FROM Playlist",
            MAX_PLAYLISTS,
            |row, _| {
                let title = row.text(1)?.unwrap_or_else(|| "Untitled".into());
                match (row.integer(0)?, row.integer(2)?, row.integer(3)?) {
                    (Some(id), Some(parent), Some(next)) => {
                        lists.entry(parent).or_default().push((id, next, title));
                    }
                    _ => row.warnings.add(WarningKind::DamagedRecord, title),
                }
                Ok(())
            },
        )?;
        let warnings = &mut self.exchange.warnings;
        let has_children: HashSet<i64> = lists.keys().copied().collect();
        let mut flat = Vec::new();
        let mut parents: Vec<i64> = has_children.iter().copied().collect();
        parents.sort_unstable();
        for parent in parents {
            let (ordered, whole) = chain(lists.remove(&parent).unwrap_or_default());
            if !whole {
                warnings.add(WarningKind::DamagedRecord, "order of the playlists");
            }
            for (id, title) in ordered {
                let (members, whole) = chain(entries.remove(&id).unwrap_or_default());
                if !whole {
                    warnings.add(WarningKind::DamagedRecord, title.clone());
                }
                let mut playlist = ExchangePlaylist::new(title);
                playlist.is_folder = members.is_empty() && has_children.contains(&id);
                for (_, entry) in members {
                    let missing = match entry {
                        Entry::Track(place) => {
                            playlist.tracks.push(place);
                            continue;
                        }
                        Entry::Skipped => continue,
                        Entry::Unknown => WarningKind::UnknownPlaylistTrack,
                        Entry::Elsewhere => WarningKind::OtherDrive,
                    };
                    warnings.add(missing, playlist.name.clone());
                }
                flat.push(FlatPlaylist {
                    id,
                    parent: (parent != 0).then_some(parent),
                    playlist,
                });
            }
        }
        if !entries.is_empty() {
            warnings.add_many(
                WarningKind::DamagedRecord,
                entries.len(),
                "entries of a missing playlist",
            );
        }
        let (playlists, lost) = nest(flat);
        for name in lost {
            warnings.add(WarningKind::DamagedRecord, name);
        }
        self.exchange.playlists = playlists;

        // Versions before 2.20 have none.
        let smart = [("Smartlist", ["title"].as_slice())];
        if VENDOR.check_schema(self.connection, &smart, "").is_ok() {
            self.rows("SELECT title FROM Smartlist", MAX_PLAYLISTS, |row, _| {
                let title = row.text(0)?.unwrap_or_default();
                row.warnings.add(WarningKind::SmartCrate, title);
                Ok(())
            })?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Entry {
    Track(usize),
    /// Counted with the tracks.
    Skipped,
    Unknown,
    /// In the database of another drive.
    Elsewhere,
}

/// Follows a chain of `(id, next, value)` from its start. When it is broken, the rest comes in the
/// order of the IDs, and the answer is `false`.
fn chain<T>(mut links: Vec<(i64, i64, T)>) -> (Vec<(i64, T)>, bool) {
    links.sort_by_key(|(id, _, _)| *id);
    let followed: HashSet<i64> = links.iter().map(|(_, next, _)| *next).collect();
    let mut starts = links.iter().filter(|(id, _, _)| !followed.contains(id));
    let mut current = starts.next().map_or(0, |(id, _, _)| *id);
    let mut whole = links.is_empty() || (current != 0 && starts.next().is_none());
    let rest_order: Vec<i64> = links.iter().map(|(id, _, _)| *id).collect();
    let mut left: HashMap<i64, (i64, T)> = links
        .into_iter()
        .map(|(id, next, value)| (id, (next, value)))
        .collect();
    let mut ordered = Vec::with_capacity(rest_order.len());
    while let Some((next, value)) = left.remove(&current) {
        ordered.push((current, value));
        current = next;
    }
    whole &= left.is_empty() && current == 0 || rest_order.is_empty();
    for id in rest_order {
        if let Some((_, value)) = left.remove(&id) {
            ordered.push((id, value));
        }
    }
    (ordered, whole)
}

// ── Tracks ────────────────────────────────────────────────────────────────────────────────

/// `None` for a track that was skipped and counted.
fn read_track(
    row: &mut Columns<'_, '_>,
    base: &Path,
    unpacker: &mut Unpacker,
) -> Result<Option<ExchangeTrack>, String> {
    let path = row.text(1)?.unwrap_or_default();
    let title = row.text(2)?;
    let uri = row.text(12)?.unwrap_or_default();
    let example = title.clone().unwrap_or_else(|| path.clone());
    let streamed = row.text(13)?.is_some() || is_stream(&uri);
    let location = if path.is_empty() && streamed {
        Err(LocationError::Stream)
    } else {
        parse_entry(&path, base)
    };
    let path = match location {
        Ok(path) => path,
        Err(error) => {
            let kind = match error {
                LocationError::Stream => WarningKind::Stream,
                LocationError::Unsupported => WarningKind::UnsupportedLocation,
            };
            row.warnings.add(kind, example);
            return Ok(None);
        }
    };
    let mut track = ExchangeTrack {
        external_id: row.integer(0)?.map(|id| id.to_string()),
        path,
        title,
        artist: row.text(3)?,
        album: row.text(4)?,
        genre: row.text(5)?,
        comments: row.text(6)?,
        duration: row.number(11)?.filter(|seconds| *seconds > 0.0),
        ..ExchangeTrack::default()
    };
    // The analysis is more exact than the whole number beside it.
    let bpm = row.number(8)?.filter(|bpm| *bpm != 0.0).or(row.number(7)?);
    match bpm {
        Some(bpm) if is_valid_bpm(bpm) => track.bpm = Some(bpm),
        None | Some(0.0) => {}
        Some(bpm) => row.warnings.add(WarningKind::InvalidBpm, bpm.to_string()),
    }
    match row.integer(9)? {
        // Around the circle of fifths from C, each major key with its relative minor.
        Some(key @ 0..24) => {
            let fifths = (key / 2 * 7 % 12) as u8;
            track.key = Some(if key % 2 == 0 {
                MusicalKey::major(fifths)
            } else {
                MusicalKey::minor(fifths + 9)
            });
        }
        None | Some(-1) => {}
        Some(key) => row.warnings.add(WarningKind::UnknownKey, key.to_string()),
    }
    match row.integer(10)? {
        None | Some(0) => {}
        Some(rating @ (20 | 40 | 60 | 80 | 100)) => track.rating = Some((rating / 20) as u8),
        Some(_) => row.warnings.add(WarningKind::InvalidRating, ""),
    }
    for (index, name) in NO_FIELD.into_iter().enumerate() {
        let filled = match name {
            "year" => row.integer(16 + index)?.is_some_and(|year| year != 0),
            _ => row.text(16 + index)?.is_some(),
        };
        if filled {
            row.warnings.add(WarningKind::UnsupportedField, name);
        }
    }
    let read = read_performance(row, &mut track, unpacker)?;
    if read.is_err() {
        // Nobody knows what is in there, which is not the same as nothing.
        track.marks_unread = true;
        row.warnings
            .add(WarningKind::UnreadableMarks, label(&track));
    }
    if row.integer(24)? != Some(0) {
        // No row at all. A track that Engine DJ looked at has one, also without cues.
        track.marks_unread = true;
        track.grid_unread = true;
    }
    Ok(Some(track))
}

/// A packed value that cannot be trusted.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Refused;

/// Reads the cues, loops and grid. What can be read stays when another part is refused.
fn read_performance(
    row: &mut Columns<'_, '_>,
    track: &mut ExchangeTrack,
    unpacker: &mut Unpacker,
) -> Result<Result<(), Refused>, String> {
    let packed = |index: usize| {
        let value = row.row.get_ref(20 + index);
        Ok::<_, String>(match value.map_err(|error| VENDOR.sql_error(error))? {
            ValueRef::Null => Ok([].as_slice()),
            ValueRef::Blob(bytes) => Ok(bytes),
            _ => Err(Refused),
        })
    };
    let [data, cues, loops, grid] = [packed(0)?, packed(1)?, packed(2)?, packed(3)?];
    let warnings = &mut *row.warnings;
    let mut whole = Ok(());
    let grid = grid.and_then(|bytes| unpacker.unpack(bytes, MAX_GRID));
    let data = data.and_then(|bytes| unpacker.unpack(bytes, MAX_TRACK_DATA));
    let rate_of = |bytes: &Result<Vec<u8>, Refused>| {
        let mut bytes = Bytes(bytes.as_deref().unwrap_or_default());
        bytes
            .big_f64()
            .ok()
            .filter(|rate| (8_000.0..=768_000.0).contains(rate))
    };
    let rate = rate_of(&data).or_else(|| rate_of(&grid));
    let mut settle = |read: Result<(), Refused>| {
        if read.is_err() {
            whole = Err(Refused);
        }
    };
    settle(data.map(drop));
    let cues = cues.and_then(|bytes| unpacker.unpack(bytes, MAX_MARKS));
    settle(cues.and_then(|bytes| read_cues(&bytes, rate, track, warnings)));
    // Loops are the only value that is not compressed.
    settle(loops.and_then(|bytes| {
        if bytes.len() > MAX_MARKS {
            return Err(Refused);
        }
        read_loops(bytes, rate, track, warnings)
    }));
    let grid = grid.and_then(|bytes| {
        let markers = read_grid(&bytes, track, warnings)?;
        unpacker.markers += markers.len();
        if unpacker.markers > MAX_MARKERS {
            return Err(Refused);
        }
        track.tempo = markers;
        Ok(())
    });
    track.grid_unread |= grid.is_err();
    settle(grid);
    Ok(whole)
}

/// Unpacks values and counts what they hold together.
#[derive(Default)]
pub(super) struct Unpacker {
    pub(super) total: u64,
    pub(super) markers: usize,
}

impl Unpacker {
    /// Four bytes with the size, then zlib data. The size is only compared, never believed.
    pub(super) fn unpack(&mut self, packed: &[u8], limit: usize) -> Result<Vec<u8>, Refused> {
        if packed.is_empty() {
            return Ok(Vec::new());
        }
        let (stated, packed) = packed.split_first_chunk::<4>().ok_or(Refused)?;
        let stated = u32::from_be_bytes(*stated) as usize;
        if stated == 0 && packed.is_empty() {
            return Ok(Vec::new());
        }
        if stated > limit {
            return Err(Refused);
        }
        let left = MAX_UNPACKED.saturating_sub(self.total);
        // One byte past the limit shows that there is more. It is refused then, not cut off.
        let cap = (limit as u64).min(left) + 1;
        let mut unpacked = Vec::new();
        let mut decoder = ZlibDecoder::new(packed).take(cap);
        let result = decoder.read_to_end(&mut unpacked);
        self.total = self.total.saturating_add(unpacked.len() as u64);
        if result.is_err() || unpacked.len() as u64 >= cap || unpacked.len() != stated {
            return Err(Refused);
        }
        // The decoder says nothing about data that ends before its checksum.
        let used = decoder.get_ref().total_in() as usize;
        let sum = packed.get(..used).and_then(|used| used.last_chunk::<4>());
        (sum == Some(&adler32(&unpacked).to_be_bytes()))
            .then_some(unpacked)
            .ok_or(Refused)
    }
}

/// The checksum at the end of zlib data.
fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // The most bytes after which `b` still fits.
    for part in bytes.chunks(5552) {
        for &byte in part {
            a += u32::from(byte);
            b += a;
        }
        a %= 65_521;
        b %= 65_521;
    }
    b << 16 | a
}

/// Takes values from the front of a packed value.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Refused> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or(Refused)?;
        self.0 = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Refused> {
        self.take(N)?.try_into().map_err(|_| Refused)
    }

    fn byte(&mut self) -> Result<u8, Refused> {
        self.array::<1>().map(|[byte]| byte)
    }

    fn big_f64(&mut self) -> Result<f64, Refused> {
        self.array().map(f64::from_be_bytes)
    }

    fn little_f64(&mut self) -> Result<f64, Refused> {
        self.array().map(f64::from_le_bytes)
    }

    fn name(&mut self) -> Result<Option<String>, Refused> {
        let length = self.byte()?;
        let text = String::from_utf8_lossy(self.take(usize::from(length))?);
        let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        Ok((!text.is_empty()).then(|| text.to_owned()))
    }

    /// Opacity, red, green and blue. Nothing at all is no color.
    fn color(&mut self) -> Result<Option<u32>, Refused> {
        let color = u32::from_be_bytes(self.array()?);
        Ok((color != 0).then_some(color & 0xFF_FFFF))
    }
}

fn slots(count: u64) -> Result<u8, Refused> {
    (count <= MAX_SLOTS).then_some(count as u8).ok_or(Refused)
}

fn read_cues(
    bytes: &[u8],
    rate: Option<f64>,
    track: &mut ExchangeTrack,
    warnings: &mut Warnings,
) -> Result<(), Refused> {
    if bytes.is_empty() {
        return Ok(());
    }
    let mut bytes = Bytes(bytes);
    let mut cues = Vec::new();
    let mut dropped = 0;
    let mut add = |slot, position: f64, label, color| {
        // A free pad.
        if position == -1.0 {
            return Ok(());
        }
        let position = position / rate.ok_or(Refused)?;
        if position.is_finite() && position >= 0.0 {
            cues.push(ExchangeCue {
                slot,
                position,
                label,
                color,
                ..ExchangeCue::default()
            });
        } else {
            dropped += 1;
        }
        Ok(())
    };
    for slot in 0..slots(u64::from_be_bytes(bytes.array()?))? {
        let name = bytes.name()?;
        let position = bytes.big_f64()?;
        let color = bytes.color()?;
        add(Some(slot), position, name, color)?;
    }
    // The main cue. Engine DJ sets one by itself, so only one that the DJ moved counts.
    let main = bytes.big_f64()?;
    if bytes.byte()? == 1 {
        add(None, main, Some("Main cue".into()), None)?;
    }
    track.cues = cues;
    for _ in 0..dropped {
        track.drop_mark(WarningKind::InvalidCue, warnings);
    }
    Ok(())
}

fn read_loops(
    bytes: &[u8],
    rate: Option<f64>,
    track: &mut ExchangeTrack,
    warnings: &mut Warnings,
) -> Result<(), Refused> {
    if bytes.is_empty() {
        return Ok(());
    }
    let mut bytes = Bytes(bytes);
    let mut loops = Vec::new();
    for slot in 0..slots(u64::from_le_bytes(bytes.array()?))? {
        let label = bytes.name()?;
        let (start, end) = (bytes.little_f64()?, bytes.little_f64()?);
        let set = (bytes.byte()?, bytes.byte()?);
        let color = bytes.color()?;
        if set != (1, 1) {
            continue;
        }
        let rate = rate.ok_or(Refused)?;
        let (start, end) = (start / rate, end / rate);
        if start.is_finite() && end.is_finite() && start >= 0.0 && end > start {
            loops.push(SavedLoop {
                start,
                end,
                slot: Some(slot),
                label,
                color,
            });
        } else {
            track.drop_mark(WarningKind::InvalidLoop, warnings);
        }
    }
    track.loops = loops;
    Ok(())
}

/// Two grids: the one of the analysis and the one that the DJ sees. Each marker is a position with
/// the number of its beat. The last one only ends the grid.
fn read_grid(
    bytes: &[u8],
    track: &mut ExchangeTrack,
    warnings: &mut Warnings,
) -> Result<Vec<TempoMarker>, Refused> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut bytes = Bytes(bytes);
    let rate = bytes.big_f64()?;
    bytes.big_f64()?;
    let is_set = bytes.byte()? != 0;
    let mut points: Vec<(f64, i64)> = Vec::new();
    for _ in 0..2 {
        let count = u64::from_be_bytes(bytes.array()?);
        if count > bytes.0.len() as u64 / 24 {
            return Err(Refused);
        }
        let mut found = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let position = bytes.little_f64()?;
            let beat = i64::from_le_bytes(bytes.array()?);
            bytes.take(8)?;
            found.push((position, beat));
        }
        if !found.is_empty() {
            points = found;
        }
    }
    if !is_set || points.is_empty() {
        return Ok(Vec::new());
    }
    if !(8_000.0..=768_000.0).contains(&rate) {
        return Err(Refused);
    }
    let mut markers: Vec<TempoMarker> = Vec::new();
    for pair in points.windows(2) {
        let [(start, beat), (end, next)] = [pair[0], pair[1]];
        let beats = next.checked_sub(beat).unwrap_or_default() as f64;
        let bpm = 60.0 * rate * beats / (end - start);
        // Nothing in a track is further than this from its start.
        if !is_valid_bpm(bpm) || !(start / rate).is_finite() || start.abs() / rate > 1.0e6 {
            track.drop_mark(WarningKind::InvalidTempo, warnings);
            continue;
        }
        // The first marker is usually some beats before the track.
        let marker = TempoMarker::on_beat(start / rate, bpm, beat);
        if end / rate <= marker.start {
            continue;
        }
        if markers
            .last()
            .is_none_or(|last| (last.bpm - bpm).abs() >= 0.0005)
        {
            markers.push(marker);
        }
    }
    if markers.is_empty() && !track.grid_unread {
        track.drop_mark(WarningKind::InvalidTempo, warnings);
    }
    if markers
        .iter()
        .any(|marker| (marker.bpm - markers[0].bpm).abs() >= 0.01)
    {
        warnings.add(WarningKind::VariableTempo, label(track));
    }
    Ok(markers)
}
