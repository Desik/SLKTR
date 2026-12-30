//! Dedicated headphone cue transport.
//!
//! The main render callback is the only producer: it writes stereo cue frames into a
//! pre-allocated SPSC ring. A second output device drains that ring in its own callback. The
//! receiver is a linear resampler with a small fill-level target, so two independent hardware
//! clocks can drift without ever blocking or allocating on either audio thread.

use super::routing::ChannelPair;
use super::track::ENGINE_RATE;
use rtrb::{Consumer, Producer, RingBuffer};

/// One second of stereo cue frames at the engine rate. The ring is allocated once when the
/// dedicated phone route is opened, never from an audio callback.
pub const CUE_RING_SECONDS: usize = 1;
pub const CUE_RING_SAMPLES: usize = ENGINE_RATE as usize * 2 * CUE_RING_SECONDS;

/// Keep roughly this much audio buffered between the main graph and the phone callback.
const CUE_TARGET_SECONDS: f32 = 0.030;
/// Maximum pitch correction used to chase clock drift. 0.3% is inaudible on a cue bus and
/// comfortably covers normal crystal mismatch between two interfaces.
const CUE_MAX_DRIFT: f32 = 0.003;
/// A backlog this many times the target is a startup/seek transient: fast-forward instead of
/// letting latency grow.
const CUE_RESYNC_FACTOR: usize = 4;
/// Do not start playing until a small cushion exists, otherwise the first callback chatters
/// between a handful of frames and silence.
const CUE_PRIME_NUMERATOR: usize = 1;
const CUE_PRIME_DENOMINATOR: usize = 3;

/// Creates the SPSC ring shared by the main cue tap and the secondary output callback.
pub fn cue_ring() -> (Producer<f32>, Consumer<f32>) {
    RingBuffer::new(CUE_RING_SAMPLES)
}

/// Converts stereo cue frames from the engine rate to a secondary device's sample rate.
///
/// The receiver never allocates; its interpolation state and the ring buffer are sized when the
/// route opens. If the ring underruns, the callback emits clean silence and re-primes when the
/// main graph catches up. If it overfills (or the main graph is ahead after a startup burst), the
/// surplus is discarded to keep monitoring latency bounded.
pub struct CueReceiver {
    consumer: Consumer<f32>,
    step: f32,
    drift: f32,
    phase: f32,
    previous: [f32; 2],
    next: [f32; 2],
    primed: bool,
    target_frames: usize,
    pair: ChannelPair,
}

impl CueReceiver {
    /// Creates a receiver that plays on device channels 1/2.
    pub fn new(consumer: Consumer<f32>, source_rate: u32, output_rate: u32) -> Self {
        Self::with_pair(consumer, source_rate, output_rate, ChannelPair::CH_1_2)
    }

    /// Creates a receiver that plays on `pair` of the secondary device.
    pub fn with_pair(
        consumer: Consumer<f32>,
        source_rate: u32,
        output_rate: u32,
        pair: ChannelPair,
    ) -> Self {
        let source_rate = source_rate.max(1);
        let output_rate = output_rate.max(1);
        let target_frames = (source_rate as f32 * CUE_TARGET_SECONDS) as usize;
        Self {
            consumer,
            step: source_rate as f32 / output_rate as f32,
            drift: 1.0,
            phase: 0.0,
            previous: [0.0, 0.0],
            next: [0.0, 0.0],
            primed: false,
            target_frames: target_frames.max(2),
            pair,
        }
    }

    /// Moves playback to another channel pair of the same device.
    pub fn set_pair(&mut self, pair: ChannelPair) {
        self.pair = pair;
    }

    /// Renders one device callback. `output` is interleaved and `channels` is at least one.
    ///
    /// Only the target pair carries audio; every other channel is silent. A pair the device does
    /// not have stays silent rather than moving to channels the user did not choose. A mono
    /// device receives a centred mix of the default pair.
    pub fn render(&mut self, output: &mut [f32], channels: usize) {
        let channels = channels.max(1);
        let frames = output.len() / channels;
        if frames == 0 {
            output.fill(0.0);
            return;
        }

        self.resync_backlog();
        let available = self.consumer.slots() / 2;
        let prime_frames =
            (self.target_frames * CUE_PRIME_NUMERATOR / CUE_PRIME_DENOMINATOR).max(2);
        if !self.primed && (available < prime_frames || !self.prime()) {
            output.fill(0.0);
            return;
        }

        let error =
            (available as f32 - self.target_frames as f32) / self.target_frames.max(1) as f32;
        let wanted = (1.0 + error.clamp(-1.0, 1.0) * CUE_MAX_DRIFT)
            .clamp(1.0 - CUE_MAX_DRIFT, 1.0 + CUE_MAX_DRIFT);
        // One-pole servo: follow clock drift slowly instead of warbling on ring jitter.
        self.drift += (wanted - self.drift) * 0.25;
        let step = self.step * self.drift;

        let mut device_frames = output.chunks_exact_mut(channels);
        for frame in device_frames.by_ref() {
            while self.phase >= 1.0 {
                match self.pop_frame() {
                    Some(next) => {
                        self.previous = self.next;
                        self.next = next;
                        self.phase -= 1.0;
                    }
                    None => {
                        self.primed = false;
                        self.phase = 0.0;
                        break;
                    }
                }
            }
            if !self.primed {
                frame.fill(0.0);
                continue;
            }

            let position = self.phase.clamp(0.0, 1.0);
            let left = self.previous[0] + (self.next[0] - self.previous[0]) * position;
            let right = self.previous[1] + (self.next[1] - self.previous[1]) * position;
            write_frame(frame, self.pair, left, right);
            self.phase += step;
        }
        device_frames.into_remainder().fill(0.0);
    }

    fn resync_backlog(&mut self) {
        let available = self.consumer.slots() / 2;
        let maximum = self.target_frames.saturating_mul(CUE_RESYNC_FACTOR).max(4);
        if available <= maximum {
            return;
        }
        let mut discard = available.saturating_sub(self.target_frames);
        while discard > 0 {
            if self.pop_frame().is_none() {
                break;
            }
            discard -= 1;
        }
        self.primed = false;
        self.phase = 0.0;
    }

    fn prime(&mut self) -> bool {
        let Some(first) = self.pop_frame() else {
            return false;
        };
        let second = self.pop_frame().unwrap_or(first);
        self.previous = first;
        self.next = second;
        self.phase = 0.0;
        self.primed = true;
        true
    }

    fn pop_frame(&mut self) -> Option<[f32; 2]> {
        if self.consumer.slots() < 2 {
            return None;
        }
        let left = self.consumer.pop().ok()?;
        let right = self.consumer.pop().ok()?;
        Some([left, right])
    }
}

#[inline]
fn write_frame(frame: &mut [f32], pair: ChannelPair, left: f32, right: f32) {
    frame.fill(0.0);
    if let [mono] = frame {
        if pair == ChannelPair::CH_1_2 {
            *mono = (left + right) * 0.5;
        }
        return;
    }
    let first = usize::from(pair.first);
    if let Some([out_left, out_right]) = frame.get_mut(first..first + 2) {
        *out_left = left;
        *out_right = right;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(producer: &mut Producer<f32>, frames: usize) {
        for frame in 0..frames {
            let value = (frame as f32 * 0.01).sin() * 0.5;
            // The right channel is quieter, so swapped channels are visible.
            producer.push(value).unwrap();
            producer.push(value * 0.5).unwrap();
        }
    }

    #[test]
    fn cue_routing_and_ring_latency() {
        {
            // Cue reaches only the chosen channels at every rate and layout.
            let (full, cd) = (ENGINE_RATE, 44_100);
            let buffered = ENGINE_RATE as usize / 10;
            let pair = ChannelPair::new;
            for (rate, channels, pair, buffered, audible) in [
                (full, 2, pair(0), buffered, 0..2),
                (cd, 2, pair(0), buffered, 0..2),
                (full, 6, pair(0), buffered, 0..2),
                (full, 4, pair(2), buffered, 2..4),
                // A mono device gets a centred mix.
                (full, 1, pair(0), buffered, 0..1),
                // Channels 5/6 and the half-present 4/5 do not exist here: silence, never a panic.
                (full, 4, pair(4), buffered, 0..0),
                (full, 4, pair(3), buffered, 0..0),
                // An empty ring overwrites stale device data with silence.
                (full, 2, pair(0), 0, 0..0),
            ] {
                let context =
                    format!("{rate} Hz, {channels} channels, {pair:?}, {buffered} frames");
                let (mut producer, consumer) = cue_ring();
                fill(&mut producer, buffered);
                let mut receiver =
                    CueReceiver::with_pair(consumer, ENGINE_RATE, rate, ChannelPair::CH_1_2);
                receiver.set_pair(pair);
                let mut output = vec![0.5f32; 256 * channels];
                receiver.render(&mut output, channels);

                assert!(output.iter().all(|sample| sample.is_finite()), "{context}");
                let mut peaks = vec![0.0f32; channels];
                for frame in output.chunks_exact(channels) {
                    for (peak, sample) in peaks.iter_mut().zip(frame) {
                        *peak = peak.max(sample.abs());
                    }
                }
                for (channel, peak) in peaks.iter().enumerate() {
                    if audible.contains(&channel) {
                        assert!(*peak > 0.001, "{context}: {peaks:?}");
                    } else {
                        assert_eq!(*peak, 0.0, "{context}: {peaks:?}");
                    }
                }
                if audible.len() == 2 {
                    let (left, right) = (peaks[audible.start], peaks[audible.start + 1]);
                    assert!((right / left - 0.5).abs() < 0.01, "{context}: {peaks:?}");
                }
            }
        }
        {
            // Cue targets are times from the given source rate.
            for source_rate in [44_100u32, 48_000] {
                let (_producer, consumer) = cue_ring();
                let receiver = CueReceiver::new(consumer, source_rate, 48_000);
                let expected = (source_rate as f32 * CUE_TARGET_SECONDS) as usize;
                assert_eq!(receiver.target_frames, expected.max(2), "{source_rate}");
                assert!(
                    (receiver.target_frames as f64 / f64::from(source_rate)
                        - f64::from(CUE_TARGET_SECONDS))
                    .abs()
                        < 1.0 / f64::from(source_rate) + 1e-6,
                    "{source_rate}"
                );
                assert!(
                    (receiver.step - source_rate as f32 / 48_000.0).abs() < 1e-6,
                    "{source_rate}"
                );
            }
            // The ring keeps the 48 kHz size, which still holds more than a second at 44.1 kHz.
            const { assert!(CUE_RING_SAMPLES / 2 >= 44_100) };
        }
        {
            // A full ring resyncs to the target instead of growing latency.
            let (mut producer, consumer) = cue_ring();
            fill(&mut producer, ENGINE_RATE as usize);
            let mut receiver = CueReceiver::new(consumer, ENGINE_RATE, ENGINE_RATE);
            let mut output = vec![0.0f32; 480 * 2];
            receiver.render(&mut output, 2);
            let remaining = receiver.consumer.slots() / 2;
            assert!(
                remaining <= receiver.target_frames + 480,
                "the receiver should discard the startup backlog, left {remaining}"
            );
        }
    }
}
