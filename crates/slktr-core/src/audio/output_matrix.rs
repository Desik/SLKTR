//! Output matrix: places the Master, Cue and Booth buses on device channels.
//!
//! The mixer produces one [`BusFrame`] per frame: a clean stereo master and a stereo cue.
//! [`write_frame`] is the pure routing rule for one device frame. [`OutputMatrix`] is the
//! audio-thread state around it: the current [`OutputPlan`], click-free booth gain and CUE SPLIT,
//! and the rings that feed separate cue and booth devices. [`MatrixControl`] is its control-thread
//! half. Nothing on the audio side allocates, frees, locks, waits or panics.
//!
//! Take master meters from [`BusFrame::master`], never from the device frame: CUE SPLIT rewrites
//! the device frame only.

use super::biquad::Smoothed;
use super::routing::{ChannelPair, OutputPlan};
use super::track::ENGINE_RATE;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

const ORDER: Ordering = Ordering::Relaxed;

/// Booth samples are untouched up to the knee (-0.45 dBFS) and never exceed the ceiling
/// (-0.1 dBFS). Booth trim can add gain after the master limiter.
const BOOTH_KNEE: f32 = 0.95;
const BOOTH_CEILING: f32 = 0.988_553;

/// Channels in an interleaved mixer bus block: master L/R, then cue L/R.
pub const BUS_CHANNELS: usize = 4;

/// Slots for control changes waiting for the next audio block.
const COMMAND_SLOTS: usize = 32;

/// One frame of mixer output, before any routing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BusFrame {
    pub master: [f32; 2],
    pub cue: [f32; 2],
}

impl BusFrame {
    /// Folds both buses into one stereo pair for split monitoring. `split` runs from 0.0 (stereo master)
    /// to 1.0 (left = mono master, right = mono cue).
    #[inline]
    fn split_mono(self, split: f32) -> [f32; 2] {
        let [left, right] = self.master;
        let master_mono = (left + right) * 0.5;
        let cue_mono = (self.cue[0] + self.cue[1]) * 0.5;
        [
            left + (master_mono - left) * split,
            right + (cue_mono - right) * split,
        ]
    }

    #[inline]
    fn sanitized(self) -> Self {
        Self {
            master: self.master.map(finite),
            cue: self.cue.map(finite),
        }
    }
}

/// Highest cue and booth levels since the last read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OutputPeaks {
    pub cue: [f32; 2],
    pub booth: [f32; 2],
}

#[inline]
fn finite(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

/// The booth feed for one master sample: trim, then the soft ceiling.
#[inline]
fn booth_sample(sample: f32, gain: f32) -> f32 {
    let driven = sample * gain;
    let level = driven.abs();
    if level <= BOOTH_KNEE {
        return driven;
    }
    let range = BOOTH_CEILING - BOOTH_KNEE;
    let over = (level - BOOTH_KNEE) / range;
    (BOOTH_KNEE + range * (1.0 - 1.0 / (1.0 + over))).copysign(driven)
}

/// Writes both channels of `pair`, or neither when the frame does not have them.
#[inline]
fn write_pair(out: &mut [f32], pair: ChannelPair, samples: [f32; 2]) {
    let first = usize::from(pair.first);
    if let Some([left, right]) = out.get_mut(first..first + 2) {
        [*left, *right] = samples;
    }
}

/// Writes one interleaved device frame and silences every channel the plan does not use.
///
/// `booth_gain` is linear. `split` only applies when the plan allows split-mono and has no
/// dedicated cue. Cue reaches this stream only through `plan.cue`, so a separate cue device
/// (`plan.cue_ring`) never leaks onto main channels 3/4. A mono device gets a mono master.
#[inline]
pub fn write_frame(plan: &OutputPlan, out: &mut [f32], bus: BusFrame, booth_gain: f32, split: f32) {
    let bus = bus.sanitized();
    if let [mono] = out {
        *mono = (bus.master[0] + bus.master[1]) * 0.5;
        return;
    }
    out.fill(0.0);
    if let Some(pair) = plan.booth {
        write_pair(
            out,
            pair,
            bus.master.map(|sample| booth_sample(sample, booth_gain)),
        );
    }
    if let Some(pair) = plan.cue {
        write_pair(out, pair, bus.cue);
    }
    // Master goes last, so it survives even a hand-built plan with overlapping pairs.
    let master = if plan.split_mono && !plan.has_dedicated_cue() {
        bus.split_mono(split.clamp(0.0, 1.0))
    } else {
        bus.master
    };
    write_pair(out, plan.master, master);
}

/// Fits `plan` to the channel count the device really delivered.
#[inline]
fn fit_plan(plan: &OutputPlan, channels: usize) -> OutputPlan {
    let channels = u16::try_from(channels).unwrap_or(u16::MAX);
    if channels == plan.channels {
        return *plan;
    }
    OutputPlan::build(
        channels,
        plan.master,
        plan.cue,
        plan.booth,
        plan.cue_ring,
        plan.booth_ring,
        plan.split_mono || plan.cue.is_some(),
    )
}

/// The device has queued too many routing changes without rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatrixBusy;

enum MatrixCommand {
    Plan(OutputPlan),
    CueRing(Option<Producer<f32>>),
    BoothRing(Option<Producer<f32>>),
}

/// Control-thread half of the matrix.
pub struct MatrixControl {
    commands: Producer<MatrixCommand>,
    retired: Consumer<Producer<f32>>,
    booth_gain: Arc<AtomicU32>,
}

impl MatrixControl {
    /// Applies `plan` from the next audio block.
    pub fn set_plan(&mut self, plan: OutputPlan) -> Result<(), MatrixBusy> {
        self.send(MatrixCommand::Plan(plan))
    }

    /// Attaches or detaches the ring for a separate cue device. Audio flows only while the plan
    /// also has `cue_ring` set.
    pub fn set_cue_ring(&mut self, ring: Option<Producer<f32>>) -> Result<(), MatrixBusy> {
        self.send(MatrixCommand::CueRing(ring))
    }

    /// Attaches or detaches the ring for a separate booth device.
    pub fn set_booth_ring(&mut self, ring: Option<Producer<f32>>) -> Result<(), MatrixBusy> {
        self.send(MatrixCommand::BoothRing(ring))
    }

    /// Sets the linear booth gain. The audio thread glides to it.
    pub fn set_booth_gain(&self, gain: f32) {
        self.booth_gain
            .store(finite(gain).max(0.0).to_bits(), ORDER);
    }

    /// Frees rings the audio thread has finished with.
    pub fn collect_retired(&mut self) {
        while self.retired.pop().is_ok() {}
    }

    fn send(&mut self, command: MatrixCommand) -> Result<(), MatrixBusy> {
        self.collect_retired();
        self.commands.push(command).map_err(|_| MatrixBusy)
    }
}

/// Audio-thread half of the matrix.
pub struct OutputMatrix {
    plan: OutputPlan,
    /// `plan` fitted to the channel count of the current block.
    active: OutputPlan,
    cue_ring: Option<Producer<f32>>,
    booth_ring: Option<Producer<f32>>,
    commands: Consumer<MatrixCommand>,
    retired: Producer<Producer<f32>>,
    booth_target: Arc<AtomicU32>,
    sample_rate: f32,
    booth_gain: Smoothed,
    split: Smoothed,
    peaks: OutputPeaks,
}

/// Creates a connected control/audio pair. This is the only step that allocates.
pub fn output_matrix(plan: OutputPlan, booth_gain: f32) -> (MatrixControl, OutputMatrix) {
    let (command_tx, command_rx) = RingBuffer::new(COMMAND_SLOTS);
    let (retired_tx, retired_rx) = RingBuffer::new(COMMAND_SLOTS);
    let booth_gain = finite(booth_gain).max(0.0);
    let booth_target = Arc::new(AtomicU32::new(booth_gain.to_bits()));
    (
        MatrixControl {
            commands: command_tx,
            retired: retired_rx,
            booth_gain: booth_target.clone(),
        },
        OutputMatrix {
            plan,
            active: plan,
            cue_ring: None,
            booth_ring: None,
            commands: command_rx,
            retired: retired_tx,
            booth_target,
            sample_rate: ENGINE_RATE as f32,
            booth_gain: Smoothed::at_rate(booth_gain, 0.002, ENGINE_RATE as f32),
            split: Smoothed::at_rate(0.0, 0.004, ENGINE_RATE as f32),
            peaks: OutputPeaks::default(),
        },
    )
}

impl OutputMatrix {
    /// Updates the smoothing rate after the audio stream has stopped, keeping current values.
    pub fn set_sample_rate(&mut self, rate: u32) {
        self.sample_rate = rate as f32;
        let booth_gain = self.booth_gain.current();
        self.booth_gain = Smoothed::at_rate(booth_gain, 0.002, self.sample_rate);
        let split = self.split.current();
        self.split = Smoothed::at_rate(split, 0.004, self.sample_rate);
    }

    /// Starts a block: applies queued changes, fits the plan to `channels` and aims the
    /// smoothers. `split` is the user's CUE SPLIT switch.
    pub fn begin_block(&mut self, channels: usize, split: bool) {
        self.apply_commands();
        self.active = fit_plan(&self.plan, channels);
        self.booth_gain
            .set(f32::from_bits(self.booth_target.load(ORDER)));
        self.split.set(if split { 1.0 } else { 0.0 });
    }

    /// Applies queued control changes. Replaced rings go back to the control thread to be freed.
    pub fn apply_commands(&mut self) {
        // Take a command only when a replaced ring can be handed back, so none is freed here.
        while self.retired.slots() > 0 {
            let Ok(command) = self.commands.pop() else {
                return;
            };
            let old = match command {
                MatrixCommand::Plan(plan) => {
                    self.plan = plan;
                    None
                }
                MatrixCommand::CueRing(ring) => std::mem::replace(&mut self.cue_ring, ring),
                MatrixCommand::BoothRing(ring) => std::mem::replace(&mut self.booth_ring, ring),
            };
            if let Some(old) = old {
                let _ = self.retired.push(old);
            }
        }
    }

    /// Routes one mixer frame to one device frame and to the separate-device rings.
    #[inline]
    pub fn write_frame(&mut self, out: &mut [f32], bus: BusFrame) {
        let bus = bus.sanitized();
        let booth_gain = self.booth_gain.next();
        let split = self.split.next();
        write_frame(&self.active, out, bus, booth_gain, split);

        if self.active.has_dedicated_cue() {
            raise(&mut self.peaks.cue, bus.cue);
        }
        if self.active.cue_ring {
            push_pair(&mut self.cue_ring, bus.cue);
        }
        if self.active.has_booth() {
            let booth = bus.master.map(|sample| booth_sample(sample, booth_gain));
            raise(&mut self.peaks.booth, booth);
            if self.active.booth_ring {
                push_pair(&mut self.booth_ring, booth);
            }
        }
    }

    /// Routes an interleaved [`BUS_CHANNELS`] block to an interleaved device block. Call
    /// [`Self::begin_block`] first. Device samples without a matching bus frame become silent.
    pub fn write_block(&mut self, bus: &[f32], output: &mut [f32], channels: usize) {
        let channels = channels.max(1);
        let frames = (bus.len() / BUS_CHANNELS).min(output.len() / channels);
        for (bus, out) in bus
            .as_chunks::<BUS_CHANNELS>()
            .0
            .iter()
            .zip(output.chunks_exact_mut(channels))
        {
            let [master_left, master_right, cue_left, cue_right] = *bus;
            self.write_frame(
                out,
                BusFrame {
                    master: [master_left, master_right],
                    cue: [cue_left, cue_right],
                },
            );
        }
        if let Some(rest) = output.get_mut(frames * channels..) {
            rest.fill(0.0);
        }
    }

    /// Cue and booth peaks since the last call, for `MeterBus::publish_output_peaks`.
    pub fn take_peaks(&mut self) -> OutputPeaks {
        std::mem::take(&mut self.peaks)
    }
}

#[inline]
fn raise(peaks: &mut [f32; 2], samples: [f32; 2]) {
    for (peak, sample) in peaks.iter_mut().zip(samples) {
        *peak = peak.max(sample.abs());
    }
}

/// Queues one stereo frame. A full ring drops the newest frame whole, so left and right never
/// swap; the receiver's fill servo absorbs the slip.
#[inline]
fn push_pair(ring: &mut Option<Producer<f32>>, samples: [f32; 2]) {
    if let Some(ring) = ring.as_mut()
        && ring.slots() >= 2
    {
        for sample in samples {
            let _ = ring.push(sample);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUS: BusFrame = BusFrame {
        master: [0.4, 0.2],
        cue: [0.7, 0.5],
    };

    fn plan(channels: u16, cue: bool, booth: bool, cue_ring: bool) -> OutputPlan {
        OutputPlan::build(
            channels,
            ChannelPair::CH_1_2,
            cue.then_some(ChannelPair::CH_3_4),
            booth.then_some(ChannelPair::CH_5_6),
            cue_ring,
            false,
            true,
        )
    }

    fn route<const N: usize>(plan: OutputPlan, split: f32) -> [f32; N] {
        let mut out = [9.0; N];
        write_frame(&plan, &mut out, BUS, 0.5, split);
        out
    }

    #[test]
    fn buses_stay_isolated_and_never_leak() {
        {
            // Each bus reaches only its own pair or falls back to split mono.
            assert_eq!(route(plan(2, false, false, false), 0.0), [0.4, 0.2]);
            assert_eq!(
                route(plan(4, true, false, false), 1.0),
                [0.4, 0.2, 0.7, 0.5]
            );
            assert_eq!(
                route(plan(8, true, true, false), 1.0),
                [0.4, 0.2, 0.7, 0.5, 0.2, 0.1, 0.0, 0.0]
            );

            // Two channels cannot hold a cue pair: mono master goes left and mono cue goes right.
            let [left, right] = route(plan(2, true, true, false), 1.0);
            assert!((left - 0.3).abs() < 1.0e-6, "mono master: {left}");
            assert!((right - 0.6).abs() < 1.0e-6, "mono cue: {right}");
        }
        {
            // Bad channel counts and samples never panic or leak.
            // Six-channel plan on smaller frames: missing pairs are dropped whole.
            let six = plan(6, true, true, false);
            assert_eq!(route(six, 0.0), [] as [f32; 0]);
            assert_eq!(route(six, 0.0), [0.4, 0.2, 0.0]);
            assert_eq!(route(six, 0.0), [0.4, 0.2, 0.7, 0.5, 0.0]);
            let [mono] = route(six, 1.0);
            assert!((mono - 0.3).abs() < 1.0e-6);
            let mut wild = six;
            wild.booth = Some(ChannelPair::new(u16::MAX));
            assert_eq!(route(wild, 0.0), [0.4, 0.2, 0.7, 0.5, 0.0, 0.0]);

            let mut out = [9.0; 4];
            let bus = BusFrame {
                master: [f32::NAN, 0.2],
                cue: [f32::INFINITY, 0.5],
            };
            write_frame(&plan(4, true, false, false), &mut out, bus, 1.0, 0.0);
            assert_eq!(out, [0.0, 0.2, 0.0, 0.5]);
        }
        {
            // Separate cue ring never leaks to main channels 3 4.
            let (mut control, mut matrix) = output_matrix(plan(4, true, false, true), 1.0);
            let (producer, mut consumer) = RingBuffer::new(5);
            control.set_cue_ring(Some(producer)).unwrap();
            let bus = [0.4, 0.2, 0.7, 0.5].repeat(3);
            // The last device frame has no bus frame and must be silent.
            let mut out = [9.0; 16];
            matrix.begin_block(4, true);
            matrix.write_block(&bus, &mut out, 4);
            for frame in &out.as_chunks::<4>().0[..3] {
                assert_eq!(*frame, [0.4, 0.2, 0.0, 0.0]);
            }
            assert_eq!(out[12..], [0.0; 4]);
            assert_eq!(matrix.take_peaks().cue, [0.7, 0.5]);

            // Five slots hold two whole frames; the third is dropped without splitting the pair.
            let cue: Vec<f32> = std::iter::from_fn(|| consumer.pop().ok()).collect();
            assert_eq!(cue, [0.7, 0.5, 0.7, 0.5]);

            // A detached ring returns to the control thread instead of being freed by audio.
            control.set_cue_ring(None).unwrap();
            matrix.begin_block(4, true);
            assert!(!consumer.is_abandoned());
            control.collect_retired();
            assert!(consumer.is_abandoned());
        }
    }

    #[test]
    fn booth_boost_never_clips() {
        let plus_6_db = 10f32.powf(6.0 / 20.0);
        let (_control, mut matrix) = output_matrix(plan(8, true, true, false), plus_6_db);
        let (mut out, mut previous) = ([0.0; 8], -1.0);
        matrix.begin_block(8, false);
        for step in -100i8..=100 {
            let level = f32::from(step) / 100.0;
            let bus = BusFrame {
                master: [level, level],
                cue: [0.0; 2],
            };
            matrix.write_frame(&mut out, bus);
            let booth = out[4];
            assert!(booth.abs() <= BOOTH_CEILING, "{level}: {booth}");
            assert!(booth >= previous, "{level}: the curve must not fold back");
            previous = booth;
            if (level * plus_6_db).abs() <= BOOTH_KNEE {
                assert_eq!(booth, level * plus_6_db, "below the knee");
            }
        }
        assert!(matrix.take_peaks().booth[0] <= BOOTH_CEILING);
        assert!(booth_sample(f32::MAX, 2.0) <= BOOTH_CEILING);
    }

    #[test]
    fn device_changes_keep_gains_smooth() {
        {
            // Set sample rate keeps current smoother values.
            let (control, mut matrix) = output_matrix(plan(2, true, true, false), 0.5);
            control.set_booth_gain(0.0);
            matrix.begin_block(2, true);
            let bus = [0.4, 0.2, 0.7, 0.5].repeat(8);
            let mut out = vec![0.0; 16];
            matrix.write_block(&bus, &mut out, 2);
            let booth_before = matrix.booth_gain.current();
            let split_before = matrix.split.current();
            assert!(booth_before < 0.5 && split_before > 0.0);
            matrix.set_sample_rate(44_100);
            assert_eq!(
                matrix.booth_gain.current().to_bits(),
                booth_before.to_bits(),
                "booth gain must keep its current value across a rate change"
            );
            assert_eq!(
                matrix.split.current().to_bits(),
                split_before.to_bits(),
                "split must keep its current value across a rate change"
            );
            matrix.begin_block(2, true);
            matrix.write_block(&bus, &mut out, 2);
            assert!(out.iter().all(|sample| sample.is_finite()));
        }
        {
            // Booth gain glides and a stereo device refits the plan.
            let (control, mut matrix) = output_matrix(plan(6, true, true, false), 1.0);
            control.set_booth_gain(0.0);
            let bus = [0.4, 0.2, 0.7, 0.5].repeat(24_000);
            let mut out = vec![9.0; 24_000 * 6];
            matrix.begin_block(6, false);
            matrix.write_block(&bus, &mut out, 6);
            assert!(out[4] > 0.39, "booth gain must not jump: {}", out[4]);
            assert!(
                out[out.len() - 2].abs() < 1.0e-4,
                "booth must reach silence"
            );

            // The device came back with two channels: cue falls back to split-mono.
            let mut out = vec![9.0; 24_000 * 2];
            matrix.begin_block(2, true);
            matrix.write_block(&bus, &mut out, 2);
            let [left, right] = [out[out.len() - 2], out[out.len() - 1]];
            assert!((left - 0.3).abs() < 1.0e-3 && (right - 0.6).abs() < 1.0e-3);
        }
    }
}
