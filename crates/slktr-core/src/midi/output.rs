//! MIDI output: a bounded lock-free queue drained by one background thread per open port.
//!
//! Drivers can block while sending, so the port belongs to that thread and the caller only pushes
//! to the queue.

use super::{PortScan, drop_in_background, pick_port, plan_ports, port_names};
use midir::{MidiOutput, MidiOutputConnection};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const QUEUE_CAPACITY: usize = 512;
/// How long closing a port may spend sending what is still queued, such as "all LEDs off".
const FLUSH_LIMIT: Duration = Duration::from_millis(250);
/// Software ports that automatic selection must skip: LED notes would play as music or reach other
/// apps.
const NOT_CONTROLLERS: [&str; 3] = ["wavetable synth", "midi through", "loopback"];

/// A short MIDI message. Channels are 1..=16, as in [`MidiEvent`](super::MidiEvent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiOutMessage {
    pub bytes: [u8; 3],
    pub len: u8,
}

impl MidiOutMessage {
    fn new(kind: u8, channel: u8, data1: u8, data2: u8) -> Self {
        let channel = channel.saturating_sub(1).min(15);
        Self {
            bytes: [kind | channel, data1 & 0x7F, data2 & 0x7F],
            len: 3,
        }
    }

    pub fn note_on(channel: u8, note: u8, velocity: u8) -> Self {
        Self::new(0x90, channel, note, velocity)
    }

    pub fn note_off(channel: u8, note: u8) -> Self {
        Self::new(0x80, channel, note, 0)
    }

    pub fn cc(channel: u8, controller: u8, value: u8) -> Self {
        Self::new(0xB0, channel, controller, value)
    }

    /// The MSB on `msb_cc` (0..=31), then the LSB on `msb_cc + 32`. Values above 16383 are clamped.
    pub fn cc_14bit(channel: u8, msb_cc: u8, value_14bit: u16) -> [Self; 2] {
        let msb_cc = msb_cc & 0x1F;
        let value = value_14bit.min(0x3FFF);
        [
            Self::cc(channel, msb_cc, (value >> 7) as u8),
            Self::cc(channel, msb_cc + 32, (value & 0x7F) as u8),
        ]
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len).min(self.bytes.len())]
    }
}

/// Where the output thread sends messages. Lets tests stand in for a port.
trait MidiSink: Send + 'static {
    /// False when the port no longer accepts messages.
    fn send(&mut self, message: &[u8]) -> bool;
}

impl MidiSink for MidiOutputConnection {
    fn send(&mut self, message: &[u8]) -> bool {
        MidiOutputConnection::send(self, message).is_ok()
    }
}

/// Totals for the life of the hub, across reconnects.
#[derive(Default)]
struct Counters {
    sent: AtomicU64,
    dropped: AtomicU64,
}

#[derive(Default)]
struct Signals {
    /// Set after a push, cleared before draining: a busy thread needs no second wake.
    wake: AtomicBool,
    shutdown: AtomicBool,
    /// The port refused a message and the thread has stopped.
    failed: AtomicBool,
}

fn run_output(
    mut sink: impl MidiSink,
    mut queue: Consumer<MidiOutMessage>,
    signals: &Signals,
    counters: &Counters,
) {
    let mut flush_deadline = None;
    loop {
        signals.wake.swap(false, Ordering::AcqRel);
        // Read before draining, so everything queued before shutdown is still sent.
        let closing = signals.shutdown.load(Ordering::Acquire);
        while let Ok(message) = queue.pop() {
            let out_of_time = signals.shutdown.load(Ordering::Acquire) && {
                let now = Instant::now();
                now > *flush_deadline.get_or_insert(now + FLUSH_LIMIT)
            };
            if out_of_time || !sink.send(message.as_slice()) {
                signals.failed.store(true, Ordering::Release);
                let lost = 1 + queue.slots() as u64;
                counters.dropped.fetch_add(lost, Ordering::Relaxed);
                return;
            }
            counters.sent.fetch_add(1, Ordering::Relaxed);
        }
        if closing {
            return;
        }
        std::thread::park();
    }
}

struct Worker {
    queue: Producer<MidiOutMessage>,
    signals: Arc<Signals>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn spawn(sink: impl MidiSink, counters: Arc<Counters>) -> std::io::Result<Self> {
        let (queue, consumer) = RingBuffer::new(QUEUE_CAPACITY);
        let signals = Arc::new(Signals::default());
        let thread_signals = signals.clone();
        let thread = std::thread::Builder::new()
            .name("slktr-midi-out".into())
            .spawn(move || run_output(sink, consumer, &thread_signals, &counters))?;
        Ok(Self {
            queue,
            signals,
            thread: Some(thread),
        })
    }

    fn failed(&self) -> bool {
        self.signals.failed.load(Ordering::Acquire)
    }

    fn wake(&self) {
        if !self.signals.wake.swap(true, Ordering::AcqRel)
            && let Some(thread) = &self.thread
        {
            thread.thread().unpark();
        }
    }
}

impl Drop for Worker {
    /// Waits for the thread, because some systems refuse to reopen a port that is still open.
    fn drop(&mut self) {
        self.signals.shutdown.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

enum Link {
    Closed,
    Open(Worker),
    /// Holds messages in memory until [`MidiOutHub::take_mock_sent`] collects them.
    Mock {
        queue: Producer<MidiOutMessage>,
        sent: Consumer<MidiOutMessage>,
    },
}

pub struct MidiOutHub {
    link: Link,
    counters: Arc<Counters>,
    wanted: Option<String>,
    port: Option<String>,
    status: String,
    enabled: bool,
    /// False until a port is asked for, so a disconnected hub never opens one by itself.
    auto_connect: bool,
    scan: PortScan<MidiOutputConnection>,
}

fn list_outputs() -> Result<Vec<String>, String> {
    MidiOutput::new("SLKTR health")
        .map(|output| port_names(&output, &output.ports()))
        .map_err(|error| format!("MIDI output unavailable: {error}"))
}

fn missing_output(wanted: Option<&str>) -> String {
    match wanted {
        Some(wanted) => format!("MIDI output not found: {wanted}"),
        None => "No MIDI output found".into(),
    }
}

/// Lists the output ports and opens the wanted one. Returns the list too.
fn open_output(
    wanted: Option<&str>,
) -> (Vec<String>, Result<(MidiOutputConnection, String), String>) {
    let output = match MidiOutput::new("SLKTR") {
        Ok(output) => output,
        Err(error) => {
            let status = format!("MIDI output unavailable: {error}");
            return (Vec::new(), Err(status));
        }
    };
    let ports = output.ports();
    let names = port_names(&output, &ports);
    let Some(index) = pick_port(&names, wanted, &NOT_CONTROLLERS) else {
        return (names, Err(missing_output(wanted)));
    };
    let opened = output
        .connect(&ports[index], "slktr-out")
        .map(|connection| (connection, names[index].clone()))
        .map_err(|error| format!("MIDI output connect failed: {error}"));
    (names, opened)
}

impl MidiOutHub {
    /// Opens a likely controller port and keeps looking for one in
    /// [`poll_health`](Self::poll_health).
    pub fn new() -> Self {
        let mut hub = Self::new_disconnected();
        hub.auto_connect = true;
        hub.connect();
        hub
    }

    /// Touches no MIDI port until [`select_port`](Self::select_port) is called.
    pub fn new_disconnected() -> Self {
        Self {
            link: Link::Closed,
            counters: Arc::default(),
            wanted: None,
            port: None,
            status: "No MIDI output".into(),
            enabled: true,
            auto_connect: false,
            scan: PortScan::new(None),
        }
    }

    /// An in-memory port for tests. It never touches hardware and never reconnects.
    pub fn new_mock() -> Self {
        let (queue, sent) = RingBuffer::new(QUEUE_CAPACITY);
        Self {
            link: Link::Mock { queue, sent },
            port: Some("Mock MIDI output".into()),
            status: "MIDI OUT: Mock MIDI output".into(),
            ..Self::new_disconnected()
        }
    }

    /// Everything queued on a mock hub since the last call, now counted as sent. Empty for other
    /// hubs.
    pub fn take_mock_sent(&mut self) -> Vec<MidiOutMessage> {
        let Link::Mock { sent, .. } = &mut self.link else {
            return Vec::new();
        };
        let messages: Vec<_> = std::iter::from_fn(|| sent.pop().ok()).collect();
        self.counters
            .sent
            .fetch_add(messages.len() as u64, Ordering::Relaxed);
        messages
    }

    pub fn list_output_ports() -> Vec<String> {
        list_outputs().unwrap_or_default()
    }

    /// Selects a port by name, or automatically for `None`. A missing port is opened by
    /// [`poll_health`](Self::poll_health) when it appears.
    pub fn select_port(&mut self, wanted: Option<&str>) {
        let wanted = wanted.map(str::trim).filter(|name| !name.is_empty());
        let unchanged = self.wanted.as_deref() == wanted;
        self.wanted = wanted.map(str::to_owned);
        if matches!(self.link, Link::Mock { .. }) || (unchanged && self.is_open()) {
            return;
        }
        self.auto_connect = true;
        self.connect();
    }

    /// Sends what is still queued, waits for it to leave and closes the port for good. Call on
    /// exit, after queueing "all LEDs off". A mock keeps its queue for the test to read.
    pub fn close(&mut self) {
        if matches!(self.link, Link::Mock { .. }) {
            return;
        }
        self.auto_connect = false;
        self.scan.cancel();
        self.link = Link::Closed;
        self.port = None;
        self.status = "No MIDI output".into();
    }

    pub fn wanted_port(&self) -> Option<&str> {
        self.wanted.as_deref()
    }

    pub fn port(&self) -> Option<&str> {
        self.port.as_deref()
    }

    /// The port that is open now.
    pub fn active_port(&self) -> Option<&str> {
        self.port.as_deref()
    }

    /// Output port names from the latest scan. Never touches the driver.
    pub fn available_ports(&self) -> &[String] {
        &self.scan.available
    }

    /// True while a chosen port is not open.
    pub fn is_waiting(&self) -> bool {
        self.wanted.is_some() && self.port.is_none()
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// While disabled, new messages are refused. The port stays open and still sends what was
    /// already queued, so "all LEDs off" can be queued just before disabling.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Queues one message without blocking. False when it was not accepted.
    pub fn enqueue(&mut self, msg: MidiOutMessage) -> bool {
        self.enqueue_batch(&[msg]) == 1
    }

    /// Queues messages in order without blocking and returns how many were accepted. The rest,
    /// always the tail of `msgs`, count as dropped if the port is open.
    pub fn enqueue_batch(&mut self, msgs: &[MidiOutMessage]) -> usize {
        if !self.enabled || msgs.is_empty() {
            return 0;
        }
        let accepted = match &mut self.link {
            Link::Closed => return 0,
            Link::Open(worker) if worker.failed() => 0,
            Link::Open(worker) => {
                let accepted = push_all(&mut worker.queue, msgs);
                worker.wake();
                accepted
            }
            Link::Mock { queue, .. } => push_all(queue, msgs),
        };
        self.counters
            .dropped
            .fetch_add((msgs.len() - accepted) as u64, Ordering::Relaxed);
        accepted
    }

    /// Messages lost to a full queue or a failed port.
    pub fn dropped(&self) -> u64 {
        self.counters.dropped.load(Ordering::Relaxed)
    }

    /// Messages handed to the port.
    pub fn sent(&self) -> u64 {
        self.counters.sent.load(Ordering::Relaxed)
    }

    /// Hot-plug check that never waits: ports are listed and opened on background threads. True
    /// when the connection, the status or the port list changed; the controller may then have
    /// lost its LED state, so resend it.
    pub fn poll_health(&mut self) -> bool {
        if !self.auto_connect {
            return false;
        }
        if let Some(opened) = self.scan.opening.poll() {
            let result = opened.and_then(|(connection, name)| self.open(&name, connection));
            return match result {
                Ok(()) => true,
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
                    self.scan.opening.start(move || open_output(Some(&name)).1);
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
        // A port that refused a message counts as gone, even while it is still listed.
        let active = self.port.as_deref().filter(|_| self.is_open());
        let plan = plan_ports(&names, active, self.wanted.as_deref(), &NOT_CONTROLLERS);
        let close = plan.close || (self.port.is_some() && !self.is_open());
        let mut changed = close || names != self.scan.available;
        self.scan.available = names;
        if close {
            drop_in_background(std::mem::replace(&mut self.link, Link::Closed));
            self.port = None;
        }
        let open = plan.open.map(|index| self.scan.available[index].clone());
        if self.port.is_none() && (open.is_none() || close) {
            changed |= self.set_status(missing_output(self.wanted.as_deref()));
        }
        (changed, open)
    }

    /// True when the status changed.
    fn set_status(&mut self, status: String) -> bool {
        let changed = status != self.status;
        self.status = status;
        changed
    }

    fn is_open(&self) -> bool {
        matches!(&self.link, Link::Open(worker) if !worker.failed())
    }

    /// Opens the wanted port now, on this thread. Only for launch and the user's own requests.
    fn connect(&mut self) {
        self.scan.list = Some(list_outputs);
        self.scan.cancel();
        self.link = Link::Closed;
        self.port = None;
        let (names, opened) = open_output(self.wanted.as_deref());
        self.scan.available = names;
        if let Err(status) = opened.and_then(|(connection, name)| self.open(&name, connection)) {
            self.status = status;
        }
    }

    fn open(&mut self, name: &str, sink: impl MidiSink) -> Result<(), String> {
        let worker = Worker::spawn(sink, self.counters.clone())
            .map_err(|error| format!("MIDI output thread failed: {error}"))?;
        self.link = Link::Open(worker);
        self.port = Some(name.to_owned());
        self.status = format!("MIDI OUT: {name}");
        Ok(())
    }
}

fn push_all(queue: &mut Producer<MidiOutMessage>, msgs: &[MidiOutMessage]) -> usize {
    msgs.iter()
        .take_while(|message| queue.push(**message).is_ok())
        .count()
}

impl Default for MidiOutHub {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    struct ChannelSink(mpsc::Sender<Vec<u8>>);

    impl MidiSink for ChannelSink {
        fn send(&mut self, message: &[u8]) -> bool {
            self.0.send(message.to_vec()).is_ok()
        }
    }

    #[test]
    fn output_queue_encodes_bounds_and_flushes() {
        {
            // Messages encode channels and 14bit pairs.
            assert_eq!(
                MidiOutMessage::note_on(1, 60, 100).as_slice(),
                [0x90, 60, 100]
            );
            assert_eq!(MidiOutMessage::note_off(16, 60).as_slice(), [0x8F, 60, 0]);
            let [msb, lsb] = MidiOutMessage::cc_14bit(2, 7, 0x2A55);
            assert_eq!(msb.as_slice(), [0xB1, 7, 0x54]);
            assert_eq!(lsb.as_slice(), [0xB1, 39, 0x55]);
        }
        {
            // A full queue drops the tail and counts it.
            let mut hub = MidiOutHub::new_mock();
            let batch: Vec<_> = (0..QUEUE_CAPACITY + 10)
                .map(|index| MidiOutMessage::cc(1, (index % 128) as u8, 1))
                .collect();
            assert_eq!(hub.enqueue_batch(&batch), QUEUE_CAPACITY);
            assert!(!hub.enqueue(batch[0]));
            assert_eq!((hub.sent(), hub.dropped()), (0, 11));

            assert_eq!(hub.take_mock_sent(), batch[..QUEUE_CAPACITY]);
            assert_eq!(hub.sent(), QUEUE_CAPACITY as u64);
            assert!(hub.enqueue(batch[0]), "draining frees the queue");

            hub.set_enabled(false);
            assert!(!hub.enqueue(batch[0]));
            assert_eq!(hub.dropped(), 11, "a disabled output drops nothing");
        }
        {
            // The thread wakes for each message and flushes on close.
            let (tx, rx) = mpsc::channel();
            let mut hub = MidiOutHub::new_disconnected();
            hub.open("test", ChannelSink(tx)).unwrap();
            for value in 0..100 {
                assert!(hub.enqueue(MidiOutMessage::cc(1, 1, value)));
                let sent = rx.recv_timeout(Duration::from_secs(5)).expect("woken");
                assert_eq!(sent, [0xB0, 1, value]);
            }
            let batch: Vec<_> = (0..100)
                .map(|note| MidiOutMessage::note_on(1, note, 0))
                .collect();
            assert_eq!(hub.enqueue_batch(&batch), 100);
            hub.close();
            assert!(!hub.enqueue(batch[0]) && !hub.poll_health());
            let flushed: Vec<_> = rx.iter().collect();
            assert!(
                flushed
                    .iter()
                    .eq(batch.iter().map(|message| message.as_slice()))
            );
        }
    }

    #[test]
    fn failed_outputs_refuse_and_reopen() {
        {
            // A failed port refuses messages instead of queueing them.
            let (tx, rx) = mpsc::channel();
            drop(rx);
            let mut hub = MidiOutHub::new_disconnected();
            hub.open("test", ChannelSink(tx)).unwrap();
            hub.enqueue(MidiOutMessage::note_on(1, 1, 1));
            let deadline = Instant::now() + Duration::from_secs(5);
            while hub.dropped() == 0 {
                assert!(Instant::now() < deadline, "the failure was never noticed");
                std::thread::yield_now();
            }
            assert!(!hub.enqueue(MidiOutMessage::note_on(1, 1, 1)));
            assert_eq!((hub.sent(), hub.dropped()), (0, 2));
        }
        {
            // A wanted output is awaited and a failed one is reopened.
            let mut hub = MidiOutHub::new_disconnected();
            hub.wanted = Some("MIDI Mix".into());
            let listed = vec!["MIDI Mix".to_owned()];
            assert_eq!(hub.apply_scan(Vec::new()).1, None);
            assert!(hub.is_waiting());

            assert_eq!(
                hub.apply_scan(listed.clone()).1.as_deref(),
                Some("MIDI Mix")
            );
            let (tx, rx) = mpsc::channel();
            hub.open("MIDI Mix", ChannelSink(tx)).unwrap();
            assert_eq!(hub.apply_scan(listed.clone()), (false, None));

            drop(rx);
            hub.enqueue(MidiOutMessage::note_on(1, 1, 1));
            let deadline = Instant::now() + Duration::from_secs(5);
            while hub.is_open() {
                assert!(Instant::now() < deadline, "the failure was never noticed");
                std::thread::yield_now();
            }
            let (changed, open) = hub.apply_scan(listed);
            assert!(changed);
            assert_eq!(open.as_deref(), Some("MIDI Mix"));
            assert!(hub.is_waiting());
        }
    }
}
