//! MIDI input: a background port connection feeding a bounded lock-free event queue.
//!
//! The mapping table lives on the UI/state side, so the MIDI thread never touches audio or UI
//! state directly. The built-in profile follows the Akai MIDI Mix.

pub mod feedback;
pub mod mapping;
pub mod output;
pub mod presets;

use midir::{Ignore, MidiIO, MidiInput};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const QUEUE_CAPACITY: usize = 512;
/// How often the background scan lists the ports again.
const SCAN_INTERVAL: Duration = Duration::from_secs(2);
/// Automatic selection prefers these controllers, in this order. Lower case.
const PREFERRED_PORTS: [&str; 4] = ["midimix", "midi mix", "akai", "reloop"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiEvent {
    Control {
        channel: u8,
        controller: u8,
        value: u8,
    },
    Note {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    /// `value` is 0..=16383 and rests at 8192.
    PitchBend {
        channel: u8,
        value: u16,
    },
}

impl MidiEvent {
    pub fn channel(self) -> u8 {
        match self {
            Self::Control { channel, .. }
            | Self::Note { channel, .. }
            | Self::PitchBend { channel, .. } => channel,
        }
    }
}

fn parse_message(message: &[u8]) -> Option<MidiEvent> {
    let status = *message.first()?;
    if message.len() < 3 {
        return None;
    }
    let channel = (status & 0x0f) + 1;
    match status & 0xF0 {
        0xB0 => Some(MidiEvent::Control {
            channel,
            controller: message[1],
            value: message[2],
        }),
        0x90 => Some(MidiEvent::Note {
            channel,
            note: message[1],
            velocity: message[2],
        }),
        0x80 => Some(MidiEvent::Note {
            channel,
            note: message[1],
            velocity: 0,
        }),
        0xE0 => Some(MidiEvent::PitchBend {
            channel,
            value: (u16::from(message[2]) << 7) | u16::from(message[1]),
        }),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssembledEvent {
    Raw(MidiEvent),
    /// A 14-bit control, named by its MSB controller (0..=31). `value` is 0..=16383.
    Control14 {
        channel: u8,
        controller: u8,
        value: u16,
    },
}

/// Joins the two halves of 14-bit controls: CC 0..=31 carries the MSB and CC 32..=63 the LSB.
///
/// Only the caller knows which controls are 14-bit, because many controllers use CC 32..=63 for
/// unrelated 7-bit controls. Everything else passes through unchanged.
#[derive(Clone, Debug, Default)]
pub struct Cc14Assembler {
    msb: [[Option<u8>; 32]; 16],
    lsb: [[Option<u8>; 32]; 16],
}

impl Cc14Assembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// `is_14bit` receives the channel (1..=16) and the MSB controller (0..=31). Each half gives a
    /// value at once, using the last known other half, or 0.
    pub fn process(
        &mut self,
        event: MidiEvent,
        is_14bit: impl Fn(u8, u8) -> bool,
    ) -> AssembledEvent {
        let MidiEvent::Control {
            channel,
            controller,
            value,
        } = event
        else {
            return AssembledEvent::Raw(event);
        };
        let msb_controller = controller & 0x1F;
        if controller >= 64 || !is_14bit(channel, msb_controller) {
            return AssembledEvent::Raw(event);
        }
        let ch = usize::from(channel.saturating_sub(1)).min(15);
        let cc = usize::from(msb_controller);
        let half = if controller < 32 {
            &mut self.msb
        } else {
            &mut self.lsb
        };
        half[ch][cc] = Some(value & 0x7F);
        let msb = u16::from(self.msb[ch][cc].unwrap_or(0));
        let lsb = u16::from(self.lsb[ch][cc].unwrap_or(0));
        AssembledEvent::Control14 {
            channel,
            controller: msb_controller,
            value: (msb << 7) | lsb,
        }
    }

    /// Forgets every stored half. Call it when the controller or the mapping changes.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Port names in the order of `ports`.
fn port_names<T: MidiIO>(io: &T, ports: &[T::Port]) -> Vec<String> {
    ports
        .iter()
        .map(|port| {
            io.port_name(port)
                .unwrap_or_else(|_| "Unnamed MIDI port".to_owned())
        })
        .collect()
}

/// The index of the port to open. A wanted port matches by its exact name, then by any part of it
/// in any case; no other port replaces it. Without one, a preferred controller wins, then the
/// first port whose name contains nothing from `skip` (lower case).
fn pick_port(names: &[String], wanted: Option<&str>, skip: &[&str]) -> Option<usize> {
    let lower: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
    if let Some(wanted) = wanted {
        let part = wanted.to_lowercase();
        return names
            .iter()
            .position(|name| name == wanted)
            .or_else(|| lower.iter().position(|name| name.contains(&part)));
    }
    PREFERRED_PORTS
        .iter()
        .find_map(|preferred| lower.iter().position(|name| name.contains(preferred)))
        .or_else(|| {
            lower
                .iter()
                .position(|name| !skip.iter().any(|skipped| name.contains(skipped)))
        })
}

/// One piece of port work on a short-lived thread, so a slow driver cannot stall the caller.
struct Background<T>(Option<mpsc::Receiver<T>>);

impl<T: Send + 'static> Background<T> {
    fn start(&mut self, work: impl FnOnce() -> T + Send + 'static) {
        let (send, receive) = mpsc::channel();
        self.0 = std::thread::Builder::new()
            .name("slktr-midi-scan".into())
            .spawn(move || {
                // A cancelled job drops its result, and any port it opened, on this thread.
                let _ = send.send(work());
            })
            .is_ok()
            .then_some(receive);
    }

    /// The result, once. Never waits.
    fn poll(&mut self) -> Option<T> {
        let result = self.0.as_ref()?.try_recv();
        if !matches!(result, Err(mpsc::TryRecvError::Empty)) {
            self.0 = None;
        }
        result.ok()
    }

    fn busy(&self) -> bool {
        self.0.is_some()
    }
}

type ListPorts = fn() -> Result<Vec<String>, String>;

/// The hot-plug work of one hub. `Opened` is what opening a port gives back.
struct PortScan<Opened> {
    /// `None` where the hub must never look for ports by itself.
    list: Option<ListPorts>,
    listing: Background<Result<Vec<String>, String>>,
    opening: Background<Result<(Opened, String), String>>,
    started: Instant,
    /// Port names from the latest scan or connection attempt.
    available: Vec<String>,
}

impl<Opened: Send + 'static> PortScan<Opened> {
    fn new(list: Option<ListPorts>) -> Self {
        Self {
            list,
            listing: Background(None),
            opening: Background(None),
            started: Instant::now(),
            available: Vec::new(),
        }
    }

    /// Forgets work in progress, because the caller is about to choose a port itself.
    fn cancel(&mut self) {
        self.listing = Background(None);
        self.opening = Background(None);
        self.started = Instant::now();
    }

    fn list_when_due(&mut self) {
        if let Some(list) = self.list
            && !self.listing.busy()
            && self.started.elapsed() >= SCAN_INTERVAL
        {
            self.started = Instant::now();
            self.listing.start(list);
        }
    }
}

/// What a port list means for the current connection.
#[derive(Debug, PartialEq, Eq)]
struct PortPlan {
    /// The active port has gone.
    close: bool,
    /// The index of the port to open now.
    open: Option<usize>,
}

/// An active port is kept for as long as it is listed. Otherwise [`pick_port`] decides.
fn plan_ports(
    names: &[String],
    active: Option<&str>,
    wanted: Option<&str>,
    skip: &[&str],
) -> PortPlan {
    if active.is_some_and(|active| names.iter().any(|name| name == active)) {
        return PortPlan {
            close: false,
            open: None,
        };
    }
    PortPlan {
        close: active.is_some(),
        open: pick_port(names, wanted, skip),
    }
}

/// Closes a port that has gone on its own thread: its driver can be slow to let go.
fn drop_in_background(value: impl Send + 'static) {
    // If no thread starts, the closure and the value are dropped here instead.
    let _ = std::thread::Builder::new()
        .name("slktr-midi-close".into())
        .spawn(move || drop(value));
}

struct OpenedInput {
    /// Held only to keep the port open.
    connection: Box<dyn Send>,
    events: Consumer<MidiEvent>,
}

fn event_queue(dropped: Arc<AtomicU64>) -> (EventSink, Consumer<MidiEvent>) {
    let (queue, events) = RingBuffer::new(QUEUE_CAPACITY);
    (EventSink { queue, dropped }, events)
}

fn list_inputs() -> Result<Vec<String>, String> {
    MidiInput::new("SLKTR health")
        .map(|input| port_names(&input, &input.ports()))
        .map_err(|error| format!("MIDI unavailable: {error}"))
}

fn missing_input(wanted: Option<&str>) -> String {
    match wanted {
        Some(wanted) => format!("MIDI input not found: {wanted}"),
        None => "No MIDI input found".into(),
    }
}

/// Lists the input ports and opens the wanted one. Returns the list too.
fn open_input(
    wanted: Option<&str>,
    dropped: Arc<AtomicU64>,
) -> (Vec<String>, Result<(OpenedInput, String), String>) {
    let mut input = match MidiInput::new("SLKTR") {
        Ok(input) => input,
        Err(error) => return (Vec::new(), Err(format!("MIDI unavailable: {error}"))),
    };
    input.ignore(Ignore::None);
    let ports = input.ports();
    let names = port_names(&input, &ports);
    let Some(index) = pick_port(&names, wanted, &[]) else {
        return (names, Err(missing_input(wanted)));
    };
    let (mut sink, events) = event_queue(dropped);
    let opened = input
        .connect(
            &ports[index],
            "slktr-in",
            move |_timestamp, message, _| sink.receive(message),
            (),
        )
        .map(|connection| {
            let opened = OpenedInput {
                connection: Box::new(connection),
                events,
            };
            (opened, names[index].clone())
        })
        .map_err(|error| format!("MIDI connect failed: {error}"));
    (names, opened)
}

/// The driver callback's end of the queue. It never locks, blocks or allocates.
struct EventSink {
    queue: Producer<MidiEvent>,
    dropped: Arc<AtomicU64>,
}

impl EventSink {
    fn receive(&mut self, message: &[u8]) {
        if let Some(event) = parse_message(message)
            && self.queue.push(event).is_err()
        {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub struct MidiHub {
    /// The open connection's queue.
    events: Option<Consumer<MidiEvent>>,
    /// Total for the life of the hub, across reconnects.
    dropped: Arc<AtomicU64>,
    connection: Option<Box<dyn Send>>,
    wanted: Option<String>,
    port: Option<String>,
    status: String,
    scan: PortScan<OpenedInput>,
    /// Set when an open connection goes away, until taken.
    connection_lost: bool,
}

impl MidiHub {
    pub fn new() -> Self {
        let mut hub = Self::unconnected();
        hub.scan.list = Some(list_inputs);
        hub.connect();
        hub
    }

    fn unconnected() -> Self {
        Self {
            events: None,
            dropped: Arc::default(),
            connection: None,
            wanted: None,
            port: None,
            status: "No MIDI input".into(),
            scan: PortScan::new(None),
            connection_lost: false,
        }
    }

    /// Closes an open connection and drops what it still had queued: a press from it would never
    /// be followed by its release.
    fn disconnect(&mut self) -> Option<Box<dyn Send>> {
        let connection = self.connection.take();
        self.connection_lost |= connection.is_some();
        self.events = None;
        self.port = None;
        connection
    }

    /// True once after an open connection was closed, by unplugging, a rescan or a port change.
    /// Anything the controller was holding must be released.
    pub fn take_connection_lost(&mut self) -> bool {
        std::mem::take(&mut self.connection_lost)
    }

    fn install(&mut self, opened: OpenedInput, name: String) {
        self.connection = Some(opened.connection);
        self.events = Some(opened.events);
        self.status = format!("MIDI: {name}");
        self.port = Some(name);
    }

    /// Opens the wanted port now, on this thread. Only for launch and the user's own requests.
    fn connect(&mut self) {
        self.scan.cancel();
        drop(self.disconnect());
        let (names, opened) = open_input(self.wanted.as_deref(), self.dropped.clone());
        self.scan.available = names;
        match opened {
            Ok((opened, name)) => self.install(opened, name),
            Err(status) => self.status = status,
        }
    }

    pub fn rescan(&mut self) {
        self.connect();
    }

    pub fn list_input_ports() -> Vec<String> {
        list_inputs().unwrap_or_default()
    }

    /// Selects a port by name, or automatically for `None`. A missing port is opened by
    /// [`poll_health`](Self::poll_health) when it appears.
    pub fn select_port(&mut self, wanted: Option<&str>) {
        let wanted = wanted.map(str::trim).filter(|name| !name.is_empty());
        let unchanged = self.wanted.as_deref() == wanted;
        self.wanted = wanted.map(str::to_owned);
        if !(unchanged && self.connection.is_some()) {
            self.connect();
        }
    }

    pub fn wanted_port(&self) -> Option<&str> {
        self.wanted.as_deref()
    }

    /// The port that is open now.
    pub fn active_port(&self) -> Option<&str> {
        self.port.as_deref()
    }

    /// Input port names from the latest scan. Never touches the driver.
    pub fn available_ports(&self) -> &[String] {
        &self.scan.available
    }

    /// True while a chosen port is not open.
    pub fn is_waiting(&self) -> bool {
        self.wanted.is_some() && self.port.is_none()
    }

    /// Hot-plug check that never waits: ports are listed and opened on background threads. True
    /// when the connection, the status or the port list changed.
    pub fn poll_health(&mut self) -> bool {
        if let Some(opened) = self.scan.opening.poll() {
            return match opened {
                Ok((opened, name)) => {
                    self.install(opened, name);
                    true
                }
                Err(status) => self.set_status(status),
            };
        }
        if self.scan.opening.busy() {
            return false;
        }
        let changed = match self.scan.listing.poll() {
            Some(Ok(names)) => {
                let (changed, open) = self.apply_scan(names);
                if let Some(name) = open {
                    let dropped = self.dropped.clone();
                    self.scan
                        .opening
                        .start(move || open_input(Some(&name), dropped).1);
                }
                changed
            }
            Some(Err(status)) => self.set_status(status),
            None => false,
        };
        self.scan.list_when_due();
        changed
    }

    /// Acts on a new port list. Returns whether anything changed, and the port to open.
    fn apply_scan(&mut self, names: Vec<String>) -> (bool, Option<String>) {
        let plan = plan_ports(&names, self.port.as_deref(), self.wanted.as_deref(), &[]);
        let mut changed = plan.close || names != self.scan.available;
        self.scan.available = names;
        if plan.close
            && let Some(connection) = self.disconnect()
        {
            drop_in_background(connection);
        }
        let open = plan.open.map(|index| self.scan.available[index].clone());
        if self.port.is_none() && (open.is_none() || plan.close) {
            changed |= self.set_status(missing_input(self.wanted.as_deref()));
        }
        (changed, open)
    }

    /// True when the status changed.
    fn set_status(&mut self, status: String) -> bool {
        let changed = status != self.status;
        self.status = status;
        changed
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn port(&self) -> Option<&str> {
        self.port.as_deref()
    }

    /// Events lost because the queue was full.
    pub fn dropped_events(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Replaces `batch` with the queued events, oldest first. One call takes at most one queue's
    /// worth, so a busy controller cannot hold the caller here.
    pub fn drain_into(&mut self, batch: &mut Vec<MidiEvent>) {
        batch.clear();
        if let Some(events) = &mut self.events {
            batch.extend(std::iter::from_fn(|| events.pop().ok()).take(QUEUE_CAPACITY));
        }
    }
}

impl Default for MidiHub {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_parse_and_14bit_pairs_assemble() {
        {
            // Parse message decodes controls notes releases and pitch bend.
            let note = |velocity| MidiEvent::Note {
                channel: 1,
                note: 13,
                velocity,
            };
            let bend = |value| MidiEvent::PitchBend { channel: 4, value };
            for (message, expected) in [
                ([0xB0, 19, 127], cc(1, 19, 127)),
                ([0x90, 13, 100], note(100)),
                // Both ways of sending a release.
                ([0x80, 13, 0], note(0)),
                ([0x90, 13, 0], note(0)),
                ([0xE3, 0, 0], bend(0)),
                ([0xE3, 0, 64], bend(8_192)),
                ([0xE3, 127, 127], bend(16_383)),
                ([0xE3, 5, 1], bend(133)),
            ] {
                assert_eq!(parse_message(&message), Some(expected), "{message:?}");
            }
        }
        {
            // Assembler joins 14bit pairs on their own channel.
            let mut assembler = Cc14Assembler::new();
            let is_14bit = |_: u8, controller: u8| controller == 9;
            let joined = |channel, value| AssembledEvent::Control14 {
                channel,
                controller: 9,
                value,
            };
            let mut process = |event| assembler.process(event, is_14bit);
            assert_eq!(process(cc(1, 9, 127)), joined(1, 127 << 7));
            assert_eq!(process(cc(1, 41, 127)), joined(1, 16383));
            assert_eq!(process(cc(1, 9, 64)), joined(1, (64 << 7) | 127));
            assert_eq!(process(cc(2, 41, 3)), joined(2, 3), "LSB can come first");

            assembler.reset();
            assert_eq!(
                assembler.process(cc(1, 41, 1), is_14bit),
                joined(1, 1),
                "reset forgets the MSB"
            );
        }
        {
            // Phase 0 audit defect 9: moving CC 19 used to silence CC 51 until the port reconnected.
            let mut assembler = Cc14Assembler::new();
            for low in [16, 19, 20, 24, 27, 28, 30] {
                for controller in [low, low + 32, low + 32] {
                    let event = cc(1, controller, 100);
                    assert_eq!(
                        assembler.process(event, |_, controller| controller == 9),
                        AssembledEvent::Raw(event)
                    );
                }
            }
        }
    }

    fn cc(channel: u8, controller: u8, value: u8) -> MidiEvent {
        MidiEvent::Control {
            channel,
            controller,
            value,
        }
    }

    #[test]
    fn a_full_input_queue_counts_drops_and_keeps_the_oldest_events() {
        let mut hub = MidiHub::unconnected();
        let (mut sink, events) = event_queue(hub.dropped.clone());
        hub.events = Some(events);
        for index in 0..QUEUE_CAPACITY + 7 {
            sink.receive(&[0xB0, 1, (index % 128) as u8]);
        }
        assert_eq!(hub.dropped_events(), 7);

        let mut batch = Vec::new();
        hub.drain_into(&mut batch);
        assert_eq!(batch.len(), QUEUE_CAPACITY);
        assert_eq!(batch[1], cc(1, 1, 1));

        sink.receive(&[0xB0, 2, 3]);
        hub.drain_into(&mut batch);
        assert_eq!(batch, [cc(1, 2, 3)], "draining frees the queue");
    }

    #[test]
    fn ports_are_chosen_awaited_and_never_substituted() {
        {
            // Port choice follows the request and never substitutes.
            let names = ["Synth", "Reloop Mixtour Pro", "MIDI Mix", "Mix"].map(str::to_owned);
            assert_eq!(pick_port(&names, Some("Mix"), &[]), Some(3), "exact first");
            assert_eq!(pick_port(&names, Some("mixtour"), &[]), Some(1));
            assert_eq!(pick_port(&names, Some("DDJ"), &[]), None);
            assert_eq!(pick_port(&names, None, &[]), Some(2));
            assert_eq!(pick_port(&names[..2], None, &[]), Some(1));
            assert_eq!(pick_port(&names[..1], None, &[]), Some(0));
            assert_eq!(pick_port(&names[..1], None, &["synth"]), None);
        }
        {
            // A wanted port is awaited lost and reopened.
            let mut hub = MidiHub::unconnected();
            hub.wanted = Some("MIDI Mix".into());
            let (_, open) = hub.apply_scan(names(&["Synth"]));
            assert_eq!(open, None, "no other port replaces the wanted one");
            assert!(hub.is_waiting());
            assert_eq!(hub.status(), "MIDI input not found: MIDI Mix");

            for round in 0..2 {
                let (changed, open) = hub.apply_scan(names(&["Synth", "MIDI Mix"]));
                assert!(changed, "round {round}");
                let name = open.expect("the wanted port appeared");
                let (_, events) = event_queue(hub.dropped.clone());
                let connection = Box::new(());
                hub.install(OpenedInput { connection, events }, name);
                assert_eq!(hub.active_port(), Some("MIDI Mix"));
                assert!(!hub.is_waiting());

                assert_eq!(
                    hub.apply_scan(names(&["Synth", "MIDI Mix"])),
                    (false, None),
                    "a listed port stays open"
                );
                assert!(!hub.take_connection_lost());

                let (changed, open) = hub.apply_scan(names(&["Synth"]));
                assert!(changed && open.is_none());
                assert!(hub.take_connection_lost());
                assert!(hub.is_waiting());
                assert_eq!(hub.available_ports(), ["Synth"]);
            }
        }
        {
            // Automatic selection replaces only a port that has gone.
            let ports = names(&["Synth", "MIDI Mix"]);
            let plan = |active, close, open| {
                assert_eq!(
                    plan_ports(&ports, active, None, &[]),
                    PortPlan { close, open },
                    "{active:?}"
                );
            };
            plan(None, false, Some(1));
            plan(Some("Synth"), false, None);
            plan(Some("DDJ"), true, Some(1));
        }
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }
}
