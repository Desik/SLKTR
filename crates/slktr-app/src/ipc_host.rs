//! Hosts the IPC server inside the desktop app.
//!
//! Connection threads never touch [`State`]: they queue work for the UI thread, wake it, and
//! wait. The UI drains the queue from `State::poll`, so every command goes through the same
//! `State` methods as the buttons.
//!
//! `library.reload` is a three step exchange with the library worker so an external write to
//! `library.db` can never be reverted by a later save:
//! 1. the UI sends its current state ([`LibraryJob::Reload`]); the worker saves the local edits
//!    and loads the database, keeping the result as a candidate baseline;
//! 2. if nothing was edited meanwhile the UI applies the loaded state, otherwise it starts over;
//! 3. only after applying, [`LibraryJob::AdoptReload`] makes the candidate the baseline.

use crate::crate_list::{self, CrateList};
use crate::db::LibrarySnapshot;
use crate::preset::{ConsoleMode, LayoutMode};
use crate::track_meta::{LibrarySidebarSelection, path_cache_key};
use crate::{LibraryJob, MASTER_NONE, ParamId, PendingModal, State, deck_label};
use slktr_ipc::protocol::{
    APP_TIMEOUT, AppMode, AppStatusResult, Command, ConsoleKind, DeckId, DeckSource,
    DeckStatusResult, INVALID_PARAMS, LayoutKind, PingResult, ReloadResult, Reply, RpcError,
};
use slktr_ipc::{ENDPOINT_ENV, Endpoint, IpcError, IpcServer, RequestHandler, TcpConfig};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// A request is waiting for the UI thread.
const QUEUED: u8 = 0;
/// The UI thread is executing it; the caller waits for the answer.
const CLAIMED: u8 = 1;
/// The caller gave up; the UI thread must never execute it.
const ABANDONED: u8 = 2;

/// How often a waiting connection thread wakes the UI and checks for shutdown.
const WAIT_SLICE: Duration = Duration::from_millis(30);
/// Output time must have advanced this recently for audio to count as running.
const AUDIO_STALL: Duration = Duration::from_millis(500);

// ── Waking the UI ────────────────────────────────────────────────────────────────────────

type Waker = Box<dyn Fn() + Send + Sync>;

static WAKER: OnceLock<Waker> = OnceLock::new();

/// Lets connection threads run `State::poll` immediately, also while the window is hidden.
/// Without one the regular poll cadence drains the queue.
pub(crate) fn set_waker(waker: impl Fn() + Send + Sync + 'static) {
    let _ = WAKER.set(Box::new(waker));
}

fn wake() {
    if let Some(waker) = WAKER.get() {
        waker();
    }
}

// ── Connection side ──────────────────────────────────────────────────────────────────────

enum Work {
    Command(Command),
    /// First half of `deck.load`: the file check happens on the connection thread.
    Resolve(String),
    Load(DeckId, PathBuf),
}

enum Answer {
    Reply(Reply),
    Path(PathBuf),
}

type Outcome = Result<Answer, RpcError>;

struct Caller {
    deadline: Instant,
    state: Arc<AtomicU8>,
    reply: mpsc::SyncSender<Outcome>,
}

impl Caller {
    fn waiting(&self) -> bool {
        self.state.load(Ordering::Acquire) != ABANDONED && Instant::now() < self.deadline
    }

    /// Claims the request for execution. False means it expired and must be dropped.
    fn claim(&self) -> bool {
        Instant::now() < self.deadline
            && self
                .state
                .compare_exchange(QUEUED, CLAIMED, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
    }

    fn answer(&self, outcome: Outcome) {
        // Capacity one and a single answer per caller: this never blocks.
        let _ = self.reply.try_send(outcome);
    }
}

struct Request {
    work: Work,
    caller: Caller,
}

#[cfg(test)]
pub(crate) struct HeldRequest(Request);

struct Link {
    queue: mpsc::Sender<Request>,
    closing: Arc<AtomicBool>,
}

fn closing_error() -> RpcError {
    RpcError::rejected("SLKTR is closing")
}

fn timeout_error() -> RpcError {
    RpcError::new(APP_TIMEOUT, "SLKTR did not process the command in time")
}

impl Link {
    fn handle(&self, command: Command) -> Result<Reply, RpcError> {
        if let Command::AppPing(_) = command {
            return Ok(Reply::Ping(PingResult {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                pid: std::process::id(),
            }));
        }
        let deadline = Instant::now() + command.timeout();
        let work = match command {
            Command::DeckLoad(params) => {
                let resolve = Work::Resolve(params.path_key_or_path);
                let Answer::Path(path) = self.ask(resolve, deadline)? else {
                    return Err(RpcError::internal("unexpected answer"));
                };
                if !path.is_file() {
                    return Err(RpcError::rejected(format!(
                        "File not found: {}",
                        path.display()
                    )));
                }
                Work::Load(params.deck, path)
            }
            command => Work::Command(command),
        };
        match self.ask(work, deadline)? {
            Answer::Reply(reply) => Ok(reply),
            Answer::Path(_) => Err(RpcError::internal("unexpected answer")),
        }
    }

    fn ask(&self, work: Work, deadline: Instant) -> Outcome {
        if self.closing.load(Ordering::Acquire) {
            return Err(closing_error());
        }
        let (reply, answer) = mpsc::sync_channel(1);
        let state = Arc::new(AtomicU8::new(QUEUED));
        let caller = Caller {
            deadline,
            state: state.clone(),
            reply,
        };
        self.queue
            .send(Request { work, caller })
            .map_err(|_| closing_error())?;
        loop {
            wake();
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return match state.compare_exchange(
                    QUEUED,
                    ABANDONED,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => Err(timeout_error()),
                    // Already executing: its answer is imminent and tells the truth.
                    Err(_) => answer
                        .recv_timeout(Duration::from_secs(1))
                        .unwrap_or_else(|_| Err(timeout_error())),
                };
            }
            match answer.recv_timeout(left.min(WAIT_SLICE)) {
                Ok(outcome) => return outcome,
                Err(RecvTimeoutError::Disconnected) => return Err(closing_error()),
                Err(RecvTimeoutError::Timeout) => {
                    if self.closing.load(Ordering::Acquire) {
                        return answer.try_recv().unwrap_or_else(|_| Err(closing_error()));
                    }
                }
            }
        }
    }
}

// ── UI side ──────────────────────────────────────────────────────────────────────────────

/// The running servers and the queue their connection threads feed. The local socket and TCP
/// are independent: either may be absent.
struct IpcHost {
    local: Option<IpcServer>,
    tcp: Option<IpcServer>,
    sender: mpsc::Sender<Request>,
    queue: Option<Receiver<Request>>,
    closing: Arc<AtomicBool>,
}

impl IpcHost {
    fn new() -> Self {
        let (sender, queue) = mpsc::channel();
        Self {
            local: None,
            tcp: None,
            sender,
            queue: Some(queue),
            closing: Arc::new(AtomicBool::new(false)),
        }
    }

    fn handler(&self) -> Arc<dyn RequestHandler> {
        let link = Link {
            queue: self.sender.clone(),
            closing: self.closing.clone(),
        };
        Arc::new(move |command: Command| link.handle(command))
    }
}

impl Drop for IpcHost {
    fn drop(&mut self) {
        // Order matters: connection threads wait for the UI, and shutdown joins them. Release
        // every waiting caller first.
        self.closing.store(true, Ordering::Release);
        if let Some(queue) = self.queue.take() {
            while queue.try_recv().is_ok() {}
        }
        for server in [&mut self.local, &mut self.tcp].into_iter().flatten() {
            server.shutdown();
        }
    }
}

struct Flight {
    token: u64,
    /// Library revision of the state the worker was given.
    revision: u64,
    callers: Vec<Caller>,
}

#[derive(Default)]
struct DeckMemo {
    path: Option<PathBuf>,
    artist: String,
}

/// Everything IPC keeps inside [`State`].
#[derive(Default)]
pub(crate) struct IpcSlot {
    host: Option<IpcHost>,
    /// Why the library did not open at startup.
    library_error: Option<String>,
    /// Reload callers not yet covered by a running pass.
    waiting: Vec<Caller>,
    flight: Option<Flight>,
    next_token: u64,
    /// Track identity of each deck as of the last time it was not loading.
    settled: [DeckMemo; 2],
    rendered: f64,
    rendered_at: Option<Instant>,
}

impl IpcSlot {
    pub(crate) fn new(library_error: Option<String>) -> Self {
        Self {
            library_error,
            ..Self::default()
        }
    }
}

fn local_failure_notice(error: &IpcError) -> String {
    match error {
        IpcError::AlreadyRunning => {
            "Another SLKTR is already running; the command line and MCP control that one".into()
        }
        error => format!("Command line and MCP control not available: {error}"),
    }
}

fn tcp_failure_notice(error: &IpcError) -> String {
    let message = format!("TCP remote control not available: {error}");
    eprintln!("slktr ipc: {message}");
    message
}

fn finite(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

impl State {
    /// Starts IPC for a normal desktop run, or wherever the endpoint is set explicitly.
    pub(crate) fn start_ipc_if_enabled(&mut self) {
        let explicit = std::env::var_os(ENDPOINT_ENV)
            .is_some_and(|value| !value.to_string_lossy().trim().is_empty());
        if !explicit && (rune::is_headless() || cfg!(test)) {
            return;
        }
        let mut notices = Vec::new();
        if let Err(error) = Endpoint::resolve().and_then(|endpoint| self.start_ipc(endpoint)) {
            eprintln!("slktr ipc: not available: {error}");
            notices.push(local_failure_notice(&error));
        }
        // After the local socket, which restarts the host, and whether or not it started.
        match TcpConfig::from_env() {
            Ok(None) => {}
            Ok(Some(config)) => {
                let auth = if config.token().is_some() {
                    "token required"
                } else {
                    "no token"
                };
                match self.start_ipc_tcp(config) {
                    Ok(addr) => eprintln!("slktr ipc: TCP on {addr} ({auth})"),
                    Err(error) => notices.push(tcp_failure_notice(&error)),
                }
            }
            Err(error) => notices.push(tcp_failure_notice(&error)),
        }
        self.show_ipc_notices(&notices);
    }

    /// Says on screen what remote control is missing, without hiding a startup error: that stays
    /// first in the status line.
    fn show_ipc_notices(&mut self, notices: &[String]) {
        if notices.is_empty() {
            return;
        }
        let notice = notices.join(". ");
        let output = self.engine.output_status();
        let failed_start = self.ipc.library_error.is_some()
            || output.starts_with("Silent output")
            || output.starts_with("Audio unavailable");
        self.status = if failed_start {
            format!("{} {notice}.", self.status)
        } else {
            format!("{notice}. {}", self.status)
        };
    }

    pub(crate) fn start_ipc(&mut self, endpoint: Endpoint) -> Result<(), IpcError> {
        self.stop_ipc();
        let mut host = IpcHost::new();
        host.local = Some(IpcServer::start(endpoint, host.handler())?);
        self.ipc.host = Some(host);
        self.sample_ipc();
        Ok(())
    }

    /// Adds the TCP server, sharing the queue of a running local server, and returns the bound
    /// address. A failure leaves the local server untouched.
    pub(crate) fn start_ipc_tcp(&mut self, config: TcpConfig) -> Result<SocketAddr, IpcError> {
        let mut fresh = None;
        let host = match &mut self.ipc.host {
            Some(host) => host,
            None => fresh.insert(IpcHost::new()),
        };
        if let Some(addr) = host.tcp.as_ref().and_then(IpcServer::tcp_addr) {
            return Err(IpcError::AddressInUse(addr));
        }
        let server = IpcServer::start_tcp(config, host.handler())?;
        let addr = server
            .tcp_addr()
            .ok_or_else(|| IpcError::Io(std::io::Error::other("TCP server has no address")))?;
        host.tcp = Some(server);
        if fresh.is_some() {
            self.ipc.host = fresh;
        }
        self.sample_ipc();
        Ok(addr)
    }

    /// Releases every waiting caller, then stops the servers. Safe to call repeatedly.
    pub(crate) fn stop_ipc(&mut self) {
        if let Some(host) = &self.ipc.host {
            host.closing.store(true, Ordering::Release);
        }
        self.ipc.waiting.clear();
        self.ipc.flight = None;
        self.ipc.host = None;
    }

    /// Runs what `State::poll` does for IPC, without a window or the 30 Hz gate.
    #[cfg(test)]
    pub(crate) fn pump_ipc(&mut self) -> bool {
        let mut changed = self.drain_ipc();
        changed |= self.poll_library_io();
        changed | self.drain_ipc()
    }

    /// Takes the next request off the queue once it arrives, so a test can fix the order.
    #[cfg(test)]
    pub(crate) fn hold_ipc_request(&self, timeout: Duration) -> HeldRequest {
        let host = self.ipc.host.as_ref().unwrap();
        let queue = host.queue.as_ref().unwrap();
        HeldRequest(queue.recv_timeout(timeout).expect("no request arrived"))
    }

    #[cfg(test)]
    pub(crate) fn requeue_ipc_request(&self, request: HeldRequest) {
        let host = self.ipc.host.as_ref().unwrap();
        assert!(host.sender.send(request.0).is_ok());
    }

    /// Executes queued requests. Returns true when state the view reads changed.
    pub(crate) fn drain_ipc(&mut self) -> bool {
        if self.ipc.host.is_none() {
            return false;
        }
        self.sample_ipc();
        let mut changed = false;
        // Bounded so a busy client cannot starve the frame.
        for _ in 0..64 {
            let Some(request) = self
                .ipc
                .host
                .as_ref()
                .and_then(|host| host.queue.as_ref())
                .and_then(|queue| queue.try_recv().ok())
            else {
                break;
            };
            changed |= self.run_ipc(request);
            self.sample_ipc();
        }
        self.dispatch_reload();
        changed
    }

    fn sample_ipc(&mut self) {
        let rendered = self.engine.rendered_seconds();
        if rendered != self.ipc.rendered {
            // The first sample only sets the reference point.
            if self.ipc.rendered > 0.0 {
                self.ipc.rendered_at = Some(Instant::now());
            }
            self.ipc.rendered = rendered;
        }
        for deck in 0..2 {
            if self.ipc_deck_loading(deck) {
                continue;
            }
            let memo = &mut self.ipc.settled[deck];
            if memo.path != self.deck_track_paths[deck] {
                memo.path.clone_from(&self.deck_track_paths[deck]);
            }
            if memo.artist != self.deck_artists[deck] {
                memo.artist.clone_from(&self.deck_artists[deck]);
            }
        }
    }

    fn ipc_deck_loading(&self, deck: usize) -> bool {
        self.deck_loading[deck] || self.engine.deck_loading(deck)
    }

    fn run_ipc(&mut self, request: Request) -> bool {
        let Request { work, caller } = request;
        if matches!(work, Work::Command(Command::LibraryReload(_))) {
            // Reload is answered later and is harmless to repeat, so it is never claimed.
            if let Some(error) = &self.ipc.library_error {
                caller.answer(Err(RpcError::rejected(format!(
                    "The library is unavailable: {error}"
                ))));
            } else {
                self.ipc.waiting.push(caller);
            }
            return false;
        }
        if !caller.claim() {
            return false;
        }
        let mut changed = false;
        let outcome = match work {
            Work::Command(command) => self.ipc_command(command, &mut changed).map(Answer::Reply),
            Work::Resolve(text) => self.ipc_resolve(&text).map(Answer::Path),
            Work::Load(deck, path) => self
                .ipc_load(deck.index(), path, &mut changed)
                .map(Answer::Reply),
        };
        caller.answer(outcome);
        changed
    }

    fn ipc_command(&mut self, command: Command, changed: &mut bool) -> Result<Reply, RpcError> {
        match command {
            Command::AppStatus(_) => Ok(Reply::AppStatus(Box::new(self.ipc_app_status()))),
            Command::DeckStatus(params) => Ok(Reply::DeckStatus(Box::new(
                self.ipc_deck_status(params.deck),
            ))),
            Command::DeckPlay(params) => {
                let deck = params.deck.index();
                self.ipc_play(deck, Some(true), changed)
            }
            Command::DeckPause(params) => {
                let deck = params.deck.index();
                self.ipc_play(deck, Some(false), changed)
            }
            Command::DeckTogglePlay(params) => {
                let deck = params.deck.index();
                self.ipc_play(deck, None, changed)
            }
            Command::DeckCue(params) => {
                let deck = params.deck.index();
                self.ipc_deck_guard(deck)?;
                self.ipc_track_guard(deck)?;
                self.jump_to_cue(deck);
                *changed = true;
                Ok(Reply::ACK)
            }
            Command::DeckBeatJump(params) => {
                let deck = params.deck.index();
                if params.beats == 0 {
                    return Err(RpcError::new(INVALID_PARAMS, "beats must not be 0"));
                }
                self.ipc_deck_guard(deck)?;
                self.ipc_track_guard(deck)?;
                if !self.deck_can_beat_jump(deck) {
                    return Err(RpcError::rejected("Beat Jump requires a BPM or beatgrid."));
                }
                *changed = true;
                if self.beat_jump_checked(deck, params.beats) {
                    Ok(Reply::ACK)
                } else {
                    Err(RpcError::rejected(self.status.clone()))
                }
            }
            Command::DeckInstantDouble(params) => {
                let target = params.target().index();
                self.ipc_modal_guard(target)?;
                *changed = true;
                if self.instant_double(params.source().index()) {
                    Ok(Reply::ACK)
                } else {
                    Err(RpcError::rejected(self.status.clone()))
                }
            }
            Command::AppPing(_) | Command::DeckLoad(_) | Command::LibraryReload(_) => {
                Err(RpcError::internal("command was routed incorrectly"))
            }
        }
    }

    /// Rules shared by every mutation of one deck.
    fn ipc_deck_guard(&self, deck: usize) -> Result<(), RpcError> {
        let label = deck_label(deck);
        if self.settings.layout == LayoutMode::SingleDeck && deck != self.visible_single_deck.min(1)
        {
            return Err(RpcError::rejected(format!(
                "{label} is hidden in 1-Deck layout."
            )));
        }
        if self.deck_source_live(deck) {
            return Err(RpcError::rejected(format!("{label} is in LIVE mode.")));
        }
        if self.ipc_deck_loading(deck) {
            return Err(RpcError::rejected(format!("{label} is still loading.")));
        }
        Ok(())
    }

    fn ipc_track_guard(&self, deck: usize) -> Result<(), RpcError> {
        if self.engine.duration_deck_seconds(deck) <= 0.0 {
            return Err(RpcError::rejected(format!(
                "No track is loaded on {}.",
                deck_label(deck)
            )));
        }
        Ok(())
    }

    /// An open confirmation that would later replace this deck's content.
    fn ipc_modal_guard(&self, deck: usize) -> Result<(), RpcError> {
        let pending = match &self.pending_modal {
            Some(PendingModal::DeckDrop(drop)) => drop.deck == deck,
            Some(PendingModal::SourceSwitch(switch)) => switch.deck == deck,
            _ => false,
        };
        if pending {
            return Err(RpcError::rejected(format!(
                "SLKTR is asking for confirmation about {}.",
                deck_label(deck)
            )));
        }
        Ok(())
    }

    /// `want` is the target transport state, or `None` to toggle.
    fn ipc_play(
        &mut self,
        deck: usize,
        want: Option<bool>,
        changed: &mut bool,
    ) -> Result<Reply, RpcError> {
        self.ipc_deck_guard(deck)?;
        if want == Some(self.engine.is_playing_deck(deck)) {
            return Ok(Reply::ACK);
        }
        self.ipc_track_guard(deck)?;
        self.toggle_play(deck);
        *changed = true;
        Ok(Reply::ACK)
    }

    /// Turns a `path_key` or path into the path the app already knows it by.
    fn ipc_resolve(&self, text: &str) -> Result<PathBuf, RpcError> {
        let key = path_cache_key(Path::new(text));
        let matches = |path: &Path| !key.is_empty() && path_cache_key(path) == key;
        let lists = [&self.crate_a, &self.crate_b];
        let local = self
            .library
            .entries
            .iter()
            .chain(lists.iter().flat_map(|list| &list.entries))
            .map(|entry| entry.path.as_path())
            .chain(self.deck_track_paths.iter().flatten().map(PathBuf::as_path))
            .find(|path| matches(path));
        if let Some(path) = local {
            return Ok(path.to_path_buf());
        }
        let imported = self
            .library
            .virtual_crates
            .iter()
            .chain(lists.iter().flat_map(|list| &list.virtual_crates))
            .flat_map(|source| &source.playlists)
            .flat_map(|playlist| playlist.all_tracks())
            .find(|track| matches(&track.path));
        if let Some(track) = imported {
            return Ok(track.path.clone());
        }
        let path = Path::new(text);
        if path.is_absolute() && crate_list::is_supported_audio(path) {
            Ok(path.to_path_buf())
        } else {
            Err(RpcError::rejected(format!(
                "Not a library track or an absolute path to a supported audio file: {text}"
            )))
        }
    }

    fn ipc_load(
        &mut self,
        deck: usize,
        path: PathBuf,
        changed: &mut bool,
    ) -> Result<Reply, RpcError> {
        self.ipc_deck_guard(deck)?;
        self.ipc_modal_guard(deck)?;
        if self.engine.is_playing_deck(deck) || self.deck_playing[deck] {
            return Err(RpcError::rejected(format!(
                "{} is playing. Pause it before loading.",
                deck_label(deck)
            )));
        }
        *changed = true;
        self.load_track_with_policy(deck, path, false, false);
        if self.deck_loading[deck] {
            Ok(Reply::ACK)
        } else {
            Err(RpcError::rejected(self.status.clone()))
        }
    }

    fn ipc_app_status(&self) -> AppStatusResult {
        let output = self.engine.output_status();
        let audible =
            !output.starts_with("Silent output") && !output.starts_with("Audio unavailable");
        let master = self.clock_frame().active_master;
        AppStatusResult {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            mode: AppMode {
                console: match self.settings.console_mode {
                    ConsoleMode::Selector => ConsoleKind::Selector,
                    ConsoleMode::Dj => ConsoleKind::Dj,
                },
                layout: match self.settings.layout {
                    LayoutMode::SingleDeck => LayoutKind::SingleDeck,
                    LayoutMode::DualDeck => LayoutKind::DualDeck,
                },
            },
            audio_running: audible
                && self
                    .ipc
                    .rendered_at
                    .is_some_and(|at| at.elapsed() < AUDIO_STALL),
            master_deck: match master {
                MASTER_NONE => None,
                0 => Some(DeckId::A),
                _ => Some(DeckId::B),
            },
            crossfader: finite(f64::from(self.params.get(ParamId::CROSSFADER))) as f32,
            deck_a: self.ipc_deck_status(DeckId::A),
            deck_b: self.ipc_deck_status(DeckId::B),
        }
    }

    fn ipc_deck_status(&self, id: DeckId) -> DeckStatusResult {
        let deck = id.index();
        let live = self.deck_source_live(deck);
        let loading = self.ipc_deck_loading(deck);
        let snapshot = self.engine.deck_transport_snapshot(deck);
        let sample_rate = crate::audio::track::ENGINE_RATE;
        let duration = if live {
            0.0
        } else {
            finite(self.deck_durations[deck]).max(0.0)
        };
        let loaded = duration > 0.0;
        // While a load is in flight these still describe the previous track.
        let (path, artist) = if loading {
            let memo = &self.ipc.settled[deck];
            (memo.path.as_deref(), memo.artist.as_str())
        } else {
            (
                self.deck_track_paths[deck].as_deref(),
                self.deck_artists[deck].as_str(),
            )
        };
        let path = path.filter(|_| loaded);
        let analysis = path.and_then(|path| self.analysis_cache.get(path));
        let bpm = analysis
            .and_then(|analysis| analysis.effective_bpm())
            .filter(|bpm| bpm.is_finite() && *bpm > 0.0);
        let title = &self.deck_names[deck];
        let playhead = if live { 0 } else { snapshot.playhead_samples };
        let ab_loop = !live && self.params.get_bool(ParamId::DECK_LOOP_ABS[deck]);
        let whole_loop = !live && self.params.get_bool(ParamId::DECK_LOOPS[deck]);
        let loop_beats = bpm.filter(|_| ab_loop && loaded).and_then(|bpm| {
            let start = f64::from(self.params.get(ParamId::DECK_LOOP_STARTS[deck]));
            let end = f64::from(self.params.get(ParamId::DECK_LOOP_ENDS[deck]));
            let beats = ((end - start) * bpm / 60.0 * 1000.0).round() / 1000.0;
            (beats.is_finite() && beats > 0.0).then_some(beats)
        });
        let rate = snapshot.playback_rate;
        DeckStatusResult {
            deck: id,
            source: if live {
                DeckSource::Live
            } else {
                DeckSource::File
            },
            loading,
            is_playing: !live && snapshot.is_playing,
            playhead_samples: playhead,
            playhead_seconds: playhead as f64 / f64::from(sample_rate),
            sample_rate,
            duration_seconds: duration,
            playback_rate: if rate.is_finite() { rate } else { 1.0 },
            bpm,
            key: analysis
                .and_then(|analysis| analysis.key)
                .map(|key| key.standard()),
            title: (loaded && !title.is_empty() && title != "No track loaded")
                .then(|| title.clone()),
            artist: (loaded && !artist.is_empty()).then(|| artist.to_owned()),
            path_key: path.map(path_cache_key),
            loop_active: ab_loop || whole_loop,
            loop_beats,
            sync: self.params.get_bool(ParamId::DECK_SYNCS[deck]),
            master: self.params.get_bool(ParamId::DECK_MASTERS[deck]),
            quantize: self.deck_quantize[deck],
        }
    }

    // ── library.reload ───────────────────────────────────────────────────────────────────

    /// While true, background results that edit the library are left queued so they cannot
    /// keep invalidating the pass in flight.
    pub(crate) fn ipc_reload_in_flight(&self) -> bool {
        self.ipc.flight.is_some()
    }

    fn dispatch_reload(&mut self) {
        if self.ipc.flight.is_some() {
            let worker_died = self
                .persistence
                .worker
                .as_ref()
                .is_some_and(|worker| worker.handle.is_finished());
            if worker_died && let Some(flight) = self.ipc.flight.take() {
                for caller in flight.callers {
                    caller.answer(Err(RpcError::internal("Library worker stopped")));
                }
            }
            return;
        }
        self.ipc.waiting.retain(Caller::waiting);
        // Never queue a second large snapshot behind one that is being written.
        if self.ipc.waiting.is_empty() || self.persistence.writing.is_some() {
            return;
        }
        let token = self.ipc.next_token;
        self.ipc.next_token = token.wrapping_add(1);
        let snapshot = Box::new(LibrarySnapshot {
            library: self.library.clone(),
            decks: [self.crate_a.clone(), self.crate_b.clone()],
            analysis: self.analysis_cache.clone(),
        });
        let callers = std::mem::take(&mut self.ipc.waiting);
        match self.persistence.send(LibraryJob::Reload(token, snapshot)) {
            Ok(()) => {
                // This job saves everything pending.
                self.persistence.pending = None;
                self.analysis_cache_dirty = false;
                self.ipc.flight = Some(Flight {
                    token,
                    revision: self.persistence.revision,
                    callers,
                });
            }
            Err(error) => {
                for caller in callers {
                    caller.answer(Err(RpcError::internal(error.clone())));
                }
            }
        }
    }

    /// The worker saved and re-read the database. Returns true when the new state was applied.
    pub(crate) fn ipc_reload_finished(
        &mut self,
        token: u64,
        result: Result<Box<LibrarySnapshot>, String>,
    ) -> bool {
        let Some(flight) = self.ipc.flight.take_if(|flight| flight.token == token) else {
            return false;
        };
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(error) => {
                // The save may be what failed: keep the local edits queued.
                self.schedule_library_save();
                for caller in flight.callers {
                    caller.answer(Err(RpcError::internal(error.clone())));
                }
                return false;
            }
        };
        if flight.revision != self.persistence.revision || self.analysis_cache_dirty {
            // Edited meanwhile: applying would lose the edit. Go again with the newer state.
            let newer = std::mem::replace(&mut self.ipc.waiting, flight.callers);
            self.ipc.waiting.extend(newer);
            return false;
        }
        self.apply_reloaded(*snapshot);
        if let Err(error) = self.persistence.send(LibraryJob::AdoptReload(token)) {
            self.status = error;
        }
        let counts = ReloadResult {
            tracks: self.library.total_track_count(),
            crates: self.library.custom_crates.len(),
            smart_crates: self.library.smart_crates.len(),
        };
        self.status = format!("Library reloaded: {} tracks.", counts.tracks);
        for caller in flight.callers {
            caller.answer(Ok(Answer::Reply(Reply::Reload(counts))));
        }
        true
    }

    /// Swaps in the persisted state from disk and keeps everything that only lives at runtime.
    fn apply_reloaded(&mut self, snapshot: LibrarySnapshot) {
        let selected_row_path = self
            .library_selected_row
            .and_then(|row| self.library_path(row));
        let LibrarySnapshot {
            mut library,
            decks: [mut crate_a, mut crate_b],
            analysis,
        } = snapshot;
        library.played_tracks = std::mem::take(&mut self.library.played_tracks);
        library.expanded_nodes = std::mem::take(&mut self.library.expanded_nodes);
        carry_runtime(&mut self.crate_a, &mut crate_a);
        carry_runtime(&mut self.crate_b, &mut crate_b);
        self.library = library;
        self.crate_a = crate_a;
        self.crate_b = crate_b;
        self.analysis_cache = analysis;

        for deck in 0..2 {
            if let Some((index, path)) = &mut self.pending_crate_load[deck] {
                let list = if deck == 0 {
                    &self.crate_a
                } else {
                    &self.crate_b
                };
                if let Some(found) = list.entries.iter().position(|entry| entry.path == *path) {
                    *index = found;
                }
            }
            if let Some(id) = &self.pending_virtual_load[deck] {
                let list = self.crate_for(deck);
                if list.virtual_track(id).map(|track| &track.path)
                    != self.deck_track_paths[deck].as_ref()
                {
                    self.pending_virtual_load[deck] = None;
                }
            }
        }

        let selection_exists = match &self.library_selection {
            LibrarySidebarSelection::AllTracks | LibrarySidebarSelection::Prepare => true,
            LibrarySidebarSelection::CustomCrate(name) => self
                .library
                .custom_crates
                .iter()
                .any(|custom| custom.name == *name),
            LibrarySidebarSelection::SmartCrate(id) => self.library.smart_crate(id).is_some(),
            LibrarySidebarSelection::ImportedCrate { crate_id, .. } => self
                .library
                .virtual_crates
                .iter()
                .any(|source| source.id == *crate_id),
            LibrarySidebarSelection::Folder(folder) => self
                .library
                .folders
                .iter()
                .any(|root| self.library.folder_includes(root, folder)),
        };
        if !selection_exists {
            self.library_selection = LibrarySidebarSelection::AllTracks;
        }
        self.library_menu = None;

        // A loading deck gets its analysis when the new track is published.
        for deck in 0..2 {
            if self.pending_analysis_path[deck].is_none()
                && !self.engine.deck_loading(deck)
                && let Some(path) = self.deck_track_paths[deck].as_deref()
            {
                self.publish_deck_analysis(deck, path);
            }
        }
        self.library.invalidate_indexes();
        self.autodj.invalidate_caches();
        for deck in 0..2 {
            if self.crate_for(deck).query.is_active() {
                self.sync_crate_query_selection(deck);
            }
        }
        self.rebuild_library_cache();
        // Follow the track, never the row number: Enter would load whatever moved into its place.
        self.library_selected_row = selected_row_path.and_then(|path| {
            (0..self.library_view_cache.rows.len())
                .find(|&row| self.library_path(row).as_ref() == Some(&path))
        });
    }
}

/// Moves what the database does not hold (and the deck's own selection and load markers) from
/// `old` onto the freshly loaded `new`, re-resolving positions by path.
fn carry_runtime(old: &mut CrateList, new: &mut CrateList) {
    let path_at = |index: usize| old.entries.get(index).map(|entry| entry.path.clone());
    let selected = path_at(old.selected);
    let loaded = old.loaded.and_then(path_at);
    let position = |list: &CrateList, path: Option<PathBuf>| {
        let path = path?;
        list.entries.iter().position(|entry| entry.path == path)
    };
    if let Some(index) = position(new, selected) {
        new.select(index);
    }
    new.loaded = position(new, loaded);
    let same_track = |id: &crate_list::VirtualTrackId| {
        old.virtual_track(id).map(|track| &track.path)
            == new.virtual_track(id).map(|track| &track.path)
            && new.virtual_track(id).is_some()
    };
    let selected_virtual = old.selected_virtual.clone().filter(|id| same_track(id));
    let loaded_virtual = old.loaded_virtual.clone().filter(|id| same_track(id));
    new.selected_virtual = selected_virtual;
    new.loaded_virtual = loaded_virtual;
    new.expanded = std::mem::take(&mut old.expanded);
    new.directories = std::mem::take(&mut old.directories);
    new.expanded_virtual = std::mem::take(&mut old.expanded_virtual);
    new.selected_row = old.selected_row;
    new.query = std::mem::take(&mut old.query);
}
