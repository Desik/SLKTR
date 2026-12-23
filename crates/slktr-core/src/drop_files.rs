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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackDropTarget {
    DeckA,
    DeckB,
    Queue { insert_index: usize },
}

/// Confirmation modal state when a track load targets a currently playing or LIVE deck.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDeckDrop {
    pub deck: usize,
    pub path: PathBuf,
    pub title: String,
    pub autoplay: bool,
    pub was_live: bool,
}

/// A place a desktop drag can land. Indices are zero-based and normalized on construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    Deck(usize),
    /// The Unified Library sidebar and its backing deck list.
    Crate(usize),
    SamplePad(usize),
}

impl DropTarget {
    pub fn normalized(self) -> Self {
        match self {
            Self::Deck(deck) => Self::Deck(deck.min(1)),
            Self::Crate(deck) => Self::Crate(deck.min(1)),
            Self::SamplePad(pad) => Self::SamplePad(pad.min(PAD_COUNT - 1)),
        }
    }
}

/// Human-readable target for footer status text.
pub fn target_label(target: DropTarget) -> String {
    match target.normalized() {
        DropTarget::Deck(0) => "Deck A".to_owned(),
        DropTarget::Deck(_) => "Deck B".to_owned(),
        DropTarget::Crate(_) => "the library".to_owned(),
        DropTarget::SamplePad(pad) => format!("sample pad {:02}", pad + 1),
    }
}

/// Which drop targets currently show the accent border. Only the innermost target under the
/// pointer is true at a time, and every hover/false or drop clears the whole set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DropHover {
    deck: [bool; 2],
    library: bool,
    pads: [bool; PAD_COUNT],
}

impl DropHover {
    pub fn deck(&self, deck: usize) -> bool {
        self.deck[deck.min(1)]
    }

    pub fn library(&self) -> bool {
        self.library
    }

    pub fn pad(&self, pad: usize) -> bool {
        self.pads[pad.min(PAD_COUNT - 1)]
    }

    pub fn any(&self) -> bool {
        self.library || self.deck.iter().any(|&over| over) || self.pads.iter().any(|&over| over)
    }

    pub fn set(&mut self, target: DropTarget, over: bool) {
        match target.normalized() {
            DropTarget::Deck(deck) => self.deck[deck] = over,
            DropTarget::Crate(_) => self.library = over,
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
    Pad { pad: usize, batch: DropBatch },
}

pub fn plan_drop(target: DropTarget, paths: &[PathBuf]) -> DropAction {
    let batch = classify_drop(paths);
    match target.normalized() {
        DropTarget::Deck(deck) => DropAction::Deck { deck, batch },
        DropTarget::Crate(deck) => DropAction::Crate { deck, batch },
        DropTarget::SamplePad(pad) => DropAction::Pad { pad, batch },
    }
}

/// Deck and crate drops take folders as well as supported audio files.
pub fn accepts_folder_or_audio(path: &Path) -> bool {
    path.is_dir() || is_supported_audio(path)
}

/// Sample pads take one supported audio file each; a folder is rejected with status text.
pub fn accepts_audio_file(path: &Path) -> bool {
    !path.is_dir() && is_supported_audio(path)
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
    fn drop_classification_and_acceptance_split_audio_folders_and_unsupported() {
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

        let mut hover = DropHover::default();
        hover.set(DropTarget::Deck(1), true);
        assert!(hover.deck(1), "deck hover should be tracked");
        assert!(!hover.deck(0), "other decks should not be hovered");
        assert!(hover.any(), "hover should report an active target");
        hover.set(DropTarget::Deck(1), false);
        assert!(!hover.any(), "clearing the only hover should clear any()");

        hover.set(DropTarget::Crate(0), true);
        hover.set(DropTarget::SamplePad(7), true);
        assert!(hover.library(), "library hover should be tracked");
        assert!(hover.pad(7), "pad hover should be tracked");
        hover.clear();
        assert!(!hover.any(), "clear should reset every hover slot");
        assert!(!hover.library(), "clear should reset library hover");
        assert!(!hover.pad(7), "clear should reset pad hover");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn plan_routes_to_each_deck_crate_and_pad() {
        let dir = temp_dir("plan");
        let wav = dir.join("tune.wav");
        touch(&wav);
        let paths = vec![wav.clone()];

        match plan_drop(DropTarget::Deck(0), &paths) {
            DropAction::Deck { deck, batch } => {
                assert_eq!(deck, 0);
                assert_eq!(batch.audio, paths);
            }
            other => panic!("expected Deck A route, got {other:?}"),
        }
        match plan_drop(DropTarget::Deck(9), &paths) {
            DropAction::Deck { deck, .. } => assert_eq!(deck, 1),
            other => panic!("expected normalized Deck B route, got {other:?}"),
        }
        match plan_drop(DropTarget::Crate(1), &paths) {
            DropAction::Crate { deck, batch } => {
                assert_eq!(deck, 1);
                assert_eq!(batch.audio, paths);
            }
            other => panic!("expected crate B route, got {other:?}"),
        }
        match plan_drop(DropTarget::SamplePad(4), &paths) {
            DropAction::Pad { pad, batch } => {
                assert_eq!(pad, 4);
                assert_eq!(batch.audio, paths);
            }
            other => panic!("expected pad 05 route, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
