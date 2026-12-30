//! Shared drag-and-drop contract: drop targets, hover state and path classification.
//!
//! The UI only attaches Rune drop handlers and draws the highlight from [`DropHover`]; the
//! state layer owns ingestion. Keeping the classification and routing here makes the deck /
//! crate / pad rules testable without constructing the audio engine.

use crate::audio::sampler::PAD_COUNT;
use crate::crate_list::is_supported_audio;
use std::path::{Path, PathBuf};

pub const SUPPORTED_AUDIO_LABEL: &str = "WAV, MP3, FLAC, M4A, AAC, OGG, OPUS, AIFF";

/// Payload carried by an in-app track drag from the Unified Library or PREPARE queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackDragPayload {
    /// Dragging a track row from the library table.
    LibraryTrack { path: PathBuf, title: String },
    /// Dragging an existing row inside the PREPARE queue to reorder or load onto a deck.
    QueueItem {
        source_index: usize,
        path: PathBuf,
        title: String,
    },
}

impl TrackDragPayload {
    pub fn path(&self) -> &Path {
        match self {
            Self::LibraryTrack { path, .. } | Self::QueueItem { path, .. } => path.as_path(),
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::LibraryTrack { title, .. } | Self::QueueItem { title, .. } => title.as_str(),
        }
    }
}

/// Drop targets for an in-app track drag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackDropTarget {
    DeckA,
    DeckB,
    Queue {
        insert_index: usize,
    },
    /// A custom crate in the library sidebar, by name.
    UserCrate(String),
}

/// Confirmation modal state when a track load targets a currently playing or LIVE deck.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDeckDrop {
    pub deck: usize,
    pub path: PathBuf,
    pub title: String,
    pub was_live: bool,
}

/// A place a desktop drag can land. Indices are zero-based and normalized on construction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropTarget {
    Deck(usize),
    /// The Unified Library sidebar and its backing deck list.
    Crate(usize),
    /// The main library table.
    LibraryTable,
    /// A custom crate in the library sidebar, by name.
    UserCrate(String),
    /// The PREPARE queue panel.
    Queue,
    SamplePad(usize),
}

impl DropTarget {
    pub fn normalized(self) -> Self {
        match self {
            Self::Deck(deck) => Self::Deck(deck.min(1)),
            Self::Crate(deck) => Self::Crate(deck.min(1)),
            Self::SamplePad(pad) => Self::SamplePad(pad.min(PAD_COUNT - 1)),
            Self::LibraryTable | Self::UserCrate(_) | Self::Queue => self,
        }
    }
}

/// Human-readable target for footer status text.
pub fn target_label(target: DropTarget) -> String {
    match target.normalized() {
        DropTarget::Deck(0) => "Deck A".to_owned(),
        DropTarget::Deck(_) => "Deck B".to_owned(),
        DropTarget::Crate(_) | DropTarget::LibraryTable => "the library".to_owned(),
        DropTarget::UserCrate(name) => format!("crate '{name}'"),
        DropTarget::Queue => "the queue".to_owned(),
        DropTarget::SamplePad(pad) => format!("sample pad {:02}", pad + 1),
    }
}

/// Which drop targets currently show the accent border. Only the innermost target under the
/// pointer is true at a time, and every hover/false or drop clears the whole set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DropHover {
    deck: [bool; 2],
    library: bool,
    library_table: bool,
    user_crate: Option<String>,
    queue: bool,
    pads: [bool; PAD_COUNT],
}

impl DropHover {
    pub fn deck(&self, deck: usize) -> bool {
        self.deck[deck.min(1)]
    }

    pub fn library(&self) -> bool {
        self.library
    }

    pub fn library_table(&self) -> bool {
        self.library_table
    }

    pub fn user_crate(&self, name: &str) -> bool {
        self.user_crate.as_deref() == Some(name)
    }

    pub fn queue(&self) -> bool {
        self.queue
    }

    pub fn pad(&self, pad: usize) -> bool {
        self.pads[pad.min(PAD_COUNT - 1)]
    }

    pub fn any(&self) -> bool {
        self.library
            || self.library_table
            || self.user_crate.is_some()
            || self.queue
            || self.deck.iter().any(|&over| over)
            || self.pads.iter().any(|&over| over)
    }

    pub fn set(&mut self, target: DropTarget, over: bool) {
        match target.normalized() {
            DropTarget::Deck(deck) => self.deck[deck] = over,
            DropTarget::Crate(_) => self.library = over,
            DropTarget::LibraryTable => self.library_table = over,
            DropTarget::UserCrate(name) => {
                // Entering a new row can arrive before leaving the old one, so a late leave
                // must not clear the newer row's highlight.
                if over {
                    self.user_crate = Some(name);
                } else if self.user_crate(&name) {
                    self.user_crate = None;
                }
            }
            DropTarget::Queue => self.queue = over,
            DropTarget::SamplePad(pad) => self.pads[pad] = over,
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Dropped paths split into the three kinds the ingestion path understands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DropBatch {
    pub audio: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
    pub unsupported: Vec<PathBuf>,
}

impl DropBatch {
    pub fn is_empty(&self) -> bool {
        self.audio.is_empty() && self.folders.is_empty() && self.unsupported.is_empty()
    }
}

pub fn classify_drop(paths: &[PathBuf]) -> DropBatch {
    let mut batch = DropBatch::default();
    for path in paths {
        if path.is_dir() {
            batch.folders.push(path.clone());
        } else if is_supported_audio(path) {
            batch.audio.push(path.clone());
        } else {
            batch.unsupported.push(path.clone());
        }
    }
    batch
}

/// The pure routing decision, separated from the state mutations that execute it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropAction {
    Deck { deck: usize, batch: DropBatch },
    Crate { deck: usize, batch: DropBatch },
    LibraryTable { batch: DropBatch },
    UserCrate { name: String, batch: DropBatch },
    Queue { batch: DropBatch },
    Pad { pad: usize, batch: DropBatch },
}

pub fn plan_drop(target: DropTarget, paths: &[PathBuf]) -> DropAction {
    let batch = classify_drop(paths);
    match target.normalized() {
        DropTarget::Deck(deck) => DropAction::Deck { deck, batch },
        DropTarget::Crate(deck) => DropAction::Crate { deck, batch },
        DropTarget::LibraryTable => DropAction::LibraryTable { batch },
        DropTarget::UserCrate(name) => DropAction::UserCrate { name, batch },
        DropTarget::Queue => DropAction::Queue { batch },
        DropTarget::SamplePad(pad) => DropAction::Pad { pad, batch },
    }
}

/// Deck and crate drops take folders as well as supported audio files. This runs on every move of a
/// desktop drag, so the extension is checked first and most drags never touch the disk.
pub fn accepts_folder_or_audio(path: &Path) -> bool {
    is_supported_audio(path) || path.is_dir()
}

/// Sample pads take one supported audio file each; a folder is rejected with status text.
pub fn accepts_audio_file(path: &Path) -> bool {
    is_supported_audio(path) && !path.is_dir()
}

/// File names for a status line, capped so a many-file drop stays readable in the footer.
pub fn summarize_paths(paths: &[PathBuf]) -> String {
    const MAX_NAMES: usize = 2;
    let mut names = paths
        .iter()
        .take(MAX_NAMES)
        .map(|path| {
            path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            )
        })
        .collect::<Vec<_>>();
    if paths.len() > MAX_NAMES {
        names.push(format!("+{} more", paths.len() - MAX_NAMES));
    }
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "slktr-drop-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::write(path, b"audio").unwrap();
    }

    #[test]
    fn drops_classify_route_and_track_hover() {
        {
            // Drop classification and acceptance split audio folders and unsupported.
            let dir = temp_dir("classify");
            let folder = dir.join("set");
            std::fs::create_dir_all(&folder).unwrap();
            let wav = dir.join("one.WAV");
            let mp3 = dir.join("two.mp3");
            let txt = dir.join("notes.txt");
            touch(&wav);
            touch(&mp3);
            touch(&txt);

            let batch = classify_drop(&[wav.clone(), folder.clone(), mp3.clone(), txt.clone()]);
            assert_eq!(
                batch.audio,
                vec![wav, mp3],
                "audio files should be classified"
            );
            assert_eq!(
                batch.folders,
                vec![folder.clone()],
                "folders should be classified"
            );
            assert_eq!(
                batch.unsupported,
                vec![txt.clone()],
                "unsupported files should be classified"
            );
            assert_eq!(
                batch.audio.len() + batch.folders.len() + batch.unsupported.len(),
                4,
                "all dropped paths should be classified"
            );

            let flac = dir.join("tune.flac");
            touch(&flac);
            assert!(
                accepts_folder_or_audio(&folder),
                "decks should accept folders"
            );
            assert!(
                accepts_folder_or_audio(&flac),
                "decks should accept audio files"
            );
            assert!(
                !accepts_folder_or_audio(&txt),
                "decks should reject non-audio files"
            );
            assert!(!accepts_audio_file(&folder), "pads should reject folders");
            assert!(accepts_audio_file(&flac), "pads should accept audio files");
            assert!(
                !accepts_audio_file(&txt),
                "pads should reject non-audio files"
            );

            let _ = std::fs::remove_dir_all(dir);
        }
        {
            // Every target routes the whole mixed batch.
            let dir = temp_dir("mixed");
            let folder = dir.join("set");
            std::fs::create_dir_all(&folder).unwrap();
            let (wav, mp3, txt) = (
                dir.join("one.wav"),
                dir.join("two.mp3"),
                dir.join("notes.txt"),
            );
            for path in [&wav, &mp3, &txt] {
                touch(path);
            }
            let paths = [txt.clone(), wav.clone(), folder.clone(), mp3.clone()];
            let batch = DropBatch {
                audio: vec![wav, mp3],
                folders: vec![folder],
                unsupported: vec![txt],
            };
            let on_deck = |deck| DropAction::Deck {
                deck,
                batch: batch.clone(),
            };
            for (target, label, expected) in [
                (DropTarget::Deck(0), "Deck A", on_deck(0)),
                (DropTarget::Deck(1), "Deck B", on_deck(1)),
                // An out-of-range deck falls back to Deck B.
                (DropTarget::Deck(9), "Deck B", on_deck(1)),
                (
                    DropTarget::Crate(1),
                    "the library",
                    DropAction::Crate {
                        deck: 1,
                        batch: batch.clone(),
                    },
                ),
                (
                    DropTarget::SamplePad(4),
                    "sample pad 05",
                    DropAction::Pad {
                        pad: 4,
                        batch: batch.clone(),
                    },
                ),
                (
                    DropTarget::LibraryTable,
                    "the library",
                    DropAction::LibraryTable {
                        batch: batch.clone(),
                    },
                ),
                (
                    DropTarget::UserCrate("Dub Set".into()),
                    "crate 'Dub Set'",
                    DropAction::UserCrate {
                        name: "Dub Set".into(),
                        batch: batch.clone(),
                    },
                ),
                (
                    DropTarget::Queue,
                    "the queue",
                    DropAction::Queue {
                        batch: batch.clone(),
                    },
                ),
            ] {
                assert_eq!(plan_drop(target.clone(), &paths), expected);
                assert_eq!(target_label(target), label);
            }
            let _ = std::fs::remove_dir_all(dir);
        }
        {
            // Hover tracks one target at a time and ignores a late crate leave.
            let crate_target = |name: &str| DropTarget::UserCrate(name.into());
            for target in [
                DropTarget::Deck(0),
                DropTarget::Deck(1),
                DropTarget::Crate(0),
                DropTarget::SamplePad(7),
                DropTarget::LibraryTable,
                crate_target("Roots"),
                DropTarget::Queue,
            ] {
                let mut hover = DropHover::default();
                hover.set(target.clone(), true);
                assert_eq!(hover.deck(0), target == DropTarget::Deck(0));
                assert_eq!(hover.deck(1), target == DropTarget::Deck(1));
                assert_eq!(hover.pad(7), target == DropTarget::SamplePad(7));
                // The sidebar, table and user crates each have their own highlight.
                assert_eq!(hover.library(), target == DropTarget::Crate(0));
                assert_eq!(hover.library_table(), target == DropTarget::LibraryTable);
                assert_eq!(hover.user_crate("Roots"), target == crate_target("Roots"));
                assert_eq!(hover.queue(), target == DropTarget::Queue);
                assert!(hover.any());
                let mut cleared = hover.clone();
                cleared.clear();
                assert_eq!(cleared, DropHover::default());
                hover.set(target, false);
                assert!(!hover.any());
            }

            let mut hover = DropHover::default();
            hover.set(crate_target("Roots"), true);
            hover.set(crate_target("Dub"), true);
            hover.set(crate_target("Roots"), false);
            assert!(hover.user_crate("Dub") && !hover.user_crate("Roots"));
        }
    }
}
