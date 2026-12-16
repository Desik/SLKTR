//! Dedicated headphone cue transport.
//!
//! The main render callback is the only producer: it writes stereo cue frames into a
//! pre-allocated SPSC ring. A second output device drains that ring in its own callback. The
//! receiver is a linear resampler with a small fill-level target, so two independent hardware
//! clocks can drift without ever blocking or allocating on either audio thread.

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
}

impl CueReceiver {
    pub fn new(consumer: Consumer<f32>, source_rate: u32, output_rate: u32) -> Self {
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
        }
    }

    /// Renders one device callback. `output` is interleaved and `channels` is at least one.
    pub fn render(&mut self, output: &mut [f32], channels: usize) {
        let channels = channels.max(1);
        let frames = output.len() / channels;
        if frames == 0 {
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

        for frame in 0..frames {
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
                output[frame * channels..(frame + 1) * channels].fill(0.0);
                continue;
            }

            let position = self.phase.clamp(0.0, 1.0);
            let left = self.previous[0] + (self.next[0] - self.previous[0]) * position;
            let right = self.previous[1] + (self.next[1] - self.previous[1]) * position;
            write_frame(output, frame * channels, channels, left, right);
            self.phase += step;
        }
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
fn write_frame(output: &mut [f32], offset: usize, channels: usize, left: f32, right: f32) {
    match channels {
        1 => output[offset] = (left + right) * 0.5,
        _ => {
            output[offset] = left;
            output[offset + 1] = right;
            for channel in 2..channels {
                output[offset + channel] = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(producer: &mut Producer<f32>, frames: usize) {
        for frame in 0..frames {
            let value = (frame as f32 * 0.01).sin() * 0.5;
            producer.push(value).unwrap();
            producer.push(-value).unwrap();
        }
    }

    #[test]
    fn empty_ring_renders_clean_silence_without_panicking() {
        let (_producer, consumer) = cue_ring();
        let mut receiver = CueReceiver::new(consumer, ENGINE_RATE, ENGINE_RATE);
        let mut output = [0.5f32; 256 * 2];
        receiver.render(&mut output, 2);
        assert!(output.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn stereo_cue_resamples_to_a_secondary_rate() {
        let (mut producer, consumer) = cue_ring();
        fill(&mut producer, ENGINE_RATE as usize / 5);
        let mut receiver = CueReceiver::new(consumer, ENGINE_RATE, 44_100);
        let mut output = vec![0.0f32; 441 * 2];
        receiver.render(&mut output, 2);
        assert!(output.iter().all(|sample| sample.is_finite()));
        assert!(output.iter().any(|sample| sample.abs() > 0.0001));
    }

    #[test]
    fn cue_receiver_channel_layout_handles_mono_and_extra_channels() {
        let (mut producer, consumer) = cue_ring();
        fill(&mut producer, ENGINE_RATE as usize / 10);
        let mut receiver = CueReceiver::new(consumer, ENGINE_RATE, ENGINE_RATE);
        let mut output = vec![0.0f32; 256 * 6];
        receiver.render(&mut output, 6);
        for frame in 0..256 {
            for channel in 2..6 {
                assert_eq!(
                    output[frame * 6 + channel],
                    0.0,
                    "extra device channel {channel} must stay silent"
                );
            }
        }
        assert!(
            output.iter().any(|sample| sample.abs() > 0.0001),
            "extra-channel render should still carry cue audio"
        );

        let (mut producer, consumer) = cue_ring();
        for frame in 0..ENGINE_RATE as usize / 10 {
            let value = (frame as f32 * 0.01).sin() * 0.5;
            producer.push(value).unwrap();
            producer.push(value).unwrap();
        }
        let mut receiver = CueReceiver::new(consumer, ENGINE_RATE, ENGINE_RATE);
        let mut output = vec![0.0f32; 256];
        receiver.render(&mut output, 1);
        assert!(
            output.iter().all(|sample| sample.is_finite()),
            "mono cue render must stay finite"
        );
        assert!(
            output.iter().any(|sample| sample.abs() > 0.0001),
            "mono device should receive a centred cue mix"
        );
    }

    #[test]
    fn a_full_ring_resyncs_to_the_target_instead_of_growing_latency() {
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
