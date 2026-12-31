//! Serato's hot cues and saved loops inside audio files.
//!
//! Serato keeps them in the file itself. [`read_marks`] reads them. [`write_marks`] changes them,
//! and nothing in SLKTR calls it without an explicit choice of the user: it is the only code that
//! writes to a file of the user's music.
//!
//! A write makes a new file beside the old one, reads it back, and compares both: every other
//! tag, every byte of the audio, and the decoded sound. Only then does the new file take the
//! place of the old one. Containers and layouts that this code cannot prove safe are refused.

mod container;
mod marks;
#[cfg(test)]
mod tests;

pub use marks::Marks;

use crate::audio::packets::read_packets;
use crate::exchange::{
    ExchangeCue, LibraryExchange, SavedLoop, WarningKind, Warnings, network_host, replace_checked,
};
use crate::track_meta::{FileFingerprint, HotCue, path_cache_key};
use container::{Kind, Layout};
use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::{AudioFile, FileType, TaggedFile, TaggedFileExt};
use lofty::flac::FlacFile;
use lofty::id3::v2::{Frame, FrameFlags, GeneralEncapsulatedObject, Id3v2Tag};
use lofty::ogg::VorbisFile;
use lofty::probe::Probe;
use lofty::tag::TagExt;
use marks::{OldTable, label_fits, marks_of, millis, read_entries, replace_marks};
use std::fs::File;
use std::hash::{DefaultHasher, Hasher};
use std::path::{Path, PathBuf};

/// Serato has eight cues and eight loops.
const SLOTS: u8 = 8;

// ── Reading ───────────────────────────────────────────────────────────────────────────────

/// The two payloads as they are in the file.
#[derive(Default, PartialEq)]
struct Raw {
    markers: Option<Vec<u8>>,
    old: Option<Vec<u8>>,
}

impl Raw {
    fn from_id3(tag: &Id3v2Tag, warnings: &mut Vec<String>) -> Self {
        let mut raw = Self::default();
        for frame in tag {
            let Frame::Binary(binary) = frame else {
                continue;
            };
            if frame.id().as_str() != "GEOB" {
                continue;
            }
            let object = GeneralEncapsulatedObject::parse(
                &binary.data,
                ParsingMode::BestAttempt,
                FrameFlags::default(),
            );
            match object {
                Ok(object) => match object.descriptor.as_deref().map(str::trim) {
                    Some("Serato Markers2") => raw.markers = Some(object.data),
                    Some("Serato Markers_") => raw.old = Some(object.data),
                    _ => {}
                },
                Err(error) => warnings.push(format!("could not decode a GEOB frame: {error}")),
            }
        }
        raw
    }

    fn marks(&self, warnings: &mut Vec<String>) -> Result<Option<Marks>, String> {
        let old = match self.old.as_deref().map(OldTable::read) {
            Some(Ok(old)) => Some(old),
            Some(Err(error)) => {
                warnings.push(format!("Serato Markers_: {error}"));
                None
            }
            None => None,
        };
        let entries = match &self.markers {
            Some(data) => {
                read_entries(data, warnings).map_err(|error| format!("Serato Markers2: {error}"))?
            }
            None if old.is_none() => return Ok(None),
            None => Vec::new(),
        };
        Ok(Some(marks_of(&entries, old.as_ref(), warnings)))
    }
}

/// The marks in an ID3 tag that is already in memory.
pub(crate) fn marks_from_id3(
    tag: &Id3v2Tag,
    warnings: &mut Vec<String>,
) -> Result<Option<Marks>, String> {
    Raw::from_id3(tag, warnings).marks(warnings)
}

/// The marks in the comments of a FLAC or Ogg Vorbis file. Other types have none.
pub(crate) fn marks_from_comments(
    path: &Path,
    file_type: FileType,
    warnings: &mut Vec<String>,
) -> Result<Option<Marks>, String> {
    raw_from_comments(path, file_type)?.marks(warnings)
}

fn raw_from_comments(path: &Path, file_type: FileType) -> Result<Raw, String> {
    let explain = |error: lofty::error::FileParseError| error.to_string();
    let options = ParseOptions::new()
        .read_properties(false)
        .read_cover_art(false)
        .parsing_mode(ParsingMode::BestAttempt);
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let markers = match file_type {
        FileType::Flac => FlacFile::read_from(&mut file, options)
            .map_err(explain)?
            .vorbis_comments()
            .and_then(|tag| tag.get("SERATO_MARKERS_V2"))
            .map(|text| marks::from_flac_text(text.as_bytes()).ok_or("the markers are damaged"))
            .transpose()?,
        FileType::Vorbis => VorbisFile::read_from(&mut file, options)
            .map_err(explain)?
            .vorbis_comments()
            .get("SERATO_MARKERS2")
            .map(|text| text.as_bytes().to_vec()),
        _ => None,
    };
    Ok(Raw { markers, old: None })
}

fn file_type_of(path: &Path) -> Result<FileType, String> {
    Probe::open(path)
        .map_err(|error| error.to_string())?
        .guess_file_type()
        .map_err(|error| error.to_string())?
        .file_type()
        .ok_or_else(|| "unknown kind of file".to_owned())
}

fn read_raw(path: &Path, warnings: &mut Vec<String>) -> Result<Raw, String> {
    let file_type = file_type_of(path)?;
    let raw = raw_from_comments(path, file_type)?;
    if raw != Raw::default() || file_type == FileType::Vorbis {
        return Ok(raw);
    }
    let tag = crate::analysis::tags::read_id3v2(path, file_type)?;
    Ok(tag.map_or(raw, |tag| Raw::from_id3(&tag, warnings)))
}

/// The cues and loops that Serato stored in an audio file, with a list of what was damaged.
/// `None` is a file that Serato never marked.
pub fn read_marks(path: &Path) -> Result<(Option<Marks>, Vec<String>), String> {
    let mut warnings = Vec::new();
    let marks = read_raw(path, &mut warnings)?.marks(&mut warnings)?;
    Ok((marks, warnings))
}

/// How many music files [`add_file_marks`] opens. Other sources than Serato keep their cues in a
/// library, and a file without any would look like removed cues.
pub(crate) fn unread_files(exchange: &LibraryExchange) -> usize {
    if !exchange.format.cues_in_files() {
        return 0;
    }
    exchange.tracks.iter().filter(|t| t.marks_unread).count()
}

/// Fills in the cues and loops of the tracks whose source left them in the audio files.
///
/// A file that cannot be read stays marked as unread, so that an import keeps the cues it
/// already knows. Files on a network computer are only opened if `trusted_hosts` has its name.
pub fn add_file_marks(
    exchange: &mut LibraryExchange,
    trusted_hosts: &[String],
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    if unread_files(exchange) == 0 {
        return Ok(());
    }
    for track in exchange.tracks.iter_mut().filter(|t| t.marks_unread) {
        if cancelled() {
            return Err("stopped".to_owned());
        }
        let shown = track.path.to_string_lossy().into_owned();
        if let Some(host) = network_host(&track.path)
            && !trusted_hosts.iter().any(|h| h.eq_ignore_ascii_case(&host))
        {
            exchange
                .warnings
                .add(WarningKind::UntrustedNetwork, shown.clone());
            continue;
        }
        let Ok((marks, damage)) = read_marks(&track.path) else {
            exchange.warnings.add(WarningKind::UnreadableMarks, shown);
            continue;
        };
        if !damage.is_empty() {
            // Some marks may be missing, so none of them may count as removed.
            exchange.warnings.add(WarningKind::UnreadableMarks, shown);
            continue;
        }
        let marks = marks.unwrap_or_default();
        track.cues = marks.cues.iter().map(ExchangeCue::from_hot_cue).collect();
        track.loops = marks.loops;
        track.color = track.color.or(marks.color);
        track.marks_unread = false;
    }
    Ok(())
}

// ── Writing ───────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WriteMode {
    /// Cues and loops in other slots of the file stay.
    #[default]
    Merge,
    /// The file gets exactly these cues and loops.
    Replace,
}

pub struct WriteOptions<'a> {
    pub mode: WriteMode,
    /// Files that are on a deck. They are refused.
    pub in_use: &'a [PathBuf],
    pub cancelled: &'a dyn Fn() -> bool,
}

/// The state of a file after [`write_marks`].
#[derive(Clone, Debug, PartialEq)]
pub struct WriteReport {
    /// False if the file already had these cues and loops. It was not touched then.
    pub changed: bool,
    /// The library has to store this, or it takes the file for a changed one.
    pub fingerprint: FileFingerprint,
    /// What the file holds now.
    pub marks: Marks,
    /// What Serato has no place for.
    pub warnings: Warnings,
}

/// Puts hot cues and loops into an audio file, for Serato.
///
/// On every error the file is exactly as it was before.
pub fn write_marks(
    path: &Path,
    cues: &[ExchangeCue],
    loops: &[SavedLoop],
    options: &WriteOptions,
) -> Result<WriteReport, String> {
    let shown = path.display();
    let refuse = |error: String| format!("{shown} was not changed: {error}");
    let path = std::fs::canonicalize(path).map_err(|error| refuse(error.to_string()))?;
    let key = |path: &Path| path_cache_key(&std::fs::canonicalize(path).unwrap_or(path.into()));
    if options.in_use.iter().any(|used| key(used) == key(&path)) {
        return Err(refuse("it is on a deck".to_owned()));
    }
    write_checked(&path, cues, loops, options).map_err(refuse)
}

fn write_checked(
    path: &Path,
    cues: &[ExchangeCue],
    loops: &[SavedLoop],
    options: &WriteOptions,
) -> Result<WriteReport, String> {
    let metadata = std::fs::metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.permissions().readonly() {
        return Err("it is read-only or not a file".to_owned());
    }
    let before = FileFingerprint::from_metadata(&metadata);
    let kind = match file_type_of(path)? {
        FileType::Mpeg => Kind::Mp3,
        FileType::Aiff => Kind::Aiff,
        FileType::Flac => Kind::Flac,
        FileType::Vorbis => Kind::OggVorbis,
        _ => return Err("SLKTR cannot write cues into this kind of file".to_owned()),
    };
    let file = File::open(path).map_err(|error| error.to_string())?;
    let layout = Layout::read(&file, kind)?;
    let raw = Raw {
        markers: layout.markers.clone(),
        old: layout.old.clone(),
    };
    // Two readers that disagree about the old file could also disagree about the new one.
    if read_raw(path, &mut Vec::new())? != raw {
        return Err("its Serato markers have an unusual layout".to_owned());
    }
    let mut damage = Vec::new();
    let entries = match &layout.markers {
        Some(data) => read_entries(data, &mut damage)?,
        None => Vec::new(),
    };
    let old = layout.old.as_deref().map(OldTable::read).transpose()?;
    let present = marks_of(&entries, old.as_ref(), &mut damage);
    if !damage.is_empty() {
        return Err(format!("its Serato markers are damaged ({})", damage[0]));
    }

    let mut warnings = Warnings::default();
    let wanted = merged(&present, cues, loops, options.mode, &mut warnings);
    if (&wanted.cues, &wanted.loops) == (&present.cues, &present.loops) {
        return Ok(WriteReport {
            changed: false,
            fingerprint: before,
            marks: present,
            warnings,
        });
    }
    let new_entries = replace_marks(&entries, &wanted);
    let new_old = old.as_ref().map(|old| old.with(&wanted));
    let pieces = layout.with(&file, &new_entries, new_old.as_ref())?;
    replace_checked(
        path,
        |out| container::write(&file, &pieces, out),
        |new_path| {
            let new_file = File::open(new_path).map_err(|error| error.to_string())?;
            let new_layout = Layout::read(&new_file, kind)?;
            let same = container::same_rest(
                (&file, &layout),
                (&new_file, &new_layout),
                options.cancelled,
            )?;
            if !same {
                return Err("another tag or the audio is not the same".to_owned());
            }
            let (found, damage) = read_marks(new_path)?;
            let found = found.unwrap_or_default();
            if found != wanted || !damage.is_empty() {
                return Err("the cues do not read back".to_owned());
            }
            same_tags(path, new_path)?;
            let samples = match kind {
                Kind::Aiff => container::aiff_samples(&file),
                _ => None,
            };
            same_sound(path, new_path, samples, options.cancelled)?;
            // The comparison used the old file, so it must still be the one from the start.
            if !before.matches(path) {
                return Err("another program changed the file".to_owned());
            }
            Ok(())
        },
    )?;
    Ok(WriteReport {
        changed: true,
        fingerprint: FileFingerprint::from_path(path).unwrap_or_default(),
        marks: wanted,
        warnings,
    })
}

/// The marks that the file should have, exactly as they will read back.
fn merged(
    present: &Marks,
    cues: &[ExchangeCue],
    loops: &[SavedLoop],
    mode: WriteMode,
    warnings: &mut Warnings,
) -> Marks {
    let mut marks = match mode {
        WriteMode::Merge => present.clone(),
        WriteMode::Replace => Marks {
            color: present.color,
            ..Marks::default()
        },
    };
    let time = |seconds: f64| {
        let valid = seconds.is_finite() && seconds >= 0.0;
        valid
            .then(|| millis(seconds))
            .filter(|time| *time <= OldTable::MAX_TIME)
    };
    let fitted = |label: Option<&str>, warnings: &mut Warnings| {
        let label = label.map(str::trim).filter(|label| !label.is_empty())?;
        if !label_fits(label) {
            warnings.add(WarningKind::NotInFormat, format!("long name: {label}"));
        }
        marks::fit_label(label)
    };

    for cue in cues {
        let Some(new) = cue.hot_cue().filter(|cue| cue.index < SLOTS) else {
            let what = match cue.slot {
                None => "memory cue",
                Some(_) if cue.kind != Default::default() => "fade or load marker",
                Some(_) => "cue after slot 8",
            };
            warnings.add(WarningKind::NotInFormat, what);
            continue;
        };
        let Some(position) = time(new.position_seconds) else {
            warnings.add(WarningKind::InvalidCue, new.position_seconds.to_string());
            continue;
        };
        let before = present.cues.iter().find(|old| old.index == new.index);
        let color = new.color.or(before.and_then(|old| old.color));
        marks.cues.retain(|old| old.index != new.index);
        marks.cues.push(HotCue {
            index: new.index,
            position_seconds: f64::from(position) / 1000.0,
            label: fitted(new.label.as_deref(), warnings),
            color: Some(color.unwrap_or(marks::DEFAULT_CUE_COLOR) & 0xFF_FF_FF),
        });
    }

    // Loops with a slot come first, so that the others only take what is left.
    let (with_slot, without): (Vec<_>, Vec<_>) = loops.iter().partition(|l| l.slot.is_some());
    for saved in with_slot.into_iter().chain(without) {
        let (Some(start), Some(end)) = (time(saved.start), time(saved.end)) else {
            warnings.add(WarningKind::InvalidLoop, saved.start.to_string());
            continue;
        };
        if end <= start {
            warnings.add(WarningKind::InvalidLoop, saved.start.to_string());
            continue;
        }
        let (start, end) = (f64::from(start) / 1000.0, f64::from(end) / 1000.0);
        let slot = saved.slot.or_else(|| {
            let same = marks
                .loops
                .iter()
                .find(|l| (l.start, l.end) == (start, end));
            let is_free = |slot: &u8| marks.loops.iter().all(|l| l.slot != Some(*slot));
            same.and_then(|same| same.slot)
                .or_else(|| (0..SLOTS).find(is_free))
        });
        let Some(slot) = slot.filter(|slot| *slot < SLOTS) else {
            warnings.add(WarningKind::NotInFormat, "loop without a free slot");
            continue;
        };
        if saved.color.is_some() {
            warnings.add(WarningKind::NotInFormat, "loop color");
        }
        marks.loops.retain(|old| old.slot != Some(slot));
        marks.loops.push(SavedLoop {
            start,
            end,
            slot: Some(slot),
            label: fitted(saved.label.as_deref(), warnings),
            color: None,
        });
    }
    marks.cues.sort_by_key(|cue| cue.index);
    marks.loops.sort_by_key(|saved| saved.slot);
    marks
}

/// Asks the tag library, which did not write the file, whether all other tags are the same.
fn same_tags(old: &Path, new: &Path) -> Result<(), String> {
    let read = |path: &Path| -> Result<TaggedFile, String> {
        Probe::open(path)
            .map_err(|error| error.to_string())?
            .guess_file_type()
            .map_err(|error| error.to_string())?
            .read()
            .map_err(|error| format!("the tags cannot be read: {error}"))
    };
    let (old, new) = (read(old)?, read(new)?);
    let tags = |file: &TaggedFile| {
        let tags = file.tags().iter().filter(|tag| !tag.is_empty());
        tags.map(|tag| {
            let items: Vec<_> = tag.items().cloned().collect();
            (tag.tag_type(), items, tag.pictures().to_vec())
        })
        .collect::<Vec<_>>()
    };
    let sound = |file: &TaggedFile| {
        let info = file.properties();
        let rate = (info.sample_rate(), info.channels(), info.bit_depth());
        (file.file_type(), info.duration(), rate)
    };
    if tags(&old) != tags(&new) || sound(&old) != sound(&new) {
        return Err("another tag is not the same".to_owned());
    }
    Ok(())
}

/// Decodes both files to the end and compares every sample, or the first `limit`.
///
/// AIFF needs the limit: its decoder reads 8 bytes past the sound, into whatever comes next.
fn same_sound(
    old: &Path,
    new: &Path,
    limit: Option<u64>,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let limit = limit.unwrap_or(u64::MAX);
    let heard = |path: &Path| {
        let mut hasher = DefaultHasher::new();
        let mut count = 0u64;
        read_packets(path, cancelled, |rate, channels, samples, _| {
            hasher.write_u32(rate);
            hasher.write_u16(channels);
            let left = usize::try_from(limit - count).unwrap_or(usize::MAX);
            let samples = &samples[..samples.len().min(left)];
            for sample in samples {
                hasher.write_u32(sample.to_bits());
            }
            count += samples.len() as u64;
            Ok(())
        })
        .map_err(|error| format!("the audio cannot be decoded: {error}"))?;
        Ok::<_, String>((count, hasher.finish()))
    };
    let first = heard(old)?;
    if first.0 == 0 {
        return Err("the audio cannot be decoded".to_owned());
    }
    if first != heard(new)? {
        return Err("the sound is not the same".to_owned());
    }
    Ok(())
}
