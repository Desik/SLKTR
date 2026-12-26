//! Lock-free, tear-free DVS telemetry bus and Lissajous scope ring buffer.
//!
//! The audio thread publishes [`DvsBlock`] snapshots into [`DvsTelemetryBus`] using a
//! sequence-locked atomic protocol under `#![forbid(unsafe_code)]`, so UI and IPC threads
//! always observe a consistent snapshot without locks or heap allocations.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};

use super::decoder::DvsBlock;
use super::lfsr::LockState;

/// Default capacity of the decimated X/Y Lissajous scope ring (~2,048 points).
pub const DEFAULT_SCOPE_CAPACITY: usize = 2_048;

/// Convenience alias for the SPSC Lissajous scope ring buffer.
pub type ScopeRing = rtrb::RingBuffer<[f32; 2]>;

/// Creates a new SPSC ring buffer pair for decimated Lissajous X/Y scope points.
pub fn scope_ring() -> (rtrb::Producer<[f32; 2]>, rtrb::Consumer<[f32; 2]>) {
    rtrb::RingBuffer::new(DEFAULT_SCOPE_CAPACITY)
}

/// Consistent, point-in-time snapshot of DVS decoder telemetry.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DvsTelemetrySnapshot {
    pub sequence: u64,
    pub lock: LockState,
    pub velocity: f64,
    pub position_seconds: Option<f64>,
    /// Raw absolute record position in seconds, before any lead-in or Sticker Lock offset.
    pub raw_position_seconds: Option<f64>,
    pub confidence: f32,
    pub signal_quality: f32,
    pub level_db: [f32; 2],
    pub phase_radians: f32,
    pub phase_error: f32,
    pub relocks: u64,
    pub dropped_frames: u64,
}

/// Sequence-locked atomic telemetry bus shared between the audio thread and UI/IPC readers.
pub struct DvsTelemetryBus {
    /// Even = stable snapshot; odd = write in progress.
    sequence: AtomicU64,
    lock: AtomicU32,
    velocity_bits: AtomicU64,
    position_bits: AtomicU64,
    raw_position_bits: AtomicU64,
    confidence_bits: AtomicU32,
    signal_quality_bits: AtomicU32,
    level_left_bits: AtomicU32,
    level_right_bits: AtomicU32,
    phase_radians_bits: AtomicU32,
    phase_error_bits: AtomicU32,
    relocks: AtomicU64,
    dropped_frames: AtomicU64,
}

impl Default for DvsTelemetryBus {
    fn default() -> Self {
        Self::new()
    }
}

impl DvsTelemetryBus {
    pub fn new() -> Self {
        Self {
            sequence: AtomicU64::new(0),
            lock: AtomicU32::new(encode_lock(LockState::Unlocked)),
            velocity_bits: AtomicU64::new(0.0_f64.to_bits()),
            position_bits: AtomicU64::new(f64::NAN.to_bits()),
            raw_position_bits: AtomicU64::new(f64::NAN.to_bits()),
            confidence_bits: AtomicU32::new(0.0_f32.to_bits()),
            signal_quality_bits: AtomicU32::new(0.0_f32.to_bits()),
            level_left_bits: AtomicU32::new((-96.0_f32).to_bits()),
            level_right_bits: AtomicU32::new((-96.0_f32).to_bits()),
            phase_radians_bits: AtomicU32::new(0.0_f32.to_bits()),
            phase_error_bits: AtomicU32::new(0.0_f32.to_bits()),
            relocks: AtomicU64::new(0),
            dropped_frames: AtomicU64::new(0),
        }
    }

    /// Publishes the latest [`DvsBlock`] from the audio thread. Allocation-free and wait-free.
    pub fn publish(&self, block: &DvsBlock) {
        let current = self.sequence.load(Ordering::Relaxed);
        // Mark write in progress (odd).
        self.sequence
            .store(current.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);

        self.lock.store(encode_lock(block.lock), Ordering::Relaxed);
        self.velocity_bits
            .store(block.velocity.to_bits(), Ordering::Relaxed);
        let pos = block.position_seconds.unwrap_or(f64::NAN);
        self.position_bits.store(pos.to_bits(), Ordering::Relaxed);
        let raw_pos = block.raw_position_seconds.unwrap_or(f64::NAN);
        self.raw_position_bits
            .store(raw_pos.to_bits(), Ordering::Relaxed);
        self.confidence_bits
            .store(block.confidence.to_bits(), Ordering::Relaxed);
        self.signal_quality_bits
            .store(block.signal_quality.to_bits(), Ordering::Relaxed);
        self.level_left_bits
            .store(block.level_db[0].to_bits(), Ordering::Relaxed);
        self.level_right_bits
            .store(block.level_db[1].to_bits(), Ordering::Relaxed);
        self.phase_radians_bits
            .store(block.phase_radians.to_bits(), Ordering::Relaxed);
        self.phase_error_bits
            .store(block.phase_error.to_bits(), Ordering::Relaxed);
        self.relocks.store(block.relocks, Ordering::Relaxed);

        // Publish completed snapshot (even).
        self.sequence
            .store(current.wrapping_add(2), Ordering::Release);
    }

    /// Atomically increments the dropped-frame counter from a capture or consumer thread.
    pub fn record_dropped_frames(&self, frames: u64) {
        self.dropped_frames.fetch_add(frames, Ordering::Relaxed);
    }

    /// Reads a tear-free telemetry snapshot from any UI or IPC thread.
    pub fn snapshot(&self) -> DvsTelemetrySnapshot {
        for _ in 0..64 {
            let seq1 = self.sequence.load(Ordering::Acquire);
            if seq1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }

            let lock = decode_lock(self.lock.load(Ordering::Relaxed));
            let velocity = f64::from_bits(self.velocity_bits.load(Ordering::Relaxed));
            let raw_pos = f64::from_bits(self.position_bits.load(Ordering::Relaxed));
            let position_seconds = raw_pos.is_finite().then_some(raw_pos);
            let raw_abs = f64::from_bits(self.raw_position_bits.load(Ordering::Relaxed));
            let raw_position_seconds = raw_abs.is_finite().then_some(raw_abs);
            let confidence = f32::from_bits(self.confidence_bits.load(Ordering::Relaxed));
            let signal_quality = f32::from_bits(self.signal_quality_bits.load(Ordering::Relaxed));
            let level_left = f32::from_bits(self.level_left_bits.load(Ordering::Relaxed));
            let level_right = f32::from_bits(self.level_right_bits.load(Ordering::Relaxed));
            let phase_radians = f32::from_bits(self.phase_radians_bits.load(Ordering::Relaxed));
            let phase_error = f32::from_bits(self.phase_error_bits.load(Ordering::Relaxed));
            let relocks = self.relocks.load(Ordering::Relaxed);
            let dropped_frames = self.dropped_frames.load(Ordering::Relaxed);

            fence(Ordering::Acquire);
            let seq2 = self.sequence.load(Ordering::Relaxed);
            if seq1 == seq2 {
                return DvsTelemetrySnapshot {
                    sequence: seq1 / 2,
                    lock,
                    velocity,
                    position_seconds,
                    raw_position_seconds,
                    confidence,
                    signal_quality,
                    level_db: [level_left, level_right],
                    phase_radians,
                    phase_error,
                    relocks,
                    dropped_frames,
                };
            }
        }

        // Fallback if the writer preempted 64 times in a row (never happens in practice).
        DvsTelemetrySnapshot {
            sequence: self.sequence.load(Ordering::Acquire) / 2,
            dropped_frames: self.dropped_frames.load(Ordering::Relaxed),
            ..DvsTelemetrySnapshot::default()
        }
    }
}

#[inline]
const fn encode_lock(lock: LockState) -> u32 {
    match lock {
        LockState::Unlocked => 0,
        LockState::Acquiring => 1,
        LockState::Locked => 2,
    }
}

#[inline]
const fn decode_lock(raw: u32) -> LockState {
    match raw {
        1 => LockState::Acquiring,
        2 => LockState::Locked,
        _ => LockState::Unlocked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_keeps_raw_and_effective_positions_apart() {
        let bus = DvsTelemetryBus::new();
        bus.publish(&DvsBlock {
            lock: LockState::Locked,
            position_seconds: Some(15.0),
            raw_position_seconds: Some(25.0),
            ..DvsBlock::default()
        });
        let snapshot = bus.snapshot();
        assert_eq!(snapshot.lock, LockState::Locked);
        assert_eq!(snapshot.position_seconds, Some(15.0));
        assert_eq!(snapshot.raw_position_seconds, Some(25.0));
    }
}
