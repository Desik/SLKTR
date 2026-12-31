//! Mixxx's `mixxxdb.sqlite`. Read only.
//!
//! Tables, columns and the grid are those that Mixxx 2.3 and later write, which are the schema
//! versions from 32 on. Only a private copy is opened, see [`super::sqlite`].
//!
//! Cues count in samples of a stereo track, so two for each frame. The grid counts in frames. A
//! crate is a set of tracks without an order.

use super::location::{LocationError, parse_native};
use super::model::{
    ExchangeCue, ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange, SavedLoop,
    TempoMarker, markers_from_beats,
};
use super::source_info;
use super::sqlite::{CANCELLED, Columns, Vendor};
use super::warning::{WarningKind, Warnings};
use super::xml::label;
use crate::track_meta::{MusicalKey, is_valid_bpm};
use rusqlite::Connection;
use rusqlite::types::ValueRef;
use std::collections::HashMap;
use std::path::Path;

const VENDOR: Vendor = Vendor("Mixxx");
/// Mixxx 2.3 wrote the first of these. The last one is the newest that SLKTR was made for.
const FIRST: i64 = 32;
const LAST: i64 = 40;

const MAX_TRACKS: usize = 2_000_000;
const MAX_CUES: usize = 10_000_000;
const MAX_ENTRIES: usize = 10_000_000;
const MAX_LISTS: usize = 200_000;
/// A grid larger than this is not even loaded.
const MAX_GRID: usize = 4 * 1024 * 1024;
const MAX_BEATS: usize = 200_000;
/// The most tempo markers of one import, for the memory they stay in.
const MAX_MARKERS: usize = 5_000_000;
/// How far a beat may be from a steady tempo. Mixxx itself rounds to whole frames.
const STEADY: f64 = 0.001;

/// Columns of `library` that SLKTR has no field for.
const NO_FIELD: [&str; 4] = ["composer", "grouping", "year", "album_artist"];

const CHOOSE: &str = "Choose mixxxdb.sqlite.";
const TABLES: [(&str, &[&str]); 8] = [
    (
        "library",
        &[
            "id",
            "artist",
            "title",
            "album",
            "genre",
            "comment",
            "duration",
            "bpm",
            "key",
            "key_id",
            "rating",
            "color",
            "samplerate",
            "beats",
            "beats_version",
            "mixxx_deleted",
            "location",
        ],
    ),
    ("library", &NO_FIELD),
    ("track_locations", &["id", "location"]),
    (
        "cues",
        &[
            "id", "track_id", "type", "position", "length", "hotcue", "label", "color",
        ],
    ),
    ("Playlists", &["id", "name", "hidden"]),
    (
        "PlaylistTracks",
        &["id", "playlist_id", "track_id", "position"],
    ),
    ("crates", &["id", "name"]),
    ("crate_tracks", &["crate_id", "track_id"]),
];

/// Reads a `mixxxdb.sqlite`. Missing files stay in it. This does not look for the files.
///
/// Any damage that SQLite notices is an error, never a part of the library.
pub fn read(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<LibraryExchange, String> {
    read_in(path, &std::env::temp_dir(), cancelled)
}

/// [`read`] with its private copy inside `temp`.
pub(super) fn read_in(
    path: &Path,
    temp: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<LibraryExchange, String> {
    let mut exchange = LibraryExchange::new(ExchangeFormat::Mixxx, "Mixxx Library");
    exchange.source = source_info(ExchangeFormat::Mixxx, path);
    let copy = VENDOR.open(path, temp, cancelled)?;
    let connection = &copy.connection;
    VENDOR.check_schema(connection, &[("settings", &["name", "value"])], CHOOSE)?;
    let mut reader = Reader {
        connection,
        cancelled,
        exchange,
    };
    let version = reader.version()?;
    if version < FIRST {
        return Err(format!(
            "This Mixxx database has version {version}. SLKTR reads versions {FIRST} and later. \
             Update Mixxx and open it once."
        ));
    }
    reader.exchange.source.vendor = Some("Mixxx".into());
    reader.exchange.source.vendor_version = Some(version.to_string());
    if version > LAST {
        let warnings = &mut reader.exchange.warnings;
        warnings.add(WarningKind::UnknownVersion, version.to_string());
    }
    VENDOR.check_schema(connection, &TABLES, CHOOSE)?;
    let cues = reader.cues()?;
    let places = reader.tracks(cues)?;
    reader.playlists(&places)?;
    reader.crates(&places)?;
    let mut exchange = reader.exchange;
    exchange.complete = !exchange.warnings.say_incomplete();
    Ok(exchange)
}

/// Where each track of the database is in the exchange. `None` for one that was left out and
/// counted.
type Places = HashMap<i64, Option<usize>>;

struct RawCue {
    kind: Option<i64>,
    position: Option<f64>,
    length: Option<f64>,
    slot: Option<i64>,
    label: Option<String>,
    color: Option<i64>,
}

struct Reader<'a> {
    connection: &'a Connection,
    cancelled: &'a dyn Fn() -> bool,
    exchange: LibraryExchange,
}

impl Reader<'_> {
    fn rows(
        &mut self,
        sql: &str,
        limit: usize,
        mut each: impl FnMut(&mut Columns<'_, '_>) -> Result<(), String>,
    ) -> Result<(), String> {
        let fail = |error| VENDOR.sql_error(error);
        let mut statement = self.connection.prepare(sql).map_err(fail)?;
        let mut rows = statement.query([]).map_err(fail)?;
        let mut count = 0usize;
        while let Some(row) = rows.next().map_err(fail)? {
            count += 1;
            if count > limit {
                return Err("The Mixxx library is too large.".into());
            }
            if count % 256 == 1 && (self.cancelled)() {
                return Err(CANCELLED.into());
            }
            each(&mut Columns {
                row,
                warnings: &mut self.exchange.warnings,
                vendor: VENDOR,
            })?;
        }
        Ok(())
    }

    fn version(&mut self) -> Result<i64, String> {
        let mut found = Vec::new();
        self.rows(
            "SELECT CAST(value AS TEXT) FROM settings WHERE name = 'mixxx.schema.version'",
            16,
            |row| {
                found.push(row.text(0)?);
                Ok(())
            },
        )?;
        match &found[..] {
            [Some(version)] => version.trim().parse().ok(),
            _ => None,
        }
        .ok_or_else(|| "This Mixxx database does not say its version.".into())
    }

    fn cues(&mut self) -> Result<HashMap<i64, Vec<RawCue>>, String> {
        let mut cues: HashMap<i64, Vec<RawCue>> = HashMap::new();
        self.rows(
            "SELECT track_id, type, position, length, hotcue, label, color FROM cues ORDER BY id",
            MAX_CUES,
            |row| {
                let Some(track) = row.integer(0)? else {
                    row.warnings.add(WarningKind::DamagedRecord, "cue");
                    return Ok(());
                };
                let cue = RawCue {
                    kind: row.integer(1)?,
                    position: row.number(2)?,
                    length: row.number(3)?,
                    slot: row.integer(4)?,
                    label: row.text(5)?,
                    color: row.integer(6)?,
                };
                cues.entry(track).or_default().push(cue);
                Ok(())
            },
        )?;
        Ok(cues)
    }

    fn tracks(&mut self, mut cues: HashMap<i64, Vec<RawCue>>) -> Result<Places, String> {
        // `length` does not load the value. Text stands for one that is too large.
        let sql = format!(
            "SELECT t.id, l.location, t.title, t.artist, t.album, t.genre, t.comment, t.duration,
                t.bpm, t.key_id, t.key, t.rating, t.color, t.samplerate, t.mixxx_deleted,
                t.beats_version,
                CASE WHEN length(t.beats) > {MAX_GRID} THEN 'x' ELSE t.beats END,
                t.composer, t.grouping, t.year, t.album_artist
             FROM library AS t LEFT JOIN track_locations AS l ON l.id = t.location ORDER BY t.id"
        );
        let mut places = Places::new();
        let mut tracks = Vec::new();
        let mut markers = 0;
        self.rows(&sql, MAX_TRACKS, |row| {
            let Some(id) = row.integer(0)? else {
                row.warnings.add(WarningKind::DamagedRecord, "track");
                return Ok(());
            };
            let cues = cues.remove(&id).unwrap_or_default();
            let place = read_track(row, &cues, &mut markers)?.map(|track| {
                tracks.push(track);
                tracks.len() - 1
            });
            places.insert(id, place);
            Ok(())
        })?;
        self.exchange.tracks = tracks;
        Ok(places)
    }

    fn playlists(&mut self, places: &Places) -> Result<(), String> {
        // Everything else is the queue of Auto DJ or the history of a session.
        let lists = self.lists("SELECT id, name FROM Playlists WHERE hidden = 0")?;
        let entries = "SELECT playlist_id, track_id FROM PlaylistTracks ORDER BY position, id";
        let playlists = self.fill(lists, entries, places)?;
        self.exchange.playlists.extend(playlists);
        Ok(())
    }

    fn crates(&mut self, places: &Places) -> Result<(), String> {
        let lists = self.lists("SELECT id, name FROM crates")?;
        let entries = "SELECT crate_id, track_id FROM crate_tracks ORDER BY track_id";
        let mut crates = self.fill(lists, entries, places)?;
        if crates.is_empty() {
            return Ok(());
        }
        let exchange = &mut self.exchange;
        for list in &mut crates {
            list.unordered = true;
            if list.tracks.len() > 1 {
                let warnings = &mut exchange.warnings;
                warnings.add(WarningKind::UnorderedCrate, list.name.clone());
            }
            list.tracks.sort_by_cached_key(|&place| {
                let track = &exchange.tracks[place];
                let low = |text: &Option<String>| text.as_deref().unwrap_or("").to_lowercase();
                (low(&track.artist), label(track).to_lowercase(), place)
            });
        }
        let folder = ExchangePlaylist::folder("Crates", crates);
        exchange.playlists.push(folder);
        Ok(())
    }

    /// Lists by name, as Mixxx shows them.
    fn lists(&mut self, sql: &str) -> Result<Vec<(i64, String)>, String> {
        let mut lists = Vec::new();
        self.rows(sql, MAX_LISTS, |row| {
            let name = row.text(1)?.unwrap_or_else(|| "Untitled".into());
            match row.integer(0)? {
                Some(id) => lists.push((id, name)),
                None => row.warnings.add(WarningKind::DamagedRecord, name),
            }
            Ok(())
        })?;
        lists.sort_by_cached_key(|(id, name)| (name.to_lowercase(), *id));
        Ok(lists)
    }

    fn fill(
        &mut self,
        lists: Vec<(i64, String)>,
        entries: &str,
        places: &Places,
    ) -> Result<Vec<ExchangePlaylist>, String> {
        let at: HashMap<i64, usize> = lists
            .iter()
            .enumerate()
            .map(|(index, (id, _))| (*id, index))
            .collect();
        let mut filled: Vec<ExchangePlaylist> = lists
            .into_iter()
            .map(|(_, name)| ExchangePlaylist::new(name))
            .collect();
        self.rows(entries, MAX_ENTRIES, |row| {
            let (Some(list), Some(track)) = (row.integer(0)?, row.integer(1)?) else {
                row.warnings
                    .add(WarningKind::DamagedRecord, "playlist entry");
                return Ok(());
            };
            // Entries of lists that are left out.
            let Some(&list) = at.get(&list) else {
                return Ok(());
            };
            match places.get(&track) {
                Some(Some(place)) => filled[list].tracks.push(*place),
                // Counted with the tracks.
                Some(None) => {}
                None => {
                    let name = filled[list].name.clone();
                    row.warnings.add(WarningKind::UnknownPlaylistTrack, name);
                }
            }
            Ok(())
        })?;
        Ok(filled)
    }
}

// ── Tracks ────────────────────────────────────────────────────────────────────────────────

/// `None` for a track that was left out and counted.
fn read_track(
    row: &mut Columns<'_, '_>,
    cues: &[RawCue],
    markers: &mut usize,
) -> Result<Option<ExchangeTrack>, String> {
    let location = row.text(1)?.unwrap_or_default();
    let title = row.text(2)?;
    let example = title.clone().unwrap_or_else(|| location.clone());
    if row.integer(14)?.is_some_and(|hidden| hidden != 0) {
        row.warnings.add(WarningKind::HiddenTrack, example);
        return Ok(None);
    }
    let path = match parse_native(&location) {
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
        duration: row
            .number(7)?
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0),
        ..ExchangeTrack::default()
    };
    match row.number(8)? {
        Some(bpm) if is_valid_bpm(bpm) => track.bpm = Some(bpm),
        None | Some(0.0) => {}
        Some(bpm) => row.warnings.add(WarningKind::InvalidBpm, bpm.to_string()),
    }
    let name = row.text(10)?;
    track.key = match (row.integer(9)?, &name) {
        // The twelve major keys from C, then the twelve minor ones.
        (Some(key @ 1..=12), _) => Some(MusicalKey::major(key as u8 - 1)),
        (Some(key @ 13..=24), _) => Some(MusicalKey::minor(key as u8 - 13)),
        (_, Some(name)) => MusicalKey::parse(name),
        _ => None,
    };
    if let (None, Some(name)) = (track.key, name) {
        row.warnings.add(WarningKind::UnknownKey, name);
    }
    match row.integer(11)? {
        None | Some(0) => {}
        Some(rating @ 1..=5) => track.rating = Some(rating as u8),
        Some(_) => row.warnings.add(WarningKind::InvalidRating, ""),
    }
    match row.integer(12)? {
        None => {}
        Some(color @ 0..=0xFF_FFFF) => track.color = Some(color as u32),
        Some(_) => row.warnings.add(WarningKind::InvalidColor, ""),
    }
    for (index, name) in NO_FIELD.into_iter().enumerate() {
        let filled = match name {
            "year" => row.text(17 + index)?.is_some_and(|year| year != "0"),
            _ => row.text(17 + index)?.is_some(),
        };
        if filled {
            let name = name.replace('_', " ");
            row.warnings.add(WarningKind::UnsupportedField, name);
        }
    }
    let rate = row
        .number(13)?
        .filter(|rate| (8_000.0..=768_000.0).contains(rate));

    if !cues.is_empty() {
        match rate {
            Some(rate) => read_cues(cues, rate, &mut track, row.warnings),
            None => {
                // They are there, and nobody can tell where.
                track.marks_unread = true;
                row.warnings
                    .add(WarningKind::UnreadableMarks, label(&track));
            }
        }
    }
    let version = row.text(15)?.unwrap_or_default();
    let grid = match row
        .row
        .get_ref(16)
        .map_err(|error| VENDOR.sql_error(error))?
    {
        ValueRef::Null | ValueRef::Blob([]) => return Ok(Some(track)),
        ValueRef::Blob(bytes) => rate
            .ok_or(Refused)
            .and_then(|rate| read_grid(&version, bytes, rate, *markers)),
        _ => Err(Refused),
    };
    match grid {
        Ok(grid) => {
            *markers += grid.len();
            if grid.iter().any(|m| (m.bpm - grid[0].bpm).abs() >= 0.01) {
                row.warnings.add(WarningKind::VariableTempo, label(&track));
            }
            track.tempo = grid;
        }
        Err(Refused) => {
            track.grid_unread = true;
            row.warnings
                .add(WarningKind::UnreadableMarks, label(&track));
        }
    }
    Ok(Some(track))
}

fn read_cues(cues: &[RawCue], rate: f64, track: &mut ExchangeTrack, warnings: &mut Warnings) {
    const HOT_CUE: i64 = 1;
    const MAIN_CUE: i64 = 2;
    const LOOP: i64 = 4;
    const JUMP: i64 = 5;
    const INTRO: i64 = 6;
    const OUTRO: i64 = 7;
    const SOUND: i64 = 8;
    let seconds = |samples: f64| samples / (2.0 * rate);
    // -1 is a cue that is not set.
    let at = |cue: &RawCue| cue.position.filter(|position| *position != -1.0);
    // Mixxx puts the main cue on the first sound by itself. Only one that the DJ moved counts.
    let first_sound = cues
        .iter()
        .find(|cue| cue.kind == Some(SOUND))
        .and_then(at)
        .map_or(0.0, seconds);
    let mut slots = std::collections::HashSet::new();
    for cue in cues {
        let Some(position) = at(cue).map(seconds) else {
            if cue.position.is_none() {
                track.drop_mark(WarningKind::InvalidCue, warnings);
            }
            continue;
        };
        let color = cue
            .color
            .and_then(|color| u32::try_from(color).ok())
            .map(|color| color & 0xFF_FFFF);
        let valid = position.is_finite() && position >= 0.0;
        let mut slot = cue.slot.and_then(|slot| u8::try_from(slot).ok());
        let mut own_slot = |warnings: &mut Warnings| {
            // Mixxx has the same pads for cues and loops, so two in one are an error of its own.
            if slot.is_some_and(|slot| !slots.insert(slot)) {
                warnings.add(WarningKind::RepeatedCueSlot, "");
                slot = None;
            }
            slot
        };
        match cue.kind {
            Some(HOT_CUE | MAIN_CUE) => {
                let main = cue.kind == Some(MAIN_CUE);
                if main && (position - first_sound).abs() < 0.001 {
                    continue;
                }
                // Left behind by an old version, and thrown away by Mixxx too.
                if !main && position == 0.0 && cue.color == Some(0) {
                    continue;
                }
                if !valid {
                    track.drop_mark(WarningKind::InvalidCue, warnings);
                    continue;
                }
                track.cues.push(ExchangeCue {
                    slot: if main { None } else { own_slot(warnings) },
                    position,
                    label: if main {
                        Some("Main cue".into())
                    } else {
                        cue.label.clone()
                    },
                    color: color.filter(|_| !main),
                    ..ExchangeCue::default()
                });
            }
            Some(LOOP) => {
                let length = cue.length.map(seconds).unwrap_or(f64::NAN);
                if length == 0.0 {
                    continue;
                }
                let end = position + length;
                if !valid || !end.is_finite() || end <= position {
                    track.drop_mark(WarningKind::InvalidLoop, warnings);
                    continue;
                }
                track.loops.push(SavedLoop {
                    start: position,
                    end,
                    slot: own_slot(warnings),
                    label: cue.label.clone(),
                    color,
                });
            }
            Some(JUMP) => warnings.add(WarningKind::UnsupportedField, "jump cues"),
            Some(INTRO | OUTRO) => {
                // Mixxx sets one end of them by itself, on the first and the last sound.
                if cue.length.is_some_and(|length| length > 0.0) {
                    warnings.add(WarningKind::UnsupportedField, "intro and outro");
                }
            }
            // The last two have no meaning in Mixxx itself.
            Some(SOUND | 0 | 3) => {}
            _ => track.drop_mark(WarningKind::InvalidCue, warnings),
        }
    }
    let order = |slot: Option<u8>| (slot.is_none(), slot);
    track.cues.sort_by_key(|cue| order(cue.slot));
    track.loops.sort_by_key(|saved| order(saved.slot));
}

// ── The grid ──────────────────────────────────────────────────────────────────────────────

/// A grid that cannot be trusted.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Refused;

pub(super) fn read_grid(
    version: &str,
    bytes: &[u8],
    rate: f64,
    markers_before: usize,
) -> Result<Vec<TempoMarker>, Refused> {
    let steady = |bpm: f64, first_frame: f64| {
        let start = first_frame / rate;
        // Nothing in a track is further than this from its start.
        if !is_valid_bpm(bpm) || !start.is_finite() || start.abs() > 1.0e6 {
            return Err(Refused);
        }
        Ok(vec![TempoMarker::on_beat(start, bpm, 0)])
    };
    let markers = match version {
        "BeatGrid-1.0" => {
            let bytes: [u8; 16] = bytes.try_into().map_err(|_| Refused)?;
            let number =
                |at: usize| f64::from_le_bytes(std::array::from_fn(|index| bytes[at + index]));
            steady(number(0), number(8))
        }
        "BeatGrid-2.0" => {
            let (mut bpm, mut first) = (None, None);
            for field in Fields(bytes) {
                match field? {
                    (1, Value::Bytes(inner)) => {
                        for field in Fields(inner) {
                            if let (1, Value::Fixed64(bits)) = field? {
                                bpm = Some(f64::from_bits(bits));
                            }
                        }
                    }
                    (2, Value::Bytes(inner)) => first = Some(beat(inner)?),
                    (1 | 2, _) => return Err(Refused),
                    _ => {}
                }
            }
            steady(bpm.ok_or(Refused)?, first.ok_or(Refused)?)
        }
        "BeatMap-1.0" => {
            let mut beats = Vec::new();
            for field in Fields(bytes) {
                match field? {
                    (1, Value::Bytes(inner)) if beats.len() < MAX_BEATS => {
                        beats.push(beat(inner)? / rate);
                    }
                    (1, _) => return Err(Refused),
                    _ => {}
                }
            }
            // Nothing says where a bar starts.
            markers_from_beats(&beats, STEADY, &|beat| beat as i64, &|_| None).ok_or(Refused)
        }
        _ => Err(Refused),
    }?;
    if markers_before + markers.len() > MAX_MARKERS {
        return Err(Refused);
    }
    Ok(markers)
}

/// The frame of one beat.
fn beat(bytes: &[u8]) -> Result<f64, Refused> {
    let mut frame = None;
    for field in Fields(bytes) {
        match field? {
            // A negative number is written with 64 bits.
            (1, Value::Number(number)) => {
                let number = i32::try_from(number as i64).map_err(|_| Refused)?;
                frame = Some(f64::from(number));
            }
            (1, _) => return Err(Refused),
            _ => {}
        }
    }
    // An absent number is 0.
    Ok(frame.unwrap_or(0.0))
}

/// The fields of a message in the form of Protocol Buffers.
struct Fields<'a>(&'a [u8]);

enum Value<'a> {
    Number(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32,
}

impl<'a> Fields<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Refused> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or(Refused)?;
        self.0 = rest;
        Ok(taken)
    }

    fn number(&mut self) -> Result<u64, Refused> {
        let mut number = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.take(1)?[0];
            let part = u64::from(byte & 0x7F);
            if shift == 63 && part > 1 {
                return Err(Refused);
            }
            number |= part << shift;
            if byte & 0x80 == 0 {
                return Ok(number);
            }
        }
        Err(Refused)
    }

    fn field(&mut self) -> Result<(u64, Value<'a>), Refused> {
        let tag = self.number()?;
        let value = match tag & 7 {
            0 => Value::Number(self.number()?),
            1 => {
                let bytes = self.take(8)?.try_into().map_err(|_| Refused)?;
                Value::Fixed64(u64::from_le_bytes(bytes))
            }
            2 => {
                let length = usize::try_from(self.number()?).map_err(|_| Refused)?;
                Value::Bytes(self.take(length)?)
            }
            5 => {
                self.take(4)?;
                Value::Fixed32
            }
            _ => return Err(Refused),
        };
        match tag >> 3 {
            0 => Err(Refused),
            field => Ok((field, value)),
        }
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Result<(u64, Value<'a>), Refused>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let field = self.field();
        if field.is_err() {
            self.0 = &[];
        }
        Some(field)
    }
}
