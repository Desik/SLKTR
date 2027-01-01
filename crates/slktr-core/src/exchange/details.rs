//! The details of a track as SLKTR stores them, and which side wins when two versions differ.

use super::model::{ExchangeTrack, PlayHistory, SavedLoop, SavedLoops, grid_from_markers};
use super::warning::{WarningKind, Warnings};
use crate::track_meta::{
    BeatGrid, BpmMultiplier, HOT_CUE_SLOTS, HotCue, MusicalKey, normalize_tag_text,
};

/// Rekordbox writes thousandths of a second.
const SAME_TIME: f64 = 0.0011;
const SAME_BPM: f64 = 0.006;

/// A group of details that is kept or replaced as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Title,
    Artist,
    Album,
    Genre,
    Comments,
    /// BPM and beat grid.
    Tempo,
    Key,
    Rating,
    Color,
    Cues,
    Loops,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Details {
    /// `None` also for a title that only repeats the file name.
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub comments: Option<String>,
    pub bpm: Option<f64>,
    pub grid: Option<BeatGrid>,
    pub downbeat: f64,
    pub key: Option<MusicalKey>,
    pub rating: Option<u8>,
    pub color: Option<u32>,
    pub cues: Vec<HotCue>,
    pub loops: Vec<SavedLoop>,
}

fn text(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

impl Details {
    /// What SLKTR can hold of a source track.
    pub(super) fn of(track: &ExchangeTrack) -> Self {
        let grid = grid_from_markers(&track.tempo, track.duration);
        let downbeat = grid.as_ref().map_or(0.0, |grid| {
            grid.downbeats
                .first()
                .copied()
                .unwrap_or(grid.first_beat_seconds)
        });
        let mut cues: Vec<_> = track.cues.iter().filter_map(|cue| cue.hot_cue()).collect();
        cues.sort_by_key(|cue| cue.index);
        Self {
            title: text(&track.title)
                .filter(|title| *title != super::model::file_title(&track.path, "")),
            artist: text(&track.artist),
            album: text(&track.album),
            genre: track.genre.as_deref().and_then(normalize_tag_text),
            comments: text(&track.comments),
            bpm: track.bpm.or(grid.as_ref().map(|grid| grid.bpm)),
            grid,
            downbeat,
            key: track.key,
            rating: track.rating,
            color: track.color,
            cues,
            loops: track.loops.clone(),
        }
    }

    /// Names what [`Self::of`] leaves behind or the deck does not show.
    pub(super) fn warn(track: &ExchangeTrack, warnings: &mut Warnings) {
        use super::model::CueKind;
        let name = track.title.clone().unwrap_or_default();
        let count = |test: &dyn Fn(&super::model::ExchangeCue) -> bool| {
            track.cues.iter().filter(|cue| test(cue)).count()
        };
        let memory = count(&|cue| cue.kind == CueKind::Cue && cue.slot.is_none());
        let other = count(&|cue| cue.kind != CueKind::Cue);
        let beyond = count(&|cue| {
            cue.kind == CueKind::Cue && cue.slot.is_some_and(|slot| slot >= HOT_CUE_SLOTS)
        });
        warnings.add_many(WarningKind::MemoryCue, memory, name.clone());
        warnings.add_many(WarningKind::CueType, other, name.clone());
        warnings.add_many(WarningKind::CueBeyondPads, beyond, name);
    }

    /// Settles every group between the library (`self`), the source as it was last time and the
    /// source now. Changes `self` to the result, and returns the groups that changed and the ones
    /// where the library's own version was kept against the source.
    ///
    /// - The user did not touch it since the last import: the source wins, also when it now has
    ///   nothing.
    /// - The user changed it: the user wins.
    /// - There was no last import: the source only fills what is empty.
    pub(super) fn settle(&mut self, last: Option<&Self>, new: &Self) -> (Vec<Field>, Vec<Field>) {
        let mut changed = Vec::new();
        let mut kept = Vec::new();
        macro_rules! settle {
            ($field:ident, $same:ident, $empty:ident, |$to:ident, $from:ident| $copy:expr) => {
                let outcome = decide(
                    $same(self, new),
                    last.map(|last| ($same(last, new), $same(self, last))),
                    $empty(self),
                    $empty(new),
                );
                match outcome {
                    Outcome::Keep => {}
                    Outcome::Take => {
                        let ($to, $from) = (&mut *self, new);
                        $copy;
                        changed.push(Field::$field);
                    }
                    Outcome::Conflict => kept.push(Field::$field),
                }
            };
            ($field:ident, $name:ident) => {
                fn $name(a: &Details, b: &Details) -> bool {
                    a.$name == b.$name
                }
                let empty = |d: &Details| d.$name.is_none();
                settle!($field, $name, empty, |to, from| to.$name =
                    from.$name.clone());
            };
        }
        settle!(Title, title);
        settle!(Artist, artist);
        settle!(Album, album);
        settle!(Genre, genre);
        settle!(Comments, comments);
        settle!(Key, key);
        settle!(Rating, rating);
        settle!(Color, color);
        let no_tempo = |d: &Self| d.bpm.is_none() && d.grid.is_none();
        settle!(Tempo, same_tempo, no_tempo, |to, from| {
            to.bpm = from.bpm;
            to.grid = from.grid.clone();
            to.downbeat = from.downbeat;
        });
        let no_loops = |d: &Self| d.loops.is_empty();
        settle!(Loops, same_loops, no_loops, |to, from| to.loops =
            from.loops.clone());
        let no_cues = |d: &Self| d.cues.is_empty();
        settle!(Cues, same_cues, no_cues, |to, from| to.cues =
            from.cues.clone());

        if last.is_none() {
            // A first import still adds a grid to a matching BPM, and cues to free slots.
            if self.grid.is_none()
                && let (Some(own), Some(bpm), Some(grid)) = (self.bpm, new.bpm, &new.grid)
                && (own - bpm).abs() < 0.05
            {
                self.grid = Some(grid.clone());
                self.downbeat = new.downbeat;
                kept.retain(|field| *field != Field::Tempo);
                changed.push(Field::Tempo);
            }
            if kept.contains(&Field::Cues) && self.add_free_cues(&new.cues) {
                changed.push(Field::Cues);
                if new
                    .cues
                    .iter()
                    .all(|cue| self.cues.iter().any(|own| same_cue(own, cue)))
                {
                    kept.retain(|field| *field != Field::Cues);
                }
            }
        }
        (changed, kept)
    }

    fn add_free_cues(&mut self, cues: &[HotCue]) -> bool {
        let before = self.cues.len();
        for cue in cues {
            let taken = self.cues.iter().any(|own| {
                own.index == cue.index
                    || (own.position_seconds - cue.position_seconds).abs() < SAME_TIME
            });
            if !taken {
                self.cues.push(cue.clone());
            }
        }
        self.cues.sort_by_key(|cue| cue.index);
        self.cues.len() != before
    }

    /// Whether the user may have worked on a track since `last` was imported. Values that only
    /// the library has and that analysis can find by itself do not count.
    pub(super) fn edited_since(&self, last: &Self) -> bool {
        let differs = |own: bool, empty: bool| !own && !empty;
        self.rating != last.rating
            || self.color != last.color
            || self.comments != last.comments
            || self.album != last.album
            || !same_loops(self, last)
            || !same_cues(self, last)
            || differs(self.title == last.title, last.title.is_none())
            || differs(self.artist == last.artist, last.artist.is_none())
            || differs(self.genre == last.genre, last.genre.is_none())
            || differs(self.key == last.key, last.key.is_none())
            || differs(same_tempo(self, last), last.bpm.is_none())
    }
}

enum Outcome {
    Keep,
    Take,
    Conflict,
}

/// `since` tells whether the source, and whether the library, still has the last imported value.
fn decide(same: bool, since: Option<(bool, bool)>, empty: bool, new_empty: bool) -> Outcome {
    match since {
        _ if same => Outcome::Keep,
        Some((true, _)) => Outcome::Keep,
        Some((_, true)) => Outcome::Take,
        _ if new_empty => Outcome::Keep,
        _ if empty && since.is_none() => Outcome::Take,
        _ => Outcome::Conflict,
    }
}

fn close(a: Option<f64>, b: Option<f64>, limit: f64) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() < limit,
        (a, b) => a.is_none() && b.is_none(),
    }
}

pub(super) fn same_tempo(a: &Details, b: &Details) -> bool {
    let (a_downbeat, b_downbeat) = (a.downbeat, b.downbeat);
    let same_grid = match (&a.grid, &b.grid) {
        (Some(a), Some(b)) => {
            a.kind == b.kind
                && (a.bpm - b.bpm).abs() < SAME_BPM
                && (a.first_beat_seconds - b.first_beat_seconds).abs() < SAME_TIME
                && a.beats.len() == b.beats.len()
                && a.beats
                    .iter()
                    .zip(&b.beats)
                    .all(|(a, b)| (a - b).abs() < SAME_TIME)
                && (a_downbeat - b_downbeat).abs() < SAME_TIME
        }
        (a, b) => a.is_none() && b.is_none(),
    };
    same_grid && close(a.bpm, b.bpm, SAME_BPM)
}

fn same_cue(a: &HotCue, b: &HotCue) -> bool {
    a.index == b.index
        && (a.position_seconds - b.position_seconds).abs() < SAME_TIME
        && a.label.as_deref().unwrap_or_default() == b.label.as_deref().unwrap_or_default()
        && a.color == b.color
}

fn same_cues(a: &Details, b: &Details) -> bool {
    a.cues.len() == b.cues.len()
        && a.cues
            .iter()
            .all(|cue| b.cues.iter().any(|c| same_cue(cue, c)))
}

fn same_loops(a: &Details, b: &Details) -> bool {
    a.loops.len() == b.loops.len()
        && a.loops.iter().zip(&b.loops).all(|(a, b)| {
            (a.start - b.start).abs() < SAME_TIME
                && (a.end - b.end).abs() < SAME_TIME
                && (a.slot, &a.label, a.color) == (b.slot, &b.label, b.color)
        })
}

/// A library row as far as an exchange is concerned.
#[derive(Clone, Debug)]
pub(super) struct StoredTrack {
    pub path: std::path::PathBuf,
    pub in_library: bool,
    pub duration: Option<f64>,
    pub details: Details,
    pub multiplier: BpmMultiplier,
    /// The loops column holds something this build cannot read. It must stay as it is.
    pub foreign_loops: bool,
    /// Tags, a riddim, a hand-moved grid or play history, which no source gives.
    pub personal: bool,
    /// Which of them no export can hold.
    pub slktr_only: Vec<&'static str>,
    pub plays: Option<PlayHistory>,
}

impl StoredTrack {
    pub(super) fn read(conn: &rusqlite::Connection, key: &str) -> Result<Option<Self>, String> {
        use rusqlite::OptionalExtension;
        let row = conn
            .prepare_cached(
                "SELECT path, in_library, title, artist, album, genre, comments, duration_secs,
                        rating, track_color, saved_loops_json,
                        EXISTS (SELECT 1 FROM track_tags t WHERE t.path_key = tracks.path_key),
                        riddim IS NOT NULL,
                        play_count, last_played_at
                 FROM tracks WHERE path_key = ?1",
            )
            .and_then(|mut statement| {
                statement
                    .query_row([key], |row| {
                        let loops: Option<String> = row.get(10)?;
                        let parsed = loops.as_deref().map(SavedLoops::parse);
                        let mut slktr_only = Vec::new();
                        for (column, name) in [(11, "tags"), (12, "riddim")] {
                            if row.get(column)? {
                                slktr_only.push(name);
                            }
                        }
                        let (count, last): (i64, Option<i64>) = (row.get(13)?, row.get(14)?);
                        let plays = (count != 0 || last.is_some()).then(|| PlayHistory {
                            count: u32::try_from(count.max(0)).unwrap_or(u32::MAX),
                            last,
                        });
                        Ok(Self {
                            path: std::path::PathBuf::from(row.get::<_, String>(0)?),
                            in_library: row.get(1)?,
                            duration: row.get(7)?,
                            multiplier: BpmMultiplier::Normal,
                            foreign_loops: matches!(parsed, Some(None)),
                            personal: !slktr_only.is_empty() || plays.is_some(),
                            slktr_only,
                            plays,
                            details: Details {
                                title: text(&row.get(2)?),
                                artist: text(&row.get(3)?),
                                album: text(&row.get(4)?),
                                genre: text(&row.get(5)?),
                                comments: text(&row.get(6)?),
                                rating: row.get(8)?,
                                color: row
                                    .get::<_, Option<i64>>(9)?
                                    .map(|color| (color & 0xFF_FFFF) as u32),
                                loops: parsed.flatten().unwrap_or_default(),
                                ..Details::default()
                            },
                        })
                    })
                    .optional()
            })
            .map_err(|error| format!("Read track: {error}"))?;
        let Some(mut track) = row else {
            return Ok(None);
        };
        if track.details.title.as_deref()
            == Some(super::model::file_title(&track.path, "").as_str())
        {
            track.details.title = None;
        }
        let cache = crate::db::cache_with(conn, key)?;
        if let Some(analysis) = cache.get(&track.path) {
            let details = &mut track.details;
            details.bpm = analysis.bpm;
            details.grid = analysis.beat_grid.clone().filter(|grid| !grid.is_empty());
            details.downbeat = analysis.downbeat_offset;
            details.key = analysis.key;
            details.cues = analysis.hot_cues.clone();
            details.cues.sort_by_key(|cue| cue.index);
            details.artist = details.artist.take().or_else(|| text(&analysis.artist));
            track.multiplier = analysis.bpm_multiplier;
            track.personal |= analysis.grid_edited;
        }
        Ok(Some(track))
    }
}
