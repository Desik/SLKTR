//! Audio device control: hot-plug recovery and the `slktr-audio-control` thread.
//!
//! [`HotplugController`] decides what should be open. It is pure: callers feed it device lists,
//! stream errors and results, and carry out the [`ControlAction`] it returns. [`AudioControl`] does
//! that on its own thread, so no UI or IPC caller ever waits for a stream to open or close.
//!
//! The user's `wanted` routing changes only through [`HotplugController::set_wanted`]. Fallbacks
//! live in `active`, so a device that comes back is picked up again.
#![allow(dead_code)] // Used once the engine hands its streams to this thread.

use arc_swap::ArcSwap;
use slktr_core::audio::routing::{
    AudioRoutingConfig, ChannelPair, DeviceCapabilities, DeviceRef, HotplugState, InputAssignment,
    InputMode, OutputAssignment, StreamErrorKind,
};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::cpal_input::pair_available;

const COMMAND_SLOTS: usize = 32;
/// How often stream errors are collected.
const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// How often devices are listed while something is missing. Never while all is well: listing
/// probes every device.
const RESCAN_INTERVAL: Duration = Duration::from_secs(2);
/// Quiet time after which earlier failures no longer count against a device.
const SETTLE_TIME: Duration = Duration::from_secs(10);
/// Fatal errors in a row before a device that keeps opening and dying is left alone.
const MAX_STRIKES: u8 = 3;

/// One independently routed input or output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioEndpoint {
    Master,
    Cue,
    Booth,
    DeckA,
    DeckB,
    Mic,
}

impl AudioEndpoint {
    const COUNT: usize = 6;
    const INPUTS: [Self; 3] = [Self::DeckA, Self::DeckB, Self::Mic];

    /// The endpoint of a capture slot (`CAPTURE_DECK_A`, `CAPTURE_DECK_B` or `CAPTURE_MIC`).
    pub fn from_capture_slot(slot: usize) -> Option<Self> {
        Self::INPUTS.get(slot).copied()
    }
}

/// A set of endpoints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EndpointSet(u8);

impl EndpointSet {
    pub fn insert(&mut self, endpoint: AudioEndpoint) {
        self.0 |= 1 << endpoint as u8;
    }

    pub fn contains(self, endpoint: AudioEndpoint) -> bool {
        self.0 & (1 << endpoint as u8) != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// What the backend must bring the streams in line with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutingPlan {
    pub revision: u64,
    pub config: AudioRoutingConfig,
    /// Endpoints that do not run on their wanted device.
    pub missing: EndpointSet,
    /// Endpoints that must stay closed. A subset of `missing`.
    pub disabled: EndpointSet,
    /// Endpoints whose stream died and must be reopened even if their settings are unchanged.
    /// Every other unchanged endpoint must keep playing.
    pub restart: EndpointSet,
}

impl RoutingPlan {
    fn same_target(&self, other: &Self) -> bool {
        self.config == other.config
            && self.missing == other.missing
            && self.disabled == other.disabled
    }
}

/// The endpoint that refused to open, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyError {
    pub endpoint: AudioEndpoint,
    pub message: String,
}

/// What to do next.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum ControlAction {
    None,
    /// List the devices and call [`HotplugController::devices_changed`].
    RefreshDevices,
    /// Open the plan and call [`HotplugController::applied`].
    Apply(Box<RoutingPlan>),
}

/// How far an endpoint has been pushed off its wanted device by failures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Block {
    #[default]
    Free,
    /// The wanted device is present but does not work: use the fallback.
    Wanted,
    /// The fallback does not work either.
    Fallback,
}

/// Decides which devices to use as they come, go and fail.
pub struct HotplugController {
    wanted: AudioRoutingConfig,
    active: AudioRoutingConfig,
    state: HotplugState,
    devices: Vec<DeviceCapabilities>,
    generation: u64,
    revision: u64,
    pending: Option<RoutingPlan>,
    applied: Option<RoutingPlan>,
    restart: EndpointSet,
    blocked: [Block; AudioEndpoint::COUNT],
    strikes: [u8; AudioEndpoint::COUNT],
    /// No output could be opened at all.
    stuck: bool,
    xruns: u64,
    realtime_denied: bool,
    last_error: Option<String>,
}

impl HotplugController {
    /// Starts with nothing open. List the devices first.
    pub fn new(wanted: AudioRoutingConfig) -> Self {
        Self {
            active: wanted.clone(),
            wanted,
            state: HotplugState::Ready,
            devices: Vec::new(),
            generation: 0,
            revision: 0,
            pending: None,
            applied: None,
            restart: EndpointSet::default(),
            blocked: Default::default(),
            strikes: [0; AudioEndpoint::COUNT],
            stuck: false,
            xruns: 0,
            realtime_denied: false,
            last_error: None,
        }
    }

    /// What the user chose. Save this, never `active`.
    pub fn wanted(&self) -> &AudioRoutingConfig {
        &self.wanted
    }

    /// What was last opened.
    pub fn active(&self) -> &AudioRoutingConfig {
        &self.active
    }

    pub fn state(&self) -> HotplugState {
        self.state
    }

    /// Counts changes to the device list.
    pub fn device_generation(&self) -> u64 {
        self.generation
    }

    /// Whether the device list should be polled for a device to return.
    pub fn needs_rescan(&self) -> bool {
        self.state != HotplugState::Ready
    }

    /// Takes a new user choice, already checked with [`AudioRoutingConfig::validate`].
    pub fn set_wanted(&mut self, wanted: AudioRoutingConfig) -> ControlAction {
        self.wanted = wanted;
        self.retry_blocked();
        if self.generation == 0 {
            return ControlAction::RefreshDevices;
        }
        self.next_action()
    }

    /// Gives devices that failed to open another chance, for a user-requested rescan.
    pub fn retry_blocked(&mut self) {
        self.blocked = Default::default();
        self.strikes = [0; AudioEndpoint::COUNT];
    }

    /// Call after a quiet period, so failures hours apart never add up.
    pub fn settled(&mut self) {
        self.strikes = [0; AudioEndpoint::COUNT];
    }

    pub fn devices_changed(&mut self, mut devices: Vec<DeviceCapabilities>) -> ControlAction {
        devices.sort_by(|left, right| left.id.cmp(&right.id));
        if self.generation == 0 || devices != self.devices {
            self.devices = devices;
            self.generation += 1;
            self.retry_blocked();
        } else if self.stuck {
            // Nothing plays, so trying again costs nothing.
            self.retry_blocked();
        }
        self.next_action()
    }

    /// Takes `count` errors reported by an endpoint's stream. Only fatal ones change any routing.
    pub fn stream_error(
        &mut self,
        endpoint: AudioEndpoint,
        kind: StreamErrorKind,
        count: u64,
    ) -> ControlAction {
        match kind {
            StreamErrorKind::None => ControlAction::None,
            StreamErrorKind::Xrun => {
                self.xruns = self.xruns.saturating_add(count);
                ControlAction::None
            }
            StreamErrorKind::RealtimeDenied => {
                self.realtime_denied = true;
                ControlAction::None
            }
            StreamErrorKind::DeviceChanged => ControlAction::RefreshDevices,
            StreamErrorKind::DeviceNotAvailable
            | StreamErrorKind::StreamInvalidated
            | StreamErrorKind::Backend => {
                self.state = HotplugState::Lost;
                self.restart.insert(endpoint);
                self.last_error = Some(format!("{endpoint:?}: {}", fatal_message(kind)));
                let strikes = &mut self.strikes[endpoint as usize];
                *strikes = strikes.saturating_add(1);
                if *strikes >= MAX_STRIKES {
                    *strikes = 0;
                    self.block(endpoint);
                }
                ControlAction::RefreshDevices
            }
        }
    }

    /// Takes the result of a [`ControlAction::Apply`]. Results of older plans are ignored.
    pub fn applied(&mut self, revision: u64, result: Result<(), ApplyError>) -> ControlAction {
        let Some(plan) = self.pending.take_if(|plan| plan.revision == revision) else {
            return ControlAction::None;
        };
        match result {
            Ok(()) => {
                self.active = plan.config.clone();
                self.state = if plan.missing.is_empty() {
                    self.last_error = None;
                    HotplugState::Ready
                } else {
                    HotplugState::Fallback
                };
                self.applied = Some(plan);
                self.next_action()
            }
            Err(ApplyError { endpoint, message }) => {
                self.state = HotplugState::Lost;
                self.last_error = Some(format!("{endpoint:?}: {message}"));
                self.applied = None;
                self.restart = plan.restart;
                self.restart.insert(endpoint);
                if self.block(endpoint) {
                    self.next_action()
                } else {
                    // Even the plan without this endpoint failed: wait for the next rescan.
                    self.stuck = true;
                    ControlAction::None
                }
            }
        }
    }

    /// Moves an endpoint one step further from its wanted device. False if it is out of steps.
    fn block(&mut self, endpoint: AudioEndpoint) -> bool {
        let on_fallback = self
            .plan()
            .is_none_or(|plan| plan.missing.contains(endpoint));
        let blocked = &mut self.blocked[endpoint as usize];
        let next = if on_fallback {
            Block::Fallback
        } else {
            Block::Wanted
        };
        let moved = next > *blocked;
        *blocked = next.max(*blocked);
        moved
    }

    fn next_action(&mut self) -> ControlAction {
        if self.pending.is_some() {
            return ControlAction::None; // `applied` looks again.
        }
        let Some(mut plan) = self.plan() else {
            self.state = HotplugState::Lost;
            self.applied = None;
            self.stuck = true;
            return ControlAction::None;
        };
        self.stuck = false;
        if self.restart.is_empty()
            && self
                .applied
                .as_ref()
                .is_some_and(|applied| applied.same_target(&plan))
        {
            return ControlAction::None;
        }
        if self.state != HotplugState::Ready && plan.missing.is_empty() {
            self.state = HotplugState::Recovering;
        }
        self.revision += 1;
        plan.revision = self.revision;
        plan.restart = std::mem::take(&mut self.restart);
        self.pending = Some(plan.clone());
        ControlAction::Apply(Box::new(plan))
    }

    /// The best routing the current devices allow, or `None` without any usable output.
    fn plan(&self) -> Option<RoutingPlan> {
        let mut config = self.wanted.clone();
        let mut missing = EndpointSet::default();
        let mut disabled = EndpointSet::default();

        let main = match &self.wanted.master.device {
            Some(wanted) if self.is_free(AudioEndpoint::Master) => self.output(wanted),
            Some(_) => None,
            None => {
                let usable = self.is_free(AudioEndpoint::Master);
                usable.then(|| self.default_output()).flatten()
            }
        };
        let fell_back = main.is_none();
        let main = match main {
            Some(main) => main,
            None => {
                if self.wanted.master.device.is_none()
                    || self.blocked[AudioEndpoint::Master as usize] == Block::Fallback
                {
                    return None;
                }
                let main = self.default_output()?;
                missing.insert(AudioEndpoint::Master);
                let pair = self.wanted.master.pair;
                config.master = OutputAssignment {
                    device: None,
                    pair: if pair.fits(main.output_channels) {
                        pair
                    } else {
                        ChannelPair::CH_1_2
                    },
                };
                main
            }
        };

        // A cue or booth without its device stays silent: its sound must not come out of the main
        // speakers. The same goes for channels the stand-in main device lacks or needs itself.
        let mut taken = vec![config.master.pair];
        for (endpoint, bus) in [
            (AudioEndpoint::Cue, &mut config.cue),
            (AudioEndpoint::Booth, &mut config.booth),
        ] {
            let Some(assignment) = bus else { continue };
            let on_main = assignment
                .device
                .as_ref()
                .is_none_or(|device| device.matches(Some(&main.id), &main.name));
            let present = assignment
                .device
                .as_ref()
                .is_none_or(|device| self.output(device).is_some());
            let conflict = fell_back
                && on_main
                && (!assignment.pair.fits(main.output_channels)
                    || taken.iter().any(|pair| pair.overlaps(assignment.pair)));
            if !present || conflict || !self.is_free(endpoint) {
                *bus = None;
                missing.insert(endpoint);
                disabled.insert(endpoint);
            } else if on_main {
                taken.push(assignment.pair);
            }
        }

        let [deck_a, deck_b] = &mut config.decks;
        let inputs = [deck_a, deck_b, &mut config.mic];
        for (endpoint, assignment) in AudioEndpoint::INPUTS.into_iter().zip(inputs) {
            let present = assignment
                .device
                .as_ref()
                .is_none_or(|device| self.input(device).is_some());
            if present && self.is_free(endpoint) {
                continue;
            }
            missing.insert(endpoint);
            let blocked = self.blocked[endpoint as usize];
            let stand_in = self.default_input().filter(|_| {
                // Another device cannot stand in for a turntable.
                assignment.device.is_some()
                    && assignment.mode == InputMode::Live
                    && blocked < Block::Fallback
            });
            match stand_in {
                Some(device) => {
                    *assignment = InputAssignment {
                        device: None,
                        pair: if pair_available(assignment.pair, device.input_channels) {
                            assignment.pair
                        } else {
                            ChannelPair::CH_1_2
                        },
                        mode: assignment.mode,
                    };
                }
                None => disabled.insert(endpoint),
            }
        }

        Some(RoutingPlan {
            revision: 0,
            config,
            missing,
            disabled,
            restart: EndpointSet::default(),
        })
    }

    fn is_free(&self, endpoint: AudioEndpoint) -> bool {
        self.blocked[endpoint as usize] == Block::Free
    }

    fn output(&self, wanted: &DeviceRef) -> Option<&DeviceCapabilities> {
        self.outputs()
            .find(|device| wanted.matches(Some(&device.id), &device.name))
    }

    fn input(&self, wanted: &DeviceRef) -> Option<&DeviceCapabilities> {
        self.inputs()
            .find(|device| wanted.matches(Some(&device.id), &device.name))
    }

    fn default_output(&self) -> Option<&DeviceCapabilities> {
        self.outputs()
            .find(|device| device.default_output)
            .or_else(|| self.outputs().next())
    }

    fn default_input(&self) -> Option<&DeviceCapabilities> {
        self.inputs()
            .find(|device| device.default_input)
            .or_else(|| self.inputs().next())
    }

    fn outputs(&self) -> impl Iterator<Item = &DeviceCapabilities> {
        self.devices
            .iter()
            .filter(|device| device.output_channels > 0)
    }

    fn inputs(&self) -> impl Iterator<Item = &DeviceCapabilities> {
        self.devices
            .iter()
            .filter(|device| device.input_channels > 0)
    }

    fn snapshot(&self, completed: u64) -> AudioControlSnapshot {
        AudioControlSnapshot {
            completed,
            wanted: self.wanted.clone(),
            active: self.active.clone(),
            missing: self
                .applied
                .as_ref()
                .map_or(EndpointSet::default(), |plan| plan.missing),
            state: self.state,
            device_generation: self.generation,
            devices: self.devices.clone(),
            xruns: self.xruns,
            realtime_denied: self.realtime_denied,
            last_error: self.last_error.clone(),
        }
    }
}

fn fatal_message(kind: StreamErrorKind) -> &'static str {
    match kind {
        StreamErrorKind::DeviceNotAvailable => "the device was disconnected",
        StreamErrorKind::StreamInvalidated => "the device settings changed",
        _ => "the audio driver reported an error",
    }
}

/// Latest state of the control thread. Loading it never blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioControlSnapshot {
    /// Highest [`Ticket`] carried out.
    pub completed: u64,
    pub wanted: AudioRoutingConfig,
    pub active: AudioRoutingConfig,
    /// Endpoints that do not run on their wanted device.
    pub missing: EndpointSet,
    pub state: HotplugState,
    pub device_generation: u64,
    pub devices: Vec<DeviceCapabilities>,
    pub xruns: u64,
    pub realtime_denied: bool,
    pub last_error: Option<String>,
}

/// Opens and closes real streams for the control thread.
pub trait AudioBackend: Send + 'static {
    fn devices(&mut self) -> Vec<DeviceCapabilities>;

    /// Brings the streams in line with `plan`, touching only endpoints that changed or are in
    /// [`RoutingPlan::restart`].
    fn apply(&mut self, plan: &RoutingPlan) -> Result<(), ApplyError>;

    /// Reports stream errors since the last call as `(endpoint, kind, count)`.
    fn poll_errors(&mut self, report: &mut dyn FnMut(AudioEndpoint, StreamErrorKind, u64));
}

/// Identifies a submitted command. It is done once [`AudioControlSnapshot::completed`] reaches it.
pub type Ticket = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubmitError {
    /// The routing itself is not possible, for example two buses on one channel pair.
    Invalid(String),
    /// Too many commands are waiting.
    Busy,
    /// The control thread ended.
    Stopped,
}

enum ControlCommand {
    SetWanted(Box<AudioRoutingConfig>),
    Rescan,
}

/// Handle to the `slktr-audio-control` thread. Dropping it ends the thread without waiting for it.
pub struct AudioControl {
    /// The last ticket is counted under the same lock as the send, so tickets finish in order.
    /// Held only for a `try_send`; no audio callback comes near it.
    commands: Mutex<(SyncSender<(Ticket, ControlCommand)>, Ticket)>,
    snapshot: Arc<ArcSwap<AudioControlSnapshot>>,
}

impl AudioControl {
    /// Starts the thread, which lists the devices and opens `wanted`.
    pub fn spawn(backend: impl AudioBackend, wanted: AudioRoutingConfig) -> std::io::Result<Self> {
        let controller = HotplugController::new(wanted);
        let snapshot = Arc::new(ArcSwap::from_pointee(controller.snapshot(0)));
        let (sender, receiver) = mpsc::sync_channel(COMMAND_SLOTS);
        let published = snapshot.clone();
        std::thread::Builder::new()
            .name("slktr-audio-control".into())
            .spawn(move || run(backend, controller, &receiver, &published))?;
        Ok(Self {
            commands: Mutex::new((sender, 0)),
            snapshot,
        })
    }

    /// Submits a new user routing and returns at once.
    pub fn set_wanted(&self, wanted: AudioRoutingConfig) -> Result<Ticket, SubmitError> {
        wanted.validate().map_err(SubmitError::Invalid)?;
        self.submit(ControlCommand::SetWanted(Box::new(wanted)))
    }

    /// Asks for a fresh device list, retries devices that failed, and returns at once.
    pub fn rescan(&self) -> Result<Ticket, SubmitError> {
        self.submit(ControlCommand::Rescan)
    }

    pub fn snapshot(&self) -> Arc<AudioControlSnapshot> {
        self.snapshot.load_full()
    }

    fn submit(&self, command: ControlCommand) -> Result<Ticket, SubmitError> {
        let mut commands = self
            .commands
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (sender, last_ticket) = &mut *commands;
        let ticket = *last_ticket + 1;
        sender
            .try_send((ticket, command))
            .map_err(|error| match error {
                TrySendError::Full(_) => SubmitError::Busy,
                TrySendError::Disconnected(_) => SubmitError::Stopped,
            })?;
        *last_ticket = ticket;
        Ok(ticket)
    }
}

fn run(
    mut backend: impl AudioBackend,
    mut controller: HotplugController,
    commands: &Receiver<(Ticket, ControlCommand)>,
    published: &ArcSwap<AudioControlSnapshot>,
) {
    let mut completed = 0;
    let mut last_scan = Instant::now();
    let mut last_fatal = None;
    let mut errors = Vec::new();
    execute(
        &mut backend,
        &mut controller,
        ControlAction::RefreshDevices,
        &mut last_scan,
    );
    loop {
        let snapshot = controller.snapshot(completed);
        if **published.load() != snapshot {
            published.store(Arc::new(snapshot));
        }

        match commands.recv_timeout(POLL_INTERVAL) {
            Ok((ticket, command)) => {
                let action = match command {
                    ControlCommand::SetWanted(wanted) => controller.set_wanted(*wanted),
                    ControlCommand::Rescan => {
                        controller.retry_blocked();
                        ControlAction::RefreshDevices
                    }
                };
                execute(&mut backend, &mut controller, action, &mut last_scan);
                completed = ticket;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }

        backend.poll_errors(&mut |endpoint, kind, count| errors.push((endpoint, kind, count)));
        // One device can fail for several endpoints at once; one device list answers them all.
        let mut refresh = false;
        for (endpoint, kind, count) in errors.drain(..) {
            if kind.is_fatal() {
                last_fatal = Some(Instant::now());
            }
            refresh |= controller.stream_error(endpoint, kind, count) != ControlAction::None;
        }
        if last_fatal.is_some_and(|at| at.elapsed() >= SETTLE_TIME) {
            last_fatal = None;
            controller.settled();
        }
        if refresh || (controller.needs_rescan() && last_scan.elapsed() >= RESCAN_INTERVAL) {
            execute(
                &mut backend,
                &mut controller,
                ControlAction::RefreshDevices,
                &mut last_scan,
            );
        }
    }
}

/// Carries out an action and whatever follows from it. Ends because every failed plan blocks one
/// more endpoint.
fn execute(
    backend: &mut impl AudioBackend,
    controller: &mut HotplugController,
    mut action: ControlAction,
    last_scan: &mut Instant,
) {
    loop {
        action = match action {
            ControlAction::None => return,
            ControlAction::RefreshDevices => {
                let devices = backend.devices();
                *last_scan = Instant::now();
                controller.devices_changed(devices)
            }
            ControlAction::Apply(plan) => {
                let result = backend.apply(&plan);
                controller.applied(plan.revision, result)
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, inputs: u16, outputs: u16, default: bool) -> DeviceCapabilities {
        DeviceCapabilities {
            id: id.into(),
            name: id.into(),
            host: "test".into(),
            input_channels: inputs,
            output_channels: outputs,
            default_input: default && inputs > 0,
            default_output: default && outputs > 0,
            sample_rates: vec![48_000],
            buffer_frames_min: None,
            buffer_frames_max: None,
        }
    }

    fn laptop() -> DeviceCapabilities {
        device("laptop", 1, 2, true)
    }

    fn interface() -> DeviceCapabilities {
        device("interface", 6, 6, false)
    }

    /// Everything on one interface: cue on 3/4, booth on 5/6, Deck A LIVE, Deck B DVS.
    fn club() -> AudioRoutingConfig {
        let device = Some(DeviceRef::with_id("interface", "interface"));
        let output = |first| OutputAssignment {
            device: None,
            pair: ChannelPair::new(first),
        };
        let input = |first, mode| InputAssignment {
            device: device.clone(),
            pair: ChannelPair::new(first),
            mode,
        };
        AudioRoutingConfig {
            master: OutputAssignment {
                device: device.clone(),
                pair: ChannelPair::CH_1_2,
            },
            cue: Some(output(2)),
            booth: Some(output(4)),
            decks: [input(2, InputMode::Live), input(0, InputMode::Dvs)],
            ..AudioRoutingConfig::default()
        }
    }

    fn expect_plan(action: ControlAction) -> RoutingPlan {
        match action {
            ControlAction::Apply(plan) => *plan,
            other => panic!("expected a plan, got {other:?}"),
        }
    }

    fn running() -> HotplugController {
        let mut controller = HotplugController::new(club());
        let plan = expect_plan(controller.devices_changed(vec![laptop(), interface()]));
        assert_eq!(plan.config, club());
        assert_eq!(
            controller.applied(plan.revision, Ok(())),
            ControlAction::None
        );
        assert_eq!(controller.state(), HotplugState::Ready);
        controller
    }

    #[test]
    fn routing_survives_recoverable_errors_unplug_and_replug() {
        // Recoverable errors never touch the routing.
        {
            let mut controller = running();
            let deck = AudioEndpoint::DeckB;
            assert_eq!(
                controller.stream_error(deck, StreamErrorKind::Xrun, 3),
                ControlAction::None
            );
            assert_eq!(
                controller.stream_error(deck, StreamErrorKind::RealtimeDenied, 1),
                ControlAction::None
            );
            assert_eq!(
                controller.stream_error(deck, StreamErrorKind::DeviceChanged, 1),
                ControlAction::RefreshDevices
            );
            // The list comes back in another order, with a new device nobody asked for.
            let devices = vec![device("usb", 2, 2, false), interface(), laptop()];
            assert_eq!(controller.devices_changed(devices), ControlAction::None);
            let snapshot = controller.snapshot(0);
            assert_eq!(snapshot.state, HotplugState::Ready);
            assert_eq!((snapshot.xruns, snapshot.realtime_denied), (3, true));
            assert_eq!(snapshot.device_generation, 2);
        }

        // Unplugging falls back and replugging restores the wanted routing.
        {
            let mut controller = running();
            let lost = controller.stream_error(
                AudioEndpoint::Master,
                StreamErrorKind::DeviceNotAvailable,
                1,
            );
            assert_eq!(lost, ControlAction::RefreshDevices);
            assert_eq!(controller.state(), HotplugState::Lost);

            let plan = expect_plan(controller.devices_changed(vec![laptop()]));
            assert_eq!(plan.config.master, OutputAssignment::default());
            // Cue and booth never land on the laptop speakers.
            assert_eq!((&plan.config.cue, &plan.config.booth), (&None, &None));
            // LIVE falls back to the laptop's mono input; a turntable does not.
            assert_eq!(plan.config.decks[0], InputAssignment::default());
            assert_eq!(plan.config.decks[1], club().decks[1]);
            assert!(!plan.disabled.contains(AudioEndpoint::DeckA));
            assert!(plan.disabled.contains(AudioEndpoint::DeckB));
            assert!(!plan.missing.contains(AudioEndpoint::Mic));
            assert!(plan.restart.contains(AudioEndpoint::Master));
            assert_eq!(
                controller.applied(plan.revision, Ok(())),
                ControlAction::None
            );
            assert_eq!(controller.state(), HotplugState::Fallback);
            assert_eq!(controller.active(), &plan.config);
            assert_eq!(controller.wanted(), &club(), "the user's choice stands");

            // An unchanged list leaves the fallback playing.
            assert_eq!(
                controller.devices_changed(vec![laptop()]),
                ControlAction::None
            );
            let generation = controller.device_generation();
            let plan = expect_plan(controller.devices_changed(vec![interface(), laptop()]));
            assert_eq!(controller.state(), HotplugState::Recovering);
            assert_eq!(controller.device_generation(), generation + 1);
            assert_eq!(plan.config, club());
            assert_eq!(
                controller.applied(plan.revision, Ok(())),
                ControlAction::None
            );
            assert_eq!(controller.state(), HotplugState::Ready);
            assert_eq!(controller.active(), &club());
        }
    }

    #[test]
    fn failing_devices_stop_being_reopened() {
        // A device that will not open is left alone until devices change.
        {
            let mut controller = running();
            let _ = controller.stream_error(
                AudioEndpoint::Master,
                StreamErrorKind::StreamInvalidated,
                1,
            );
            // Still listed, so it is tried first, and refuses.
            let devices = vec![laptop(), interface()];
            let refuse = |endpoint| {
                Err(ApplyError {
                    endpoint,
                    message: "in use".into(),
                })
            };
            let wanted = expect_plan(controller.devices_changed(devices.clone()));
            assert_eq!(controller.state(), HotplugState::Recovering);
            let fallback =
                expect_plan(controller.applied(wanted.revision, refuse(AudioEndpoint::Master)));
            assert!(fallback.missing.contains(AudioEndpoint::Master));
            // The late result of an old plan changes nothing.
            assert_eq!(
                controller.applied(wanted.revision, Ok(())),
                ControlAction::None
            );
            assert_eq!(
                controller.applied(fallback.revision, Ok(())),
                ControlAction::None
            );
            assert_eq!(controller.state(), HotplugState::Fallback);
            assert_eq!(
                controller.devices_changed(devices.clone()),
                ControlAction::None,
                "retrying would interrupt the fallback"
            );

            // With no output left at all, every rescan tries again.
            let _ = controller.stream_error(AudioEndpoint::Master, StreamErrorKind::Backend, 1);
            let plan = expect_plan(controller.devices_changed(devices.clone()));
            assert_eq!(
                controller.applied(plan.revision, refuse(AudioEndpoint::Master)),
                ControlAction::None
            );
            assert_eq!(controller.state(), HotplugState::Lost);
            let plan = expect_plan(controller.devices_changed(devices));
            assert_eq!(plan.config, club());
            assert_eq!(
                controller.applied(plan.revision, Ok(())),
                ControlAction::None
            );
            assert_eq!(controller.state(), HotplugState::Ready);
        }

        // A stream that keeps dying stops being reopened.
        {
            let mut controller = running();
            let devices = vec![laptop(), interface()];
            for round in 1..=MAX_STRIKES {
                let _ = controller.stream_error(
                    AudioEndpoint::DeckB,
                    StreamErrorKind::StreamInvalidated,
                    1,
                );
                let plan = expect_plan(controller.devices_changed(devices.clone()));
                assert_eq!(plan.config.master, club().master, "master keeps playing");
                assert!(!plan.restart.contains(AudioEndpoint::Master));
                assert_eq!(
                    plan.disabled.contains(AudioEndpoint::DeckB),
                    round == MAX_STRIKES
                );
                let _ = controller.applied(plan.revision, Ok(()));
            }
            assert_eq!(controller.state(), HotplugState::Fallback);
            controller.retry_blocked();
            let plan = expect_plan(controller.devices_changed(devices));
            assert!(plan.missing.is_empty());
        }
    }

    struct SlowBackend {
        gate: Receiver<()>,
    }

    impl AudioBackend for SlowBackend {
        fn devices(&mut self) -> Vec<DeviceCapabilities> {
            vec![laptop(), interface()]
        }

        fn apply(&mut self, _plan: &RoutingPlan) -> Result<(), ApplyError> {
            let _ = self.gate.recv();
            Ok(())
        }

        fn poll_errors(&mut self, _report: &mut dyn FnMut(AudioEndpoint, StreamErrorKind, u64)) {}
    }

    #[test]
    fn callers_never_wait_for_a_stream_to_open() {
        let (open_gate, gate) = mpsc::channel();
        let control =
            AudioControl::spawn(SlowBackend { gate }, AudioRoutingConfig::default()).unwrap();
        // The first open hangs until the gate opens, yet submitting and reading go on.
        let mut colliding = club();
        colliding.cue = Some(OutputAssignment::default());
        assert!(matches!(
            control.set_wanted(colliding),
            Err(SubmitError::Invalid(_))
        ));
        let ticket = control.set_wanted(club()).unwrap();
        assert!(control.snapshot().completed < ticket);
        while control.rescan().is_ok() {}
        assert_eq!(control.rescan(), Err(SubmitError::Busy));

        drop(open_gate);
        let deadline = Instant::now() + Duration::from_secs(10);
        while control.snapshot().completed < ticket {
            assert!(Instant::now() < deadline, "the command never finished");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(control.snapshot().active, club());
        assert_eq!(control.snapshot().state, HotplugState::Ready);
    }
}
