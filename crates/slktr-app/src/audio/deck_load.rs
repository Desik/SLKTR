//! The deck load state machine. Each deck owns one [`DeckLoadSlot`] behind a control-side mutex
//! the audio callback never takes.
//!
//! A load's identity (path, request id, autoplay intent and metadata) lives inside the
//! [`DeckLoad`] itself, from request to outcome. The loaded track's identity therefore stays
//! untouched until a new track has really replaced it in the engine.

use super::engine::TrackSummary;
use crate::crate_list::VirtualTrackId;
use std::path::{Path, PathBuf};

/// Where a load came from, so its crate row can be marked once the track lands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DeckLoadSource {
    File,
    /// A local crate entry and its index when the load was requested.
    CrateEntry(usize),
    Imported(VirtualTrackId),
}

/// One load request and everything that becomes the deck's identity if it lands.
#[derive(Clone, Debug)]
pub(crate) struct DeckLoad {
    /// Assigned when the slot accepts the load. Zero before that.
    pub request: u64,
    pub path: PathBuf,
    pub artist: String,
    pub source: DeckLoadSource,
    /// Whether the deck starts once the track lands. Cancellable until then.
    pub autoplay: bool,
    /// Whether it takes the place of a load in progress. Otherwise it is refused.
    pub replaces: bool,
}

impl DeckLoad {
    fn new(path: PathBuf, autoplay: bool, replaces: bool) -> Self {
        Self {
            request: 0,
            path,
            artist: String::new(),
            source: DeckLoadSource::File,
            autoplay,
            replaces,
        }
    }

    /// The DJ picked a track. It waits for PLAY, and the newest pick wins.
    pub fn picked(path: PathBuf) -> Self {
        Self::new(path, false, true)
    }

    /// PREV, NEXT and auto-next: the only loads that start the deck.
    pub fn skip(path: PathBuf) -> Self {
        Self::new(path, true, true)
    }

    /// AutoDJ preloads and remote commands: paused, and never in the way of another load.
    pub fn background(path: PathBuf) -> Self {
        Self::new(path, false, false)
    }
}

/// A load whose track is on the deck, waiting for the UI to adopt its identity.
pub(crate) struct LandedDeckLoad {
    pub load: DeckLoad,
    pub summary: TrackSummary,
}

/// A load that ended without touching the deck.
struct FailedDeckLoad {
    request: u64,
    error: String,
}

#[derive(Default)]
enum DeckLoadState {
    #[default]
    Settled,
    Loading(DeckLoad),
}

/// `Settled -> Loading -> Settled`, leaving a landed or failed outcome for the UI to take.
///
/// The outcomes sit beside the state because a newer load may start, or even fail, before the UI
/// has adopted a track that already landed; that track is still what the deck holds.
#[derive(Default)]
pub(super) struct DeckLoadSlot {
    last_request: u64,
    state: DeckLoadState,
    landed: Option<LandedDeckLoad>,
    failed: Option<FailedDeckLoad>,
    /// A decode thread is running and will pick up the latest load by itself.
    worker: bool,
}

impl DeckLoadSlot {
    fn next_request(&mut self) -> u64 {
        // Zero means "no request".
        self.last_request = self.last_request.wrapping_add(1).max(1);
        self.last_request
    }

    /// Accepts a load and returns its id plus whether a decode thread must be started. A
    /// background load never replaces one in progress; a refusal changes nothing.
    pub fn begin(&mut self, mut load: DeckLoad) -> Result<(u64, bool), String> {
        if !load.replaces && self.loading().is_some() {
            return Err("this deck is already loading".into());
        }
        let request = self.next_request();
        load.request = request;
        self.state = DeckLoadState::Loading(load);
        self.failed = None;
        Ok((request, !std::mem::replace(&mut self.worker, true)))
    }

    /// The decode thread's next job. `None` ends that thread.
    pub fn next_job(&mut self) -> Option<(u64, PathBuf)> {
        let job = self.loading().map(|load| (load.request, load.path.clone()));
        self.worker = job.is_some();
        job
    }

    pub fn worker_failed_to_start(&mut self) {
        self.worker = false;
        self.state = DeckLoadState::Settled;
    }

    pub fn loading(&self) -> Option<&DeckLoad> {
        match &self.state {
            DeckLoadState::Loading(load) => Some(load),
            DeckLoadState::Settled => None,
        }
    }

    /// The load in progress, only if it is still `request`.
    pub fn current(&self, request: u64) -> Option<&DeckLoad> {
        self.loading().filter(|load| load.request == request)
    }

    fn settle(&mut self, request: u64) -> Option<DeckLoad> {
        self.current(request)?;
        match std::mem::take(&mut self.state) {
            DeckLoadState::Loading(load) => Some(load),
            DeckLoadState::Settled => None,
        }
    }

    /// Call while still holding the lock the track was published under.
    pub fn land(&mut self, request: u64, summary: TrackSummary) {
        if let Some(load) = self.settle(request) {
            self.landed = Some(LandedDeckLoad { load, summary });
        }
    }

    /// Returns false when a newer load took over, which then owns the outcome.
    pub fn fail(&mut self, request: u64, error: String) -> bool {
        let failed = self.settle(request).is_some();
        if failed {
            self.failed = Some(FailedDeckLoad { request, error });
        }
        failed
    }

    /// Something else replaced the deck's track: drops any load and untaken outcome.
    pub fn supersede(&mut self) {
        self.state = DeckLoadState::Settled;
        self.landed = None;
        self.failed = None;
    }

    pub fn cancel_autoplay(&mut self) {
        if let DeckLoadState::Loading(load) = &mut self.state {
            load.autoplay = false;
        }
    }

    pub fn take_landed(&mut self) -> Option<LandedDeckLoad> {
        self.landed.take()
    }

    pub fn take_error(&mut self) -> Option<String> {
        self.failed.take().map(|failed| failed.error)
    }

    pub(crate) fn take_failed(&mut self) -> Option<(u64, String)> {
        self.failed
            .take()
            .map(|failed| (failed.request, failed.error))
    }

    pub fn has_landed(&self) -> bool {
        self.landed.is_some()
    }

    /// The newest load the UI has not seen the end of.
    pub fn unsettled_request(&self) -> Option<u64> {
        self.loading()
            .map(|load| load.request)
            .or_else(|| self.failed.as_ref().map(|failed| failed.request))
            .or_else(|| self.landed.as_ref().map(|landed| landed.load.request))
    }

    /// Files on their way to the deck's identity: landed but not adopted, then loading.
    pub fn incoming_paths(&self) -> impl Iterator<Item = &Path> {
        self.landed
            .iter()
            .map(|landed| &landed.load)
            .chain(self.loading())
            .map(|load| load.path.as_path())
    }
}
