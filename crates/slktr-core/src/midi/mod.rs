//! MIDI input: a background port connection feeding a bounded lock-free event queue.
//!
//! The mapping table lives on the UI/state side, so the MIDI thread never touches audio or UI
//! state directly. The built-in profile follows the Akai MIDI Mix.

pub mod feedback;
pub mod mapping;
pub mod output;
pub mod presets;

use midir::{Ignore, MidiIO, MidiInput, MidiInputConnection};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const QUEUE_CAPACITY: usize = 512;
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
    connection: Option<MidiInputConnection<()>>,
    wanted: Option<String>,
    port: Option<String>,
    status: String,
    last_health: Instant,
    /// Set when an open connection goes away, until taken.
    connection_lost: bool,
}

impl MidiHub {
    pub fn new() -> Self {
        let mut hub = Self::unconnected();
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
            last_health: Instant::now(),
            connection_lost: false,
        }
    }

    /// Closes an open connection and drops what it still had queued: a press from it would never
    /// be followed by its release.
    fn disconnect(&mut self) {
        if self.connection.take().is_some() {
            self.connection_lost = true;
        }
        self.events = None;
        self.port = None;
    }

    /// True once after an open connection was closed, by unplugging, a rescan or a port change.
    /// Anything the controller was holding must be released.
    pub fn take_connection_lost(&mut self) -> bool {
        std::mem::take(&mut self.connection_lost)
    }

    /// Opens a new queue for one connection.
    fn open_queue(&mut self) -> EventSink {
        let (queue, events) = RingBuffer::new(QUEUE_CAPACITY);
        self.events = Some(events);
        EventSink {
            queue,
            dropped: self.dropped.clone(),
        }
    }

    fn connect(&mut self) {
        self.last_health = Instant::now();
        self.disconnect();
        if let Err(status) = self.try_connect() {
            self.disconnect();
            self.status = status;
        }
    }

    fn try_connect(&mut self) -> Result<(), String> {
        let mut input =
            MidiInput::new("SLKTR").map_err(|error| format!("MIDI unavailable: {error}"))?;
        input.ignore(Ignore::None);
        let ports = input.ports();
        let names = port_names(&input, &ports);
        let Some(index) = pick_port(&names, self.wanted.as_deref(), &[]) else {
            return Err(self.missing_status());
        };
        let mut sink = self.open_queue();
        let connection = input
            .connect(
                &ports[index],
                "slktr-in",
                move |_timestamp, message, _| sink.receive(message),
                (),
            )
            .map_err(|error| format!("MIDI connect failed: {error}"))?;
        self.connection = Some(connection);
        self.status = format!("MIDI: {}", names[index]);
        self.port = Some(names[index].clone());
        Ok(())
    }

    fn missing_status(&self) -> String {
        match &self.wanted {
            Some(wanted) => format!("MIDI input not found: {wanted}"),
            None => "No MIDI input found".into(),
        }
    }

    pub fn rescan(&mut self) {
        self.connect();
    }

    pub fn list_input_ports() -> Vec<String> {
        MidiInput::new("SLKTR port list")
            .map(|input| port_names(&input, &input.ports()))
            .unwrap_or_default()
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

    /// Best-effort hot-plug check. Reconnects when the current port disappears or a usable port
    /// appears. True when the port or status changed.
    pub fn poll_health(&mut self) -> bool {
        if self.last_health.elapsed() < Duration::from_secs(2) {
            return false;
        }
        self.last_health = Instant::now();
        let names = match MidiInput::new("SLKTR health") {
            Ok(input) => port_names(&input, &input.ports()),
            Err(error) => return self.set_status(format!("MIDI unavailable: {error}")),
        };

        if let Some(current) = &self.port {
            if names.contains(current) {
                return false;
            }
            self.connect();
            return true;
        }

        if pick_port(&names, self.wanted.as_deref(), &[]).is_none() {
            return self.set_status(self.missing_status());
        }
        let old_status = self.status.clone();
        self.connect();
        self.status != old_status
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
    fn parse_message_decodes_controls_notes_releases_and_pitch_bend() {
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

    fn cc(channel: u8, controller: u8, value: u8) -> MidiEvent {
        MidiEvent::Control {
            channel,
            controller,
            value,
        }
    }

    #[test]
    fn assembler_joins_14bit_pairs_on_their_own_channel() {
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

    /// Phase 0 audit defect 9: moving CC 19 used to silence CC 51 until the port reconnected.
    #[test]
    fn unrelated_ccs_32_apart_pass_through_untouched() {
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

    #[test]
    fn a_full_input_queue_counts_drops_and_keeps_the_oldest_events() {
        let mut hub = MidiHub::unconnected();
        let mut sink = hub.open_queue();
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
    fn port_choice_follows_the_request_and_never_substitutes() {
        let names = ["Synth", "Reloop Mixtour Pro", "MIDI Mix", "Mix"].map(str::to_owned);
        assert_eq!(pick_port(&names, Some("Mix"), &[]), Some(3), "exact first");
        assert_eq!(pick_port(&names, Some("mixtour"), &[]), Some(1));
        assert_eq!(pick_port(&names, Some("DDJ"), &[]), None);
        assert_eq!(pick_port(&names, None, &[]), Some(2));
        assert_eq!(pick_port(&names[..2], None, &[]), Some(1));
        assert_eq!(pick_port(&names[..1], None, &[]), Some(0));
        assert_eq!(pick_port(&names[..1], None, &["synth"]), None);
    }
}
