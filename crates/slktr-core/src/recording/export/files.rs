//! The names of the exported files, and temporary files that take those names only at the end.

use super::{ExportChoices, ExportError, ExportRequest, MainFormat, Mp3Preset, Stem, failed};
use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_NAME: &str = "SLKTR recording";
/// Leaves room for the stem and the extension in a 255 byte file name.
const MAX_NAME_BYTES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Depth {
    Int16,
    Int24,
    Float,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Wav(Depth),
    Flac,
    Mp3(Mp3Preset),
}

impl Kind {
    fn extension(self) -> &'static str {
        match self {
            Self::Wav(_) => "wav",
            Self::Flac => "flac",
            Self::Mp3(_) => "mp3",
        }
    }
}

/// One audio file to make.
pub(super) struct Output {
    pub(super) stem: Stem,
    pub(super) kind: Kind,
    pub(super) file_name: String,
}

/// A stereo take has only the master, whatever was chosen for longer takes.
pub(super) fn stems(choices: &ExportChoices, channels: u16) -> Vec<Stem> {
    if channels < 6 {
        return vec![Stem::Master];
    }
    [Stem::Master, Stem::MusicOnly, Stem::Mic]
        .into_iter()
        .filter(|stem| choices.stems.contains(stem))
        .collect()
}

pub(super) fn kinds(choices: &ExportChoices) -> Vec<Kind> {
    let main = match choices.main {
        MainFormat::Wav16 => Some(Kind::Wav(Depth::Int16)),
        MainFormat::Wav24 => Some(Kind::Wav(Depth::Int24)),
        MainFormat::Wav32Float => Some(Kind::Wav(Depth::Float)),
        MainFormat::Flac => Some(Kind::Flac),
        MainFormat::Off => None,
    };
    main.into_iter().chain(choices.mp3.map(Kind::Mp3)).collect()
}

/// The audio files in the order they are made: the main format before the MP3, the master first.
pub(super) fn outputs(request: &ExportRequest, channels: u16) -> Result<Vec<Output>, String> {
    let kinds = kinds(&request.choices);
    if kinds.is_empty() {
        return Err("Choose WAV, FLAC or MP3.".into());
    }
    let stems = stems(&request.choices, channels);
    if stems.is_empty() {
        return Err("Choose Master, Music Only or Mic.".into());
    }
    let name = clean_name(&request.name);
    let plain = stems == [Stem::Master];
    let mut outputs = Vec::new();
    for kind in kinds {
        for &stem in &stems {
            let label = match stem {
                _ if plain => "",
                Stem::Master => " - Master",
                Stem::MusicOnly => " - Music Only",
                Stem::Mic => " - Mic",
            };
            // Not `with_extension`: it would cut a name that contains a dot.
            let file_name = format!("{name}{label}.{}", kind.extension());
            outputs.push(Output {
                stem,
                kind,
                file_name,
            });
        }
    }
    Ok(outputs)
}

/// The tracklist files, in the order cue, txt, json.
pub(super) fn tracklist_names(request: &ExportRequest) -> [Option<String>; 3] {
    let name = clean_name(&request.name);
    let files = request.choices.tracklist;
    [(files.cue, "cue"), (files.txt, "txt"), (files.json, "json")]
        .map(|(wanted, extension)| wanted.then(|| format!("{name}.{extension}")))
}

/// Makes a name that every system accepts. Unicode stays.
pub(super) fn clean_name(name: &str) -> String {
    let mut clean: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    clean = clean.trim_start().to_owned();
    let mut length = clean.len().min(MAX_NAME_BYTES);
    while !clean.is_char_boundary(length) {
        length -= 1;
    }
    clean.truncate(length);
    clean.truncate(
        clean
            .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
            .len(),
    );
    if clean.is_empty() {
        return DEFAULT_NAME.into();
    }
    if is_reserved(&clean) {
        clean.insert(0, '_');
    }
    clean
}

/// Windows keeps these names for devices, with any extension.
fn is_reserved(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let port = base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"));
    port.is_some_and(|number| {
        let mut digits = number.chars();
        matches!(digits.next(), Some('1'..='9' | '¹' | '²' | '³')) && digits.next().is_none()
    })
}

pub(super) fn taken(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

struct Staged {
    temp: PathBuf,
    target: PathBuf,
}

/// Temporary files in the destination folder. Dropping it removes all that were not renamed.
#[derive(Default)]
pub(super) struct Staging {
    files: Vec<Staged>,
}

impl Staging {
    /// Makes an empty temporary file that will become `target`.
    pub(super) fn add(&mut self, target: PathBuf) -> Result<PathBuf, ExportError> {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        let temp = target.with_file_name(format!(
            ".slktr-export-{}-{nanos}-{}.tmp",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| failed(&e))?;
        self.files.push(Staged {
            temp: temp.clone(),
            target,
        });
        Ok(temp)
    }

    /// Gives every file its real name, or none of the new ones.
    pub(super) fn commit(self, replace: bool) -> Result<Vec<PathBuf>, ExportError> {
        if !replace {
            let existing: Vec<PathBuf> = self
                .files
                .iter()
                .filter(|file| taken(&file.target))
                .map(|file| file.target.clone())
                .collect();
            if !existing.is_empty() {
                return Err(ExportError::Exists(existing));
            }
        }
        let mut created = Vec::new();
        for file in &self.files {
            let new = !taken(&file.target);
            if let Err(error) = fs::rename(&file.temp, &file.target) {
                for path in created {
                    let _ = fs::remove_file(path);
                }
                return Err(failed(&error));
            }
            if new {
                created.push(&file.target);
            }
        }
        Ok(self.files.iter().map(|file| file.target.clone()).collect())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        for file in &self.files {
            // A renamed file is no longer here. A stopped program can hold its file a moment longer.
            for _ in 0..20 {
                match fs::remove_file(&file.temp) {
                    Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    _ => break,
                }
            }
        }
    }
}
