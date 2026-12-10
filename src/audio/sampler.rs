//! One-shot sample pad bank with a small polyphonic voice pool and click-free envelopes.

#![allow(dead_code)]

use super::biquad::Smoothed;
use super::track::Track;
use std::sync::Arc;

pub const PAD_COUNT: usize = 8;
const VOICE_COUNT: usize = 24;
const ENV_SECONDS: f32 = 0.003;
const RELEASE_SECONDS: f32 = 0.004;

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
}

struct Pending {
    sample: Arc<Track>,
    pad: usize,
}

struct Voice {
    sample: Arc<Track>,
    position: u64,
    pad: usize,
    env: f32,
    releasing: bool,
}

pub struct Sampler {
    voices: [Option<Voice>; VOICE_COUNT],
    pending: [Option<Pending>; PAD_COUNT],
    last_triggers: [u64; PAD_COUNT],
    gains: [Smoothed; PAD_COUNT],
    echo_sends: [Smoothed; PAD_COUNT],
    reverb_sends: [Smoothed; PAD_COUNT],
    peaks: [f32; PAD_COUNT],
    sample_rate: f32,
    env_coeff: f32,
    release_frames: u64,
}

impl Sampler {
    pub fn new(sample_rate: f32) -> Self {
        let env_coeff = 1.0 - (-1.0 / (ENV_SECONDS * sample_rate)).exp();
        Self {
            voices: std::array::from_fn(|_| None),
            pending: std::array::from_fn(|_| None),
            last_triggers: [0; PAD_COUNT],
            gains: std::array::from_fn(|_| Smoothed::with_coeff(0.75, 0.002)),
            echo_sends: std::array::from_fn(|_| Smoothed::with_coeff(0.25, 0.002)),
            reverb_sends: std::array::from_fn(|_| Smoothed::with_coeff(0.0, 0.002)),
            peaks: [0.0; PAD_COUNT],
            sample_rate,
            env_coeff,
            release_frames: (RELEASE_SECONDS * sample_rate).round() as u64,
        }
    }

    pub fn set_pad_targets(
        &mut self,
        gains: [f32; PAD_COUNT],
        echo_sends: [f32; PAD_COUNT],
        reverb_sends: [f32; PAD_COUNT],
    ) {
        for pad in 0..PAD_COUNT {
            self.gains[pad].set(gains[pad].clamp(0.0, 1.5));
            self.echo_sends[pad].set(echo_sends[pad].clamp(0.0, 1.0));
            self.reverb_sends[pad].set(reverb_sends[pad].clamp(0.0, 1.0));
        }
    }

    /// Observes new pad triggers and starts or queues one voice per trigger.
    pub fn begin_block(&mut self, bank: &SampleBank, triggers: &[u64; PAD_COUNT]) {
        self.peaks = [0.0; PAD_COUNT];
        for (pad, &trigger) in triggers.iter().enumerate() {
            if trigger != self.last_triggers[pad] {
                self.last_triggers[pad] = trigger;
                if let Some(sample) = bank.slots[pad].as_ref().cloned() {
                    self.start_or_queue(sample, pad);
                }
            }
            self.allocate_pending(pad);
        }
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
            let Some(voice) = &mut self.voices[index] else {
                continue;
            };
            let frames = voice.sample.frames();
            if voice.position >= frames
                || (!voice.releasing
                    && frames > self.release_frames
                    && voice.position + self.release_frames >= frames)
            {
                voice.releasing = true;
            }

            let sample = if voice.position < frames {
                let sample = voice.sample.frame(voice.position);
                voice.position += 1;
                sample
            } else {
                [0.0, 0.0]
            };

            let target = if voice.releasing { 0.0 } else { 1.0 };
            voice.env += (target - voice.env) * self.env_coeff;
            let pad = voice.pad;
            let gain = voice.env * gains[pad];
            let left = sample[0] * gain;
            let right = sample[1] * gain;

            output.dry[0] += left;
            output.dry[1] += right;
            output.echo[0] += left * echo_sends[pad];
            output.echo[1] += right * echo_sends[pad];
            output.reverb[0] += left * reverb_sends[pad];
            output.reverb[1] += right * reverb_sends[pad];
            self.peaks[pad] = self.peaks[pad].max(left.abs().max(right.abs()));

            let finished = voice.releasing && voice.env < 0.0001;
            if finished {
                self.voices[index] = None;
            }
        }

        for pad in 0..PAD_COUNT {
            self.allocate_pending(pad);
        }
        output
    }

    pub fn take_peaks(&mut self) -> [f32; PAD_COUNT] {
        std::mem::take(&mut self.peaks)
    }

    fn start_or_queue(&mut self, sample: Arc<Track>, pad: usize) {
        if let Some(index) = self.free_voice() {
            self.spawn(index, sample, pad);
        } else {
            // The pool is busy: keep the newest trigger and start it as soon as a
            // release fade frees a voice. This is the click-free "steal" path.
            self.pending[pad] = Some(Pending { sample, pad });
        }
    }

    fn allocate_pending(&mut self, pad: usize) {
        if self.pending[pad].is_none() {
            return;
        }
        if let Some(index) = self.free_voice() {
            let Some(pending) = self.pending[pad].take() else {
                return;
            };
            self.spawn(index, pending.sample, pending.pad);
        }
    }

    fn free_voice(&self) -> Option<usize> {
        self.voices.iter().position(Option::is_none)
    }

    fn spawn(&mut self, index: usize, sample: Arc<Track>, pad: usize) {
        self.voices[index] = Some(Voice {
            sample,
            position: 0,
            pad,
            env: 0.0,
            releasing: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::track::ENGINE_RATE;

    fn dc_sample(value: f32) -> Arc<Track> {
        let samples = vec![value; ENGINE_RATE as usize * 2];
        Arc::new(Track::from_pcm("dc", ENGINE_RATE, 2, &samples).unwrap())
    }

    fn bank_with(slot: usize, sample: Arc<Track>) -> SampleBank {
        let mut bank = SampleBank::empty();
        bank.slots[slot] = Some(sample);
        bank
    }

    #[test]
    fn pad_gain_and_sends_scale_the_voice() {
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
        sampler.begin_block(&bank, &triggers);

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
        assert!(sampler.take_peaks()[0] > 0.4);
    }

    #[test]
    fn pad_sends_are_independent() {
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
        sampler.begin_block(&bank, &triggers);

        let mut output = SampleOutput::default();
        for _ in 0..2_000 {
            output = sampler.next_frame();
        }
        assert!((output.dry[0] - 1.0).abs() < 0.03, "dry {}", output.dry[0]);
        assert!(
            (output.echo[0] - 0.5).abs() < 0.03,
            "echo {}",
            output.echo[0]
        );
        assert!(
            (output.reverb[0] - 0.5).abs() < 0.03,
            "reverb {}",
            output.reverb[0]
        );
    }

    #[test]
    fn retrigger_is_finite_and_click_free() {
        let mut sampler = Sampler::new(ENGINE_RATE as f32);
        let bank = bank_with(0, dc_sample(0.8));
        let mut triggers = [0; PAD_COUNT];
        let mut gains = [1.0; PAD_COUNT];
        gains[1..].fill(0.0);
        sampler.set_pad_targets(gains, [0.0; PAD_COUNT], [0.0; PAD_COUNT]);

        triggers[0] = 1;
        sampler.begin_block(&bank, &triggers);
        let mut previous = 0.0f32;
        let mut peak_step = 0.0f32;
        for _ in 0..500 {
            previous = sampler.next_frame().dry[0];
        }
        triggers[0] = 2;
        sampler.begin_block(&bank, &triggers);
        for _ in 0..500 {
            let output = sampler.next_frame();
            assert!(output.dry[0].is_finite());
            peak_step = peak_step.max((output.dry[0] - previous).abs());
            previous = output.dry[0];
        }
        assert!(peak_step < 0.1, "retrigger stepped by {peak_step}");
    }
}
