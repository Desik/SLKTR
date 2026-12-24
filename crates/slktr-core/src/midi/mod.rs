//! MIDI input: a background port connection feeding a small event queue.
//!
//! The mapping table lives on the UI/state side, so the MIDI thread never touches audio or UI
//! state directly. The built-in profile follows the Akai MIDI Mix.

pub mod mapping;

use midir::{Ignore, MidiInput, MidiInputConnection};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
}

impl MidiEvent {
    pub fn channel(self) -> u8 {
        match self {
            Self::Control { channel, .. } | Self::Note { channel, .. } => channel,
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
        _ => None,
    }
}

/// Detects 14-bit MIDI CC pairs (`CC 0..=31` MSB followed within a short burst by `CC 32..=63`
/// LSB on the same channel) and suppresses the raw LSB message so DJ controllers like Numark
/// Party Mix / Pioneer DDJ never mis-bind MIDI Learn to a wrapping LSB controller.
struct Cc14Filter {
    last_msb: [[Option<Instant>; 32]; 16],
    paired: [[bool; 32]; 16],
}

impl Cc14Filter {
    const PAIR_WINDOW: Duration = Duration::from_millis(30);

    fn new() -> Self {
        Self {
            last_msb: [[None; 32]; 16],
            paired: [[false; 32]; 16],
        }
    }

    fn filter(&mut self, event: MidiEvent, now: Instant) -> Option<MidiEvent> {
        if let MidiEvent::Control {
            channel,
            controller,
            ..
        } = event
        {
            let ch = usize::from(channel.saturating_sub(1)).min(15);
            let cc = usize::from(controller);
            if cc < 32 {
                self.last_msb[ch][cc] = Some(now);
            } else if cc < 64 {
                let msb_cc = cc - 32;
                let recent_msb = self.last_msb[ch][msb_cc]
                    .is_some_and(|ts| now.saturating_duration_since(ts) <= Self::PAIR_WINDOW);
                if recent_msb || self.paired[ch][msb_cc] {
                    self.paired[ch][msb_cc] = true;
                    return None;
                }
            }
        }
        Some(event)
    }
}

pub struct MidiHub {
    events: Arc<Mutex<std::collections::VecDeque<MidiEvent>>>,
    connection: Option<MidiInputConnection<()>>,
    port: Option<String>,
    status: String,
    last_health: Instant,
    /// Set when an open connection goes away, until taken.
    connection_lost: bool,
}

impl MidiHub {
    pub fn new() -> Self {
        let mut hub = Self {
            events: Arc::new(Mutex::new(std::collections::VecDeque::with_capacity(128))),
            connection: None,
            port: None,
            status: "No MIDI input".into(),
            last_health: Instant::now(),
            connection_lost: false,
        };
        hub.connect();
        hub
    }

    /// Closes an open connection and drops what it still had queued: a press from it would never
    /// be followed by its release.
    fn disconnect(&mut self) {
        if self.connection.take().is_some() {
            self.connection_lost = true;
            self.events
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
        }
    }

    /// True once after an open connection was closed, by unplugging or a rescan. Anything the
    /// controller was holding must be released.
    pub fn take_connection_lost(&mut self) -> bool {
        std::mem::take(&mut self.connection_lost)
    }

    fn connect(&mut self) {
        self.last_health = Instant::now();
        self.disconnect();
        self.port = None;
        let mut input = match MidiInput::new("SLKTR") {
            Ok(input) => input,
            Err(error) => {
                self.status = format!("MIDI unavailable: {error}");
                return;
            }
        };
        input.ignore(Ignore::None);
        let ports = input.ports();
        if ports.is_empty() {
            self.status = "No MIDI input found".into();
            return;
        }

        let mut chosen = ports[0].clone();
        let mut chosen_name = input
            .port_name(&chosen)
            .unwrap_or_else(|_| "MIDI input".to_owned());
        for port in &ports {
            let name = input
                .port_name(port)
                .unwrap_or_else(|_| "MIDI input".to_owned());
            let lower = name.to_ascii_lowercase();
            if lower.contains("midimix") || lower.contains("midi mix") {
                chosen = port.clone();
                chosen_name = name;
                break;
            }
        }

        let events = self.events.clone();
        let mut cc14 = Cc14Filter::new();
        match input.connect(
            &chosen,
            "slktr-in",
            move |_timestamp, message, _| {
                if let Some(event) =
                    parse_message(message).and_then(|ev| cc14.filter(ev, Instant::now()))
                {
                    let mut queue = events
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    queue.push_back(event);
                }
            },
            (),
        ) {
            Ok(connection) => {
                self.connection = Some(connection);
                self.status = format!("MIDI: {chosen_name}");
                self.port = Some(chosen_name);
            }
            Err(error) => {
                self.status = format!("MIDI connect failed: {error}");
            }
        }
    }

    pub fn rescan(&mut self) {
        self.connect();
    }

    /// Best-effort hot-plug check. Reconnects when the current port disappears or a port appears.
    pub fn poll_health(&mut self) -> bool {
        if self.last_health.elapsed() < Duration::from_secs(2) {
            return false;
        }
        self.last_health = Instant::now();
        let port_names = match MidiInput::new("SLKTR health") {
            Ok(input) => {
                let ports = input.ports();
                ports
                    .iter()
                    .map(|port| input.port_name(port).unwrap_or_default())
                    .collect::<Vec<_>>()
            }
            Err(error) => {
                let status = format!("MIDI unavailable: {error}");
                if status != self.status {
                    self.status = status;
                    return true;
                }
                return false;
            }
        };

        if let Some(current) = self.port.clone() {
            if port_names.iter().any(|name| name == &current) {
                return false;
            }
            self.disconnect();
            self.port = None;
            self.status = format!("MIDI disconnected: {current}. Reconnecting…");
            self.connect();
            return true;
        }

        if !port_names.is_empty() {
            self.connect();
            return true;
        }
        if self.status != "No MIDI input found" {
            self.status = "No MIDI input found".into();
            return true;
        }
        false
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn port(&self) -> Option<&str> {
        self.port.as_deref()
    }

    pub fn drain_into(&self, batch: &mut Vec<MidiEvent>) {
        const LIMIT: usize = 128;
        batch.clear();
        batch.reserve(LIMIT);
        let mut queue = self
            .events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let count = queue.len().min(LIMIT);
        batch.extend(queue.drain(..count));
    }
}

impl Default for MidiHub {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MidiHub {
    fn drop(&mut self) {
        self.connection = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_message_decodes_cc_notes_and_releases() {
        assert_eq!(
            parse_message(&[0xB0, 19, 127]),
            Some(MidiEvent::Control {
                channel: 1,
                controller: 19,
                value: 127
            }),
            "CC message should parse"
        );
        assert_eq!(
            parse_message(&[0x90, 13, 100]),
            Some(MidiEvent::Note {
                channel: 1,
                note: 13,
                velocity: 100
            }),
            "note-on message should parse"
        );
        assert_eq!(
            parse_message(&[0x80, 13, 0]),
            Some(MidiEvent::Note {
                channel: 1,
                note: 13,
                velocity: 0
            }),
            "note-off should parse as a zero-velocity release"
        );
        assert_eq!(
            parse_message(&[0x90, 13, 0]),
            Some(MidiEvent::Note {
                channel: 1,
                note: 13,
                velocity: 0
            }),
            "note-on with velocity zero should parse as a release"
        );
    }

    #[test]
    fn suppresses_paired_14bit_lsb_while_passing_standalone_7bit_cc() {
        let mut filter = Cc14Filter::new();
        let t0 = Instant::now();
        let msb = MidiEvent::Control {
            channel: 1,
            controller: 9,
            value: 64,
        };
        let lsb = MidiEvent::Control {
            channel: 1,
            controller: 41,
            value: 12,
        };
        assert_eq!(filter.filter(msb, t0), Some(msb));
        assert_eq!(filter.filter(lsb, t0 + Duration::from_millis(2)), None);
        // Once paired, even a later standalone LSB nudge stays suppressed.
        assert_eq!(filter.filter(lsb, t0 + Duration::from_secs(1)), None);

        // An unpaired 7-bit controller in 32..64 passes straight through.
        let standalone = MidiEvent::Control {
            channel: 1,
            controller: 48,
            value: 100,
        };
        assert_eq!(filter.filter(standalone, t0), Some(standalone));
    }
}
