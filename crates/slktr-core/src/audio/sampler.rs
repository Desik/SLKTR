//! Sample pads with a small polyphonic one-shot pool, one loop voice per pad and click-free
//! envelopes.
//!
//! Everything here runs on the render thread: `begin_block` and `next_frame` never allocate,
//! format or build collections. Parameter writes only ever reach a voice at its next trigger or
//! at the loop wrap point, so moving START or flipping PLAY MODE cannot jump a live position.

#![allow(dead_code)]

use super::biquad::Smoothed;
use super::track::Track;
use std::sync::Arc;

pub const PAD_COUNT: usize = 16;
const VOICE_COUNT: usize = 24;
const ENV_SECONDS: f32 = 0.003;
const RELEASE_SECONDS: f32 = 0.004;
/// Loop de-click fade: the release envelope reaches the −80 dB floor in this time.
pub const LOOP_DECLICK_SECONDS: f32 = 0.005;
/// A Loop→OneShot flip fades the last pass over this window. Four 3 ms envelope constants
/// put the final frame below −30 dB before the sample ends, so the pass stops without a step.
const LOOP_END_FADE_SECONDS: f32 = 0.012;
/// The de-click envelope is considered silent below this level (≈ −80 dBFS).
const DECLICK_FLOOR: f32 = 0.0001;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadPlayMode {
    OneShot = 0,
    Loop = 1,
}

impl PadPlayMode {
    /// 0 => OneShot, anything else => Loop.
    pub fn from_choice(choice: usize) -> Self {
        if choice == 0 {
            Self::OneShot
        } else {
            Self::Loop
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OneShot => "OneShot",
            Self::Loop => "Loop",
        }
    }
}

/// Exact frame for a normalized start ratio, clamped so a valid frame is always returned.
pub fn start_frame_for(frames: u64, ratio: f32) -> u64 {
    if frames == 0 {
        return 0;
    }
    let ratio = if ratio.is_nan() {
        0.0
    } else {
        ratio.clamp(0.0, 1.0)
    };
    let frame = (f64::from(ratio) * frames as f64) as u64;
    frame.min(frames - 1)
}

pub struct SampleBank {
    pub slots: [Option<Arc<Track>>; PAD_COUNT],
}

impl SampleBank {
    pub fn empty() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
        }
    }

    pub fn name(&self, slot: usize) -> Option<&str> {
        self.slots
            .get(slot)
            .and_then(|slot| slot.as_ref())
            .map(|track| track.name())
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SampleOutput {
    pub dry: [f32; 2],
    pub echo: [f32; 2],
    pub reverb: [f32; 2],
    /// Headphone-only audition bus (never routed to main speakers or FX).
    pub cue: [f32; 2],
}

struct Pending {
    sample: Arc<Track>,
    pad: usize,
    position: f64,
}

struct Voice {
    sample: Arc<Track>,
    position: f64,
    pad: usize,
    env: f32,
    releasing: bool,
    /// Explicit stop/toggle-off fade. A natural end or mode flip leaves this false so a flip
    /// back to Loop before the pass ends can still wrap instead of killing the voice.
    declicking: bool,
}

pub struct Sampler {
    voices: [Option<Voice>; VOICE_COUNT],
    /// One loop voice per pad, kept apart from the one-shot pool so neither can starve the other.
    loop_voices: [Option<Voice>; PAD_COUNT],
    /// Dedicated headphone-only audition voice for the Pad Inspector CUE button.
    cue_voice: Option<Voice>,
    pending: [Option<Pending>; PAD_COUNT],
    last_triggers: [u64; PAD_COUNT],
    last_stop_all: u64,
    last_cue_cmd: u64,
    start_ratios: [f32; PAD_COUNT],
    play_modes: [PadPlayMode; PAD_COUNT],
    gains: [Smoothed; PAD_COUNT],
    echo_sends: [Smoothed; PAD_COUNT],
    reverb_sends: [Smoothed; PAD_COUNT],
    gain_targets: [f32; PAD_COUNT],
    echo_targets: [f32; PAD_COUNT],
    reverb_targets: [f32; PAD_COUNT],
    peaks: [f32; PAD_COUNT],
    sample_rate: f32,
    engine_rate: u32,
    env_coeff: f32,
    loop_release_coeff: f32,
    release_frames: u64,
    loop_end_frames: u64,
}

impl Sampler {
    pub fn new(sample_rate: f32) -> Self {
        let env_coeff = 1.0 - (-1.0 / (ENV_SECONDS * sample_rate)).exp();
        // The per-sample factor is `exp(ln(DECLICK_FLOOR) / (LOOP_DECLICK_SECONDS * rate))`,
        // so the envelope is at the floor after exactly `LOOP_DECLICK_SECONDS` of samples.
        let loop_release_coeff =
            1.0 - (DECLICK_FLOOR.ln() / (LOOP_DECLICK_SECONDS * sample_rate)).exp();
        Self {
            voices: std::array::from_fn(|_| None),
            loop_voices: std::array::from_fn(|_| None),
            cue_voice: None,
            pending: std::array::from_fn(|_| None),
            last_triggers: [0; PAD_COUNT],
            last_stop_all: 0,
            last_cue_cmd: 0,
            start_ratios: [0.0; PAD_COUNT],
            play_modes: [PadPlayMode::OneShot; PAD_COUNT],
            gains: std::array::from_fn(|_| Smoothed::at_rate(0.75, 0.002, sample_rate)),
            echo_sends: std::array::from_fn(|_| Smoothed::at_rate(0.25, 0.002, sample_rate)),
            reverb_sends: std::array::from_fn(|_| Smoothed::at_rate(0.0, 0.002, sample_rate)),
            gain_targets: [0.75; PAD_COUNT],
            echo_targets: [0.25; PAD_COUNT],
            reverb_targets: [0.0; PAD_COUNT],
            peaks: [0.0; PAD_COUNT],
            sample_rate,
            engine_rate: sample_rate.round().max(1.0) as u32,
            env_coeff,
            loop_release_coeff,
            release_frames: (RELEASE_SECONDS * sample_rate).round() as u64,
            loop_end_frames: (LOOP_END_FADE_SECONDS * sample_rate).round() as u64,
        }
    }

    /// Replaces the engine rate while no audio stream is rendering. Stops sounding voices and
    /// pending triggers, but keeps the seen trigger, stop and cue counters so old commands do
    /// not fire again.
    pub fn set_sample_rate(&mut self, rate: f32) {
        self.sample_rate = rate;
        self.engine_rate = rate.round().max(1.0) as u32;
        self.env_coeff = 1.0 - (-1.0 / (ENV_SECONDS * rate)).exp();
        self.loop_release_coeff = 1.0 - (DECLICK_FLOOR.ln() / (LOOP_DECLICK_SECONDS * rate)).exp();
        self.release_frames = (RELEASE_SECONDS * rate).round() as u64;
        self.loop_end_frames = (LOOP_END_FADE_SECONDS * rate).round() as u64;
        for pad in 0..PAD_COUNT {
            let gain = self.gains[pad].current();
            self.gains[pad] = Smoothed::at_rate(gain, 0.002, rate);
            self.gains[pad].set(self.gain_targets[pad]);
            let echo = self.echo_sends[pad].current();
            self.echo_sends[pad] = Smoothed::at_rate(echo, 0.002, rate);
            self.echo_sends[pad].set(self.echo_targets[pad]);
            let reverb = self.reverb_sends[pad].current();
            self.reverb_sends[pad] = Smoothed::at_rate(reverb, 0.002, rate);
            self.reverb_sends[pad].set(self.reverb_targets[pad]);
        }
        self.voices = std::array::from_fn(|_| None);
        self.loop_voices = std::array::from_fn(|_| None);
        self.cue_voice = None;
        self.pending = std::array::from_fn(|_| None);
    }

    pub fn set_pad_targets(
        &mut self,
        gains: [f32; PAD_COUNT],
        echo_sends: [f32; PAD_COUNT],
        reverb_sends: [f32; PAD_COUNT],
    ) {
        for pad in 0..PAD_COUNT {
            let gain = gains[pad].clamp(0.0, 1.5);
            let echo = echo_sends[pad].clamp(0.0, 1.0);
            let reverb = reverb_sends[pad].clamp(0.0, 1.0);
            self.gain_targets[pad] = gain;
            self.echo_targets[pad] = echo;
            self.reverb_targets[pad] = reverb;
            self.gains[pad].set(gain);
            self.echo_sends[pad].set(echo);
            self.reverb_sends[pad].set(reverb);
        }
    }

    /// Observes new pad triggers and records the latest start/mode targets for this block.
    ///
    /// The arrays are copied into fixed storage: a write here only affects the next trigger or
    /// the next loop wrap, never a voice that is already playing. Allocation-free by design.
    pub fn begin_block(
        &mut self,
        bank: &SampleBank,
        triggers: &[u64; PAD_COUNT],
        start_ratios: &[f32; PAD_COUNT],
        play_modes: &[PadPlayMode; PAD_COUNT],
    ) {
        self.peaks = [0.0; PAD_COUNT];
        self.start_ratios = *start_ratios;
        self.play_modes = *play_modes;
        for (pad, &trigger) in triggers.iter().enumerate() {
            if trigger != self.last_triggers[pad] {
                self.last_triggers[pad] = trigger;
                match self.play_modes[pad] {
                    PadPlayMode::OneShot => self.start_oneshot(bank, pad),
                    PadPlayMode::Loop => self.toggle_loop(bank, pad),
                }
            }
            self.allocate_pending(pad);
        }
    }

    /// Applies global STOP ALL and headphone CUE audition commands at the start of a block.
    /// `cue_cmd` packs `(generation << 8) | action` where `action < PAD_COUNT` starts/restarts
    /// headphone audition on that pad and `action == 0xFF` stops audition.
    pub fn begin_block_controls(&mut self, bank: &SampleBank, stop_all: u64, cue_cmd: u64) {
        if stop_all != self.last_stop_all {
            self.last_stop_all = stop_all;
            self.stop_all();
        }
        if cue_cmd != self.last_cue_cmd {
            self.last_cue_cmd = cue_cmd;
            let action = (cue_cmd & 0xFF) as usize;
            if action < PAD_COUNT {
                self.start_cue(bank, action);
            } else {
                self.stop_cue();
            }
        }
    }

    pub fn stop_all(&mut self) {
        for voice in self.voices.iter_mut().flatten() {
            voice.releasing = true;
            voice.declicking = true;
        }
        for voice in self.loop_voices.iter_mut().flatten() {
            voice.releasing = true;
            voice.declicking = true;
        }
        self.pending = std::array::from_fn(|_| None);
        self.stop_cue();
    }

    fn start_cue(&mut self, bank: &SampleBank, pad: usize) {
        let Some(sample) = bank.slots.get(pad).and_then(|slot| slot.as_ref()) else {
            self.stop_cue();
            return;
        };
        let frames = sample.frames();
        if frames == 0 {
            self.stop_cue();
            return;
        }
        let position = start_frame_for(frames, self.start_ratios[pad]) as f64;
        self.cue_voice = Some(Voice {
            sample: sample.clone(),
            position,
            pad,
            env: 0.0,
            releasing: false,
            declicking: false,
        });
    }

    fn stop_cue(&mut self) {
        if let Some(voice) = self.cue_voice.as_mut() {
            voice.releasing = true;
            voice.declicking = true;
        }
    }

    /// Bitmask of pads with an actively running (non-stopping) loop voice.
    pub fn loop_active_mask(&self) -> u16 {
        let mut mask = 0u16;
        for (pad, slot) in self.loop_voices.iter().enumerate() {
            if let Some(voice) = slot
                && !voice.declicking
            {
                mask |= 1u16 << pad;
            }
        }
        mask
    }

    /// Returns the pad currently auditioning in headphones, if any.
    pub fn cue_active_pad(&self) -> Option<usize> {
        self.cue_voice
            .as_ref()
            .filter(|voice| !voice.declicking)
            .map(|voice| voice.pad)
    }

    /// Normalized 0..1 playhead position for `pad`, preferring headphone cue, then loop, then
    /// the most advanced active one-shot voice on `pad`.
    pub fn pad_playhead(&self, pad: usize) -> Option<f32> {
        if let Some(voice) = &self.cue_voice
            && voice.pad == pad
            && !voice.declicking
            && voice.sample.frames() > 0
        {
            return Some((voice.position as f32 / voice.sample.frames() as f32).clamp(0.0, 1.0));
        }
        if let Some(voice) = self.loop_voices.get(pad).and_then(|v| v.as_ref())
            && !voice.declicking
            && voice.sample.frames() > 0
        {
            return Some((voice.position as f32 / voice.sample.frames() as f32).clamp(0.0, 1.0));
        }
        let mut best: Option<f32> = None;
        for voice in self.voices.iter().flatten() {
            if voice.pad == pad && !voice.declicking && voice.sample.frames() > 0 {
                let ratio = (voice.position as f32 / voice.sample.frames() as f32).clamp(0.0, 1.0);
                best = Some(best.map_or(ratio, |prev| prev.min(ratio)));
            }
        }
        best
    }

    #[inline]
    pub fn next_frame(&mut self) -> SampleOutput {
        let mut gains = [0.0f32; PAD_COUNT];
        let mut echo_sends = [0.0f32; PAD_COUNT];
        let mut reverb_sends = [0.0f32; PAD_COUNT];
        for pad in 0..PAD_COUNT {
            gains[pad] = self.gains[pad].next();
            echo_sends[pad] = self.echo_sends[pad].next();
            reverb_sends[pad] = self.reverb_sends[pad].next();
        }

        let mut output = SampleOutput::default();
        for index in 0..VOICE_COUNT {
            self.render_oneshot(index, &gains, &echo_sends, &reverb_sends, &mut output);
        }
        for pad in 0..PAD_COUNT {
            self.render_loop(pad, &gains, &echo_sends, &reverb_sends, &mut output);
        }
        self.render_cue(&gains, &mut output);

        for pad in 0..PAD_COUNT {
            self.allocate_pending(pad);
        }
        output
    }

    pub fn take_peaks(&mut self) -> [f32; PAD_COUNT] {
        std::mem::take(&mut self.peaks)
    }

    #[inline]
    fn render_oneshot(
        &mut self,
        index: usize,
        gains: &[f32; PAD_COUNT],
        echo_sends: &[f32; PAD_COUNT],
        reverb_sends: &[f32; PAD_COUNT],
        output: &mut SampleOutput,
    ) {
        let env_coeff = self.env_coeff;
        let release_frames = self.release_frames;
        let engine_rate = self.engine_rate;
        let Some(voice) = &mut self.voices[index] else {
            return;
        };
        let frames = voice.sample.frames();
        let frames_f = frames as f64;
        let step = voice.sample.step_at(engine_rate);
        let release_window = release_frames as f64 * step;
        if voice.position >= frames_f
            || (!voice.releasing
                && frames_f > release_window
                && voice.position + release_window >= frames_f)
        {
            voice.releasing = true;
        }

        let sample = if voice.position < frames_f {
            let sample = if step == 1.0 {
                voice.sample.frame(voice.position as u64)
            } else {
                voice.sample.interpolated_frame(voice.position)
            };
            voice.position += step;
            sample
        } else {
            [0.0, 0.0]
        };

        let target = if voice.releasing { 0.0 } else { 1.0 };
        let coeff = if voice.declicking {
            self.loop_release_coeff
        } else {
            env_coeff
        };
        voice.env += (target - voice.env) * coeff;
        let pad = voice.pad;
        let (left, right) = Self::accumulate(
            output,
            sample,
            voice.env,
            gains[pad],
            echo_sends[pad],
            reverb_sends[pad],
        );
        self.peaks[pad] = self.peaks[pad].max(left.abs().max(right.abs()));

        if voice.releasing && voice.env < DECLICK_FLOOR {
            self.voices[index] = None;
        }
    }

    #[inline]
    fn render_loop(
        &mut self,
        pad: usize,
        gains: &[f32; PAD_COUNT],
        echo_sends: &[f32; PAD_COUNT],
        reverb_sends: &[f32; PAD_COUNT],
        output: &mut SampleOutput,
    ) {
        let env_coeff = self.env_coeff;
        let release_coeff = self.loop_release_coeff;
        let end_frames = self.loop_end_frames;
        let engine_rate = self.engine_rate;
        let Some(voice) = &mut self.loop_voices[pad] else {
            return;
        };
        let frames = voice.sample.frames();
        let frames_f = frames as f64;
        let step = voice.sample.step_at(engine_rate);
        let end_window = end_frames as f64 * step;
        if !voice.declicking {
            let looping = self.play_modes[pad] == PadPlayMode::Loop;
            if voice.position >= frames_f {
                // The only point where the live START and PLAY MODE values are consulted: a
                // write never moves a voice inside its current pass, only shapes the next wrap.
                if looping {
                    let start = start_frame_for(frames, self.start_ratios[pad]) as f64;
                    let overflow = voice.position - frames_f;
                    let loop_len = frames_f - start;
                    let overflow = if loop_len > 0.0 {
                        overflow.rem_euclid(loop_len)
                    } else {
                        0.0
                    };
                    voice.position = start + overflow;
                    voice.releasing = false;
                } else if !voice.releasing {
                    voice.releasing = true;
                }
            } else if !looping {
                // Flipped to OneShot before the end: fade the tail early enough that the final
                // frame is effectively silent instead of cutting at the loop boundary.
                if frames_f > end_window && voice.position + end_window >= frames_f {
                    voice.releasing = true;
                }
            } else if voice.releasing {
                // Flipped back to Loop during the tail: resume into the wrap.
                voice.releasing = false;
            }
        }

        let sample = if voice.position < frames_f {
            let sample = if step == 1.0 {
                voice.sample.frame(voice.position as u64)
            } else {
                voice.sample.interpolated_frame(voice.position)
            };
            voice.position += step;
            sample
        } else {
            [0.0, 0.0]
        };

        let target = if voice.releasing { 0.0 } else { 1.0 };
        let coeff = if voice.declicking {
            release_coeff
        } else {
            env_coeff
        };
        voice.env += (target - voice.env) * coeff;
        let (left, right) = Self::accumulate(
            output,
            sample,
            voice.env,
            gains[pad],
            echo_sends[pad],
            reverb_sends[pad],
        );
        self.peaks[pad] = self.peaks[pad].max(left.abs().max(right.abs()));

        if voice.releasing && voice.env < DECLICK_FLOOR {
            self.loop_voices[pad] = None;
        }
    }

    #[inline]
    fn render_cue(&mut self, gains: &[f32; PAD_COUNT], output: &mut SampleOutput) {
        let env_coeff = self.env_coeff;
        let release_coeff = self.loop_release_coeff;
        let release_frames = self.release_frames;
        let engine_rate = self.engine_rate;
        let Some(voice) = &mut self.cue_voice else {
            return;
        };
        let pad = voice.pad;
        let frames = voice.sample.frames();
        let frames_f = frames as f64;
        let step = voice.sample.step_at(engine_rate);
        let release_window = release_frames as f64 * step;
        if !voice.declicking {
            let looping = self.play_modes[pad] == PadPlayMode::Loop;
            if voice.position >= frames_f {
                if looping {
                    let start = start_frame_for(frames, self.start_ratios[pad]) as f64;
                    let overflow = voice.position - frames_f;
                    let loop_len = frames_f - start;
                    let overflow = if loop_len > 0.0 {
                        overflow.rem_euclid(loop_len)
                    } else {
                        0.0
                    };
                    voice.position = start + overflow;
                    voice.releasing = false;
                } else {
                    voice.releasing = true;
                }
            } else if !looping
                && !voice.releasing
                && frames_f > release_window
                && voice.position + release_window >= frames_f
            {
                voice.releasing = true;
            }
        }

        let sample = if voice.position < frames_f {
            let sample = if step == 1.0 {
                voice.sample.frame(voice.position as u64)
            } else {
                voice.sample.interpolated_frame(voice.position)
            };
            voice.position += step;
            sample
        } else {
            [0.0, 0.0]
        };

        let target = if voice.releasing { 0.0 } else { 1.0 };
        let coeff = if voice.declicking {
            release_coeff
        } else {
            env_coeff
        };
        voice.env += (target - voice.env) * coeff;
        let gain = voice.env * gains[pad];
        output.cue[0] += sample[0] * gain;
        output.cue[1] += sample[1] * gain;

        if voice.releasing && voice.env < DECLICK_FLOOR {
            self.cue_voice = None;
        }
    }

    /// Mixes one enveloped frame into the three buses and returns its dry channel pair.
    #[inline]
    fn accumulate(
        output: &mut SampleOutput,
        sample: [f32; 2],
        env: f32,
        gain: f32,
        echo_send: f32,
        reverb_send: f32,
    ) -> (f32, f32) {
        let gain = env * gain;
        let left = sample[0] * gain;
        let right = sample[1] * gain;
        output.dry[0] += left;
        output.dry[1] += right;
        output.echo[0] += left * echo_send;
        output.echo[1] += right * echo_send;
        output.reverb[0] += left * reverb_send;
        output.reverb[1] += right * reverb_send;
        (left, right)
    }

    fn start_oneshot(&mut self, bank: &SampleBank, pad: usize) {
        let Some(sample) = bank.slots[pad].as_ref().cloned() else {
            return;
        };
        // A loop already running on this pad fades under the one-shot instead of stacking.
        self.stop_loop(pad);
        let position = start_frame_for(sample.frames(), self.start_ratios[pad]) as f64;
        if let Some(index) = self.free_voice() {
            self.spawn(index, sample, pad, position);
        } else {
            // The pool is busy: keep the newest trigger and start it as soon as a
            // release fade frees a voice. This is the click-free "steal" path.
            self.pending[pad] = Some(Pending {
                sample,
                pad,
                position,
            });
        }
    }

    fn toggle_loop(&mut self, bank: &SampleBank, pad: usize) {
        if let Some(voice) = &mut self.loop_voices[pad] {
            // A retrigger inside the 5 ms de-click window is ignored rather than stacking a
            // second voice on the same pad. Promote a natural tail to an explicit stop so a
            // later mode change cannot resurrect it.
            if !voice.releasing {
                voice.releasing = true;
            }
            voice.declicking = true;
            return;
        }
        let Some(sample) = bank.slots[pad].as_ref().cloned() else {
            return;
        };
        let position = start_frame_for(sample.frames(), self.start_ratios[pad]) as f64;
        self.loop_voices[pad] = Some(Voice {
            sample,
            position,
            pad,
            env: 0.0,
            releasing: false,
            declicking: false,
        });
    }

    fn stop_loop(&mut self, pad: usize) {
        if let Some(voice) = &mut self.loop_voices[pad] {
            voice.releasing = true;
            voice.declicking = true;
        }
    }

    fn allocate_pending(&mut self, pad: usize) {
        let Some(pending) = self.pending[pad].take() else {
            return;
        };
        if let Some(index) = self.free_voice() {
            self.spawn(index, pending.sample, pending.pad, pending.position);
        } else {
            self.pending[pad] = Some(pending);
        }
    }

    fn free_voice(&self) -> Option<usize> {
        self.voices.iter().position(Option::is_none)
    }

    fn spawn(&mut self, index: usize, sample: Arc<Track>, pad: usize, position: f64) {
        self.voices[index] = Some(Voice {
            sample,
            position,
            pad,
            env: 0.0,
            releasing: false,
            declicking: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::track::ENGINE_RATE;
    use std::f32::consts::TAU;

    const ONESHOT: [PadPlayMode; PAD_COUNT] = [PadPlayMode::OneShot; PAD_COUNT];
    const NO_STARTS: [f32; PAD_COUNT] = [0.0; PAD_COUNT];

    fn dc_sample(value: f32) -> Arc<Track> {
        let samples = vec![value; ENGINE_RATE as usize * 2];
        Arc::new(Track::from_pcm("dc", ENGINE_RATE, 2, &samples).unwrap())
    }

    fn dc_sample_frames(value: f32, frames: usize) -> Arc<Track> {
        let samples = vec![value; frames * 2];
        Arc::new(Track::from_pcm("dc", ENGINE_RATE, 2, &samples).unwrap())
    }

    fn bank_with(slot: usize, sample: Arc<Track>) -> SampleBank {
        let mut bank = SampleBank::empty();
        bank.slots[slot] = Some(sample);
        bank
    }

    fn solo_pad_gains(pads: &[usize]) -> [f32; PAD_COUNT] {
        let mut gains = [0.0; PAD_COUNT];
        for &pad in pads {
            gains[pad] = 1.0;
        }
        gains
    }

    fn modes_with(pad: usize, mode: PadPlayMode) -> [PadPlayMode; PAD_COUNT] {
        let mut modes = ONESHOT;
        modes[pad] = mode;
        modes
    }

    #[test]
    fn pad_triggers_offsets_and_gains() {
        {
            // Pad gain and sends scale and route independently.
            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            let bank = bank_with(0, dc_sample(0.5));
            let mut triggers = [0; PAD_COUNT];
            triggers[0] = 1;
            let mut gains = [0.0; PAD_COUNT];
            let mut echo = [0.0; PAD_COUNT];
            let mut reverb = [0.0; PAD_COUNT];
            gains[0] = 1.0;
            echo[0] = 0.4;
            reverb[0] = 0.2;
            sampler.set_pad_targets(gains, echo, reverb);
            sampler.begin_block(&bank, &triggers, &NO_STARTS, &ONESHOT);

            let mut output = SampleOutput::default();
            for _ in 0..2_000 {
                output = sampler.next_frame();
            }
            assert!((output.dry[0] - 0.5).abs() < 0.02, "dry {}", output.dry[0]);
            assert!(
                (output.echo[0] - 0.2).abs() < 0.02,
                "echo {}",
                output.echo[0]
            );
            assert!(
                (output.reverb[0] - 0.1).abs() < 0.02,
                "reverb {}",
                output.reverb[0]
            );
            assert!(
                sampler.take_peaks()[0] > 0.4,
                "pad voice peak should follow its gain"
            );

            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            let mut bank = SampleBank::empty();
            bank.slots[0] = Some(dc_sample(0.5));
            bank.slots[1] = Some(dc_sample(0.5));
            let mut triggers = [0; PAD_COUNT];
            triggers[0] = 1;
            triggers[1] = 1;
            let mut gains = [1.0; PAD_COUNT];
            let mut echo = [0.0; PAD_COUNT];
            let mut reverb = [0.0; PAD_COUNT];
            echo[1] = 1.0;
            reverb[0] = 1.0;
            gains[2..].fill(0.0);
            sampler.set_pad_targets(gains, echo, reverb);
            sampler.begin_block(&bank, &triggers, &NO_STARTS, &ONESHOT);

            let mut output = SampleOutput::default();
            for _ in 0..2_000 {
                output = sampler.next_frame();
            }
            assert!(
                (output.dry[0] - 1.0).abs() < 0.03,
                "two pads sum dry: {}",
                output.dry[0]
            );
            assert!(
                (output.echo[0] - 0.5).abs() < 0.03,
                "pad 1 echo only: {}",
                output.echo[0]
            );
            assert!(
                (output.reverb[0] - 0.5).abs() < 0.03,
                "pad 0 reverb only: {}",
                output.reverb[0]
            );
        }
        {
            // Retrigger is finite and click free.
            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            let bank = bank_with(0, dc_sample(0.8));
            let mut triggers = [0; PAD_COUNT];
            let mut gains = [1.0; PAD_COUNT];
            gains[1..].fill(0.0);
            sampler.set_pad_targets(gains, [0.0; PAD_COUNT], [0.0; PAD_COUNT]);

            triggers[0] = 1;
            sampler.begin_block(&bank, &triggers, &NO_STARTS, &ONESHOT);
            let mut previous = 0.0f32;
            let mut peak_step = 0.0f32;
            for _ in 0..500 {
                previous = sampler.next_frame().dry[0];
            }
            triggers[0] = 2;
            sampler.begin_block(&bank, &triggers, &NO_STARTS, &ONESHOT);
            for _ in 0..500 {
                let output = sampler.next_frame();
                assert!(output.dry[0].is_finite());
                peak_step = peak_step.max((output.dry[0] - previous).abs());
                previous = output.dry[0];
            }
            assert!(peak_step < 0.1, "retrigger stepped by {peak_step}");
        }
        {
            // Oneshot starts at the exact clamped offset.
            for (frames, ratio, expected) in [
                (1_000, 0.0, 0),
                (1_000, 0.25, 250),
                (1_000, 0.5, 500),
                (1_000, 1.0, 999),
                (0, 0.5, 0),
                (1_000, f32::NAN, 0),
                (1_000, -3.0, 0),
                (1_000, 4.0, 999),
                (1_000, f32::INFINITY, 999),
            ] {
                assert_eq!(
                    start_frame_for(frames, ratio),
                    expected,
                    "{frames} x {ratio}"
                );
            }

            let frames = 20_000;
            let mut samples = vec![0.0f32; frames * 2];
            for frame in 10_000..frames {
                samples[frame * 2] = 0.5;
                samples[frame * 2 + 1] = 0.5;
            }
            let sample = Arc::new(Track::from_pcm("offset", ENGINE_RATE, 2, &samples).unwrap());
            let mut triggers = [0; PAD_COUNT];
            triggers[0] = 1;
            let mut starts = NO_STARTS;
            starts[0] = 0.5;

            // Ratio 0 plays the silent first half, so nothing sounds before the start frame.
            let mut silent = Sampler::new(ENGINE_RATE as f32);
            silent.set_pad_targets(solo_pad_gains(&[0]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
            let silent_bank = bank_with(0, Arc::clone(&sample));
            silent.begin_block(&silent_bank, &triggers, &NO_STARTS, &ONESHOT);
            for _ in 0..5_000 {
                assert_eq!(silent.next_frame().dry[0], 0.0);
            }

            // Ratio 0.5 starts in the loud second half: the intro is skipped entirely.
            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            sampler.set_pad_targets(solo_pad_gains(&[0]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
            for _ in 0..3_000 {
                sampler.next_frame();
            }
            let bank = bank_with(0, sample);
            sampler.begin_block(&bank, &triggers, &starts, &ONESHOT);
            let mut first = 0.0f32;
            for _ in 0..500 {
                first = first.max(sampler.next_frame().dry[0].abs());
            }
            assert!(first > 0.4, "the offset intro was silent: {first}");
            let mut after = 0.0f32;
            for _ in 0..1_000 {
                after = after.max(sampler.next_frame().dry[0].abs());
            }
            assert!(after > 0.45, "the offset voice stopped early: {after}");
        }
        {
            // Loops and oneshots coexist without stealing.
            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            let mut bank = SampleBank::empty();
            bank.slots[0] = Some(dc_sample_frames(0.4, 4_800));
            bank.slots[1] = Some(dc_sample_frames(0.5, 480));
            sampler.set_pad_targets(solo_pad_gains(&[0, 1]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
            let mut triggers = [0; PAD_COUNT];
            triggers[0] = 1;
            triggers[1] = 1;
            sampler.begin_block(
                &bank,
                &triggers,
                &NO_STARTS,
                &modes_with(1, PadPlayMode::Loop),
            );

            let peaks = {
                for _ in 0..1_000 {
                    sampler.next_frame();
                }
                sampler.take_peaks()
            };
            assert!(peaks[0] > 0.2, "one-shot peak {}", peaks[0]);
            assert!(peaks[1] > 0.2, "loop peak {}", peaks[1]);
            assert_eq!(sampler.voices.iter().flatten().count(), 1);
            assert!(sampler.loop_voices[1].is_some());

            // The one-shot ends; the loop keeps running on its own dedicated voice.
            let mut late = 0.0f32;
            for _ in 0..5_500 {
                late = sampler.next_frame().dry[0];
            }
            assert!(late > 0.3, "the loop was starved: {late}");
            assert_eq!(sampler.voices.iter().flatten().count(), 0);
            assert!(sampler.loop_voices[1].is_some());
        }
    }

    #[test]
    fn loop_toggles_and_mode_changes_are_clean() {
        {
            // Loop wraps without a silence gap.
            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            let frames = 480;
            let bank = bank_with(0, dc_sample_frames(0.5, frames));
            sampler.set_pad_targets(solo_pad_gains(&[0]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
            let mut triggers = [0; PAD_COUNT];
            triggers[0] = 1;
            sampler.begin_block(
                &bank,
                &triggers,
                &NO_STARTS,
                &modes_with(0, PadPlayMode::Loop),
            );

            let mut levels = Vec::new();
            for _ in 0..frames * 4 {
                levels.push(sampler.next_frame().dry[0]);
            }
            assert!(levels.iter().all(|level| level.is_finite()));
            let settled = &levels[1_000..];
            let floor = settled
                .iter()
                .fold(f32::INFINITY, |min, level| min.min(*level));
            assert!(floor > 0.35, "loop lost energy at a wrap: {floor}");
            let peak = settled.iter().fold(0.0f32, |max, level| max.max(*level));
            assert!(peak > 0.45, "loop never reached level: {peak}");
            assert!(sampler.loop_voices[0].is_some());
        }
        {
            // Loop trigger toggles off with a finite declick.
            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            let bank = bank_with(0, dc_sample_frames(0.5, 48_000));
            sampler.set_pad_targets(solo_pad_gains(&[0]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
            let mut triggers = [0; PAD_COUNT];
            triggers[0] = 1;
            sampler.begin_block(
                &bank,
                &triggers,
                &NO_STARTS,
                &modes_with(0, PadPlayMode::Loop),
            );
            let mut sounding = 0.0f32;
            for _ in 0..1_000 {
                sounding = sampler.next_frame().dry[0];
            }
            assert!(sounding > 0.4);

            triggers[0] = 2;
            sampler.begin_block(
                &bank,
                &triggers,
                &NO_STARTS,
                &modes_with(0, PadPlayMode::Loop),
            );
            // Toggling off never stacks a second loop voice on the pad.
            assert!(sampler.loop_voices[0].is_some());
            assert!(sampler.loop_voices[0].as_ref().is_some_and(|v| v.releasing));

            let mut peak = 0.0f32;
            let mut tail = 0.0f32;
            for frame in 0..480 {
                if frame == 120 {
                    // A retrigger inside the de-click window is ignored: never a second voice.
                    triggers[0] = 3;
                    sampler.begin_block(
                        &bank,
                        &triggers,
                        &NO_STARTS,
                        &modes_with(0, PadPlayMode::Loop),
                    );
                    assert!(sampler.loop_voices[0].as_ref().is_some_and(|v| v.releasing));
                    assert_eq!(sampler.loop_voices.iter().flatten().count(), 1);
                }
                let level = sampler.next_frame().dry[0];
                assert!(level.is_finite());
                peak = peak.max(level.abs());
                tail = level.abs();
            }
            assert!(
                peak <= sounding.abs() * 1.05,
                "the fade stacked energy: {peak}"
            );
            assert!(
                tail < 1.0e-3,
                "the de-click did not settle in 10 ms: {tail}"
            );
            assert!(sampler.loop_voices[0].is_none());
        }
        {
            // Oneshot trigger fades a running loop on the same pad.
            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            let bank = bank_with(0, dc_sample_frames(0.5, 48_000));
            sampler.set_pad_targets(solo_pad_gains(&[0]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
            let mut triggers = [0; PAD_COUNT];
            triggers[0] = 1;
            sampler.begin_block(
                &bank,
                &triggers,
                &NO_STARTS,
                &modes_with(0, PadPlayMode::Loop),
            );
            for _ in 0..500 {
                sampler.next_frame();
            }
            assert!(sampler.loop_voices[0].is_some());

            triggers[0] = 2;
            sampler.begin_block(&bank, &triggers, &NO_STARTS, &ONESHOT);
            assert!(
                sampler.loop_voices[0]
                    .as_ref()
                    .is_some_and(|voice| voice.releasing),
                "the loop must de-click under the one-shot"
            );
            assert_eq!(sampler.voices.iter().flatten().count(), 1);
            for _ in 0..480 {
                assert!(sampler.next_frame().dry[0].is_finite());
            }
            assert!(
                sampler.loop_voices[0].is_none(),
                "the loop did not fade out"
            );
            assert_eq!(sampler.voices.iter().flatten().count(), 1);
            assert!(
                sampler.next_frame().dry[0] > 0.4,
                "the one-shot did not replace the loop"
            );
        }
        {
            // Start change moves only the next loop wrap.
            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            let frames = 1_000;
            let mut samples = Vec::with_capacity(frames * 2);
            for frame in 0..frames {
                let level = frame as f32 / frames as f32;
                samples.push(level);
                samples.push(level);
            }
            let sample = Arc::new(Track::from_pcm("ramp", ENGINE_RATE, 2, &samples).unwrap());
            let bank = bank_with(0, sample);
            sampler.set_pad_targets(solo_pad_gains(&[0]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
            let mut triggers = [0; PAD_COUNT];
            triggers[0] = 1;
            sampler.begin_block(
                &bank,
                &triggers,
                &NO_STARTS,
                &modes_with(0, PadPlayMode::Loop),
            );
            for _ in 0..900 {
                sampler.next_frame();
            }

            let mut starts = NO_STARTS;
            starts[0] = 0.5;
            sampler.begin_block(&bank, &triggers, &starts, &modes_with(0, PadPlayMode::Loop));
            let mut levels = Vec::new();
            for _ in 0..101 {
                levels.push(sampler.next_frame().dry[0]);
            }
            // The current pass keeps running from the old position; only the wrap adopts 0.5.
            assert!(levels[0] > 0.8, "the start write jumped the position");
            assert!(levels[99] > 0.9, "the pass ended early: {}", levels[99]);
            assert!(
                (levels[100] - 0.5).abs() < 0.05,
                "wrap frame {}",
                levels[100]
            );

            // The rebuilt loop now spans [500, 999]: every later frame stays on the upper ramp.
            let mut floor = f32::INFINITY;
            for _ in 0..1_500 {
                floor = floor.min(sampler.next_frame().dry[0]);
            }
            assert!(floor > 0.45, "the new start frame was ignored: {floor}");
        }
        {
            // Mode flip mid playback finishes the current pass.
            // Loop -> OneShot: play out the pass, fade the tail, then stop. Never wrap again.
            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            let long_bank = bank_with(0, dc_sample_frames(0.5, 4_800));
            sampler.set_pad_targets(solo_pad_gains(&[0]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
            let mut triggers = [0; PAD_COUNT];
            triggers[0] = 1;
            sampler.begin_block(
                &long_bank,
                &triggers,
                &NO_STARTS,
                &modes_with(0, PadPlayMode::Loop),
            );
            let mut previous = 0.0f32;
            for _ in 0..200 {
                previous = sampler.next_frame().dry[0];
            }
            sampler.begin_block(&long_bank, &triggers, &NO_STARTS, &ONESHOT);
            let mut peak_step = 0.0f32;
            for _ in 0..6_000 {
                let current = sampler.next_frame().dry[0];
                assert!(current.is_finite());
                peak_step = peak_step.max((current - previous).abs());
                previous = current;
            }
            assert!(
                sampler.loop_voices[0].is_none(),
                "the loop wrapped after a mode flip"
            );
            assert!(peak_step < 0.02, "the one-shot tail stepped by {peak_step}");
            let mut tail = 0.0f32;
            for _ in 0..500 {
                tail = tail.max(sampler.next_frame().dry[0].abs());
            }
            assert!(tail < 1.0e-3, "the finished loop kept sounding: {tail}");

            // OneShot -> Loop: the running one-shot is not converted into a loop.
            let mut sampler = Sampler::new(ENGINE_RATE as f32);
            let bank = bank_with(0, dc_sample_frames(0.5, 480));
            sampler.set_pad_targets(solo_pad_gains(&[0]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
            sampler.begin_block(&bank, &triggers, &NO_STARTS, &ONESHOT);
            for _ in 0..100 {
                sampler.next_frame();
            }
            sampler.begin_block(
                &bank,
                &triggers,
                &NO_STARTS,
                &modes_with(0, PadPlayMode::Loop),
            );
            for _ in 0..2_500 {
                sampler.next_frame();
            }
            assert!(
                sampler.loop_voices[0].is_none(),
                "the one-shot became a loop"
            );
            let mut tail = 0.0f32;
            for _ in 0..500 {
                tail = tail.max(sampler.next_frame().dry[0].abs());
            }
            assert!(tail < 1.0e-3, "the one-shot did not stop: {tail}");
        }
    }

    fn sequence_track(rate: u32, frames: usize) -> Arc<Track> {
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let left = ((frame * 37) % 101) as f32 / 101.0 - 0.5;
            samples.push(left);
            samples.push(-left);
        }
        Arc::new(Track::from_pcm_at("sequence", rate, rate, 2, &samples).unwrap())
    }

    fn tone_track(rate: u32, seconds: f32, hz: f32) -> Arc<Track> {
        let frames = (rate as f32 * seconds) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample = (TAU * hz * frame as f32 / rate as f32).sin() * 0.8;
            samples.push(sample);
            samples.push(sample);
        }
        Arc::new(Track::from_pcm_at("tone", rate, rate, 2, &samples).unwrap())
    }

    fn frequency_from_crossings(samples: &[f32], rate: f32) -> f64 {
        let mut crossings = Vec::new();
        for (offset, pair) in samples.windows(2).enumerate() {
            let previous = pair[0];
            let current = pair[1];
            if previous <= 0.0 && current > 0.0 {
                let frac = -f64::from(previous) / (f64::from(current) - f64::from(previous));
                crossings.push(offset as f64 + frac);
            }
        }
        assert!(crossings.len() > 2, "not enough zero crossings");
        let cycles = (crossings.len() - 1) as f64;
        let period = (crossings[crossings.len() - 1] - crossings[0]) / cycles;
        f64::from(rate) / period
    }

    #[test]
    fn pads_keep_speed_and_loop_length_at_every_rate() {
        {
            // Set sample rate stops voices and keeps seen counters.
            let mut sampler = Sampler::new(48_000.0);
            let bank = bank_with(0, dc_sample_frames(0.5, 4_800));
            let mut triggers = [0; PAD_COUNT];
            triggers[0] = 1;
            sampler.set_pad_targets(solo_pad_gains(&[0]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
            sampler.begin_block(&bank, &triggers, &NO_STARTS, &ONESHOT);
            for _ in 0..200 {
                let _ = sampler.next_frame();
            }
            assert_eq!(sampler.voices.iter().flatten().count(), 1);

            sampler.set_sample_rate(44_100.0);
            assert_eq!(
                sampler.voices.iter().flatten().count(),
                0,
                "rate change must stop one-shot voices"
            );
            assert_eq!(sampler.loop_voices.iter().flatten().count(), 0);
            assert!(sampler.cue_voice.is_none());

            // The old trigger count was already seen, so it must not fire again.
            sampler.begin_block(&bank, &triggers, &NO_STARTS, &ONESHOT);
            for _ in 0..200 {
                assert_eq!(sampler.next_frame().dry, [0.0, 0.0]);
            }
            assert_eq!(sampler.voices.iter().flatten().count(), 0);

            triggers[0] = 2;
            sampler.begin_block(&bank, &triggers, &NO_STARTS, &ONESHOT);
            let mut peak = 0.0f32;
            for _ in 0..480 {
                peak = peak.max(sampler.next_frame().dry[0].abs());
            }
            assert!(peak > 0.1, "a new trigger after the rate change must play");
        }
        {
            // Pads play at the right speed and tone at every rate pair.
            let tracks = [
                tone_track(44_100, 0.5, 1_000.0),
                tone_track(48_000, 0.5, 1_000.0),
            ];
            let mut durations = [[0.0f64; 2]; 2];
            let mut frequencies = [[0.0f64; 2]; 2];
            for (track_index, track) in tracks.iter().enumerate() {
                for (engine_index, engine_rate) in [44_100u32, 48_000].into_iter().enumerate() {
                    let mut sampler = Sampler::new(engine_rate as f32);
                    let bank = bank_with(0, Arc::clone(track));
                    let mut triggers = [0; PAD_COUNT];
                    triggers[0] = 1;
                    sampler.set_pad_targets(
                        solo_pad_gains(&[0]),
                        [0.0; PAD_COUNT],
                        [0.0; PAD_COUNT],
                    );
                    sampler.begin_block(&bank, &triggers, &NO_STARTS, &ONESHOT);
                    let tone_start = (engine_rate as f32 * 0.05) as usize;
                    let tone_end = (engine_rate as f32 * 0.35) as usize;
                    let mut frames = 0usize;
                    let mut tone = Vec::new();
                    for _ in 0..((engine_rate as f32 * 1.5) as usize) {
                        if sampler.voices.iter().all(Option::is_none) {
                            break;
                        }
                        let out = sampler.next_frame();
                        if frames >= tone_start && frames < tone_end {
                            tone.push(out.dry[0]);
                        }
                        frames += 1;
                    }
                    durations[track_index][engine_index] = frames as f64 / f64::from(engine_rate);
                    frequencies[track_index][engine_index] =
                        frequency_from_crossings(&tone, engine_rate as f32);
                }
            }
            let reference = durations[1][1];
            for group in &durations {
                for &duration in group {
                    assert!(
                        (duration - reference).abs() < 0.001,
                        "durations differed: {durations:?}"
                    );
                }
            }
            let reference_hz = frequencies[1][1];
            assert!(
                (reference_hz - 1_000.0).abs() / 1_000.0 < 0.001,
                "reference tone was {reference_hz} Hz"
            );
            for group in &frequencies {
                for &hz in group {
                    assert!(
                        (hz - reference_hz).abs() / reference_hz < 0.001,
                        "tone frequency differed: {frequencies:?}"
                    );
                }
            }
        }
        {
            // Loops do not drift over twenty passes and match pad rate.
            let tracks = [
                (44_100u32, sequence_track(44_100, 1_000)),
                (48_000u32, sequence_track(48_000, 1_088)),
            ];
            for (track_rate, track) in &tracks {
                for engine_rate in [44_100u32, 48_000] {
                    let mut sampler = Sampler::new(engine_rate as f32);
                    let bank = bank_with(0, Arc::clone(track));
                    let mut triggers = [0; PAD_COUNT];
                    triggers[0] = 1;
                    sampler.set_pad_targets(
                        solo_pad_gains(&[0]),
                        [0.0; PAD_COUNT],
                        [0.0; PAD_COUNT],
                    );
                    sampler.begin_block(
                        &bank,
                        &triggers,
                        &NO_STARTS,
                        &modes_with(0, PadPlayMode::Loop),
                    );
                    let frames =
                        (20.0 * track.duration() * f64::from(engine_rate)).round() as usize;
                    for _ in 0..frames {
                        let _ = sampler.next_frame();
                    }
                    let voice = sampler.loop_voices[0].as_ref().expect("loop voice");
                    let length = voice.sample.frames() as f64;
                    let remainder = voice.position.rem_euclid(length);
                    let distance = remainder.min(length - remainder);
                    assert!(
                        distance < 2.0,
                        "track {track_rate} on engine {engine_rate}: drifted {distance} frames after 20 loops"
                    );
                    assert!(
                        voice.position.is_finite(),
                        "track {track_rate} on engine {engine_rate}: invalid loop position"
                    );
                }
            }
        }
        {
            // Equal rates keep the exact integer sample path.
            for rate in [44_100u32, 48_000] {
                let frames = 1_000usize;
                let track = sequence_track(rate, frames);
                let mut sampler = Sampler::new(rate as f32);
                let bank = bank_with(0, Arc::clone(&track));
                let mut triggers = [0; PAD_COUNT];
                triggers[0] = 1;
                sampler.set_pad_targets(solo_pad_gains(&[0]), [0.0; PAD_COUNT], [0.0; PAD_COUNT]);
                sampler.gains[0].snap(1.0);
                sampler.begin_block(
                    &bank,
                    &triggers,
                    &NO_STARTS,
                    &modes_with(0, PadPlayMode::Loop),
                );
                if let Some(voice) = sampler.loop_voices[0].as_mut() {
                    voice.env = 1.0;
                }
                for index in 0..frames * 2 + 17 {
                    let out = sampler.next_frame();
                    let expected = track.frame((index % frames) as u64)[0];
                    assert_eq!(
                        out.dry[0].to_bits(),
                        expected.to_bits(),
                        "rate {rate}: frame {index} was not the exact source sample"
                    );
                }
            }
        }
    }
}
