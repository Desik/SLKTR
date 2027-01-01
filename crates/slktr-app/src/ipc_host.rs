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

use crate::audio::capture::CaptureState;
use crate::audio::dvs_bus::DvsReadHandles;
use crate::crate_list::{self, CrateList};
use crate::db::LibrarySnapshot;
use crate::dvs::{
    build_dvs_telemetry_result, format_from_ipc, loss_policy_from_ipc, mode_from_ipc,
};
use crate::library_io::LibraryJob;
use crate::preset::{ConsoleMode, LayoutMode};
use crate::track_meta::{LibrarySidebarSelection, path_cache_key};
use crate::{MASTER_NONE, ParamId, PendingModal, RecordingUi, State, deck_label};
use slktr_core::audio::dvs::{DvsMode as CoreDvsMode, PhonoEq};
use slktr_core::audio::routing::{
    ChannelPair, DeviceRef, HotplugState as CoreHotplugState, InputMode, OutputAssignment,
};
use slktr_core::audio::track::{ENGINE_RATE, ENGINE_RATES};
use slktr_core::i18n::Text;
use slktr_core::i18n::reason;
use slktr_core::i18n::{TextKey, say};
use slktr_core::params::IsolatorMode as CoreIsolatorMode;
use slktr_core::tooltips::{Locale as CoreLocale, TooltipMode as CoreTooltipMode};
use slktr_ipc::protocol::{
    APP_CLOSING, APP_TIMEOUT, AppMode, AppSetParams, AppSettingsResult, AppStatusResult,
    AudioDevice, AudioDevicesParams, AudioDevicesResult, AudioSetParams, AudioStatusResult,
    BandStatus, Command, ConsoleKind, DeckId, DeckMixerStatus, DeckSource, DeckStatusResult,
    DvsCalibrateAction, DvsMode, DvsSetParams, EchoDivision, EchoStatus, EchoTimeMode,
    FxReturnStatus, FxSendPair, FxSendsStatus, FxSetParams, FxStatusResult, FxSummary,
    HotplugState as IpcHotplugState, INVALID_PARAMS, InputRoute, IsolatorMode, LayoutKind,
    LiveInputStatus, Locale, MAX_DVS_SCOPE_POINTS, MicCaptureKind, MicSetParams, MicStatusResult,
    MicSummary, OutputRoute, PingResult, RecordMarkerResult, RecordState, RecordStatusResult,
    ReloadResult, Reply, ReverbKind, ReverbStatus, RpcError, TooltipMode, UpdateStatusResult,
};
use slktr_ipc::{ENDPOINT_ENV, Endpoint, IpcError, IpcServer, RequestHandler, TcpConfig};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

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
    Command(Box<Command>),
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
    dvs: DvsReadHandles,
}

fn closing_error() -> RpcError {
    RpcError::new(APP_CLOSING, "SLKTR is closing")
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
        // Answer `dvs.telemetry` directly on the IPC connection thread from the sequence-locked
        // `DvsTelemetryBus` and scope ring, bypassing the 30 Hz UI loop.
        if let Command::DvsTelemetry(params) = command {
            if params.scope_points > MAX_DVS_SCOPE_POINTS {
                return Err(RpcError::new(
                    INVALID_PARAMS,
                    format!("scope_points must be 0..={MAX_DVS_SCOPE_POINTS}"),
                ));
            }
            return Ok(Reply::DvsTelemetry(Box::new(build_dvs_telemetry_result(
                params.deck,
                &self.dvs,
                params.scope_points,
            ))));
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
            command => Work::Command(Box::new(command)),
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
    dvs: DvsReadHandles,
}

impl IpcHost {
    fn new(dvs: DvsReadHandles) -> Self {
        let (sender, queue) = mpsc::channel();
        Self {
            local: None,
            tcp: None,
            sender,
            queue: Some(queue),
            closing: Arc::new(AtomicBool::new(false)),
            dvs,
        }
    }

    fn handler(&self) -> Arc<dyn RequestHandler> {
        let link = Link {
            queue: self.sender.clone(),
            closing: self.closing.clone(),
            dvs: self.dvs.clone(),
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

struct PendingDeckLoad {
    request: u64,
    caller: Caller,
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
    /// IPC `deck.load` callers waiting for their background decode to land or fail.
    deck_loads: [Option<PendingDeckLoad>; 2],
    next_token: u64,
    rendered: f64,
    rendered_at: Option<Instant>,
    /// The state the view was last told about.
    shown_audio: AudioEngineState,
}

/// Whether the audio engine is playing to an output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AudioEngineState {
    Running,
    /// The output is open but has stopped asking for audio.
    Stalled,
    #[default]
    Stopped,
}

impl IpcSlot {
    pub(crate) fn new(library_error: Option<String>) -> Self {
        Self {
            library_error,
            ..Self::default()
        }
    }
}

fn dvs_off_error() -> RpcError {
    RpcError::rejected(
        "DVS is turned off, so decks stay in INT mode. Turn on Enable DVS in SLKTR Settings, or \
         send dvs_enabled: true with dvs.set.",
    )
}

fn local_failure_notice(error: &IpcError) -> Text {
    match error {
        IpcError::AlreadyRunning => TextKey::RemoteAnotherRuns.into(),
        error => say::RemoteLocalMissing {
            error: reason(error),
        }
        .say(),
    }
}

fn tcp_failure_notice(error: &IpcError) -> Text {
    let message = say::RemoteTcpMissing {
        error: reason(error),
    }
    .say();
    eprintln!("slktr ipc: {}", message.en());
    message
}

fn finite(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

fn finite_f32(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

/// `YYYY-MM-DD HH:MM` in UTC from Unix seconds.
pub(crate) fn utc_text(unix_seconds: u64) -> String {
    // Days to a civil date, after Howard Hinnant's algorithm.
    let days = (unix_seconds / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let minutes = unix_seconds / 60;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        minutes / 60 % 24,
        minutes % 60
    )
}

static BUILT_UTC: OnceLock<Option<String>> = OnceLock::new();

/// When this app file was built, UTC. Read once.
fn built_utc() -> Option<String> {
    BUILT_UTC
        .get_or_init(|| {
            let modified = std::env::current_exe()
                .ok()?
                .metadata()
                .ok()?
                .modified()
                .ok()?;
            let seconds = modified.duration_since(UNIX_EPOCH).ok()?.as_secs();
            Some(utc_text(seconds))
        })
        .clone()
}

fn ipc_isolator_mode(mode: CoreIsolatorMode) -> IsolatorMode {
    match mode {
        CoreIsolatorMode::SoundSystem => IsolatorMode::SoundSystem,
        CoreIsolatorMode::Club => IsolatorMode::Club,
        CoreIsolatorMode::Standard => IsolatorMode::Standard,
    }
}

fn core_isolator_mode(mode: IsolatorMode) -> CoreIsolatorMode {
    match mode {
        IsolatorMode::SoundSystem => CoreIsolatorMode::SoundSystem,
        IsolatorMode::Club => CoreIsolatorMode::Club,
        IsolatorMode::Standard => CoreIsolatorMode::Standard,
    }
}

fn ipc_tooltip_mode(mode: CoreTooltipMode) -> TooltipMode {
    match mode {
        CoreTooltipMode::Detailed => TooltipMode::Detailed,
        CoreTooltipMode::Simple => TooltipMode::Simple,
        CoreTooltipMode::Off => TooltipMode::Off,
    }
}

fn core_tooltip_mode(mode: TooltipMode) -> CoreTooltipMode {
    match mode {
        TooltipMode::Detailed => CoreTooltipMode::Detailed,
        TooltipMode::Simple => CoreTooltipMode::Simple,
        TooltipMode::Off => CoreTooltipMode::Off,
    }
}

fn ipc_locale(locale: CoreLocale) -> Locale {
    match locale {
        CoreLocale::En => Locale::En,
        CoreLocale::Es => Locale::Es,
    }
}

fn core_locale(locale: Locale) -> CoreLocale {
    match locale {
        Locale::En => CoreLocale::En,
        Locale::Es => CoreLocale::Es,
    }
}

fn validate_param(field: &str, id: ParamId, value: f32) -> Result<f32, RpcError> {
    let spec = id.spec();
    if !value.is_finite() || value < spec.min || value > spec.max {
        return Err(RpcError::new(
            INVALID_PARAMS,
            format!("{field} must be between {} and {}", spec.min, spec.max),
        ));
    }
    if id == ParamId::MIC_HPF_HZ && value > 0.0 && value < 20.0 {
        return Err(RpcError::new(
            INVALID_PARAMS,
            "hpf_hz must be 0 (off) or between 20 and 300",
        ));
    }
    Ok(value)
}

fn echo_division_from_param(value: f32) -> EchoDivision {
    match value.round() as i32 {
        0 => EchoDivision::Quarter,
        2 => EchoDivision::Eighth,
        _ => EchoDivision::DottedEighth,
    }
}

fn echo_division_to_param(division: EchoDivision) -> f32 {
    match division {
        EchoDivision::Quarter => 0.0,
        EchoDivision::DottedEighth => 1.0,
        EchoDivision::Eighth => 2.0,
    }
}

fn echo_time_mode_from_param(choice: usize) -> EchoTimeMode {
    match choice {
        0 => EchoTimeMode::Tape,
        _ => EchoTimeMode::Clean,
    }
}

fn echo_time_mode_to_param(mode: EchoTimeMode) -> f32 {
    match mode {
        EchoTimeMode::Tape => 0.0,
        EchoTimeMode::Clean => 1.0,
    }
}

fn reverb_kind_from_param(value: f32) -> ReverbKind {
    match value.round() as i32 {
        1 => ReverbKind::Room,
        _ => ReverbKind::Spring,
    }
}

fn reverb_kind_to_param(kind: ReverbKind) -> f32 {
    match kind {
        ReverbKind::Spring => 0.0,
        ReverbKind::Room => 1.0,
    }
}

fn capture_state_parts(state: &CaptureState) -> (MicCaptureKind, Option<String>, Option<String>) {
    match state {
        CaptureState::Off => (MicCaptureKind::Off, None, None),
        CaptureState::Open { device, .. } => (MicCaptureKind::Open, Some(device.clone()), None),
        CaptureState::NoDevice => (
            MicCaptureKind::NoDevice,
            None,
            Some("No audio input devices".into()),
        ),
        CaptureState::Failed(msg) => (MicCaptureKind::Failed, None, Some(msg.clone())),
        CaptureState::Lost(msg) => (MicCaptureKind::Lost, None, Some(msg.clone())),
    }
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
    fn show_ipc_notices(&mut self, notices: &[Text]) {
        if notices.is_empty() {
            return;
        }
        let mut notice = Text::default();
        for (index, line) in notices.iter().enumerate() {
            if index > 0 {
                notice.push(". ");
            }
            notice.push(line);
        }
        let output = self.engine.output_status();
        let failed_start = self.ipc.library_error.is_some()
            || output.starts_with("Silent output")
            || output.starts_with("Audio unavailable");
        self.status = if failed_start {
            let mut status = self.status.clone();
            status.push(" ");
            status.push(notice);
            status.push(".");
            status
        } else {
            notice.push(". ");
            notice.push(&self.status);
            notice
        };
    }

    pub(crate) fn start_ipc(&mut self, endpoint: Endpoint) -> Result<(), IpcError> {
        self.stop_ipc();
        let mut host = IpcHost::new(self.engine.dvs_read_handles());
        host.local = Some(IpcServer::start(endpoint, host.handler())?);
        self.ipc.host = Some(host);
        self.sample_ipc();
        Ok(())
    }

    /// Adds the TCP server, sharing the queue of a running local server, and returns the bound
    /// address. A failure leaves the local server untouched.
    pub(crate) fn start_ipc_tcp(&mut self, config: TcpConfig) -> Result<SocketAddr, IpcError> {
        let mut fresh = None;
        let dvs = self.engine.dvs_read_handles();
        let host = match &mut self.ipc.host {
            Some(host) => host,
            None => fresh.insert(IpcHost::new(dvs)),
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
        self.ipc.deck_loads = [None, None];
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
        if self.library_writes_paused() {
            return false;
        }
        // The Settings popup shows this too, so it is sampled without a server as well.
        self.sample_ipc();
        let audio = self.audio_engine_state();
        let mut changed =
            std::mem::replace(&mut self.ipc.shown_audio, audio) != audio && self.settings_open();
        if self.ipc.host.is_none() {
            return changed;
        }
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
        if self.ipc.deck_loads.iter().any(Option::is_some) {
            changed |= self.adopt_deck_loads();
        }
        self.dispatch_reload();
        changed
    }

    /// Reads the same output status as the footer.
    pub(crate) fn audio_engine_state(&self) -> AudioEngineState {
        let output = self.engine.output_status();
        if output.starts_with("Silent output")
            || output.starts_with("Audio unavailable")
            || self.engine.audio_hotplug_state() == CoreHotplugState::Lost
        {
            AudioEngineState::Stopped
        } else if self
            .ipc
            .rendered_at
            .is_some_and(|at| at.elapsed() >= AUDIO_STALL)
        {
            AudioEngineState::Stalled
        } else {
            AudioEngineState::Running
        }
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
    }

    fn run_ipc(&mut self, request: Request) -> bool {
        let Request { work, caller } = request;
        if matches!(work, Work::Command(ref cmd) if matches!(**cmd, Command::LibraryReload(_))) {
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
            Work::Command(command) => self.ipc_command(*command, &mut changed).map(Answer::Reply),
            Work::Resolve(text) => self.ipc_resolve(&text).map(Answer::Path),
            Work::Load(deck, path) => match self.ipc_load(deck.index(), path, &mut changed) {
                Ok(request) => {
                    let deck_idx = deck.index();
                    if let Some(previous) =
                        self.ipc.deck_loads[deck_idx].replace(PendingDeckLoad { request, caller })
                    {
                        previous.caller.answer(Err(RpcError::rejected(format!(
                            "Load on {} was superseded.",
                            deck_label(deck_idx)
                        ))));
                    }
                    changed |= self.adopt_deck_loads();
                    return changed;
                }
                Err(error) => Err(error),
            },
        };
        caller.answer(outcome);
        changed
    }

    pub(crate) fn ipc_command(
        &mut self,
        command: Command,
        changed: &mut bool,
    ) -> Result<Reply, RpcError> {
        match command {
            Command::AppStatus(_) => Ok(Reply::AppStatus(Box::new(self.ipc_app_status()))),
            Command::AppSettings(_) => Ok(Reply::AppSettings(self.ipc_app_settings())),
            Command::AppSet(params) => self.ipc_app_set(params, changed).map(Reply::AppSettings),
            Command::UpdateStatus(_) => Ok(Reply::Update(self.ipc_update_status())),
            Command::UpdateCheck(_) => {
                self.check_updates_now();
                *changed = true;
                Ok(Reply::Update(self.ipc_update_status()))
            }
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
                self.ipc_dvs_jump_guard(deck)?;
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
                self.ipc_dvs_jump_guard(deck)?;
                self.ipc_track_guard(deck)?;
                if !self.deck_can_beat_jump(deck) {
                    return Err(RpcError::rejected("Beat Jump requires a BPM or beatgrid."));
                }
                *changed = true;
                if self.beat_jump_checked(deck, params.beats) {
                    Ok(Reply::ACK)
                } else {
                    Err(RpcError::rejected(self.status.en()))
                }
            }
            Command::DeckInstantDouble(params) => {
                let target = params.target().index();
                self.ipc_modal_guard(target)?;
                *changed = true;
                if self.instant_double(params.source().index()) {
                    Ok(Reply::ACK)
                } else {
                    Err(RpcError::rejected(self.status.en()))
                }
            }
            Command::MicStatus(_) => Ok(Reply::MicStatus(Box::new(self.ipc_mic_status()))),
            Command::MicSet(params) => self
                .ipc_mic_set(params, changed)
                .map(|status| Reply::MicStatus(Box::new(status))),
            Command::FxStatus(_) => Ok(Reply::FxStatus(Box::new(self.ipc_fx_status()))),
            Command::FxSet(params) => self
                .ipc_fx_set(params, changed)
                .map(|status| Reply::FxStatus(Box::new(status))),
            Command::AudioDevices(params) => {
                Ok(Reply::AudioDevices(self.ipc_audio_devices(params)))
            }
            Command::AudioStatus(_) => Ok(Reply::AudioStatus(Box::new(self.ipc_audio_status()))),
            Command::AudioSet(params) => self
                .ipc_audio_set(params, changed)
                .map(|status| Reply::AudioStatus(Box::new(status))),
            Command::DvsStatus(_) => Ok(Reply::DvsStatus(Box::new(self.dvs_status()))),
            Command::DvsSet(params) => self
                .ipc_dvs_set(params, changed)
                .map(|status| Reply::DvsDeck(Box::new(status))),
            Command::DvsCalibrate(params) => {
                if params.action == DvsCalibrateAction::Start && !self.settings.dvs_enabled {
                    return Err(dvs_off_error());
                }
                *changed = true;
                Ok(Reply::DvsCalibrate(
                    self.dvs_calibrate(params.deck, params.action),
                ))
            }
            Command::DvsTelemetry(params) => {
                if params.scope_points > MAX_DVS_SCOPE_POINTS {
                    return Err(RpcError::new(
                        INVALID_PARAMS,
                        format!("scope_points must be 0..={MAX_DVS_SCOPE_POINTS}"),
                    ));
                }
                let handles = self.engine.dvs_read_handles();
                Ok(Reply::DvsTelemetry(Box::new(build_dvs_telemetry_result(
                    params.deck,
                    &handles,
                    params.scope_points,
                ))))
            }
            Command::MidiPorts(params) => Ok(Reply::MidiPorts(self.ipc_midi_ports(params.refresh))),
            Command::MidiStatus(_) => Ok(Reply::MidiStatus(Box::new(self.ipc_midi_status()))),
            Command::MidiSet(params) => self
                .ipc_midi_set(params, changed)
                .map(|status| Reply::MidiStatus(Box::new(status))),
            Command::MidiLearnStart(params) => self
                .ipc_midi_learn_start(params, changed)
                .map(|status| Reply::MidiLearnStatus(Box::new(status))),
            Command::MidiLearnCancel(_) => Ok(Reply::MidiLearnStatus(Box::new(
                self.ipc_midi_learn_cancel(changed),
            ))),
            Command::MidiLearnBind(params) => self
                .ipc_midi_learn_bind(params, changed)
                .map(|status| Reply::MidiLearnStatus(Box::new(status))),
            Command::MidiLearnStatus(_) => Ok(Reply::MidiLearnStatus(Box::new(
                self.ipc_midi_learn_status(),
            ))),
            Command::MidiPresetList(_) => Ok(Reply::MidiPresetList(self.ipc_midi_preset_list())),
            Command::MidiPresetLoad(params) => self
                .ipc_midi_preset_load(params, changed)
                .map(|status| Reply::MidiStatus(Box::new(status))),
            Command::MidiPresetSave(params) => {
                self.ipc_midi_preset_save(params).map(Reply::MidiPresetSave)
            }
            Command::MidiMonitor(params) => Ok(Reply::MidiMonitor(self.ipc_midi_monitor(params))),
            Command::MidiTargets(_) => Ok(Reply::MidiTargets(self.ipc_midi_targets())),
            Command::RecordStart(_) => {
                *changed = true;
                self.record_start().map_err(RpcError::rejected)?;
                Ok(Reply::RecordStatus(self.ipc_record_status()))
            }
            Command::RecordStop(_) => {
                *changed = true;
                self.record_stop().map_err(RpcError::rejected)?;
                Ok(Reply::RecordStatus(self.ipc_record_status()))
            }
            Command::RecordStatus(_) => Ok(Reply::RecordStatus(self.ipc_record_status())),
            Command::RecordMarker(params) => {
                *changed = true;
                let (number, seconds) = self
                    .record_marker(params.title.unwrap_or_default())
                    .map_err(RpcError::rejected)?;
                Ok(Reply::RecordMarker(RecordMarkerResult {
                    number,
                    seconds: finite(seconds),
                }))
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
        if self.deck_loading(deck) {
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
        let pending = match self.confirmation() {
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

    /// Rejects `deck.cue` / `deck.beat_jump` while a deck is in `THRU` mode.
    fn ipc_dvs_jump_guard(&self, deck: usize) -> Result<(), RpcError> {
        if self.dvs_settings(deck).mode == CoreDvsMode::Thru
            || self.dvs_effective_mode(deck) == CoreDvsMode::Thru
        {
            return Err(RpcError::rejected(format!(
                "{} is in THRU mode.",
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
        let mode = self.dvs_settings(deck).mode;
        if mode != CoreDvsMode::Int {
            return Err(RpcError::rejected(format!(
                "{} is controlled by DVS ({mode:?} mode).",
                deck_label(deck)
            )));
        }
        if want == Some(self.engine.is_playing_deck(deck)) {
            return Ok(Reply::ACK);
        }
        self.ipc_track_guard(deck)?;
        self.toggle_play(deck);
        *changed = true;
        Ok(Reply::ACK)
    }

    /// Every check runs before anything changes.
    fn ipc_dvs_set(
        &mut self,
        params: DvsSetParams,
        changed: &mut bool,
    ) -> Result<slktr_ipc::protocol::DvsDeckStatus, RpcError> {
        if params.is_empty() {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "dvs.set requires at least one field to update",
            ));
        }
        if let Some(gain) = params.input_gain_db
            && (!gain.is_finite() || !(-24.0..=48.0).contains(&gain))
        {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "input_gain_db must be finite and within -24..=48",
            ));
        }
        if let Some(threshold) = params.threshold_db
            && (!threshold.is_finite() || !(-72.0..=-12.0).contains(&threshold))
        {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "threshold_db must be finite and within -72..=-12",
            ));
        }
        if let Some(lead_in) = params.lead_in_seconds
            && (!lead_in.is_finite() || !(0.0..=120.0).contains(&lead_in))
        {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "lead_in_seconds must be finite and within 0..=120",
            ));
        }
        if let Some(hold_ms) = params.hold_ms
            && hold_ms > 2_000
        {
            return Err(RpcError::new(INVALID_PARAMS, "hold_ms must be 0..=2000"));
        }

        let enabled = params.dvs_enabled.unwrap_or(self.settings.dvs_enabled);
        if !enabled && params.mode.is_some_and(|mode| mode != DvsMode::Int) {
            return Err(dvs_off_error());
        }
        self.set_dvs_enabled(enabled);

        let deck = params.deck.index();
        let mut next = self.dvs_settings(deck);
        if let Some(mode) = params.mode {
            next.select_mode(mode_from_ipc(mode));
        }
        if let Some(format) = params.format {
            next.format = format_from_ipc(format);
        }
        if let Some(riaa) = params.riaa {
            next.riaa = if riaa { PhonoEq::Riaa } else { PhonoEq::Line };
        }
        if let Some(gain) = params.input_gain_db {
            next.set_input_gain_db(gain);
        }
        if let Some(threshold) = params.threshold_db {
            next.set_threshold_db(threshold);
        }
        if let Some(lead_in) = params.lead_in_seconds {
            next.set_lead_in_seconds(lead_in);
        }
        if let Some(offset) = params.lead_in_offset_secs {
            next.set_lead_in_offset_secs(offset);
        }
        if let Some(swap) = params.swap_channels {
            next.swap_channels = swap;
        }
        if let Some(policy) = params.on_signal_loss {
            next.on_signal_loss = loss_policy_from_ipc(policy);
        }
        if let Some(hold_ms) = params.hold_ms {
            next.hold_ms = hold_ms;
        }
        if let Some(auto_relock) = params.auto_relock {
            next.auto_relock = auto_relock;
        }

        self.apply_dvs_settings(deck, next);
        *changed = true;
        Ok(self.dvs_deck_status(params.deck))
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
    ) -> Result<u64, RpcError> {
        self.ipc_deck_guard(deck)?;
        self.ipc_modal_guard(deck)?;
        if self.engine.is_playing_deck(deck) || self.deck_playing[deck] {
            return Err(RpcError::rejected(format!(
                "{} is playing. Pause it before loading.",
                deck_label(deck)
            )));
        }
        *changed = true;
        let before = self.engine.unsettled_deck_load(deck);
        self.load_track_remote(deck, path);
        let after = self.engine.unsettled_deck_load(deck);
        if after != before
            && let Some(request) = after
        {
            Ok(request)
        } else {
            Err(RpcError::rejected(self.status.en()))
        }
    }

    pub(crate) fn ipc_deck_load_landed(&mut self, deck: usize, request: u64) {
        if let Some(pending) = self.ipc.deck_loads[deck].take_if(|p| p.request == request) {
            pending.caller.answer(Ok(Answer::Reply(Reply::ACK)));
        }
    }

    pub(crate) fn ipc_deck_load_failed(&mut self, deck: usize, request: u64, message: &str) {
        if let Some(pending) = self.ipc.deck_loads[deck].take_if(|p| p.request == request) {
            pending.caller.answer(Err(RpcError::rejected(message)));
        }
    }

    /// Releases any waiting `deck.load` caller whose load is no longer active in the engine
    /// (for example, superseded by another load or Instant Double).
    pub(crate) fn ipc_settle_superseded_deck_load(&mut self, deck: usize) {
        if let Some(pending) = self.ipc.deck_loads[deck].as_ref()
            && self.engine.unsettled_deck_load(deck) != Some(pending.request)
            && let Some(pending) = self.ipc.deck_loads[deck].take()
        {
            pending.caller.answer(Err(RpcError::rejected(format!(
                "Load on {} was superseded.",
                deck_label(deck)
            ))));
        }
    }

    fn ipc_update_status(&self) -> UpdateStatusResult {
        let update = self.update.clone();
        UpdateStatusResult {
            current_version: env!("CARGO_PKG_VERSION").to_owned(),
            latest_version: update.latest_version,
            release_url: update.release_url,
            update_available: update.update_available,
            checking: update.checking,
            last_checked_unix: update.last_checked_unix,
            check_for_updates: self.settings.check_for_updates,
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
            tooltip_mode: ipc_tooltip_mode(self.settings.tooltip_mode),
            locale: ipc_locale(self.settings.locale),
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
            mic: Some(self.ipc_mic_summary()),
            fx: Some(self.ipc_fx_summary()),
            audio: Some(self.ipc_audio_status()),
            update: Some(self.ipc_update_status()),
            built: built_utc(),
            recording: Some(matches!(self.recording, RecordingUi::Capturing(_))),
            auto_dj: Some(self.autodj.config.auto_enabled),
            enter_deck: Some(match self.active_crate_deck() {
                0 => DeckId::A,
                _ => DeckId::B,
            }),
            cue_split: Some(self.params.get_bool(ParamId::CUE_SPLIT_MONO)),
        }
    }

    fn ipc_record_status(&self) -> RecordStatusResult {
        let state = match self.recording {
            RecordingUi::Idle => RecordState::Idle,
            RecordingUi::Capturing(_) => RecordState::Recording,
            RecordingUi::Finishing => RecordState::Finishing,
            RecordingUi::Pending(_) => RecordState::Waiting,
            RecordingUi::Exporting(_) => RecordState::Saving,
        };
        let summary = self.record_summary();
        RecordStatusResult {
            state,
            seconds: finite(summary.seconds),
            bytes: summary.bytes,
            multitrack: summary.multitrack,
            tracks: summary.tracks,
            markers: summary.markers,
            lost_seconds: finite(summary.lost_seconds),
            free_bytes: summary.free_bytes,
            minutes_left: summary.minutes_left,
        }
    }

    fn ipc_app_settings(&self) -> AppSettingsResult {
        AppSettingsResult {
            tooltip_mode: ipc_tooltip_mode(self.settings.tooltip_mode),
            locale: ipc_locale(self.settings.locale),
            isolator_mode: ipc_isolator_mode(self.settings.isolator_mode),
        }
    }

    /// Applies every given setting before saving, and returns the resulting settings.
    fn ipc_app_set(
        &mut self,
        params: AppSetParams,
        changed: &mut bool,
    ) -> Result<AppSettingsResult, RpcError> {
        if params.is_empty() {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "app.set requires at least one field to update",
            ));
        }
        if let Some(mode) = params.tooltip_mode {
            self.set_tooltip_mode(core_tooltip_mode(mode));
        }
        if let Some(locale) = params.locale {
            let locale = core_locale(locale);
            if self.settings.locale != locale {
                self.settings.locale = locale;
                self.tooltip.dismiss();
                if let Err(error) = crate::preset::save_settings(&self.settings) {
                    self.status = say::StatusSettingsSaveFailed {
                        error: reason(&error),
                    }
                    .say();
                }
            }
        }
        if let Some(mode) = params.isolator_mode {
            self.set_isolator_mode(core_isolator_mode(mode));
        }
        *changed = true;
        Ok(self.ipc_app_settings())
    }

    pub(crate) fn ipc_audio_devices(&self, params: AudioDevicesParams) -> AudioDevicesResult {
        let (generation, devices) = self.engine.audio_devices_capabilities(params.refresh);
        AudioDevicesResult {
            generation,
            devices: devices
                .into_iter()
                .map(|device| AudioDevice {
                    id: device.id,
                    name: device.name,
                    host: device.host,
                    input_channels: device.input_channels,
                    output_channels: device.output_channels,
                    default_input: device.default_input,
                    default_output: device.default_output,
                    sample_rates: device.sample_rates,
                    buffer_frames_min: device.buffer_frames_min,
                    buffer_frames_max: device.buffer_frames_max,
                })
                .collect(),
        }
    }

    pub(crate) fn ipc_audio_status(&self) -> AudioStatusResult {
        let output_note = self.engine.output_status();
        let audible = !output_note.starts_with("Silent output")
            && !output_note.starts_with("Audio unavailable");
        let running = audible
            && self
                .ipc
                .rendered_at
                .is_some_and(|at| at.elapsed() < AUDIO_STALL);
        let active = self.engine.audio_active_outputs();
        let wanted = &self.settings.audio_routing;

        let mut routes = Vec::with_capacity(3);
        routes.push(OutputRoute {
            bus: "master".to_owned(),
            device: active.main.as_ref().map(|d| d.name.clone()),
            device_id: active.main.as_ref().and_then(|d| d.id.clone()),
            pair: active.plan.master.label(),
            active: audible,
        });
        if let Some(pair) = active.plan.cue {
            routes.push(OutputRoute {
                bus: "cue".to_owned(),
                device: active.main.as_ref().map(|d| d.name.clone()),
                device_id: active.main.as_ref().and_then(|d| d.id.clone()),
                pair: pair.label(),
                active: true,
            });
        } else if let Some((dev, pair)) = active.cue.as_ref() {
            routes.push(OutputRoute {
                bus: "cue".to_owned(),
                device: Some(dev.name.clone()),
                device_id: dev.id.clone(),
                pair: pair.label(),
                active: true,
            });
        } else {
            routes.push(OutputRoute {
                bus: "cue".to_owned(),
                device: wanted
                    .cue
                    .as_ref()
                    .and_then(|a| a.device.as_ref().map(|d| d.name.clone())),
                device_id: wanted
                    .cue
                    .as_ref()
                    .and_then(|a| a.device.as_ref().and_then(|d| d.id.clone())),
                pair: "off".to_owned(),
                active: false,
            });
        }
        if let Some(pair) = active.plan.booth {
            routes.push(OutputRoute {
                bus: "booth".to_owned(),
                device: active.main.as_ref().map(|d| d.name.clone()),
                device_id: active.main.as_ref().and_then(|d| d.id.clone()),
                pair: pair.label(),
                active: true,
            });
        } else if let Some((dev, pair)) = active.booth.as_ref() {
            routes.push(OutputRoute {
                bus: "booth".to_owned(),
                device: Some(dev.name.clone()),
                device_id: dev.id.clone(),
                pair: pair.label(),
                active: true,
            });
        } else {
            routes.push(OutputRoute {
                bus: "booth".to_owned(),
                device: wanted
                    .booth
                    .as_ref()
                    .and_then(|a| a.device.as_ref().map(|d| d.name.clone())),
                device_id: wanted
                    .booth
                    .as_ref()
                    .and_then(|a| a.device.as_ref().and_then(|d| d.id.clone())),
                pair: "off".to_owned(),
                active: false,
            });
        }

        let mode_label = |mode: InputMode| -> String {
            match mode {
                InputMode::Live => "live".to_owned(),
                InputMode::Thru => "thru".to_owned(),
                InputMode::Dvs => "dvs".to_owned(),
            }
        };
        let input_route =
            |slot: &str,
             state: CaptureState,
             assign: &slktr_core::audio::routing::InputAssignment| {
                match state {
                    CaptureState::Open {
                        device,
                        device_id,
                        pair,
                        sample_rate,
                        ..
                    } => InputRoute {
                        slot: slot.to_owned(),
                        device: Some(device),
                        device_id,
                        pair: pair.label(),
                        mode: mode_label(assign.mode),
                        sample_rate: Some(sample_rate),
                        active: true,
                    },
                    _ => InputRoute {
                        slot: slot.to_owned(),
                        device: assign.device.as_ref().map(|d| d.name.clone()),
                        device_id: assign.device.as_ref().and_then(|d| d.id.clone()),
                        pair: assign.pair.label(),
                        mode: mode_label(assign.mode),
                        sample_rate: None,
                        active: false,
                    },
                }
            };
        let inputs = vec![
            input_route("deck_a", self.engine.deck_input_state(0), &wanted.decks[0]),
            input_route("deck_b", self.engine.deck_input_state(1), &wanted.decks[1]),
            input_route("mic", self.engine.mic_input_state(), &wanted.mic),
        ];
        let full_duplex = audible && inputs.iter().any(|route| route.active);
        let engine_sample_rate = self.engine.sample_rate();
        let output_latency_ms = active
            .buffer_frames
            .map(|frames| frames as f32 * 1000.0 / engine_sample_rate as f32);
        let hotplug = match self.engine.audio_hotplug_state() {
            CoreHotplugState::Ready => IpcHotplugState::Ready,
            CoreHotplugState::Fallback => IpcHotplugState::Fallback,
            CoreHotplugState::Lost => IpcHotplugState::Lost,
            CoreHotplugState::Recovering => IpcHotplugState::Recovering,
        };
        let last_error = if output_note.starts_with("Silent output")
            || output_note.starts_with("Audio unavailable")
        {
            Some(output_note)
        } else {
            None
        };

        AudioStatusResult {
            running,
            output: active.main.as_ref().map(|d| d.name.clone()),
            output_id: active.main.as_ref().and_then(|d| d.id.clone()),
            system_default: Some(wanted.master.device.is_none()),
            engine_sample_rate,
            // The output stream runs at the engine's rate, so the two agree.
            device_sample_rate: engine_sample_rate,
            buffer_frames: active.buffer_frames,
            output_latency_ms,
            full_duplex,
            booth_gain_db: wanted.booth_gain_db(),
            routes,
            inputs,
            hotplug,
            device_generation: self.engine.audio_device_generation(),
            xruns: self.engine.audio_xrun_count(),
            last_error,
        }
    }

    pub(crate) fn ipc_audio_set(
        &mut self,
        params: AudioSetParams,
        changed: &mut bool,
    ) -> Result<AudioStatusResult, RpcError> {
        if params.is_empty() {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "at least one audio setting must be provided",
            ));
        }
        let mut next = self.settings.audio_routing.clone();
        let (_, devices) = self.engine.audio_devices_capabilities(false);
        let resolve_device = |raw: &str| -> Option<DeviceRef> {
            let trimmed = raw.trim();
            if trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("default")
                || trimmed.eq_ignore_ascii_case("system default")
            {
                return None;
            }
            if let Some(found) = devices
                .iter()
                .find(|d| d.id == trimmed || d.name == trimmed)
            {
                Some(DeviceRef::with_id(found.id.clone(), found.name.clone()))
            } else {
                Some(DeviceRef::from_name(trimmed))
            }
        };

        if let Some(raw) = params.output_device.as_deref() {
            next.master.device = resolve_device(raw);
        }
        if let Some(rate) = params.sample_rate {
            if !ENGINE_RATES.contains(&rate) {
                return Err(RpcError::new(
                    INVALID_PARAMS,
                    "sample_rate must be 44100 or 48000",
                ));
            }
            let current = self
                .settings
                .audio_routing
                .sample_rate
                .unwrap_or(ENGINE_RATE);
            if rate != current && self.engine.is_recording() {
                return Err(RpcError::rejected(
                    "Stop the recording before you change the sample rate.",
                ));
            }
            next.sample_rate = Some(rate);
        }
        if let Some(frames) = params.buffer_frames {
            if frames == 0 {
                return Err(RpcError::new(
                    INVALID_PARAMS,
                    "buffer_frames must be positive",
                ));
            }
            next.buffer_frames = Some(frames);
        }
        if let Some(raw_pair) = params.master_pair.as_deref() {
            let pair = raw_pair
                .parse::<ChannelPair>()
                .map_err(|msg| RpcError::new(INVALID_PARAMS, msg))?;
            next.master.pair = pair;
        }
        if let Some(raw_pair) = params.cue_pair.as_deref() {
            match ChannelPair::parse_optional(raw_pair)
                .map_err(|msg| RpcError::new(INVALID_PARAMS, msg))?
            {
                None => next.cue = None,
                Some(pair) => {
                    let device = next.cue.as_ref().and_then(|c| c.device.clone());
                    next.cue = Some(OutputAssignment { device, pair });
                }
            }
        }
        if let Some(raw_dev) = params.cue_device.as_deref() {
            let dev = resolve_device(raw_dev);
            if let Some(cue) = next.cue.as_mut() {
                cue.device = dev;
            } else if dev.is_some() {
                next.cue = Some(OutputAssignment {
                    device: dev,
                    pair: ChannelPair::CH_1_2,
                });
            }
        }
        if let Some(raw_pair) = params.booth_pair.as_deref() {
            match ChannelPair::parse_optional(raw_pair)
                .map_err(|msg| RpcError::new(INVALID_PARAMS, msg))?
            {
                None => next.booth = None,
                Some(pair) => {
                    let device = next.booth.as_ref().and_then(|b| b.device.clone());
                    next.booth = Some(OutputAssignment { device, pair });
                }
            }
        }
        if let Some(raw_dev) = params.booth_device.as_deref() {
            let dev = resolve_device(raw_dev);
            if let Some(booth) = next.booth.as_mut() {
                booth.device = dev;
            } else if dev.is_some() {
                next.booth = Some(OutputAssignment {
                    device: dev,
                    pair: ChannelPair::CH_1_2,
                });
            }
        }
        if let Some(gain_db) = params.booth_gain_db {
            if !gain_db.is_finite() || !(-60.0..=6.0).contains(&gain_db) {
                return Err(RpcError::new(
                    INVALID_PARAMS,
                    "booth_gain_db must be between -60.0 and 6.0",
                ));
            }
            next.set_booth_gain_db(gain_db);
        }
        if let Some(raw_dev) = params.deck_a_input_device.as_deref() {
            next.decks[0].device = resolve_device(raw_dev);
        }
        if let Some(raw_pair) = params.deck_a_input_pair.as_deref() {
            next.decks[0].pair = raw_pair
                .parse::<ChannelPair>()
                .map_err(|msg| RpcError::new(INVALID_PARAMS, msg))?;
        }
        if let Some(raw_dev) = params.deck_b_input_device.as_deref() {
            next.decks[1].device = resolve_device(raw_dev);
        }
        if let Some(raw_pair) = params.deck_b_input_pair.as_deref() {
            next.decks[1].pair = raw_pair
                .parse::<ChannelPair>()
                .map_err(|msg| RpcError::new(INVALID_PARAMS, msg))?;
        }
        if let Some(raw_dev) = params.mic_input_device.as_deref() {
            next.mic.device = resolve_device(raw_dev);
        }
        if let Some(raw_pair) = params.mic_input_pair.as_deref() {
            next.mic.pair = raw_pair
                .parse::<ChannelPair>()
                .map_err(|msg| RpcError::new(INVALID_PARAMS, msg))?;
        }

        next.validate()
            .map_err(|msg| RpcError::new(INVALID_PARAMS, msg))?;

        let gain_only = AudioSetParams {
            booth_gain_db: None,
            ..params.clone()
        }
        .is_empty();
        if gain_only {
            // The trim is smoothed while playing, so no stream has to be touched.
            self.engine.set_booth_gain_db(next.booth_gain_db());
            self.settings.audio_routing = next;
            self.sync_audio_routing_ui();
            #[cfg(not(test))]
            {
                let _ = crate::preset::save_settings(&self.settings);
            }
            *changed = true;
            return Ok(self.ipc_audio_status());
        }
        if params.force != Some(true)
            && let Some(deck) = self.deck_interrupted_by(&next)
        {
            return Err(RpcError::rejected(format!(
                "{} is playing, and this change would interrupt it. Stop the deck first, or \
                 apply it anyway with `--force` (`force: true`).",
                deck_label(deck)
            )));
        }

        let selection = self
            .engine
            .apply_audio_routing(next.clone())
            .map_err(RpcError::rejected)?;

        self.settings.audio_routing = next;
        self.settings.mirror_routing_to_legacy_fields();
        self.sync_audio_routing_ui();
        self.output_devices = self.engine.output_devices();
        self.phones_output_devices = self.engine.phones_output_devices();
        self.main_ch34_available = self.engine.main_supports_ch34();
        self.output_status = selection.note;
        self.deck_input_status[0] = self.engine.deck_input_state(0);
        self.deck_input_status[1] = self.engine.deck_input_state(1);
        self.mic_input_status = self.engine.mic_input_state();
        #[cfg(not(test))]
        {
            let _ = crate::preset::save_settings(&self.settings);
        }
        *changed = true;
        Ok(self.ipc_audio_status())
    }

    /// The first playing deck that would lose sound while `next` is applied.
    fn deck_interrupted_by(
        &self,
        next: &slktr_core::audio::routing::AudioRoutingConfig,
    ) -> Option<usize> {
        let output = self.engine.routing_interrupts_output(next);
        (0..2).find(|&deck| {
            let reads_input = self.deck_source_live(deck)
                || self.dvs_settings(deck).mode != slktr_core::audio::dvs::DvsMode::Int;
            let input = reads_input && next.decks[deck] != self.settings.audio_routing.decks[deck];
            (output || input) && self.engine.deck_in_use(deck)
        })
    }

    fn ipc_mic_summary(&self) -> MicSummary {
        let capture_state = self.engine.mic_input_state();
        let (kind, _, _) = capture_state_parts(&capture_state);
        let duck_db = finite_f32(self.talkover_duck_hold_db).max(0.0);
        MicSummary {
            enabled: self.params.get_bool(ParamId::MIC_ENABLED),
            mute: self.params.get_bool(ParamId::MIC_MUTE),
            ptt_active: self.mic_ptt_hold,
            capture_state: kind,
            talkover_enabled: self.params.get_bool(ParamId::MIC_TALKOVER_ENABLED),
            talkover_active: duck_db >= 0.3,
            talkover_duck_db: duck_db,
            peak_level: finite_f32(self.mic_peak_hold).max(0.0),
            rms_level: finite_f32(self.mic_rms_hold).max(0.0),
        }
    }

    fn ipc_fx_summary(&self) -> FxSummary {
        FxSummary {
            echo_enabled: self.params.get_bool(ParamId::ECHO_ENABLED),
            echo_sync: self.params.get_bool(ParamId::ECHO_SYNC),
            echo_ping_pong: self.params.get_bool(ParamId::ECHO_PING_PONG),
            reverb_enabled: self.params.get_bool(ParamId::REVERB_ENABLED),
            reverb_kind: reverb_kind_from_param(self.params.get(ParamId::REVERB_TYPE)),
            return_level: finite_f32(self.params.get(ParamId::FX_RETURN_LEVEL)),
            return_hpf_hz: finite_f32(self.params.get(ParamId::FX_RETURN_HPF_HZ)),
            return_kill: self.params.get_bool(ParamId::FX_RETURN_KILL),
        }
    }

    fn ipc_mic_status(&self) -> MicStatusResult {
        let capture = self.engine.mic_input_state();
        let (capture_state, active_device, capture_error) = capture_state_parts(&capture);
        let duck_db = finite_f32(self.talkover_duck_hold_db).max(0.0);
        MicStatusResult {
            enabled: self.params.get_bool(ParamId::MIC_ENABLED),
            device: self.settings.mic_input_device.clone(),
            active_device,
            capture_state,
            capture_error,
            gain_db: finite_f32(self.params.get(ParamId::MIC_GAIN_DB)),
            hpf_hz: finite_f32(self.params.get(ParamId::MIC_HPF_HZ)),
            eq_low_db: finite_f32(self.params.get(ParamId::MIC_EQ_LOW_DB)),
            eq_high_db: finite_f32(self.params.get(ParamId::MIC_EQ_HIGH_DB)),
            mute: self.params.get_bool(ParamId::MIC_MUTE),
            ptt_active: self.mic_ptt_hold,
            talkover_enabled: self.params.get_bool(ParamId::MIC_TALKOVER_ENABLED),
            talkover_depth_db: finite_f32(self.params.get(ParamId::MIC_TALKOVER_DEPTH_DB)),
            talkover_threshold_db: finite_f32(self.params.get(ParamId::MIC_TALKOVER_THRESHOLD_DB)),
            talkover_duck_db: duck_db,
            talkover_active: duck_db >= 0.3,
            echo_send: finite_f32(self.params.get(ParamId::MIC_ECHO_SEND)),
            reverb_send: finite_f32(self.params.get(ParamId::MIC_REVERB_SEND)),
            pitch_st: finite_f32(self.params.get(ParamId::MIC_PITCH_ST)),
            voice_filter: finite_f32(self.params.get(ParamId::MIC_VOICE_FILTER)),
            peak_level: finite_f32(self.mic_peak_hold).max(0.0),
            rms_level: finite_f32(self.mic_rms_hold).max(0.0),
        }
    }

    fn ipc_mic_set(
        &mut self,
        params: MicSetParams,
        changed: &mut bool,
    ) -> Result<MicStatusResult, RpcError> {
        if params.is_empty() {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "at least one mic setting must be provided",
            ));
        }
        let gain_db = params
            .gain_db
            .map(|v| validate_param("gain_db", ParamId::MIC_GAIN_DB, v))
            .transpose()?;
        let hpf_hz = params
            .hpf_hz
            .map(|v| validate_param("hpf_hz", ParamId::MIC_HPF_HZ, v))
            .transpose()?;
        let eq_low_db = params
            .eq_low_db
            .map(|v| validate_param("eq_low_db", ParamId::MIC_EQ_LOW_DB, v))
            .transpose()?;
        let eq_high_db = params
            .eq_high_db
            .map(|v| validate_param("eq_high_db", ParamId::MIC_EQ_HIGH_DB, v))
            .transpose()?;
        let talkover_depth_db = params
            .talkover_depth_db
            .map(|v| validate_param("talkover_depth_db", ParamId::MIC_TALKOVER_DEPTH_DB, v))
            .transpose()?;
        let talkover_threshold_db = params
            .talkover_threshold_db
            .map(|v| {
                validate_param(
                    "talkover_threshold_db",
                    ParamId::MIC_TALKOVER_THRESHOLD_DB,
                    v,
                )
            })
            .transpose()?;
        let echo_send = params
            .echo_send
            .map(|v| validate_param("echo_send", ParamId::MIC_ECHO_SEND, v))
            .transpose()?;
        let reverb_send = params
            .reverb_send
            .map(|v| validate_param("reverb_send", ParamId::MIC_REVERB_SEND, v))
            .transpose()?;
        let pitch_st = params
            .pitch_st
            .map(|v| validate_param("pitch_st", ParamId::MIC_PITCH_ST, v))
            .transpose()?;
        let voice_filter = params
            .voice_filter
            .map(|v| validate_param("voice_filter", ParamId::MIC_VOICE_FILTER, v))
            .transpose()?;

        if let Some(raw_device) = params.device {
            let trimmed = raw_device.trim();
            let next_device = if trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("default")
                || trimmed.eq_ignore_ascii_case("system default")
            {
                None
            } else {
                Some(trimmed.to_owned())
            };
            match self.engine.set_mic_input_device(next_device.clone()) {
                Ok(()) => {
                    self.settings.audio_routing.mic.device =
                        next_device.clone().map(DeviceRef::from_name);
                    self.settings.mirror_routing_to_legacy_fields();
                    self.sync_audio_routing_ui();
                    #[cfg(not(test))]
                    {
                        let _ = crate::preset::save_settings(&self.settings);
                    }
                    self.mic_input_status = self.engine.mic_input_state();
                }
                Err(failure) => {
                    self.mic_input_status = failure.clone();
                    return Err(RpcError::rejected(failure.to_string()));
                }
            }
        }
        if let Some(enabled) = params.enabled {
            match self.engine.set_mic_enabled(enabled) {
                Ok(()) => {
                    self.mic_input_status = self.engine.mic_input_state();
                }
                Err(failure) => {
                    self.mic_input_status = failure.clone();
                    return Err(RpcError::rejected(failure.to_string()));
                }
            }
        }
        if let Some(v) = gain_db {
            self.params.set(ParamId::MIC_GAIN_DB, v);
        }
        if let Some(v) = hpf_hz {
            self.params.set(ParamId::MIC_HPF_HZ, v);
        }
        if let Some(v) = eq_low_db {
            self.params.set(ParamId::MIC_EQ_LOW_DB, v);
        }
        if let Some(v) = eq_high_db {
            self.params.set(ParamId::MIC_EQ_HIGH_DB, v);
        }
        if let Some(v) = params.mute {
            self.params.set_bool(ParamId::MIC_MUTE, v);
        }
        if let Some(v) = params.talkover_enabled {
            self.params.set_bool(ParamId::MIC_TALKOVER_ENABLED, v);
        }
        if let Some(v) = talkover_depth_db {
            self.params.set(ParamId::MIC_TALKOVER_DEPTH_DB, v);
        }
        if let Some(v) = talkover_threshold_db {
            self.params.set(ParamId::MIC_TALKOVER_THRESHOLD_DB, v);
        }
        if let Some(v) = echo_send {
            self.params.set(ParamId::MIC_ECHO_SEND, v);
        }
        if let Some(v) = reverb_send {
            self.params.set(ParamId::MIC_REVERB_SEND, v);
        }
        if let Some(v) = pitch_st {
            self.params.set(ParamId::MIC_PITCH_ST, v);
        }
        if let Some(v) = voice_filter {
            self.params.set(ParamId::MIC_VOICE_FILTER, v);
        }
        *changed = true;
        Ok(self.ipc_mic_status())
    }

    fn ipc_fx_status(&self) -> FxStatusResult {
        FxStatusResult {
            echo: EchoStatus {
                enabled: self.params.get_bool(ParamId::ECHO_ENABLED),
                time_ms: finite_f32(self.params.get(ParamId::ECHO_TIME_MS)),
                sync: self.params.get_bool(ParamId::ECHO_SYNC),
                division: echo_division_from_param(self.params.get(ParamId::ECHO_DIVISION)),
                feedback: finite_f32(self.params.get(ParamId::ECHO_FEEDBACK)),
                tone: finite_f32(self.params.get(ParamId::ECHO_TONE)),
                filter_hz: finite_f32(self.params.get(ParamId::ECHO_SEND_BANDPASS_HZ)),
                saturation: finite_f32(self.params.get(ParamId::ECHO_SATURATION)),
                ping_pong: self.params.get_bool(ParamId::ECHO_PING_PONG),
                to_reverb_send: finite_f32(self.params.get(ParamId::ECHO_TO_REVERB_SEND)),
                return_level: finite_f32(self.params.get(ParamId::ECHO_RETURN)),
                echo_time_mode: echo_time_mode_from_param(
                    self.params.get_choice(ParamId::ECHO_TIME_MODE),
                ),
            },
            reverb: ReverbStatus {
                enabled: self.params.get_bool(ParamId::REVERB_ENABLED),
                kind: reverb_kind_from_param(self.params.get(ParamId::REVERB_TYPE)),
                decay: finite_f32(self.params.get(ParamId::REVERB_DECAY)),
                damping: finite_f32(self.params.get(ParamId::REVERB_DAMPING)),
                tone: finite_f32(self.params.get(ParamId::REVERB_TONE)),
                pre_delay_ms: finite_f32(self.params.get(ParamId::REVERB_PRE_DELAY_MS)),
                return_level: finite_f32(self.params.get(ParamId::REVERB_RETURN)),
            },
            master_return: FxReturnStatus {
                level: finite_f32(self.params.get(ParamId::FX_RETURN_LEVEL)),
                hpf_hz: finite_f32(self.params.get(ParamId::FX_RETURN_HPF_HZ)),
                kill: self.params.get_bool(ParamId::FX_RETURN_KILL),
            },
            sends: FxSendsStatus {
                deck_a: FxSendPair {
                    echo: finite_f32(self.params.get(ParamId::DECK_A_ECHO_SEND)),
                    reverb: finite_f32(self.params.get(ParamId::DECK_A_REVERB_SEND)),
                },
                deck_b: FxSendPair {
                    echo: finite_f32(self.params.get(ParamId::DECK_B_ECHO_SEND)),
                    reverb: finite_f32(self.params.get(ParamId::DECK_B_REVERB_SEND)),
                },
                mic: FxSendPair {
                    echo: finite_f32(self.params.get(ParamId::MIC_ECHO_SEND)),
                    reverb: finite_f32(self.params.get(ParamId::MIC_REVERB_SEND)),
                },
                siren: FxSendPair {
                    echo: finite_f32(self.params.get(ParamId::SIREN_ECHO_SEND)),
                    reverb: finite_f32(self.params.get(ParamId::SIREN_REVERB_SEND)),
                },
            },
        }
    }

    fn ipc_fx_set(
        &mut self,
        params: FxSetParams,
        changed: &mut bool,
    ) -> Result<FxStatusResult, RpcError> {
        if params.is_empty() {
            return Err(RpcError::new(
                INVALID_PARAMS,
                "at least one FX setting must be provided",
            ));
        }
        let float_updates = [
            ("echo_time_ms", ParamId::ECHO_TIME_MS, params.echo_time_ms),
            (
                "echo_feedback",
                ParamId::ECHO_FEEDBACK,
                params.echo_feedback,
            ),
            ("echo_tone", ParamId::ECHO_TONE, params.echo_tone),
            (
                "echo_filter_hz",
                ParamId::ECHO_SEND_BANDPASS_HZ,
                params.echo_filter_hz,
            ),
            (
                "echo_saturation",
                ParamId::ECHO_SATURATION,
                params.echo_saturation,
            ),
            (
                "echo_to_reverb_send",
                ParamId::ECHO_TO_REVERB_SEND,
                params.echo_to_reverb_send,
            ),
            (
                "echo_return_level",
                ParamId::ECHO_RETURN,
                params.echo_return_level,
            ),
            ("reverb_decay", ParamId::REVERB_DECAY, params.reverb_decay),
            (
                "reverb_damping",
                ParamId::REVERB_DAMPING,
                params.reverb_damping,
            ),
            ("reverb_tone", ParamId::REVERB_TONE, params.reverb_tone),
            (
                "reverb_pre_delay_ms",
                ParamId::REVERB_PRE_DELAY_MS,
                params.reverb_pre_delay_ms,
            ),
            (
                "reverb_return_level",
                ParamId::REVERB_RETURN,
                params.reverb_return_level,
            ),
            (
                "return_level",
                ParamId::FX_RETURN_LEVEL,
                params.return_level,
            ),
            (
                "return_hpf_hz",
                ParamId::FX_RETURN_HPF_HZ,
                params.return_hpf_hz,
            ),
            (
                "deck_a_echo_send",
                ParamId::DECK_A_ECHO_SEND,
                params.deck_a_echo_send,
            ),
            (
                "deck_a_reverb_send",
                ParamId::DECK_A_REVERB_SEND,
                params.deck_a_reverb_send,
            ),
            (
                "deck_b_echo_send",
                ParamId::DECK_B_ECHO_SEND,
                params.deck_b_echo_send,
            ),
            (
                "deck_b_reverb_send",
                ParamId::DECK_B_REVERB_SEND,
                params.deck_b_reverb_send,
            ),
            (
                "mic_echo_send",
                ParamId::MIC_ECHO_SEND,
                params.mic_echo_send,
            ),
            (
                "mic_reverb_send",
                ParamId::MIC_REVERB_SEND,
                params.mic_reverb_send,
            ),
            (
                "siren_echo_send",
                ParamId::SIREN_ECHO_SEND,
                params.siren_echo_send,
            ),
            (
                "siren_reverb_send",
                ParamId::SIREN_REVERB_SEND,
                params.siren_reverb_send,
            ),
        ];
        // Validate every float before mutating anything so a rejected call leaves state unchanged.
        let mut validated = Vec::new();
        for (field, id, value) in float_updates {
            if let Some(v) = value {
                validated.push((id, validate_param(field, id, v)?));
            }
        }
        for (id, value) in validated {
            self.params.set(id, value);
        }
        if let Some(v) = params.echo_enabled {
            self.params.set_bool(ParamId::ECHO_ENABLED, v);
        }
        if let Some(v) = params.echo_sync {
            self.params.set_bool(ParamId::ECHO_SYNC, v);
        }
        if let Some(division) = params.echo_division {
            self.params
                .set(ParamId::ECHO_DIVISION, echo_division_to_param(division));
        }
        if let Some(v) = params.echo_ping_pong {
            self.params.set_bool(ParamId::ECHO_PING_PONG, v);
        }
        if let Some(mode) = params.echo_time_mode {
            self.params
                .set(ParamId::ECHO_TIME_MODE, echo_time_mode_to_param(mode));
        }
        if let Some(v) = params.reverb_enabled {
            self.params.set_bool(ParamId::REVERB_ENABLED, v);
        }
        if let Some(kind) = params.reverb_kind {
            self.params
                .set(ParamId::REVERB_TYPE, reverb_kind_to_param(kind));
        }
        if let Some(v) = params.return_kill {
            self.params.set_bool(ParamId::FX_RETURN_KILL, v);
        }
        *changed = true;
        Ok(self.ipc_fx_status())
    }

    fn ipc_deck_status(&self, id: DeckId) -> DeckStatusResult {
        let deck = id.index();
        let live = self.deck_source_live(deck);
        let loading = self.deck_loading(deck);
        let snapshot = self.engine.deck_transport_snapshot(deck);
        let sample_rate = self.engine.track_deck_sample_rate(deck);
        let duration = if live {
            0.0
        } else {
            finite(self.deck_durations[deck]).max(0.0)
        };
        let loaded = duration > 0.0;
        // While a load is in progress these still describe the track on the deck.
        let artist = self.deck_artists[deck].as_str();
        let path = self.deck_track_paths[deck].as_deref().filter(|_| loaded);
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
            load_error: self.deck_last_load_error[deck].clone(),
            dvs: Some(self.dvs_deck_summary(deck)),
            mixer: Some(self.deck_mixer_status(deck)),
        }
    }

    fn deck_mixer_status(&self, deck: usize) -> DeckMixerStatus {
        let mode = self.params.isolator_mode();
        let bands = mode
            .control_bands()
            .iter()
            .map(|&band| BandStatus {
                name: mode.band_label(band).to_owned(),
                stored_db: finite_f32(self.params.get(ParamId::BAND_GAINS[deck][band])),
                playing_db: finite_f32(self.params.effective_band_db(deck, band)),
                killed: self.params.effective_band_killed(deck, band),
            })
            .collect();
        DeckMixerStatus {
            gain_db: finite_f32(self.params.get(ParamId::DECK_GAINS[deck])),
            volume_db: finite_f32(self.params.get(ParamId::DECK_FADERS[deck])),
            bands,
            headphone_cue: self.params.get_bool(ParamId::DECK_MONITOR_CUES[deck]),
            live: LiveInputStatus {
                riaa: self.live_riaa[deck],
                hpf_hz: finite_f32(self.live_hpf_hz[deck]),
                width_percent: finite_f32(self.live_width_pct[deck]),
                buffer_ms: finite_f32(self.live_buf_ms[deck]),
            },
        }
    }

    // ── library.reload ───────────────────────────────────────────────────────────────────

    /// While true, background results that edit the library are left queued so they cannot
    /// keep invalidating the pass in flight.
    pub(crate) fn ipc_reload_in_flight(&self) -> bool {
        self.ipc.flight.is_some()
    }

    fn dispatch_reload(&mut self) {
        if self.ipc.flight.is_some() || self.library_job_busy() {
            return;
        }
        self.ipc.waiting.retain(Caller::waiting);
        // Never queue a second large snapshot behind one that is being written, or write old paths
        // back while RELINK saves.
        if self.ipc.waiting.is_empty() || self.persistence.save.is_saving() || self.relink_saving()
        {
            return;
        }
        let token = self.ipc.next_token;
        self.ipc.next_token = token.wrapping_add(1);
        let version = self.persistence.revision;
        let job = LibraryJob::Reload {
            version,
            token,
            snapshot: self.library_snapshot(),
        };
        let callers = std::mem::take(&mut self.ipc.waiting);
        match self.persistence.send(job) {
            Ok(()) => {
                // This job saves everything pending.
                self.persistence.save.begin(version);
                self.ipc.flight = Some(Flight {
                    token,
                    revision: version,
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

    /// `library.reload` for the in-app assisted test, which has no connection to answer.
    pub(crate) fn reload_library_in_process(&mut self) -> Result<(), String> {
        if let Some(error) = &self.ipc.library_error {
            return Err(format!("The library is unavailable: {error}"));
        }
        let (reply, _) = mpsc::sync_channel(1);
        self.ipc.waiting.push(Caller {
            deadline: Instant::now() + Duration::from_secs(60),
            state: Arc::new(AtomicU8::new(QUEUED)),
            reply,
        });
        self.dispatch_reload();
        Ok(())
    }

    /// The worker died with a reload in flight.
    pub(crate) fn fail_ipc_reload(&mut self, reason: &str) {
        if let Some(flight) = self.ipc.flight.take() {
            for caller in flight.callers {
                caller.answer(Err(RpcError::internal(reason)));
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
                for caller in flight.callers {
                    caller.answer(Err(RpcError::internal(error.clone())));
                }
                return false;
            }
        };
        if flight.revision != self.persistence.revision {
            // Edited meanwhile: applying would lose the edit. Go again with the newer state.
            let newer = std::mem::replace(&mut self.ipc.waiting, flight.callers);
            self.ipc.waiting.extend(newer);
            return false;
        }
        self.apply_reloaded(*snapshot);
        if let Err(error) = self.persistence.send(LibraryJob::AdoptReload(token)) {
            self.status = Text::from(error);
        }
        let counts = ReloadResult {
            tracks: self.library.total_track_count(),
            crates: self.library.custom_crates.len(),
            smart_crates: self.library.smart_crates.len(),
        };
        self.status = say::MessageLibraryReloadedTracks {
            count: counts.tracks,
        }
        .say();
        for caller in flight.callers {
            caller.answer(Ok(Answer::Reply(Reply::Reload(counts))));
        }
        true
    }

    /// Swaps in the persisted state from disk and keeps everything that only lives at runtime.
    pub(crate) fn apply_reloaded(&mut self, snapshot: LibrarySnapshot) {
        let selected_row_path = self
            .library_selected_row
            .and_then(|row| self.library_path(row));
        let LibrarySnapshot {
            mut library,
            decks: [mut crate_a, mut crate_b],
            analysis,
        } = snapshot;
        library.played_tracks = std::mem::take(&mut self.library.played_tracks);
        library.missing_files = std::mem::take(&mut self.library.missing_files);
        library.expanded_nodes = std::mem::take(&mut self.library.expanded_nodes);
        carry_runtime(&mut self.crate_a, &mut crate_a);
        carry_runtime(&mut self.crate_b, &mut crate_b);
        self.library = library;
        self.crate_a = crate_a;
        self.crate_b = crate_b;
        self.analysis_cache = analysis;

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
        self.close_library_menu();

        for deck in 0..2 {
            if let Some(path) = self.deck_track_paths[deck].as_deref() {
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
        self.start_file_check();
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

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_core::audio::routing::AudioRoutingConfig;
    use slktr_ipc::protocol::{NoParams, REJECTED};

    #[test]
    fn audio_set_accepts_only_the_engine_rates() {
        let mut state = State::new();
        state.settings.audio_routing = AudioRoutingConfig::default();
        let mut changed = false;
        let refused = state
            .ipc_audio_set(
                AudioSetParams {
                    sample_rate: Some(96_000),
                    ..Default::default()
                },
                &mut changed,
            )
            .unwrap_err();
        assert_eq!(refused.code, INVALID_PARAMS);
        assert!(
            refused.message.contains("44100 or 48000"),
            "{}",
            refused.message
        );
        assert_eq!(state.settings.audio_routing.sample_rate, None);

        state
            .ipc_audio_set(
                AudioSetParams {
                    sample_rate: Some(44_100),
                    ..Default::default()
                },
                &mut changed,
            )
            .unwrap();
        assert_eq!(state.settings.audio_routing.sample_rate, Some(44_100));

        state
            .ipc_audio_set(
                AudioSetParams {
                    sample_rate: Some(48_000),
                    ..Default::default()
                },
                &mut changed,
            )
            .unwrap();
        assert_eq!(state.settings.audio_routing.sample_rate, Some(48_000));
    }

    #[test]
    fn only_an_applied_output_lets_a_skipped_asio_driver_load_again() {
        let dir = std::env::temp_dir().join(format!("slktr-asio-apply-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut state = State::new();
        state.settings.audio_routing = AudioRoutingConfig::default();
        let mut changed = false;

        let record = state.engine.skip_asio_for_test(&dir);
        let _ = state.ipc_audio_status();
        state.engine.settle_asio_start();
        state.engine.restore_output_if_needed(true);
        let booth = AudioSetParams {
            booth_gain_db: Some(-6.0),
            ..Default::default()
        };
        state.ipc_audio_set(booth, &mut changed).unwrap();
        let refused = AudioSetParams {
            sample_rate: Some(96_000),
            ..Default::default()
        };
        assert!(state.ipc_audio_set(refused, &mut changed).is_err());
        assert!(record.exists(), "none of these is a retry");

        // The window sends this for APPLY with nothing changed. The CLI and MCP use it too.
        let same = AudioSetParams {
            master_pair: Some("1/2".to_owned()),
            ..Default::default()
        };
        state.ipc_audio_set(same, &mut changed).unwrap();
        assert!(!record.exists(), "APPLY");

        state.engine.skip_asio_for_test(&dir);
        state.engine.switch_output_device(None);
        assert!(!record.exists(), "the OUT menu");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_commands_without_a_recording_report_idle_and_refuse_a_marker() {
        let mut state = State::new();
        let mut changed = false;
        let status = state
            .ipc_command(Command::RecordStatus(NoParams {}), &mut changed)
            .unwrap();
        let Reply::RecordStatus(status) = status else {
            panic!("{status:?}");
        };
        assert_eq!(status.state, RecordState::Idle);
        let marker = Command::RecordMarker(Default::default());
        let refused = state.ipc_command(marker, &mut changed).unwrap_err();
        assert_eq!(refused.code, REJECTED);
    }

    #[test]
    fn voice_fx_and_echo_time_mode_reach_the_params_and_refuse_out_of_range() {
        let mut state = State::new();
        let mut changed = false;
        for refused in [
            MicSetParams {
                pitch_st: Some(12.5),
                voice_filter: Some(0.5),
                ..Default::default()
            },
            MicSetParams {
                pitch_st: Some(3.0),
                voice_filter: Some(-0.1),
                ..Default::default()
            },
        ] {
            let error = state.ipc_mic_set(refused, &mut changed).unwrap_err();
            assert_eq!(error.code, INVALID_PARAMS);
        }
        assert_eq!(state.params.get(ParamId::MIC_PITCH_ST), 0.0);
        assert_eq!(state.params.get(ParamId::MIC_VOICE_FILTER), 0.0);

        let mic = MicSetParams {
            pitch_st: Some(-12.0),
            voice_filter: Some(1.0),
            ..Default::default()
        };
        let mic = state.ipc_mic_set(mic, &mut changed).unwrap();
        assert_eq!((mic.pitch_st, mic.voice_filter), (-12.0, 1.0));

        let fx = FxSetParams {
            echo_time_mode: Some(EchoTimeMode::Clean),
            ..Default::default()
        };
        let fx = state.ipc_fx_set(fx, &mut changed).unwrap();
        assert_eq!(fx.echo.echo_time_mode, EchoTimeMode::Clean);
        assert_eq!(state.params.get_choice(ParamId::ECHO_TIME_MODE), 1);
    }
}
