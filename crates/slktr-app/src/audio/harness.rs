//! Offline render harness for DSP, per-deck source and parameter-boundary tests.
//!
//! It constructs the same graph the output callback uses, but drives it synchronously without
//! opening an audio device. Both decks own an independent simulated capture ring, so FILE/LIVE
//! routing and vinyl backspin can be exercised without a sound card.

use super::demo;
use super::engine::{Dsp, Shared};
use super::input::{InputBus, InputStats};
use super::meter::MeterFrame;
use super::track::{ENGINE_RATE, Track};
use crate::params::ParamStore;
use std::collections::VecDeque;
use std::sync::Arc;

pub(crate) struct OfflineGraph {
    pub params: Arc<ParamStore>,
    shared: Shared,
    dsp: Dsp,
    input_producers: [rtrb::Producer<f32>; 2],
    mic_producer: rtrb::Producer<f32>,
    /// Simulated capture backlog delivered just ahead of each render block. Feeding it at block
    /// cadence preserves the jitter-buffer contract instead of preloading seconds of latency
    /// that the live-input servo would correctly trim away.
    pending_inputs: [VecDeque<f32>; 2],
    pending_mic: VecDeque<f32>,
    input_stats: [Arc<InputStats>; 2],
}

impl OfflineGraph {
    pub(crate) fn new() -> Self {
        Self::at_rate(ENGINE_RATE)
    }

    /// A graph whose mixer runs at `sample_rate`, changed the way a device change does it.
    pub(crate) fn at_rate(sample_rate: u32) -> Self {
        let params = Arc::new(ParamStore::new());
        let shared = Shared::new(params.clone());
        let (producer_a, consumer_a) = super::input::input_ring();
        let (producer_b, consumer_b) = super::input::input_ring();
        let (producer_mic, consumer_mic) = super::input::input_ring();
        let stats_a = Arc::new(InputStats::default());
        let stats_b = Arc::new(InputStats::default());
        let stats_mic = Arc::new(InputStats::default());
        let mut dsp = Dsp::new(
            [
                InputBus::new(consumer_a, stats_a.clone()),
                InputBus::new(consumer_b, stats_b.clone()),
            ],
            InputBus::new(consumer_mic, stats_mic),
        );
        dsp.set_sample_rate(sample_rate);
        shared.publish_sample_rate(sample_rate);
        Self {
            params,
            shared,
            dsp,
            input_producers: [producer_a, producer_b],
            mic_producer: producer_mic,
            pending_inputs: [VecDeque::new(), VecDeque::new()],
            pending_mic: VecDeque::new(),
            input_stats: [stats_a, stats_b],
        }
    }

    /// Moves the running graph to another rate between two blocks.
    pub(crate) fn set_sample_rate(&mut self, sample_rate: u32) {
        self.dsp.set_sample_rate(sample_rate);
        self.shared.publish_sample_rate(sample_rate);
    }

    /// Queues interleaved stereo samples for one deck's simulated capture stream. The next
    /// render calls deliver them at block cadence, like a real capture callback.
    pub(crate) fn push_deck_input(&mut self, deck: usize, samples: &[f32]) {
        assert!(deck < 2, "deck {deck} has no capture ring");
        self.pending_inputs[deck].extend(samples.iter().copied());
    }

    /// Queues interleaved stereo samples for the dedicated Mic capture stream.
    pub(crate) fn push_mic_input(&mut self, samples: &[f32]) {
        self.pending_mic.extend(samples.iter().copied());
    }

    pub(crate) fn set_mic_ptt_hold(&mut self, held: bool) {
        self.shared.set_mic_ptt_hold(held);
    }

    pub(crate) fn deck_input_underruns(&self, deck: usize) -> u64 {
        self.input_stats[deck].underruns()
    }

    pub(crate) fn load_demo(&mut self) -> Result<(), String> {
        self.shared.set_track(demo::make()?);
        Ok(())
    }

    pub(crate) fn set_track(&mut self, track: Track) {
        self.shared.set_track(track);
    }

    pub(crate) fn set_deck_track(&mut self, deck: usize, track: Track) {
        self.shared.set_deck_track(deck, track);
    }

    pub(crate) fn set_sample(&mut self, slot: usize, track: Track) {
        self.shared.set_sample(slot, track);
    }

    pub(crate) fn trigger_sample(&mut self, slot: usize) {
        self.shared.trigger_sample_now(slot);
    }

    pub(crate) fn play(&mut self) {
        self.shared.set_playing(true);
    }

    pub(crate) fn play_deck(&mut self, deck: usize) {
        self.shared.set_deck_playing(deck, true);
    }

    pub(crate) fn pause_deck(&mut self, deck: usize) {
        self.shared.set_deck_playing(deck, false);
    }

    pub(crate) fn set_deck_live(&mut self, deck: usize, live: bool) {
        self.shared.set_deck_live(deck, live);
    }

    pub(crate) fn set_deck_fx_hold(&mut self, deck: usize, held: bool) {
        self.shared.set_deck_fx_hold(deck, held);
    }

    pub(crate) fn set_deck_position(&mut self, deck: usize, frame: u64) {
        self.shared.set_deck_position(deck, frame);
    }

    pub(crate) fn set_deck_cue(&mut self, deck: usize, seconds: f32) {
        self.shared.set_deck_cue_seconds(deck, seconds);
    }

    pub(crate) fn request_backspin(&mut self, deck: usize) -> bool {
        self.shared.request_backspin(deck)
    }

    pub(crate) fn cancel_backspin(&mut self, deck: usize) {
        self.shared.play_out_of_backspin(deck);
    }

    pub(crate) fn backspinning(&self, deck: usize) -> bool {
        self.shared.is_backspinning(deck)
    }

    pub(crate) fn deck_is_playing(&self, deck: usize) -> bool {
        self.shared.deck_is_playing(deck)
    }

    pub(crate) fn render_into(&mut self, output: &mut [f32]) {
        // Deliver at most one output block's worth of capture samples per deck before rendering,
        // keeping the live ring at a realistic one-block-ahead cadence.
        let max_samples = output.len();
        for deck in 0..2 {
            let mut pushed = 0usize;
            while pushed < max_samples {
                let Some(sample) = self.pending_inputs[deck].pop_front() else {
                    break;
                };
                if self.input_producers[deck].push(sample).is_err() {
                    self.pending_inputs[deck].push_front(sample);
                    break;
                }
                pushed += 1;
            }
        }
        let mut pushed_mic = 0usize;
        while pushed_mic < max_samples {
            let Some(sample) = self.pending_mic.pop_front() else {
                break;
            };
            if self.mic_producer.push(sample).is_err() {
                self.pending_mic.push_front(sample);
                break;
            }
            pushed_mic += 1;
        }
        self.dsp.render(&self.shared, output, 2);
    }

    pub(crate) fn render_frames(&mut self, frames: usize) -> Vec<f32> {
        let mut output = vec![0.0f32; frames * 2];
        self.render_into(&mut output);
        output
    }

    pub(crate) fn render_seconds(&mut self, seconds: f32) -> Vec<f32> {
        let frames = (seconds * self.shared.sample_rate() as f32)
            .round()
            .max(0.0) as usize;
        self.render_frames(frames)
    }

    pub(crate) fn position_seconds(&self) -> f64 {
        self.position_deck_seconds(0)
    }

    pub(crate) fn position_deck_seconds(&self, deck: usize) -> f64 {
        self.shared.deck_position_seconds(deck)
    }

    pub(crate) fn meters(&self) -> MeterFrame {
        self.shared.meter_values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::siren::{Siren, SirenLfoShape, SirenWaveform};
    use crate::audio::track::ENGINE_RATES;
    use crate::params::{IsolatorMode, ParamId};
    use crate::preset::{ModuleKind, factory_presets};
    use std::f32::consts::TAU;

    fn set_unity(graph: &OfflineGraph) {
        graph.params.set(ParamId::MASTER_GAIN, 0.0);
        // Legacy signal-path tests address Deck A, so park the crossfader fully left.
        graph.params.set(ParamId::CROSSFADER, -1.0);
        graph.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
        for deck in 0..2 {
            graph.params.set(ParamId::DECK_SOURCES[deck], 0.0);
        }
        graph.params.set_bool(ParamId::FILTER_ENABLED, false);
        graph.params.set_bool(ParamId::SIREN_TRIGGER, false);
        graph.params.set_bool(ParamId::COLOR_FILTER_ENABLED, false);
        graph.params.set_bool(ParamId::BUS_GLUE_ENABLED, false);
        for deck in 0..2 {
            graph.params.set_bool(ParamId::DECK_FX_ENABLED[deck], true);
        }
        // Cue tests describe the monitor bus at unity; the headphone trim is tested separately.
        graph.params.set(ParamId::PHONES_LEVEL, 1.0);
        graph.params.set(ParamId::ECHO_RETURN, 0.0);
        graph.params.set(ParamId::REVERB_RETURN, 0.0);
        for deck in 0..2 {
            for band in 0..4 {
                graph.params.set(ParamId::BAND_GAINS[deck][band], 0.0);
                graph
                    .params
                    .set_bool(ParamId::BAND_KILLS[deck][band], false);
                graph
                    .params
                    .set_bool(ParamId::BAND_KILL_MOMENTARIES[deck][band], false);
            }
            graph.params.set(ParamId::DECK_ECHO_SENDS[deck], 0.0);
            graph.params.set(ParamId::DECK_REVERB_SENDS[deck], 0.0);
        }
    }

    fn sine_track(frequency: f32, seconds: f32) -> Track {
        sine_track_amp(frequency, seconds, 0.05)
    }

    fn sine_track_amp(frequency: f32, seconds: f32, amplitude: f32) -> Track {
        let frames = (seconds * ENGINE_RATE as f32) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample = (TAU * frequency * frame as f32 / ENGINE_RATE as f32).sin() * amplitude;
            samples.push(sample);
            samples.push(sample);
        }
        Track::from_pcm("sine", ENGINE_RATE, 2, &samples).unwrap()
    }

    fn panned_track(frequency: f32, seconds: f32, left_amp: f32, right_amp: f32) -> Track {
        let frames = (seconds * ENGINE_RATE as f32) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample = (TAU * frequency * frame as f32 / ENGINE_RATE as f32).sin();
            samples.push(sample * left_amp);
            samples.push(sample * right_amp);
        }
        Track::from_pcm("panned", ENGINE_RATE, 2, &samples).unwrap()
    }

    fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
    }

    /// Renders `blocks` short buffers so live-input blocks stay under `MAX_INPUT_BLOCK_FRAMES`.
    fn render_blocks(graph: &mut OfflineGraph, blocks: usize, frames: usize) -> Vec<f32> {
        let mut buffer = vec![0.0f32; frames * 2];
        let mut output = Vec::with_capacity(blocks * frames * 2);
        for _ in 0..blocks {
            graph.render_into(&mut buffer);
            output.extend_from_slice(&buffer);
        }
        output
    }

    fn assert_finite_bounded(output: &[f32], context: &str) {
        assert!(
            output
                .iter()
                .all(|sample| sample.is_finite() && sample.abs() <= 1.0),
            "{context} produced a non-finite or limiter-breaking sample"
        );
    }

    /// Routes both decks through the same post-isolator send level.
    fn set_deck_sends(graph: &OfflineGraph, echo: f32, reverb: f32) {
        for deck in 0..2 {
            graph.params.set(ParamId::DECK_ECHO_SENDS[deck], echo);
            graph.params.set(ParamId::DECK_REVERB_SENDS[deck], reverb);
        }
    }

    fn close_music_filter(graph: &OfflineGraph) {
        graph.params.set_bool(ParamId::FILTER_ENABLED, true);
        graph.params.set(ParamId::FILTER_CUTOFF_HZ, 40.0);
        graph.params.set(ParamId::FILTER_MODE, 0.0);
        graph.params.set(ParamId::DUB_FILTER_ROUTING, 0.0);
    }

    fn render_sample_case(
        kill_all_bands: bool,
        through_kills: bool,
        gain: f32,
        echo_send: f32,
        reverb_send: f32,
        echo_return: f32,
        reverb_return: f32,
    ) -> Vec<f32> {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        if kill_all_bands {
            for index in 0..4 {
                graph.params.set_bool(ParamId::BAND_KILL[index], true);
            }
        }
        graph
            .params
            .set_bool(ParamId::SAMPLER_THROUGH_KILLS, through_kills);
        graph.params.set(ParamId::SAMPLE_GAIN[0], gain);
        graph.params.set(ParamId::SAMPLE_ECHO_SEND[0], echo_send);
        graph
            .params
            .set(ParamId::SAMPLE_REVERB_SEND[0], reverb_send);
        graph.params.set(ParamId::ECHO_RETURN, echo_return);
        graph.params.set(ParamId::REVERB_RETURN, reverb_return);
        graph.params.set(ParamId::ECHO_TIME_MS, 20.0);
        graph.params.set(ParamId::ECHO_FEEDBACK, 0.0);
        graph.set_sample(0, sine_track_amp(220.0, 2.0, 0.5));
        let _ = graph.render_seconds(0.4);
        graph.trigger_sample(0);
        graph.render_seconds(0.2)
    }

    fn render_pad_tail(
        gain: f32,
        echo_send: f32,
        reverb_send: f32,
        echo_return: f32,
        reverb_return: f32,
    ) -> Vec<f32> {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set_bool(ParamId::SAMPLER_THROUGH_KILLS, false);
        graph.params.set(ParamId::SAMPLE_GAIN[0], gain);
        graph.params.set(ParamId::SAMPLE_ECHO_SEND[0], echo_send);
        graph
            .params
            .set(ParamId::SAMPLE_REVERB_SEND[0], reverb_send);
        graph.params.set(ParamId::ECHO_RETURN, echo_return);
        graph.params.set(ParamId::REVERB_RETURN, reverb_return);
        graph.params.set(ParamId::ECHO_TIME_MS, 30.0);
        graph.params.set(ParamId::ECHO_FEEDBACK, 0.6);
        graph.params.set(ParamId::REVERB_DECAY, 0.7);
        graph.set_sample(0, sine_track_amp(220.0, 0.05, 0.5));
        let _ = graph.render_seconds(0.3);
        graph.trigger_sample(0);
        graph.render_seconds(0.5)
    }

    fn render_siren_case(
        waveform: usize,
        echo_return: f32,
        reverb_return: f32,
        trigger: bool,
    ) -> Vec<f32> {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set(ParamId::SIREN_WAVEFORM, waveform as f32);
        graph.params.set(ParamId::SIREN_PITCH_HZ, 220.0);
        graph.params.set(ParamId::SIREN_RATE_HZ, 0.0);
        graph.params.set(ParamId::SIREN_DEPTH, 0.0);
        graph.params.set(ParamId::SIREN_DRY, 1.0);
        graph.params.set(ParamId::SIREN_ECHO_SEND, 1.0);
        graph.params.set(ParamId::SIREN_REVERB_SEND, 1.0);
        graph.params.set(ParamId::ECHO_RETURN, echo_return);
        graph.params.set(ParamId::REVERB_RETURN, reverb_return);
        graph.params.set(ParamId::ECHO_TIME_MS, 20.0);
        graph.params.set(ParamId::ECHO_FEEDBACK, 0.0);
        graph.params.set_bool(ParamId::SIREN_TRIGGER, trigger);
        graph.render_seconds(0.2)
    }

    /// Drives a bare siren at full depth and reports the pitch extremes it reached.
    fn siren_pitch_range(
        shape: SirenLfoShape,
        waveform: SirenWaveform,
        base_hz: f32,
        rate_hz: f32,
        seconds: f32,
    ) -> (f32, f32) {
        let mut siren = Siren::new(ENGINE_RATE as f32);
        siren.set_waveform(waveform);
        siren.set_lfo_shape(shape);
        let frames = (seconds * ENGINE_RATE as f32) as usize;
        let mut low = f32::INFINITY;
        let mut high = 0.0f32;
        for _ in 0..frames {
            let _ = siren.process(true, base_hz, rate_hz, 1.0);
            let pitch = siren.last_pitch_hz();
            low = low.min(pitch);
            high = high.max(pitch);
        }
        (low, high)
    }

    /// Renders one short, repeatable fire/release/fire siren gesture through the graph.
    fn render_siren_trigger_sequence() -> Vec<f32> {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set(ParamId::SIREN_WAVEFORM, 2.0);
        graph.params.set(ParamId::SIREN_LFO_SHAPE, 2.0);
        graph.params.set(ParamId::SIREN_PITCH_HZ, 330.0);
        graph.params.set(ParamId::SIREN_RATE_HZ, 3.0);
        graph.params.set(ParamId::SIREN_DEPTH, 1.0);
        graph.params.set(ParamId::SIREN_DRY, 1.0);
        graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
        let mut output = graph.render_seconds(0.12);
        graph.params.set_bool(ParamId::SIREN_TRIGGER, false);
        output.extend(graph.render_seconds(0.08));
        graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
        output.extend(graph.render_seconds(0.2));
        output
    }

    #[test]
    fn master_bus_smooths_limits_and_glues() {
        // Master smoothing decays instead of stepping.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_track(sine_track_amp(1_000.0, 1.0, 0.25));
            graph.play();
            let _ = graph.render_frames(512);
            graph.params.set(ParamId::MASTER_GAIN, -60.0);
            let after = graph.render_frames(1_024);
            let first = rms(&after[..128]);
            let last = rms(&after[after.len() - 128..]);
            assert!(after.iter().all(|sample| sample.is_finite()));
            assert!(first > 0.05, "the first block should not jump to silence");
            assert!(
                last < first * 0.5,
                "the master smoother should decay: {first} -> {last}"
            );
        }

        // Limiter contains hot bus and impulse.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_track(sine_track_amp(80.0, 0.5, 8.0));
            graph.play();
            let output = graph.render_seconds(0.5);
            let ceiling_db = graph.params.get(ParamId::LIMITER_CEILING);
            let ceiling = 10.0f32.powf(ceiling_db / 20.0);
            let peak = output
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!(
                output.iter().all(|sample| sample.is_finite()),
                "hot bus limiter output must stay finite"
            );
            assert!(
                peak <= ceiling + 1.0e-5,
                "limiter peak {peak} exceeded ceiling {ceiling}"
            );
            let frame = graph.meters();
            assert!(
                frame.gain_reduction_db > 0.5,
                "expected positive gain reduction, got {}",
                frame.gain_reduction_db
            );
            assert!(frame.clipped, "hot bus should report clipping");

            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            let mut samples = vec![0.0f32; 4_800 * 2];
            samples[0] = 8.0;
            samples[1] = 8.0;
            graph.set_track(Track::from_pcm("impulse", ENGINE_RATE, 2, &samples).unwrap());
            graph.play();
            let output = graph.render_seconds(0.2);
            let ceiling = 10.0f32.powf(graph.params.get(ParamId::LIMITER_CEILING) / 20.0);
            let peak = output
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!(
                output.iter().all(|sample| sample.is_finite()),
                "hot impulse limiter output must stay finite"
            );
            assert!(peak <= ceiling + 1.0e-5, "impulse peak {peak} > {ceiling}");
            assert!(
                graph.meters().gain_reduction_db > 0.0,
                "hot impulse should report gain reduction"
            );
        }

        // Bus glue compresses whatever deck fx says and mix zero restores the dry level.
        {
            for deck_fx in [false, true] {
                let mut graph = OfflineGraph::new();
                set_unity(&graph);
                graph.params.set_bool(ParamId::DECK_A_FX_ENABLED, deck_fx);
                graph.set_track(sine_track_amp(220.0, 5.0, 0.3));
                graph.play();
                let _ = graph.render_seconds(0.5); // settle the FX gate and deck path
                let dry = rms(&graph.render_seconds(0.5));

                graph.params.set_bool(ParamId::BUS_GLUE_ENABLED, true);
                graph.params.set(ParamId::BUS_GLUE_THRESHOLD_DB, -30.0);
                graph.params.set(ParamId::BUS_GLUE_MIX, 1.0);
                let _ = graph.render_seconds(1.0); // settle the compressor
                let _ = graph.meters(); // start a fresh hold window
                let glued = graph.render_seconds(0.5);
                let meters = graph.meters();
                assert_finite_bounded(&glued, "bus glue");
                let glued = rms(&glued);
                assert!(
                    glued > 0.0 && glued < dry * 0.6,
                    "deck FX {deck_fx}: dry {dry} vs glued {glued}"
                );
                assert!(
                    meters.glue_gain_reduction_db > 1.0,
                    "expected Bus Glue GR, got {} dB",
                    meters.glue_gain_reduction_db
                );
                assert!(
                    meters.gain_reduction_db >= meters.glue_gain_reduction_db - 1.0e-4,
                    "master GR {} must include glue GR {}",
                    meters.gain_reduction_db,
                    meters.glue_gain_reduction_db
                );

                graph.params.set(ParamId::BUS_GLUE_MIX, 0.0);
                let _ = graph.render_seconds(1.0); // release the compressor and the mix smoother
                let bypassed = graph.render_seconds(0.5);
                assert_finite_bounded(&bypassed, "bus glue mix 0");
                let bypassed = rms(&bypassed);
                assert!(
                    (bypassed - dry).abs() < 2.0e-3,
                    "mix 0 should restore the dry master: dry {dry} vs bypassed {bypassed}"
                );
            }
        }
    }

    /// 1 kHz stereo sine track at `amplitude` (passes the 10 Hz master DC blocker at unity).
    fn tone_track(amplitude: f32, seconds: f32) -> Track {
        sine_track_amp(1_000.0, seconds, amplitude)
    }

    /// Interleaved stereo 1 kHz sine samples for simulated live/mic capture rings.
    fn tone_samples(amplitude: f32, seconds: f32) -> Vec<f32> {
        let frames = (seconds * ENGINE_RATE as f32) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample = (TAU * 1_000.0 * frame as f32 / ENGINE_RATE as f32).sin() * amplitude;
            samples.push(sample);
            samples.push(sample);
        }
        samples
    }

    /// Equivalent peak amplitude (`RMS * sqrt(2)`) of each stereo channel over the final `seconds`.
    fn settled_levels(output: &[f32], seconds: f32) -> (f32, f32) {
        let frames = (seconds * ENGINE_RATE as f32) as usize;
        let total_frames = output.len() / 2;
        let start = total_frames.saturating_sub(frames);
        let mut left_sq = 0.0f64;
        let mut right_sq = 0.0f64;
        for frame in start..total_frames {
            let l = f64::from(output[frame * 2]);
            let r = f64::from(output[frame * 2 + 1]);
            left_sq += l * l;
            right_sq += r * r;
        }
        let count = (total_frames - start).max(1) as f64;
        (
            ((left_sq / count).sqrt() * std::f64::consts::SQRT_2) as f32,
            ((right_sq / count).sqrt() * std::f64::consts::SQRT_2) as f32,
        )
    }

    fn crossfade_level(position: f32, curve: f32) -> (f32, f32) {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, tone_track(0.1, 2.0));
        graph.set_deck_track(1, tone_track(0.2, 2.0));
        graph.params.set(ParamId::CROSSFADER, position);
        graph.params.set(ParamId::CROSSFADER_CURVE, curve);
        graph.play_deck(0);
        graph.play_deck(1);
        let output = graph.render_seconds(0.5);
        settled_levels(&output, 0.15)
    }

    fn cue_split_levels(
        split: bool,
        cue_a: bool,
        cue_b: bool,
        cue_mix: f32,
        deck_b_level: f32,
        crossfader: f32,
    ) -> (f32, f32) {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, tone_track(0.1, 2.0));
        graph.set_deck_track(1, tone_track(deck_b_level, 2.0));
        graph.params.set(ParamId::CROSSFADER, crossfader);
        graph.params.set_bool(ParamId::CUE_SPLIT_MONO, split);
        graph.params.set_bool(ParamId::DECK_A_CUE, cue_a);
        graph.params.set_bool(ParamId::DECK_B_CUE, cue_b);
        graph.params.set(ParamId::CUE_MIX, cue_mix);
        graph.play_deck(0);
        graph.play_deck(1);
        let output = graph.render_seconds(0.5);
        settled_levels(&output, 0.15)
    }

    #[test]
    fn live_and_file_decks_stay_independent() {
        // Deck a live follows its gain isolator kills and crossfader.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_deck_live(0, true);
            graph.set_deck_track(1, tone_track(0.05, 10.0));
            graph.play_deck(1);
            // Three seconds of stereo 1 kHz sine into Deck A's simulated capture ring.
            graph.push_deck_input(0, &tone_samples(0.2, 3.0));

            // Deck A LIVE passes through its gain and flat isolator while Deck B FILE is fully out.
            let output = render_blocks(&mut graph, 24, 2_048);
            assert_finite_bounded(&output, "Deck A live");
            let (left, right) = settled_levels(&output, 0.2);
            assert!(
                (left - 0.2).abs() < 0.005 && (right - 0.2).abs() < 0.005,
                "Deck A live should reach the master at 0.2, got L {left:.4} R {right:.4}"
            );

            // The live signal follows the Deck A gain stage.
            graph.params.set(ParamId::DECK_GAINS[0], -6.0);
            let output = render_blocks(&mut graph, 12, 2_048);
            assert_finite_bounded(&output, "Deck A live with gain trim");
            let (left, _) = settled_levels(&output, 0.2);
            let trimmed = 0.2 * 10.0f32.powf(-6.0 / 20.0);
            assert!(
                (left - trimmed).abs() < 0.005,
                "Deck A at -6 dB should pass {trimmed:.4}, got {left:.4}"
            );
            graph.params.set(ParamId::DECK_GAINS[0], 0.0);

            // An all-band kill on Deck A removes the live signal from the master.
            for band in 0..4 {
                graph.params.set_bool(ParamId::BAND_KILLS[0][band], true);
            }
            let output = render_blocks(&mut graph, 12, 2_048);
            assert_finite_bounded(&output, "Deck A live with all bands killed");
            let (left, right) = settled_levels(&output, 0.2);
            assert!(
                left < 1.0e-3 && right < 1.0e-3,
                "killed Deck A live should be silent, got L {left:.6} R {right:.6}"
            );

            // Clearing the kill and taking the crossfader to Deck B exposes the FILE deck alone.
            for band in 0..4 {
                graph.params.set_bool(ParamId::BAND_KILLS[0][band], false);
            }
            graph.params.set(ParamId::CROSSFADER, 1.0);
            let output = render_blocks(&mut graph, 16, 2_048);
            assert_finite_bounded(&output, "Deck A live with crossfader full B");
            let (left, right) = settled_levels(&output, 0.2);
            assert!(
                (left - 0.05).abs() < 0.005 && (right - 0.05).abs() < 0.005,
                "full-B crossfader should keep Deck B at 0.05 and remove Deck A live, got L {left:.4} R {right:.4}"
            );

            // Deck B's FILE transport advanced independently across every live-input block.
            let deck_b = graph.position_deck_seconds(1);
            assert!(
                (deck_b - 2.730_7).abs() < 0.03,
                "Deck B should advance for the whole run, got {deck_b:.4} s"
            );
        }

        // Both decks live capture independently without nan.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            for deck in 0..2 {
                graph.set_deck_live(deck, true);
            }
            graph.params.set(ParamId::CROSSFADER, 0.0);
            graph.push_deck_input(0, &tone_samples(0.15, 2.0));
            graph.push_deck_input(1, &tone_samples(0.08, 2.0));

            let output = render_blocks(&mut graph, 24, 2_048);
            assert_finite_bounded(&output, "both decks live");
            let (left, right) = settled_levels(&output, 0.2);
            let expected = (0.15 + 0.08) * std::f32::consts::FRAC_1_SQRT_2;
            assert!(
                (left - expected).abs() < 0.01 && (right - expected).abs() < 0.01,
                "centre blend should sum both live decks to {expected:.4}, got L {left:.4} R {right:.4}"
            );

            let frame = graph.meters();
            assert!(
                frame.bands[2] > 0.05 && frame.bands.iter().all(|peak| peak.is_finite()),
                "Deck A live meter should show energy: {:?}",
                frame.bands
            );
            assert!(
                frame.bands_b[2] > 0.02 && frame.bands_b.iter().all(|peak| peak.is_finite()),
                "Deck B live meter should show energy: {:?}",
                frame.bands_b
            );
            assert!(
                frame.peak_l.is_finite()
                    && frame.peak_r.is_finite()
                    && frame.rms_l.is_finite()
                    && frame.rms_r.is_finite()
                    && frame.gain_reduction_db.is_finite(),
                "both-live meters should be finite"
            );
        }

        // Switching a deck between file and live keeps the other deck moving.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.set(ParamId::CROSSFADER, 0.0);
            graph.set_deck_track(0, tone_track(0.1, 10.0));
            graph.set_deck_track(1, tone_track(0.06, 10.0));
            graph.play_deck(0);
            graph.play_deck(1);

            let mut output = render_blocks(&mut graph, 8, 1_024);
            let a_file = graph.position_deck_seconds(0);
            let b_file = graph.position_deck_seconds(1);
            assert!(a_file > 0.0 && b_file > 0.0);

            // FILE -> LIVE: the Deck A playhead freezes while its capture ring feeds the graph.
            graph.set_deck_live(0, true);
            graph.push_deck_input(0, &tone_samples(0.2, 1.0));
            output.extend(render_blocks(&mut graph, 8, 1_024));
            let a_live = graph.position_deck_seconds(0);
            let b_live = graph.position_deck_seconds(1);
            assert!(
                (a_live - a_file).abs() < 1.0e-9,
                "a LIVE deck should not advance its file playhead: {a_file} -> {a_live}"
            );
            assert!(
                b_live > b_file + 0.1,
                "Deck B should keep advancing while Deck A is live: {b_file} -> {b_live}"
            );

            // LIVE -> FILE: Deck A resumes exactly where it stopped; Deck B stays independent.
            graph.set_deck_live(0, false);
            output.extend(render_blocks(&mut graph, 8, 1_024));
            let a_resumed = graph.position_deck_seconds(0);
            let b_resumed = graph.position_deck_seconds(1);
            assert!(
                a_resumed > a_live + 0.1,
                "Deck A should resume its FILE playhead: {a_live} -> {a_resumed}"
            );
            assert!(
                b_resumed > b_live + 0.1,
                "Deck B should keep advancing after the source switch: {b_live} -> {b_resumed}"
            );
            assert_finite_bounded(&output, "FILE/LIVE/FILE switching");
        }

        // Deck input startup silence is silent without false drops.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_deck_live(0, true);
            let before_a = graph.deck_input_underruns(0);
            let before_b = graph.deck_input_underruns(1);
            let output = graph.render_frames(512);
            assert!(output.iter().all(|sample| *sample == 0.0));
            assert!(output.iter().all(|sample| sample.is_finite()));
            assert_eq!(
                graph.deck_input_underruns(0),
                before_a,
                "an empty LIVE Deck A ring during startup grace must not count a false underrun"
            );
            assert_eq!(
                graph.deck_input_underruns(1),
                before_b,
                "a FILE deck should drain stale capture frames without an underrun"
            );
        }
    }

    #[test]
    fn faders_crossfader_and_cue_routing() {
        // Crossfader blend and cut match the expected gains.
        {
            // Both decks pass through their own flat isolator in `crossfade_level`, so these cases
            // cover the post-isolator crossfade.
            // Blend is equal-power: both decks sit at -3 dB in the centre.
            for (position, expected) in [(-1.0, 0.1), (0.0, 0.212_132), (1.0, 0.2)] {
                let (left, right) = crossfade_level(position, 0.0);
                assert!(
                    (left - expected).abs() < 0.005 && (right - expected).abs() < 0.005,
                    "blend at {position:+}: expected {expected}, got L {left} R {right}"
                );
            }
            // Cut keeps both channels open at the centre and drops the opposite edge sharply.
            for (position, expected) in [(-1.0, 0.1), (0.0, 0.3), (1.0, 0.2)] {
                let (left, right) = crossfade_level(position, 1.0);
                assert!(
                    (left - expected).abs() < 0.005 && (right - expected).abs() < 0.005,
                    "cut at {position:+}: expected {expected}, got L {left} R {right}"
                );
            }
        }

        // Crossfader full throws mute the far deck dry and wet but keep cue.
        {
            for curve in [0.0, 1.0] {
                let output = crossfader_edge_case(0, curve, 1.0);
                assert_crossfader_edge_isolated(&output, 0, curve, 1.0);
            }
            for curve in [0.0, 1.0] {
                let output = crossfader_edge_case(1, curve, -1.0);
                assert_crossfader_edge_isolated(&output, 1, curve, -1.0);
            }
        }

        // Single deck mode forces deck a full.
        {
            for curve in [0.0, 1.0] {
                let single = single_deck_level(true, curve);
                assert!(
                    (single - 0.1).abs() < 0.005,
                    "single-deck mode curve {curve} should force Deck A, got {single:.4}"
                );
                let dual = single_deck_level(false, curve);
                assert!(
                    (dual - 0.2).abs() < 0.005,
                    "dual-deck mode curve {curve} should follow the crossfader to Deck B, got {dual:.4}"
                );
            }
        }

        // A closed deck fader silences its paths but keeps cue.
        {
            for deck in 0..2 {
                for fx_enabled in [true, false] {
                    let context = format!("deck {deck} fx {fx_enabled}");
                    let output = fader_closed_case(deck, fx_enabled);
                    assert!(
                        output.iter().all(|sample| sample.is_finite()),
                        "{context} produced a non-finite sample"
                    );
                    let (frames, remainder) = output.as_chunks::<2>();
                    assert!(remainder.is_empty(), "{context} output ended mid-frame");
                    assert!(
                        frames.iter().all(|frame| frame[0] == 0.0),
                        "{context} leaked into the master: peak {:.3e}",
                        frames
                            .iter()
                            .fold(0.0f32, |peak, frame| peak.max(frame[0].abs()))
                    );
                    let settled = (0.2 * ENGINE_RATE as f32) as usize;
                    let cue: Vec<f32> = frames.iter().skip(settled).map(|frame| frame[1]).collect();
                    let cue_rms = rms(&cue);
                    let expected = CROSSFADER_EDGE_AMPLITUDE * std::f32::consts::FRAC_1_SQRT_2;
                    assert!(
                        (cue_rms - expected).abs() < 0.01,
                        "{context} cue should stay at {expected:.4}, got RMS {cue_rms:.5}"
                    );
                }
            }
        }

        // Trim changes cue level while the channel fader does not.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_track(tone_track(0.1, 4.0));
            graph.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
            graph.params.set_bool(ParamId::DECK_MONITOR_CUES[0], true);
            graph.params.set(ParamId::CUE_MIX, 0.0);
            graph.play();
            let _ = graph.render_seconds(0.5);
            let (_, cue) = settled_levels(&graph.render_seconds(0.2), 0.1);
            assert!(
                (cue - 0.1).abs() < 0.005,
                "unity cue should be 0.1, got {cue:.4}"
            );

            graph.params.set(ParamId::DECK_GAINS[0], -6.0);
            let _ = graph.render_seconds(0.2);
            let (_, trimmed) = settled_levels(&graph.render_seconds(0.2), 0.1);
            let expected = 0.1 * 10.0f32.powf(-6.0 / 20.0);
            assert!(
                (trimmed - expected).abs() < 0.005,
                "trim should set the cue to {expected:.4}, got {trimmed:.4}"
            );

            graph.params.set(ParamId::DECK_GAINS[0], 0.0);
            graph.params.set(ParamId::DECK_FADERS[0], -12.0);
            let _ = graph.render_seconds(0.2);
            let (master, fader_cue) = settled_levels(&graph.render_seconds(0.2), 0.1);
            assert!(
                (fader_cue - 0.1).abs() < 0.005,
                "a channel fader must not change the cue, got {fader_cue:.4}"
            );
            assert!(
                (master - 0.1 * 10.0f32.powf(-12.0 / 20.0)).abs() < 0.005,
                "the channel fader should still set the master, got {master:.4}"
            );
        }

        // Cue monitor routing mix and phones trim.
        {
            let (left, right) = cue_split_levels(true, false, true, 0.0, 0.2, -1.0);
            assert!(
                (left - 0.1).abs() < 0.005,
                "master mono should be isolated on the left, got {left:.4}"
            );
            assert!(
                (right - 0.2).abs() < 0.005,
                "cue mono should be isolated on the right, got {right:.4}"
            );

            // The cue taps post-isolator but pre-crossfader: Deck A is fully out of the master here,
            // yet its cue is still audible while Deck B owns the master.
            let (left, right) = cue_split_levels(true, true, false, 0.0, 0.2, 1.0);
            assert!(
                (left - 0.2).abs() < 0.005,
                "full-B master should be 0.2 on the left, got {left:.4}"
            );
            assert!(
                (right - 0.1).abs() < 0.005,
                "Deck A cue is pre-crossfader and should stay at 0.1, got {right:.4}"
            );

            // The cue also follows the deck isolator: muting Deck B's isolator silences its cue.
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_deck_track(0, tone_track(0.1, 2.0));
            graph.set_deck_track(1, tone_track(0.2, 2.0));
            graph.params.set(ParamId::CROSSFADER, -1.0);
            graph.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
            graph.params.set_bool(ParamId::DECK_B_CUE, true);
            for band in 0..4 {
                graph.params.set(ParamId::BAND_GAINS[1][band], -60.0);
            }
            graph.play_deck(0);
            graph.play_deck(1);
            let output = graph.render_seconds(0.5);
            let (_, right) = settled_levels(&output, 0.15);
            assert!(
                right < 1.0e-4,
                "a muted Deck B isolator should silence its cue, got {right:.4}"
            );

            // With split off, the output stays a normal stereo master even when a cue is armed.
            let (left, right) = cue_split_levels(false, false, true, 0.0, 0.2, -1.0);
            assert!(
                (left - 0.1).abs() < 0.005 && (right - 0.1).abs() < 0.005,
                "split off should output the stereo master, got L {left:.4} R {right:.4}"
            );

            // CUE_MIX blends towards the master bus on the cue side.
            let (_, right) = cue_split_levels(true, false, true, 0.5, 0.2, -1.0);
            assert!(
                (right - 0.15).abs() < 0.005,
                "50/50 cue/master right channel should be 0.15, got {right:.4}"
            );
            let (_, right) = cue_split_levels(true, false, true, 1.0, 0.2, -1.0);
            assert!(
                (right - 0.1).abs() < 0.005,
                "pure master cue mix should isolate 0.1 on the right, got {right:.4}"
            );

            // A hot cue never exceeds the protective monitor ceiling.
            {
                let mut graph = OfflineGraph::new();
                set_unity(&graph);
                graph.set_deck_track(0, tone_track(0.1, 2.0));
                graph.set_deck_track(1, tone_track(8.0, 2.0));
                graph.params.set(ParamId::CROSSFADER, -1.0);
                graph.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
                graph.params.set_bool(ParamId::DECK_A_CUE, false);
                graph.params.set_bool(ParamId::DECK_B_CUE, true);
                graph.params.set(ParamId::CUE_MIX, 0.0);
                graph.play_deck(0);
                graph.play_deck(1);
                let output = graph.render_seconds(0.5);
                let right_peak = output
                    .iter()
                    .skip(1)
                    .step_by(2)
                    .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                assert!(
                    right_peak <= crate::audio::engine::CUE_PROTECT_CEILING + 1.0e-4,
                    "hot cue escaped the protective ceiling: {right_peak}"
                );
                assert!(
                    output.iter().all(|s| s.is_finite()),
                    "hot cue monitor level must stay finite"
                );
            }

            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
            graph.params.set_bool(ParamId::DECK_A_CUE, true);
            graph.params.set(ParamId::CUE_MIX, 0.0);
            graph.params.set(ParamId::PHONES_LEVEL, 1.0);
            graph.set_track(tone_track(0.1, 5.0));
            graph.play();
            let _ = graph.render_seconds(0.3);
            let (left, right) = settled_levels(&graph.render_seconds(0.3), 0.15);
            assert!(
                (left - 0.1).abs() < 0.005 && (right - 0.1).abs() < 0.005,
                "unity phones should pass master and cue at 0.1, got L {left:.4} R {right:.4}"
            );

            graph.params.set(ParamId::PHONES_LEVEL, 0.5);
            let _ = graph.render_seconds(0.1);
            let (left, right) = settled_levels(&graph.render_seconds(0.3), 0.15);
            assert!(
                (left - 0.1).abs() < 0.005,
                "phones level must not trim the master, got L {left:.4}"
            );
            assert!(
                (right - 0.05).abs() < 0.005,
                "half phones level should trim the cue to 0.05, got R {right:.4}"
            );
        }
    }

    /// Renders both decks through their own isolators, settles the smoothers, then reports the
    /// per-deck band peaks, Deck B's peaks and Deck A's settled master level.
    fn deck_isolation_case(
        deck_a_mid_db: f32,
        deck_b_mid_db: f32,
        latch_a: bool,
        momentary_a: bool,
        latch_b: bool,
        momentary_b: bool,
        crossfader: f32,
    ) -> ([f32; 4], [f32; 4], f32) {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, tone_track(0.1, 2.0));
        graph.set_deck_track(1, tone_track(0.2, 2.0));
        graph.params.set(ParamId::BAND_GAINS[0][2], deck_a_mid_db);
        graph.params.set(ParamId::BAND_GAINS[1][2], deck_b_mid_db);
        graph.params.set_bool(ParamId::BAND_KILLS[0][2], latch_a);
        graph
            .params
            .set_bool(ParamId::BAND_KILL_MOMENTARIES[0][2], momentary_a);
        graph.params.set_bool(ParamId::BAND_KILLS[1][2], latch_b);
        graph
            .params
            .set_bool(ParamId::BAND_KILL_MOMENTARIES[1][2], momentary_b);
        graph.params.set(ParamId::CROSSFADER, crossfader);
        graph.play_deck(0);
        graph.play_deck(1);
        let _ = graph.render_seconds(0.25); // settle gains, kills and the crossover
        let _ = graph.meters(); // drop the filter and de-click ramps from the peak hold
        let output = graph.render_seconds(0.3);
        let frame = graph.meters();
        let (left, _) = settled_levels(&output, 0.15);
        (frame.bands, frame.bands_b, left)
    }

    #[test]
    fn isolators_are_independent_flat_and_click_free() {
        // Deck isolators are independent.
        {
            let (a_flat, b_flat, left) =
                deck_isolation_case(0.0, 0.0, false, false, false, false, 0.0);
            assert!(
                (a_flat[2] - 0.1).abs() < 0.005,
                "Deck A flat mids: {a_flat:?}"
            );
            assert!(
                (b_flat[2] - 0.2).abs() < 0.005,
                "Deck B flat mids: {b_flat:?}"
            );
            let centre = 0.3 * std::f32::consts::FRAC_1_SQRT_2;
            assert!(
                (left - centre).abs() < 0.005,
                "centre sum should be {centre:.4}, got {left:.4}"
            );

            // Boosting Deck A's mids only lifts Deck A's meter and master contribution.
            let boost = 0.1 * 10.0f32.powf(12.0 / 20.0);
            let (a_boost, b_boost, left) =
                deck_isolation_case(12.0, 0.0, false, false, false, false, -1.0);
            assert!(
                (a_boost[2] - boost).abs() < 0.012,
                "Deck A boosted mids should be {boost:.4}, got {a_boost:?}"
            );
            assert!(
                (b_boost[2] - 0.2).abs() < 0.006,
                "Deck B mids should survive a Deck A boost, got {b_boost:?}"
            );
            assert!(
                (left - boost).abs() < 0.012,
                "Deck A master should be {boost:.4}, got {left:.4}"
            );

            // Cutting Deck B only shrinks Deck B's meter; Deck A's master is untouched.
            let cut = 0.2 * 10.0f32.powf(-12.0 / 20.0);
            let (a_cut, b_cut, left) =
                deck_isolation_case(0.0, -12.0, false, false, false, false, -1.0);
            assert!(
                (a_cut[2] - 0.1).abs() < 0.005,
                "Deck A mids should survive a Deck B cut, got {a_cut:?}"
            );
            assert!(
                (b_cut[2] - cut).abs() < 0.005,
                "Deck B cut mids should be {cut:.4}, got {b_cut:?}"
            );
            assert!(
                (left - 0.1).abs() < 0.005,
                "Deck A master should stay at 0.1, got {left:.4}"
            );

            // Latching kills are per deck and do not bleed into the other isolator.
            let (a_killed, b_alive, left) =
                deck_isolation_case(0.0, 0.0, true, false, false, false, -1.0);
            assert!(a_killed[2] < 1.0e-4, "Deck A latch kill: {a_killed:?}");
            assert!(
                (b_alive[2] - 0.2).abs() < 0.006,
                "Deck B meter: {b_alive:?}"
            );
            assert!(
                left < 0.005,
                "Deck A latch kill should mute mids on the master, got {left:.5}"
            );

            // Momentary kills follow the same per-deck rule.
            let (a_killed, b_alive, left) =
                deck_isolation_case(0.0, 0.0, false, true, false, false, -1.0);
            assert!(a_killed[2] < 1.0e-4, "Deck A momentary kill: {a_killed:?}");
            assert!(
                (b_alive[2] - 0.2).abs() < 0.006,
                "Deck B meter should survive a Deck A momentary kill: {b_alive:?}"
            );
            assert!(
                left < 0.005,
                "Deck A momentary kill should mute mids on the master, got {left:.5}"
            );
            let (a_alive, b_killed, _) =
                deck_isolation_case(0.0, 0.0, false, false, false, true, 1.0);
            assert!(
                (a_alive[2] - 0.1).abs() < 0.005,
                "Deck A should stay alive: {a_alive:?}"
            );
            assert!(b_killed[2] < 1.0e-4, "Deck B momentary kill: {b_killed:?}");

            let (a_killed, b_killed, _) =
                deck_isolation_case(0.0, 0.0, true, false, true, false, 0.0);
            assert!(a_killed[2] < 1.0e-4 && b_killed[2] < 1.0e-4);
        }

        // Crossover sum is flat on both decks (accounting for the 10 Hz master DC blocker).
        {
            for deck in 0..2 {
                for frequency in [
                    20.0f32, 50.0, 100.0, 300.0, 1_000.0, 3_000.0, 10_000.0, 20_000.0,
                ] {
                    let mut graph = OfflineGraph::new();
                    set_unity(&graph);
                    graph.set_deck_track(deck, sine_track(frequency, 2.0));
                    graph
                        .params
                        .set(ParamId::CROSSFADER, if deck == 0 { -1.0 } else { 1.0 });
                    graph.play_deck(deck);
                    let output = graph.render_seconds(2.0);

                    // Measure one second, a whole number of cycles, after the filters settle.
                    let energy: f64 = output[ENGINE_RATE as usize * 2..]
                        .iter()
                        .step_by(2)
                        .map(|sample| f64::from(*sample).powi(2))
                        .sum();
                    let output_rms = (energy / f64::from(ENGINE_RATE)).sqrt();
                    let dc_blocker_gain =
                        1.0 / (1.0 + (10.0 / f64::from(frequency)).powi(2)).sqrt();
                    let expected_rms = (0.05 / f64::sqrt(2.0)) * dc_blocker_gain;
                    let db = 20.0 * (output_rms / expected_rms).log10();
                    assert!(
                        db.abs() < 0.1,
                        "deck {deck} crossover sum at {frequency} Hz deviated by {db:+.3} dB"
                    );
                }
            }
        }

        // Switching to and from club while playing is click free and bounded.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_track(sine_track_amp(120.0, 8.0, 0.05));
            graph.play();
            let settled = graph.render_seconds(0.5);
            assert_finite_bounded(&settled, "isolator mode settle");
            let mut previous = settled[settled.len() - 2];
            let mut peak_step = 0.0f32;
            let mut output = Vec::new();
            for index in 0..12 {
                if index % 2 == 0 {
                    graph.params.apply_isolator_mode(IsolatorMode::Club);
                } else {
                    graph.params.apply_isolator_mode(IsolatorMode::SoundSystem);
                }
                let block = graph.render_frames(1_024);
                for sample in block.iter().step_by(2) {
                    peak_step = peak_step.max((sample - previous).abs());
                    previous = *sample;
                }
                output.extend(block);
            }
            graph.params.apply_isolator_mode(IsolatorMode::Standard);
            let block = graph.render_frames(1_024);
            for sample in block.iter().step_by(2) {
                peak_step = peak_step.max((sample - previous).abs());
                previous = *sample;
            }
            output.extend(block);
            assert_finite_bounded(&output, "isolator mode switching");
            assert!(
                peak_step < 0.02,
                "mode switching stepped by {peak_step}, expected a de-clicked crossover change"
            );
        }
    }

    fn single_deck_level(single: bool, curve: f32) -> f32 {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, tone_track(0.1, 2.0));
        graph.set_deck_track(1, tone_track(0.2, 2.0));
        graph.params.set(ParamId::CROSSFADER, 1.0);
        graph.params.set(ParamId::CROSSFADER_CURVE, curve);
        graph.params.set_bool(ParamId::SINGLE_DECK_MODE, single);
        graph.play_deck(0);
        graph.play_deck(1);
        let output = graph.render_seconds(0.5);
        settled_levels(&output, 0.2).0
    }

    const CROSSFADER_EDGE_AMPLITUDE: f32 = 0.08;

    /// Renders one deck parked on the far side of the crossfader with its sends and cue armed.
    ///
    /// The deck starts paused so the crossfader weight, cue gain and split-monitor smoothers
    /// settle while the FX state is still empty. Playback then begins into a silent FX bus, so
    /// any master output is a live dry/send leak rather than an old tail ringing out.
    fn crossfader_edge_case(deck: usize, curve: f32, crossfader: f32) -> Vec<f32> {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
        graph.params.set(ParamId::CROSSFADER, crossfader);
        graph.params.set(ParamId::CROSSFADER_CURVE, curve);

        // Drive both FX returns hard so a far-deck send leak cannot hide behind a quiet bus.
        graph.params.set_bool(ParamId::AUX_PUNCH_ENABLED, false);
        graph.params.set_bool(ParamId::ECHO_ENABLED, true);
        graph.params.set_bool(ParamId::REVERB_ENABLED, true);
        graph.params.set(ParamId::ECHO_SEND, 1.0);
        graph.params.set(ParamId::REVERB_SEND, 1.0);
        graph.params.set(ParamId::ECHO_RETURN, 1.0);
        graph.params.set(ParamId::REVERB_RETURN, 1.0);
        graph.params.set(ParamId::ECHO_FEEDBACK, 0.5);
        graph.params.set(ParamId::ECHO_TIME_MS, 60.0);
        graph.params.set_bool(ParamId::ECHO_SYNC, false);
        graph.params.set(ParamId::REVERB_DECAY, 0.8);

        graph.set_deck_track(
            deck,
            sine_track_amp(1_000.0, 6.0, CROSSFADER_EDGE_AMPLITUDE),
        );
        graph.params.set(ParamId::DECK_ECHO_SENDS[deck], 1.0);
        graph.params.set(ParamId::DECK_REVERB_SENDS[deck], 1.0);

        graph.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
        graph
            .params
            .set_bool(ParamId::DECK_MONITOR_CUES[deck], true);
        graph.params.set(ParamId::CUE_MIX, 0.0);

        // Settle first, play second: a pre-existing FX tail is legitimate, but the send leak is
        // only proven by starting playback after the crossfader and cue are already parked.
        graph.pause_deck(deck);
        let _ = graph.render_seconds(3.0);
        graph.play_deck(deck);
        graph.render_seconds(0.8)
    }

    fn assert_crossfader_edge_isolated(output: &[f32], deck: usize, curve: f32, crossfader: f32) {
        let context = format!("deck {deck} curve {curve} crossfader {crossfader:+.1}");
        assert!(
            output.iter().all(|sample| sample.is_finite()),
            "{context} produced a non-finite sample"
        );
        let (frames, remainder) = output.as_chunks::<2>();
        assert!(
            remainder.is_empty(),
            "{context} output ended mid-frame: {} trailing samples",
            remainder.len()
        );

        let master_peak = frames
            .iter()
            .fold(0.0f32, |peak, frame| peak.max(frame[0].abs()));

        let settled = (0.2 * ENGINE_RATE as f32) as usize;
        let cue: Vec<f32> = frames.iter().skip(settled).map(|frame| frame[1]).collect();
        let cue_rms = rms(&cue);
        let expected = CROSSFADER_EDGE_AMPLITUDE * std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            cue_rms > 0.01,
            "{context} cue disappeared: RMS {cue_rms:.5}"
        );
        assert!(
            (cue_rms - expected).abs() < 0.01,
            "{context} cue was attenuated by the crossfader: RMS {cue_rms:.5}, expected about {expected:.5}"
        );
        assert!(
            cue.iter()
                .all(|sample| sample.abs() <= crate::audio::engine::CUE_PROTECT_CEILING + 1.0e-4),
            "{context} cue escaped the protective ceiling"
        );
        assert!(
            frames.iter().all(|frame| frame[0] == 0.0),
            "{context} leaked into the master: peak {master_peak:e}, expected exact silence"
        );
    }

    /// Renders one deck with its channel fader closed and every deck-fed route armed: dry, FX
    /// sends, aux punch and cue. The deck starts paused so every smoother settles before playback.
    fn fader_closed_case(deck: usize, fx_enabled: bool) -> Vec<f32> {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
        graph
            .params
            .set(ParamId::CROSSFADER, if deck == 0 { -1.0 } else { 1.0 });
        graph.params.set(ParamId::CROSSFADER_CURVE, 1.0);
        graph.params.set(ParamId::DECK_FADERS[deck], -60.0);
        graph.params.set_bool(ParamId::AUX_PUNCH_ENABLED, true);
        graph.params.set_bool(ParamId::ECHO_ENABLED, true);
        graph.params.set_bool(ParamId::REVERB_ENABLED, true);
        graph.params.set(ParamId::ECHO_SEND, 1.0);
        graph.params.set(ParamId::REVERB_SEND, 1.0);
        graph.params.set(ParamId::ECHO_RETURN, 1.0);
        graph.params.set(ParamId::REVERB_RETURN, 1.0);
        graph.params.set(ParamId::ECHO_FEEDBACK, 0.0);
        graph.params.set(ParamId::ECHO_TIME_MS, 60.0);
        graph.params.set_bool(ParamId::ECHO_SYNC, false);
        graph.params.set(ParamId::REVERB_DECAY, 0.8);
        graph.params.set_bool(ParamId::ECHO_PUNCH, true);
        graph.params.set_bool(ParamId::REVERB_PUNCH, true);

        graph.set_deck_track(
            deck,
            sine_track_amp(1_000.0, 6.0, CROSSFADER_EDGE_AMPLITUDE),
        );
        graph.params.set(ParamId::DECK_ECHO_SENDS[deck], 1.0);
        graph.params.set(ParamId::DECK_REVERB_SENDS[deck], 1.0);
        graph
            .params
            .set_bool(ParamId::DECK_FX_ENABLED[deck], fx_enabled);
        graph.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
        graph
            .params
            .set_bool(ParamId::DECK_MONITOR_CUES[deck], true);
        graph.params.set(ParamId::CUE_MIX, 0.0);

        graph.pause_deck(deck);
        let _ = graph.render_seconds(0.5);
        graph.play_deck(deck);
        graph.render_seconds(0.8)
    }

    #[test]
    fn meters_follow_each_deck_channel_and_return() {
        // Meters report deck a and deck b band peaks independently.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_deck_track(0, sine_track_amp(100.0, 1.0, 0.1));
            graph.set_deck_track(1, sine_track_amp(6_000.0, 1.0, 0.2));
            graph.play_deck(0);
            graph.play_deck(1);
            let _ = graph.render_seconds(0.1);
            let _ = graph.meters(); // discard the isolation-filter onset transient
            let _ = graph.render_seconds(0.05);
            let frame = graph.meters();
            assert!(
                frame.bands[1] > 0.05,
                "Deck A bass peak should be live, got {}",
                frame.bands[1]
            );
            assert!(
                frame.bands_b[3] > 0.1,
                "Deck B tops peak should be live, got {}",
                frame.bands_b[3]
            );
            assert!(
                frame.bands[3] < 0.01,
                "Deck A should not light the tops meter, got {}",
                frame.bands[3]
            );
            assert!(
                frame.bands_b[1] < 0.01,
                "Deck B should not light the bass meter, got {}",
                frame.bands_b[1]
            );
            assert!(
                (frame.bands_b[3] - 0.2).abs() < 0.02,
                "Deck B tops should track its own amplitude, got {}",
                frame.bands_b[3]
            );
        }

        // Standard low meter sums bands zero and one per deck.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.apply_isolator_mode(IsolatorMode::Standard);
            graph.set_deck_track(0, sine_track_amp(100.0, 2.0, 0.2));
            graph.set_deck_track(1, sine_track_amp(100.0, 2.0, 0.1));
            graph.play_deck(0);
            graph.play_deck(1);
            let _ = graph.render_seconds(0.15);
            let _ = graph.meters();
            let _ = graph.render_seconds(0.1);
            let frame = graph.meters();
            assert!(
                frame.bands[0] > 0.05 && frame.bands[1] > 0.08,
                "100 Hz should split energy across bands 0 and 1: {:?}",
                frame.bands
            );
            assert!(
                (frame.low[0] - 0.2).abs() < 0.02,
                "Deck A LOW should sum bands 0 and 1 to 0.2, got {} from {:?}",
                frame.low[0],
                frame.bands
            );
            assert!(
                frame.low[0] > frame.bands[0].max(frame.bands[1]) * 1.2,
                "LOW must be the summed peak, not the larger single band: low {} bands {:?}",
                frame.low[0],
                frame.bands
            );
            assert!(
                (frame.low[1] - 0.1).abs() < 0.015,
                "Deck B LOW should track its own level of 0.1, got {}",
                frame.low[1]
            );

            // Killing LOW kills both low bands on Deck A and leaves Deck B untouched.
            graph.params.set_bool(ParamId::BAND_KILLS[0][1], true);
            let _ = graph.render_seconds(0.1);
            let _ = graph.meters();
            let _ = graph.render_seconds(0.1);
            let killed = graph.meters();
            assert!(
                killed.low[0] < 0.005,
                "a LOW kill should clear the Deck A LOW meter, got {}",
                killed.low[0]
            );
            assert!(
                (killed.low[1] - 0.1).abs() < 0.015,
                "Deck B LOW should survive a Deck A kill, got {}",
                killed.low[1]
            );
        }

        // Stereo meters are independent.
        {
            for (left, right) in [(0.2, 0.0), (0.0, 0.2)] {
                let mut graph = OfflineGraph::new();
                set_unity(&graph);
                graph.set_track(panned_track(1_000.0, 0.1, left, right));
                graph.play();
                let _ = graph.render_seconds(0.1);
                let meters = graph.meters();
                for (level, peak, rms) in [
                    (left, meters.peak_l, meters.rms_l),
                    (right, meters.peak_r, meters.rms_r),
                ] {
                    if level > 0.0 {
                        assert!(peak > 0.01 && rms > 0.001, "peak {peak}, RMS {rms}");
                    } else {
                        assert!(peak < 1.0e-6 && rms < 1.0e-6, "peak {peak}, RMS {rms}");
                    }
                }
            }
        }

        // Kills and the fader bottom reach silence and meters follow post gain.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_track(sine_track(1_000.0, 3.0));
            graph.play();
            let _ = graph.render_seconds(0.2);
            let before = graph.meters().bands[2];
            assert!(
                before > 0.01,
                "expected mids energy before the kill, got {before}"
            );

            graph.params.set_bool(ParamId::BAND_KILLS[0][2], true);
            let _ = graph.render_seconds(0.1);
            let _ = graph.meters(); // drop the de-click ramp from the peak hold
            let _ = graph.render_seconds(0.1);
            let after = graph.meters().bands[2];
            assert!(
                after < before * 0.1,
                "latch kill should attenuate the band meter: {before} -> {after}"
            );

            graph.params.set_bool(ParamId::BAND_KILLS[0][2], false);
            let _ = graph.render_seconds(0.1);
            let _ = graph.meters();
            graph
                .params
                .set_bool(ParamId::BAND_KILL_MOMENTARIES[0][2], true);
            let _ = graph.render_seconds(0.1);
            let _ = graph.meters();
            let _ = graph.render_seconds(0.1);
            let momentary = graph.meters().bands[2];
            assert!(
                momentary < before * 0.1,
                "momentary kill should attenuate the band meter: {before} -> {momentary}"
            );

            graph
                .params
                .set_bool(ParamId::BAND_KILL_MOMENTARIES[0][2], false);
            for band in 0..4 {
                graph.params.set(ParamId::BAND_GAIN[band], -60.0);
            }
            let _ = graph.render_seconds(0.3);
            let peak = graph
                .render_seconds(0.2)
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!(
                peak < 1.0e-7,
                "the bottom of every band fader is a hard mute, peak {peak}"
            );
        }

        // Aux return meters track echo and reverb and clear when zeroed.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.set_bool(ParamId::ECHO_ENABLED, true);
            graph.params.set_bool(ParamId::REVERB_ENABLED, true);
            graph.params.set(ParamId::ECHO_TIME_MS, 25.0);
            graph.params.set(ParamId::ECHO_FEEDBACK, 0.4);
            graph.params.set(ParamId::ECHO_RETURN, 1.0);
            graph.params.set(ParamId::REVERB_RETURN, 1.0);
            graph.params.set(ParamId::REVERB_DECAY, 0.8);
            set_deck_sends(&graph, 1.0, 1.0);
            graph.set_track(sine_track_amp(220.0, 5.0, 0.3));
            graph.play();

            let _ = graph.render_seconds(0.6); // seed both tails
            let _ = graph.meters(); // drop the startup hold so the next frame is fresh
            let _ = graph.render_seconds(0.2);
            let active = graph.meters();
            assert!(
                active.echo_return > 0.0,
                "the echo return meter should show wet energy, got {}",
                active.echo_return
            );
            assert!(
                active.reverb_return > 0.0,
                "the reverb return meter should show wet energy, got {}",
                active.reverb_return
            );
            assert!(active.echo_return.is_finite() && active.reverb_return.is_finite());

            // Zeroing the returns must zero the freshly published peaks even while the internal
            // tails keep ringing; take() clears the previous hold first.
            graph.params.set(ParamId::ECHO_RETURN, 0.0);
            graph.params.set(ParamId::REVERB_RETURN, 0.0);
            let _ = graph.render_seconds(0.2); // settle the smoothed returns
            let _ = graph.meters();
            let _ = graph.render_seconds(0.1);
            let zeroed = graph.meters();
            assert_eq!(zeroed.echo_return, 0.0);
            assert_eq!(zeroed.reverb_return, 0.0);

            // A bypassed module reports zero as well, even with its return fader raised.
            graph.params.set(ParamId::ECHO_RETURN, 1.0);
            graph.params.set(ParamId::REVERB_RETURN, 1.0);
            graph.params.set_bool(ParamId::ECHO_ENABLED, false);
            graph.params.set_bool(ParamId::REVERB_ENABLED, false);
            let _ = graph.render_seconds(0.2); // settle the module gates
            let _ = graph.meters();
            let _ = graph.render_seconds(0.1);
            let bypassed = graph.meters();
            assert_eq!(bypassed.echo_return, 0.0);
            assert_eq!(bypassed.reverb_return, 0.0);
        }
    }

    #[test]
    fn transport_loops_backspin_and_rate_changes() {
        // Decks transport independently.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_deck_track(0, sine_track(440.0, 5.0));
            graph.set_deck_track(1, sine_track(660.0, 5.0));
            graph.play_deck(0);
            graph.play_deck(1);
            let _ = graph.render_seconds(0.2);
            let a = graph.position_deck_seconds(0);
            let b = graph.position_deck_seconds(1);
            assert!(a > 0.1 && b > 0.1, "both decks should advance: {a}, {b}");

            graph.pause_deck(1);
            // Let the default vinyl brake ramp finish, then verify Deck B stays stopped.
            let _ = graph.render_seconds(0.2);
            let b_stopped = graph.position_deck_seconds(1);
            assert!(
                b_stopped - b < 0.1,
                "Deck B should brake quickly after pause: {b} -> {b_stopped}"
            );
            let _ = graph.render_seconds(0.2);
            let a2 = graph.position_deck_seconds(0);
            let b2 = graph.position_deck_seconds(1);
            assert!(a2 > a + 0.3, "Deck A should keep playing: {a} -> {a2}");
            assert!(
                (b2 - b_stopped).abs() < 1.0e-9,
                "Deck B should stay paused once braked: {b_stopped} -> {b2}"
            );
        }

        // Deck nudge is independent additive and restores.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_deck_track(0, sine_track(440.0, 5.0));
            graph.set_deck_track(1, sine_track(660.0, 5.0));
            graph.params.set(ParamId::DECK_B_NUDGE, 3.5);
            graph.play_deck(0);
            graph.play_deck(1);
            let _ = graph.render_seconds(1.0);
            let a = graph.position_deck_seconds(0);
            let b = graph.position_deck_seconds(1);
            assert!(
                (a - 1.0).abs() < 0.01,
                "Deck A should stay at base speed, got {a:.4}"
            );
            assert!(
                (b - 1.035).abs() < 0.01,
                "Deck B should nudge to 1.035x, got {b:.4}"
            );

            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_track(sine_track(1_000.0, 5.0));
            graph.params.set(ParamId::DECK_PITCH, 12.0);
            graph.play();

            let start = graph.position_seconds();
            let _ = graph.render_seconds(1.0);
            let base = graph.position_seconds() - start;

            let held_start = graph.position_seconds();
            graph.params.set(ParamId::DECK_A_NUDGE, 3.5);
            let _ = graph.render_seconds(1.0);
            let held = graph.position_seconds() - held_start;

            let released_start = graph.position_seconds();
            graph.params.set(ParamId::DECK_A_NUDGE, 0.0);
            let _ = graph.render_seconds(1.0);
            let released = graph.position_seconds() - released_start;

            assert!(
                (base - 1.12).abs() < 0.01,
                "base varispeed should advance 1.12 s, got {base:.3}"
            );
            assert!(
                (held - 1.155).abs() < 0.01,
                "held nudge should advance 1.155 s, got {held:.3}"
            );
            assert!(
                (released - 1.12).abs() < 0.01,
                "released nudge should restore 1.12 s, got {released:.3}"
            );
            assert!(
                (released - base).abs() < 0.006,
                "release did not restore the base pitch: {base:.4} vs {released:.4}"
            );
        }

        // Ab loop keeps the playhead in range.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_track(sine_track(1_000.0, 3.0));
            graph.params.set(ParamId::DECK_LOOP_START_SECONDS, 0.2);
            graph.params.set(ParamId::DECK_LOOP_END_SECONDS, 0.3);
            graph.params.set_bool(ParamId::DECK_LOOP_AB, true);
            graph.play();
            let _ = graph.render_seconds(1.0);
            let position = graph.position_seconds();
            assert!(
                (0.19..=0.31).contains(&position),
                "A/B loop escaped its range: {position:.3}"
            );
        }

        // Backspin reverses lands on cue or zero and parks.
        {
            // Start position in frames, cue in seconds.
            let four_seconds = 4 * u64::from(ENGINE_RATE);
            for (start, cue) in [(four_seconds, 0.0f32), (four_seconds, 1.5), (64, 0.0)] {
                let context = format!("from frame {start} to cue {cue}");
                let mut graph = backspin_graph(cue);
                graph.set_deck_position(0, start);
                assert!(graph.request_backspin(0));
                let _ = graph.render_frames(256); // apply the seek and the first brake frames
                if start > 64 {
                    let before = graph.position_deck_seconds(0);
                    assert_finite_bounded(&graph.render_seconds(0.3), &context);
                    assert!(
                        graph.position_deck_seconds(0) < before - 0.05,
                        "{context}: the platter should reverse"
                    );
                    assert!(graph.backspinning(0), "{context}: still running at 0.3 s");
                }
                assert_finite_bounded(&graph.render_seconds(1.0), &context);
                assert!(!graph.backspinning(0) && !graph.deck_is_playing(0));

                // A landed deck is paused: rendering more does not move the playhead.
                let landed = graph.position_deck_seconds(0);
                assert!(
                    (landed - f64::from(cue)).abs() < 1.0e-3,
                    "{context}: {landed}"
                );
                if cue == 0.0 {
                    assert_eq!(landed, 0.0, "{context}: clamps at frame zero");
                }
                assert_finite_bounded(&graph.render_seconds(0.2), &context);
                assert!((graph.position_deck_seconds(0) - landed).abs() < 1.0e-9);
            }
        }

        // Play cancels a backspin before its first block and in the middle.
        {
            let mut graph = backspin_graph(0.0);
            assert!(graph.request_backspin(0));
            graph.cancel_backspin(0);
            let _ = graph.render_seconds(1.0);
            assert!(!graph.backspinning(0) && graph.deck_is_playing(0));
            assert!(
                (graph.position_deck_seconds(0) - 5.0).abs() < 0.01,
                "PLAY won: the deck never spun back"
            );

            assert!(graph.request_backspin(0), "the next backspin is accepted");
            assert!(!graph.request_backspin(0), "but not a second one on top");
            let _ = graph.render_seconds(0.2);
            assert!(graph.backspinning(0));
            let cancel_point = graph.position_deck_seconds(0);
            graph.cancel_backspin(0);
            assert_finite_bounded(&graph.render_seconds(0.05), "backspin PLAY cancel");
            let released = graph.position_deck_seconds(0);
            assert!(!graph.backspinning(0) && graph.deck_is_playing(0));
            assert!(
                released > cancel_point && released < cancel_point + 0.1,
                "PLAY continues from the cancel point, not the cue: {cancel_point:.3} -> {released:.3}"
            );
        }

        // Decks keep speed pitch and cues at every pairing of track and engine rate.
        {
            for engine_rate in ENGINE_RATES {
                for track_rate in ENGINE_RATES {
                    for pitch in [0.0_f32, 8.0] {
                        let label = format!("track {track_rate}, engine {engine_rate}, {pitch} %");
                        let speed = 1.0 + f64::from(pitch) / 100.0;
                        let mut graph = OfflineGraph::at_rate(engine_rate);
                        set_unity(&graph);
                        graph.set_track(sine_at(track_rate, track_rate, 1_000.0, 6.0));
                        graph.params.set(ParamId::DECK_PITCHES[0], pitch);
                        // Let the pitch and gains settle, then measure from a known place.
                        graph.play();
                        graph.render_seconds(0.5);
                        let start = graph.position_deck_seconds(0);
                        let output = graph.render_seconds(2.0);
                        let moved = graph.position_deck_seconds(0) - start;
                        assert!(
                            (moved - 2.0 * speed).abs() < 1.0e-3,
                            "{label}: moved {moved} s"
                        );
                        let heard = frequency_of(&output, engine_rate);
                        assert!(
                            (heard / (1_000.0 * speed) - 1.0).abs() < 1.0e-3,
                            "{label}: {heard} Hz"
                        );
                    }
                }
            }
        }

        // A loop and a rate change while playing keep their time.
        {
            let mut graph = OfflineGraph::at_rate(48_000);
            set_unity(&graph);
            graph.set_track(sine_at(48_000, 44_100, 1_000.0, 8.0));
            graph.play();
            graph.render_seconds(1.0);
            let before = graph.position_deck_seconds(0);
            graph.set_sample_rate(44_100);
            assert_eq!(
                graph.position_deck_seconds(0),
                before,
                "the playhead jumped"
            );
            let output = graph.render_seconds(1.5);
            assert!((graph.position_deck_seconds(0) - before - 1.5).abs() < 1.0e-3);
            // Skip the first 100 ms, where every control settles again.
            let heard = frequency_of(&output[4_410 * 2..], 44_100);
            assert!((heard - 1_000.0).abs() < 1.0, "{heard} Hz");

            // A half-second loop in seconds stays half a second at the new engine rate.
            graph.params.set(ParamId::DECK_LOOP_STARTS[0], 3.0);
            graph.params.set(ParamId::DECK_LOOP_ENDS[0], 3.5);
            graph.params.set_bool(ParamId::DECK_LOOP_ABS[0], true);
            graph.render_seconds(1.0);
            for _ in 0..40 {
                graph.render_seconds(0.1);
                let position = graph.position_deck_seconds(0);
                assert!(
                    (2.999..3.501).contains(&position),
                    "left the loop: {position}"
                );
            }
        }

        // A rate change does not fire old pads or make the mix unsafe.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_sample(3, sine_at(48_000, 48_000, 500.0, 0.2));
            graph.trigger_sample(3);
            graph.render_seconds(0.5);
            for rate in [44_100, 48_000, 44_100] {
                graph.set_sample_rate(rate);
                let output = graph.render_seconds(0.3);
                assert!(
                    rms(&output) < 1.0e-4,
                    "an old pad trigger played again at {rate}"
                );
            }
            graph.trigger_sample(3);
            let output = graph.render_seconds(0.15);
            assert!(rms(&output) > 0.01, "pads still work");
            let heard = frequency_of(&output[2_205 * 2..], 44_100);
            assert!((heard - 500.0).abs() < 1.5, "{heard} Hz");
        }
    }

    #[test]
    fn echo_reverb_tails_bypass_and_feedback_stay_safe() {
        // Echo and reverb tails survive kills and a closed music filter.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.set(ParamId::ECHO_SEND, 1.0);
            graph.params.set(ParamId::ECHO_RETURN, 1.0);
            graph.params.set(ParamId::ECHO_FEEDBACK, 0.75);
            graph.params.set(ParamId::ECHO_TIME_MS, 90.0);
            graph.params.set(ParamId::REVERB_RETURN, 0.0);
            set_deck_sends(&graph, 1.0, 0.0);
            close_music_filter(&graph);
            graph.set_track(sine_track_amp(440.0, 2.0, 0.3));
            graph.play();
            let _ = graph.render_seconds(0.3);

            for index in 0..4 {
                graph.params.set_bool(ParamId::BAND_KILL[index], true);
            }
            let tail = graph.render_seconds(0.8);
            let settled = &tail[(0.2 * ENGINE_RATE as f32) as usize * 2..];
            assert!(
                rms(settled) > 0.001,
                "echo tail disappeared behind the music-only filter: {}",
                rms(settled)
            );
            assert!(
                settled.iter().all(|sample| sample.is_finite()),
                "echo tail must stay finite"
            );

            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.set(ParamId::REVERB_SEND, 1.0);
            graph.params.set(ParamId::REVERB_RETURN, 1.0);
            graph.params.set(ParamId::REVERB_DECAY, 0.9);
            graph.params.set(ParamId::REVERB_TONE, 0.6);
            graph.params.set(ParamId::ECHO_RETURN, 0.0);
            set_deck_sends(&graph, 0.0, 1.0);
            close_music_filter(&graph);
            graph.set_track(sine_track_amp(440.0, 2.0, 0.3));
            graph.play();
            let _ = graph.render_seconds(0.3);

            for index in 0..4 {
                graph.params.set_bool(ParamId::BAND_KILL[index], true);
            }
            let tail = graph.render_seconds(0.8);
            let settled = &tail[(0.15 * ENGINE_RATE as f32) as usize * 2..];
            assert!(
                rms(settled) > 0.0002,
                "reverb tail disappeared behind the music-only filter: {}",
                rms(settled)
            );
            assert!(
                settled.iter().all(|sample| sample.is_finite()),
                "reverb tail must stay finite"
            );
        }

        // Master routing filters the fx returns.
        {
            let render = |routing: f32| {
                let mut graph = OfflineGraph::new();
                set_unity(&graph);
                graph.params.set(ParamId::DUB_FILTER_ROUTING, routing);
                graph.params.set_bool(ParamId::FILTER_ENABLED, true);
                graph.params.set(ParamId::FILTER_CUTOFF_HZ, 100.0);
                graph.params.set(ParamId::FILTER_MODE, 0.0);
                graph.params.set(ParamId::ECHO_SEND, 1.0);
                graph.params.set(ParamId::ECHO_RETURN, 1.0);
                graph.params.set(ParamId::ECHO_FEEDBACK, 0.8);
                graph.params.set(ParamId::ECHO_TIME_MS, 40.0);
                graph.params.set(ParamId::REVERB_RETURN, 0.0);
                set_deck_sends(&graph, 1.0, 0.0);
                graph.set_track(sine_track_amp(1_000.0, 1.5, 0.2));
                graph.play();
                let output = graph.render_seconds(1.5);
                let window = &output[(1.0 * ENGINE_RATE as f32) as usize * 2..];
                assert!(output.iter().all(|sample| sample.is_finite()));
                rms(window)
            };

            let music_only = render(0.0);
            let master = render(1.0);
            assert!(
                master < music_only * 0.1,
                "master routing should filter the echo return: music {music_only} vs master {master}"
            );
        }

        // Echo and reverb punch inject filtered music without clicks.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            for index in 0..4 {
                graph.params.set(ParamId::BAND_GAIN[index], -60.0);
            }
            graph.params.set(ParamId::ECHO_SEND, 1.0);
            graph.params.set(ParamId::ECHO_RETURN, 1.0);
            graph.params.set(ParamId::ECHO_FEEDBACK, 0.4);
            graph.params.set(ParamId::ECHO_TIME_MS, 30.0);
            graph.params.set(ParamId::ECHO_SEND_BANDPASS_HZ, 220.0);
            graph.params.set(ParamId::ECHO_SEND_BANDPASS_Q, 2.0);
            graph.set_track(sine_track_amp(220.0, 2.0, 0.2));
            graph.play();

            let _ = graph.render_seconds(0.5);
            let before = graph.render_seconds(0.2);
            assert!(rms(&before) < 1.0e-7, "the dry bus should be muted");

            graph.params.set_bool(ParamId::ECHO_PUNCH, true);
            let during = graph.render_seconds(0.4);
            graph.params.set_bool(ParamId::ECHO_PUNCH, false);
            let after = graph.render_seconds(0.2);

            let mut peak_step = 0.0f32;
            let mut previous = 0.0f32;
            for sample in before
                .iter()
                .chain(during.iter())
                .chain(after.iter())
                .step_by(2)
            {
                peak_step = peak_step.max((sample - previous).abs());
                previous = *sample;
            }
            assert!(
                rms(&during) > 0.001,
                "echo punch did not reach the bus: {}",
                rms(&during)
            );
            assert!(
                peak_step < 0.02,
                "echo punch stepped by {peak_step}, expected a de-clicked ramp"
            );
            assert!(
                before
                    .iter()
                    .chain(during.iter())
                    .chain(after.iter())
                    .all(|sample| sample.is_finite()),
                "echo punch output must stay finite"
            );

            graph.params.set_bool(ParamId::AUX_PUNCH_ENABLED, false);
            graph.params.set_bool(ParamId::ECHO_PUNCH, true);
            graph.render_seconds(0.15);
            assert!(rms(&graph.render_seconds(0.05)) < 1.0e-5);
            assert!(graph.params.get_bool(ParamId::ECHO_PUNCH));

            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            for index in 0..4 {
                graph.params.set(ParamId::BAND_GAIN[index], -60.0);
            }
            graph.params.set(ParamId::REVERB_SEND, 1.0);
            graph.params.set(ParamId::REVERB_RETURN, 1.0);
            graph.params.set(ParamId::REVERB_DECAY, 0.85);
            graph.params.set(ParamId::REVERB_TONE, 0.6);
            graph.params.set(ParamId::REVERB_TYPE, 0.0);
            graph.params.set(ParamId::REVERB_SEND_BANDPASS_HZ, 220.0);
            graph.params.set(ParamId::REVERB_SEND_BANDPASS_Q, 2.0);
            // Let the post-isolator send smoother start from zero without a startup burst before the
            // track is loaded; otherwise the reverb tail from graph construction masks the punch test.
            let _ = graph.render_seconds(0.5);
            graph.set_track(sine_track_amp(220.0, 3.0, 0.2));
            graph.play();
            let _ = graph.render_seconds(0.5);
            let before = graph.render_seconds(0.2);
            assert!(rms(&before) < 1.0e-7);

            graph.params.set_bool(ParamId::REVERB_PUNCH, true);
            let during = graph.render_seconds(0.5);
            graph.params.set_bool(ParamId::REVERB_PUNCH, false);
            let after = graph.render_seconds(0.2);
            assert!(
                rms(&during) > 0.0005,
                "reverb punch did not reach the bus: {}",
                rms(&during)
            );
            let mut peak_step = 0.0f32;
            let mut previous = 0.0f32;
            for sample in before
                .iter()
                .chain(during.iter())
                .chain(after.iter())
                .step_by(2)
            {
                peak_step = peak_step.max((sample - previous).abs());
                previous = *sample;
            }
            assert!(
                peak_step < 0.05,
                "reverb punch stepped by {peak_step}, expected a de-clicked ramp"
            );
            assert!(
                before
                    .iter()
                    .chain(during.iter())
                    .chain(after.iter())
                    .all(|sample| sample.is_finite()),
                "reverb punch output must stay finite"
            );
        }

        // Maximum echo feedback stays bounded in the graph.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.set(ParamId::ECHO_SEND, 1.0);
            graph.params.set(ParamId::ECHO_RETURN, 1.0);
            graph.params.set(ParamId::ECHO_FEEDBACK, 1.05);
            graph.params.set(ParamId::ECHO_TIME_MS, 20.0);
            graph.params.set(ParamId::ECHO_MODULATION, 1.0);
            set_deck_sends(&graph, 1.0, 0.0);
            graph.set_track(sine_track_amp(110.0, 5.0, 0.3));
            graph.play();
            let output = graph.render_seconds(4.0);
            let peak = output
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!(output.iter().all(|sample| sample.is_finite()));
            assert!(peak < 1.0, "maximum feedback exceeded the limiter: {peak}");
        }

        // Echo and reverb bypasses fade wet returns without changing music.
        {
            for (enabled, send, return_id) in [
                (
                    ParamId::ECHO_ENABLED,
                    ParamId::DECK_A_ECHO_SEND,
                    ParamId::ECHO_RETURN,
                ),
                (
                    ParamId::REVERB_ENABLED,
                    ParamId::DECK_A_REVERB_SEND,
                    ParamId::REVERB_RETURN,
                ),
            ] {
                let mut dry = OfflineGraph::new();
                let mut wet = OfflineGraph::new();
                for graph in [&mut dry, &mut wet] {
                    set_unity(graph);
                    graph.set_track(sine_track_amp(217.0, 2.0, 0.2));
                    graph.play();
                    graph.params.set(send, 1.0);
                    graph.params.set(ParamId::ECHO_TIME_MS, 50.0);
                }
                wet.params.set(return_id, 1.0);
                let dry_on = dry.render_seconds(0.5);
                let wet_on = wet.render_seconds(0.5);
                assert!(
                    dry_on
                        .iter()
                        .zip(&wet_on)
                        .any(|(a, b)| (a - b).abs() > 0.005)
                );

                wet.params.set_bool(enabled, false);
                dry.render_seconds(0.05);
                wet.render_seconds(0.05);
                let dry_off = dry.render_seconds(0.1);
                let wet_off = wet.render_seconds(0.1);
                assert!(
                    dry_off
                        .iter()
                        .zip(&wet_off)
                        .all(|(a, b)| (a - b).abs() < 1.0e-5)
                );
                assert_eq!(wet.params.get(return_id), 1.0);

                // Leave an active send running while bypassed. On re-enable, a clean echo
                // buffer cannot return it before the 50 ms delay has elapsed.
                if enabled == ParamId::ECHO_ENABLED {
                    dry.render_seconds(0.8);
                    wet.render_seconds(0.8);
                    wet.params.set_bool(enabled, true);
                    let dry_before_echo = dry.render_seconds(0.02);
                    let wet_before_echo = wet.render_seconds(0.02);
                    assert!(
                        dry_before_echo
                            .iter()
                            .zip(&wet_before_echo)
                            .all(|(a, b)| (a - b).abs() < 1.0e-4)
                    );
                }
            }
        }

        // Deck fx bypass skips the master inserts.
        {
            fn render(fx_enabled: bool) -> f32 {
                let mut graph = OfflineGraph::new();
                set_unity(&graph);
                graph.params.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
                graph.params.set(ParamId::COLOR_FILTER_SWEEP, -1.0);
                graph
                    .params
                    .set_bool(ParamId::DECK_A_FX_ENABLED, fx_enabled);
                graph.set_track(sine_track_amp(1_000.0, 2.0, 0.2));
                graph.play();
                let _ = graph.render_seconds(0.5); // settle the colour sweep and FX gate
                rms(&graph.render_seconds(0.5))
            }

            let coloured = render(true);
            let bypassed = render(false);
            assert!(
                coloured < bypassed * 0.2,
                "FX ON should pass through the LP 80 Hz insert: on {coloured} vs off {bypassed}"
            );
            assert!(
                bypassed > 0.1,
                "FX OFF should skip the colour filter and keep the dry level, got {bypassed}"
            );
        }

        // Deck fx toggle and hold gate only their own wet path and leave tails.
        {
            let settled = |mut graph: OfflineGraph| {
                let _ = graph.render_seconds(0.8); // settle the gate and prime the returns
                let output = graph.render_seconds(0.5);
                assert_finite_bounded(&output, "deck FX");
                output
            };
            let peak_difference = |a: &[f32], b: &[f32]| {
                a.iter()
                    .zip(b)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0f32, f32::max)
            };
            let wet = settled(deck_a_fx_graph(true, true, false));
            let dry = settled(deck_a_fx_graph(false, true, false));
            let wet_punch = settled(deck_a_fx_graph(false, true, true));
            let dry_punch = settled(deck_a_fx_graph(true, true, true));
            assert!(rms(&dry) > 0.05, "FX OFF must still pass the dry deck");
            assert!(rms(&wet) > rms(&dry) * 1.1, "FX ON should add wet energy");
            assert!(
                rms(&wet_punch) > rms(&dry) * 1.1,
                "FX OFF + HOLD should punch wet energy: hold {} vs dry {}",
                rms(&wet_punch),
                rms(&dry)
            );
            assert!(
                rms(&dry_punch) < rms(&wet) * 0.9 && rms(&dry_punch) > 0.05,
                "FX ON + HOLD should punch dry: hold {} vs wet {}",
                rms(&dry_punch),
                rms(&wet)
            );

            // Deck B's toggle and hold cannot change Deck A's output.
            let deck_b_off = settled(deck_a_fx_graph(true, false, false));
            assert!(peak_difference(&deck_b_off, &wet) < 1.0e-6);
            let mut deck_b_hold = deck_a_fx_graph(true, true, false);
            deck_b_hold.set_deck_fx_hold(1, true);
            assert!(peak_difference(&settled(deck_b_hold), &wet) < 1.0e-6);

            // Release after a wet punch: pause the dry source and prove the FX returns ring on.
            let mut graph = deck_a_fx_graph(false, true, true);
            let _ = graph.render_seconds(0.8);
            graph.set_deck_fx_hold(0, false);
            let _ = graph.render_seconds(0.05); // gate closes, deck dry input stops below
            graph.pause_deck(0);
            let tail = graph.render_seconds(0.3);
            assert_finite_bounded(&tail, "FX hold release tail");
            assert!(
                rms(&tail) > 0.005,
                "echo/reverb tails should outlive the release, got {}",
                rms(&tail)
            );

            // Repeated toggles on both decks stay finite and bounded.
            graph.play_deck(0);
            for index in 0..16 {
                graph
                    .params
                    .set_bool(ParamId::DECK_A_FX_ENABLED, index % 2 == 0);
                graph
                    .params
                    .set_bool(ParamId::DECK_B_FX_ENABLED, index % 3 == 0);
                assert_finite_bounded(&graph.render_frames(512), "deck FX toggle");
            }
        }

        // Echo reverb and filter presets stay safe with music then the siren.
        {
            let demo = crate::audio::demo::make().unwrap();
            for module in [ModuleKind::Echo, ModuleKind::Reverb, ModuleKind::Filter] {
                for preset in module.presets() {
                    let context = format!("{} preset {:?}", module.key(), preset.name);
                    let mut graph = OfflineGraph::new();
                    set_unity(&graph);
                    graph.set_track(demo.clone());
                    graph.play();
                    preset.apply(&graph.params);
                    let music = graph.render_seconds(0.3);
                    assert_finite_bounded(&music, &context);
                    assert!(
                        music.iter().any(|sample| sample.abs() > 1.0e-5),
                        "{context} produced silence"
                    );
                    // The whole console must stay safe after a recall.
                    graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
                    assert_finite_bounded(&graph.render_seconds(2.0), &context);
                }
            }
        }
    }

    #[test]
    fn sampler_pads_follow_bypass_kills_and_sends() {
        // Sampler direct bypasses and through follows band kills.
        {
            let output = render_sample_case(true, false, 1.0, 0.0, 0.0, 0.0, 0.0);
            let settled = &output[output.len() / 2..];
            assert!(
                output.iter().all(|sample| sample.is_finite()),
                "direct sample output must stay finite"
            );
            assert!(
                rms(settled) > 0.1,
                "direct sample should bypass all kills: {}",
                rms(settled)
            );

            let output = render_sample_case(true, true, 1.0, 0.0, 0.0, 0.0, 0.0);
            let peak = output
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!(
                output.iter().all(|sample| sample.is_finite()),
                "through-kills sample output must stay finite"
            );
            assert!(
                peak < 1.0e-4,
                "through-kills sample escaped the isolator: peak {peak}"
            );
        }

        // Sampler thru kills follows a low kill in standard mode.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.apply_isolator_mode(IsolatorMode::Standard);
            graph.params.set_bool(ParamId::SAMPLER_THROUGH_KILLS, true);
            graph.params.set(ParamId::SAMPLE_ECHO_SEND[0], 0.0);
            graph.params.set(ParamId::SAMPLE_REVERB_SEND[0], 0.0);
            graph.set_sample(0, sine_track_amp(30.0, 2.0, 0.5));
            let _ = graph.render_seconds(0.4);
            graph.trigger_sample(0);
            let open = graph.render_seconds(0.2);
            assert!(
                rms(&open) > 0.1,
                "THRU sample should sound while LOW is open, got {}",
                rms(&open)
            );

            graph.params.set_bool(ParamId::BAND_KILLS[0][1], true);
            let _ = graph.render_seconds(0.15);
            let killed = graph.render_seconds(0.2);
            let peak = killed
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!(
                peak < 1.0e-3,
                "a Standard LOW kill should mute THRU samples, peak {peak}"
            );
        }

        // Pad gain and sends are independent in the graph.
        {
            let window = |output: &[f32]| {
                let start = (0.1 * ENGINE_RATE as f32) as usize * 2;
                rms(&output[start..])
            };

            let echo_tail = render_pad_tail(1.0, 1.0, 0.0, 1.0, 0.0);
            let no_echo_tail = render_pad_tail(1.0, 0.0, 0.0, 1.0, 0.0);
            let reverb_tail = render_pad_tail(1.0, 0.0, 1.0, 0.0, 1.0);
            let no_reverb_tail = render_pad_tail(1.0, 0.0, 0.0, 0.0, 1.0);
            let gain_muted_tail = render_pad_tail(0.0, 1.0, 1.0, 1.0, 1.0);

            let echo_rms = window(&echo_tail);
            let no_echo_rms = window(&no_echo_tail);
            let reverb_rms = window(&reverb_tail);
            let no_reverb_rms = window(&no_reverb_tail);
            let muted_rms = window(&gain_muted_tail);

            assert!(
                echo_rms > 0.0005 && echo_rms > no_echo_rms * 10.0,
                "echo send did not feed the echo bus: {echo_rms} vs {no_echo_rms}"
            );
            assert!(
                reverb_rms > 0.0005 && reverb_rms > no_reverb_rms * 10.0,
                "reverb send did not feed the reverb bus: {reverb_rms} vs {no_reverb_rms}"
            );
            assert!(
                muted_rms < 0.0001,
                "pad gain should gate the send buses: {muted_rms}"
            );
        }
    }

    #[test]
    fn siren_oscillator_is_bounded_and_deterministic() {
        // Siren waveforms are finite bounded and feed the aux buses.
        {
            for waveform in 0..ParamId::SIREN_WAVEFORM.spec().variants.len() {
                let dry_only = render_siren_case(waveform, 0.0, 0.0, true);
                let with_fx = render_siren_case(waveform, 1.0, 1.0, true);
                let dry_rms = rms(&dry_only[dry_only.len() / 2..]);
                let fx_rms = rms(&with_fx[with_fx.len() / 2..]);
                let peak = with_fx
                    .iter()
                    .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                assert!(
                    with_fx.iter().all(|sample| sample.is_finite()),
                    "waveform {waveform} produced a non-finite sample"
                );
                assert!(peak < 0.9, "waveform {waveform} ran away to {peak}");
                assert!(dry_rms > 0.001, "waveform {waveform} was silent");
                assert!(
                    fx_rms > dry_rms * 1.05,
                    "waveform {waveform} did not feed the aux buses: {fx_rms} vs {dry_rms}"
                );
            }
        }

        // Siren sine lfo sweeps plus or minus one and a half octaves.
        {
            let base = 330.0f32;
            let (low, high) =
                siren_pitch_range(SirenLfoShape::Sine, SirenWaveform::Sine, base, 2.0, 2.0);
            assert!(
                high / base > 2.5 && base / low > 2.5,
                "sine LFO must exceed the old ±8% cap: {low:.1}..{high:.1} Hz around {base}"
            );
            let expected_high = base * 2.0f32.powf(1.5);
            let expected_low = base / 2.0f32.powf(1.5);
            assert!(
                (high - expected_high).abs() < expected_high * 0.05,
                "sine LFO top should be about {expected_high:.1} Hz, got {high:.1}"
            );
            assert!(
                (low - expected_low).abs() < expected_low * 0.05,
                "sine LFO bottom should be about {expected_low:.1} Hz, got {low:.1}"
            );
            assert!(
                low >= 25.0 && high <= 14_000.0,
                "sine LFO escaped the 25..=14000 Hz clamp: {low}..{high}"
            );
        }

        // Siren square lfo is a smoothed two tone.
        {
            let base = 330.0f32;
            let mut siren = Siren::new(ENGINE_RATE as f32);
            siren.set_waveform(SirenWaveform::Sine);
            siren.set_lfo_shape(SirenLfoShape::Square);
            let frames = (2.0 * ENGINE_RATE as f32) as usize;
            let mut low = f32::INFINITY;
            let mut high = 0.0f32;
            let mut peak_ratio = 1.0f32;
            let mut previous: Option<f32> = None;
            for _ in 0..frames {
                let _ = siren.process(true, base, 2.0, 1.0);
                let pitch = siren.last_pitch_hz();
                low = low.min(pitch);
                high = high.max(pitch);
                if let Some(previous) = previous {
                    let ratio = (pitch / previous).max(previous / pitch);
                    peak_ratio = peak_ratio.max(ratio);
                }
                previous = Some(pitch);
            }
            let expected_high = base * 2.0f32.powf(1.5);
            let expected_low = base / 2.0f32.powf(1.5);
            assert!(
                (high - expected_high).abs() < expected_high * 0.02,
                "square LFO high plateau should be about {expected_high:.1} Hz, got {high:.1}"
            );
            assert!(
                (low - expected_low).abs() < expected_low * 0.02,
                "square LFO low plateau should be about {expected_low:.1} Hz, got {low:.1}"
            );
            assert!(
                peak_ratio < 1.3,
                "square edge jumped {peak_ratio:.2}x in one sample; the 1.5 ms slew should smooth it"
            );
        }

        // Siren ramps attack high or low and sweep monotonically.
        {
            let base = 330.0f32;
            let mut siren = Siren::new(ENGINE_RATE as f32);
            siren.set_waveform(SirenWaveform::Triangle);
            siren.set_lfo_shape(SirenLfoShape::RampDown);
            let expected_attack = base * 2.0f32.powf(1.5);
            let _ = siren.process(true, base, 1.0, 1.0);
            let attack = siren.last_pitch_hz();
            assert!(
                (attack - expected_attack).abs() < 1.0,
                "ramp down should attack high at about {expected_attack:.1} Hz, got {attack:.1}"
            );

            let mut previous = attack;
            for _ in 0..(0.4 * ENGINE_RATE as f32) as usize {
                let _ = siren.process(true, base, 1.0, 1.0);
                let pitch = siren.last_pitch_hz();
                assert!(
                    pitch <= previous + 1.0e-3,
                    "ramp down should fall across the cycle: {previous:.2} -> {pitch:.2}"
                );
                previous = pitch;
            }
            assert!(
                previous < attack * 0.5,
                "ramp down should be well below its attack after 40% of a cycle: {attack:.1} -> {previous:.1}"
            );

            let mut siren = Siren::new(ENGINE_RATE as f32);
            siren.set_waveform(SirenWaveform::Triangle);
            siren.set_lfo_shape(SirenLfoShape::RampUp);
            let expected_attack = base / 2.0f32.powf(1.5);
            let _ = siren.process(true, base, 1.0, 1.0);
            let attack = siren.last_pitch_hz();
            assert!(
                (attack - expected_attack).abs() < 1.0,
                "ramp up should attack low at about {expected_attack:.1} Hz, got {attack:.1}"
            );

            let mut previous = attack;
            for _ in 0..(0.4 * ENGINE_RATE as f32) as usize {
                let _ = siren.process(true, base, 1.0, 1.0);
                let pitch = siren.last_pitch_hz();
                assert!(
                    pitch >= previous - 1.0e-3,
                    "ramp up should rise across the cycle: {previous:.2} -> {pitch:.2}"
                );
                previous = pitch;
            }
            assert!(
                previous > attack * 2.0,
                "ramp up should be well above its attack after 40% of a cycle: {attack:.1} -> {previous:.1}"
            );
        }

        // Siren chopper gates amplitude without moving pitch.
        {
            let base = 330.0f32;
            let rate = 4.0f32;
            let mut siren = Siren::new(ENGINE_RATE as f32);
            siren.set_waveform(SirenWaveform::Sine);
            siren.set_lfo_shape(SirenLfoShape::Chopper);
            let frames = (1.0 * ENGINE_RATE as f32) as usize;
            let cycle = (ENGINE_RATE as f32 / rate) as usize;
            let mut high_energy = 0.0f64;
            let mut high_frames = 0usize;
            let mut low_energy = 0.0f64;
            let mut low_frames = 0usize;
            for frame in 0..frames {
                let output = siren.process(true, base, rate, 1.0);
                assert!(
                    (siren.last_pitch_hz() - base).abs() < 1.0e-4,
                    "chopper should hold pitch at {base} Hz, got {}",
                    siren.last_pitch_hz()
                );
                assert!(output.is_finite() && output.abs() <= 1.0);
                let phase = frame % cycle;
                // Measure the settled middle of each half, away from the 2 ms chop slew.
                if (cycle / 10..cycle * 4 / 10).contains(&phase) {
                    high_energy += f64::from(output * output);
                    high_frames += 1;
                } else if (cycle * 6 / 10..cycle * 9 / 10).contains(&phase) {
                    low_energy += f64::from(output * output);
                    low_frames += 1;
                }
            }
            let high_rms = (high_energy / high_frames as f64).sqrt();
            let low_rms = (low_energy / low_frames as f64).sqrt();
            assert!(
                high_rms > 0.05,
                "chopper high half should stay audible, RMS {high_rms:.4}"
            );
            assert!(
                low_rms < high_rms * 0.1,
                "chopper should gate the low half: high {high_rms:.4} vs low {low_rms:.4}"
            );
        }

        // Siren trigger resets lfo phase and starts at shape phase zero.
        {
            let base = 330.0f32;
            let cases = [
                (SirenLfoShape::Sine, 1.0f32),
                (SirenLfoShape::Square, 2.0f32.powf(1.5)),
                (SirenLfoShape::RampDown, 2.0f32.powf(1.5)),
                (SirenLfoShape::RampUp, 2.0f32.powf(-1.5)),
                (SirenLfoShape::Chopper, 1.0),
            ];
            for (shape, factor) in cases {
                let mut siren = Siren::new(ENGINE_RATE as f32);
                siren.set_waveform(SirenWaveform::Square);
                siren.set_lfo_shape(shape);
                for _ in 0..(0.3 * ENGINE_RATE as f32) as usize {
                    let _ = siren.process(true, base, 6.0, 1.0);
                }
                for _ in 0..(0.1 * ENGINE_RATE as f32) as usize {
                    let _ = siren.process(false, base, 6.0, 1.0);
                }
                let _ = siren.process(true, base, 6.0, 1.0);
                assert!(
                    siren.lfo_phase() < 0.001,
                    "{shape:?} did not reset its LFO phase on the rising edge: {}",
                    siren.lfo_phase()
                );
                let expected = base * factor;
                assert!(
                    (siren.last_pitch_hz() - expected).abs() < 0.5,
                    "{shape:?} should start at its phase-0 pitch: {} vs {expected:.2}",
                    siren.last_pitch_hz()
                );
            }
        }

        // Siren trigger sequences are bit identical.
        {
            let first = render_siren_trigger_sequence();
            let second = render_siren_trigger_sequence();
            assert_eq!(first.len(), second.len());
            assert!(
                first
                    .iter()
                    .zip(&second)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "two identical trigger sequences rendered different audio"
            );
        }

        // Every siren lfo shape renders bounded through the graph.
        {
            for choice in 0..ParamId::SIREN_LFO_SHAPE.spec().variants.len() {
                let mut graph = OfflineGraph::new();
                set_unity(&graph);
                graph.params.set(ParamId::SIREN_WAVEFORM, 2.0);
                graph.params.set(ParamId::SIREN_LFO_SHAPE, choice as f32);
                graph.params.set(ParamId::SIREN_PITCH_HZ, 330.0);
                graph.params.set(ParamId::SIREN_RATE_HZ, 4.0);
                graph.params.set(ParamId::SIREN_DEPTH, 1.0);
                graph.params.set(ParamId::SIREN_DRY, 1.0);
                graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
                let output = graph.render_seconds(0.5);
                assert!(
                    output
                        .iter()
                        .all(|sample| sample.is_finite() && sample.abs() <= 1.0),
                    "LFO shape {choice} produced a non-finite or limiter-breaking sample"
                );
                assert!(
                    output.iter().any(|sample| sample.abs() > 1.0e-4),
                    "LFO shape {choice} rendered silence"
                );
            }
        }

        // Siren module presets stay safe and fire into echo and reverb buses.
        {
            for preset in ModuleKind::Siren.presets() {
                let render = |fx_return: f32, seconds: f32| {
                    let mut graph = OfflineGraph::new();
                    set_unity(&graph);
                    graph.params.set(ParamId::ECHO_RETURN, fx_return);
                    graph.params.set(ParamId::REVERB_RETURN, fx_return);
                    graph.params.set(ParamId::ECHO_TIME_MS, 20.0);
                    graph.params.set(ParamId::ECHO_FEEDBACK, 0.0);
                    preset.apply(&graph.params);
                    graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
                    graph.render_seconds(seconds)
                };
                let dry = render(0.0, 0.4);
                let with_fx = render(1.0, 1.5);
                assert_finite_bounded(&with_fx, preset.name);
                let dry_rms = rms(&dry[dry.len() / 2..]);
                assert!(dry_rms > 0.001, "siren preset {:?} was silent", preset.name);
                // Delayed audio can cancel part of the dry signal at some pitches.
                let wet_only: Vec<_> = with_fx
                    .iter()
                    .zip(&dry)
                    .skip(dry.len() / 2)
                    .map(|(wet, dry)| wet - dry)
                    .collect();
                assert!(
                    rms(&wet_only) > dry_rms * 0.02,
                    "siren preset {:?} did not feed the aux buses",
                    preset.name
                );
            }
        }
    }

    #[test]
    fn siren_release_and_bypass_are_silent() {
        // Siren momentary release is click free and silent.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.set(ParamId::SIREN_WAVEFORM, 0.0);
            graph.params.set(ParamId::SIREN_PITCH_HZ, 110.0);
            graph.params.set(ParamId::SIREN_RATE_HZ, 0.0);
            graph.params.set(ParamId::SIREN_DEPTH, 0.0);
            graph.params.set(ParamId::SIREN_DRY, 1.0);
            graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
            let mut output = graph.render_seconds(0.1);
            graph.params.set_bool(ParamId::SIREN_TRIGGER, false);
            output.extend(graph.render_seconds(0.2));

            let mut previous = 0.0f32;
            let mut peak_step = 0.0f32;
            for sample in output.iter().step_by(2) {
                peak_step = peak_step.max((sample - previous).abs());
                previous = *sample;
            }
            let settled = &output[output.len() - (0.05 * ENGINE_RATE as f32) as usize * 2..];
            assert!(peak_step < 0.02, "siren release stepped by {peak_step}");
            assert!(
                rms(settled) < 1.0e-4,
                "siren did not release to silence: {}",
                rms(settled)
            );
        }

        // Siren bypass silences a held trigger without changing it.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
            assert!(rms(&graph.render_seconds(0.1)) > 0.01);

            graph.params.set_bool(ParamId::SIREN_ENABLED, false);
            graph.render_seconds(0.2);
            assert!(rms(&graph.render_seconds(0.05)) < 1.0e-5);
            assert!(graph.params.get_bool(ParamId::SIREN_TRIGGER));

            graph.params.set_bool(ParamId::SIREN_ENABLED, true);
            assert!(rms(&graph.render_seconds(0.1)) > 0.01);
        }
    }

    #[test]
    fn color_filter_sweeps_fully_wet_and_neutral_at_centre() {
        // Color filter sweep lowers tone energy and centre is neutral.
        {
            fn render_color(enabled: bool, sweep: f32) -> Vec<f32> {
                let mut graph = OfflineGraph::new();
                set_unity(&graph);
                graph
                    .params
                    .set_bool(ParamId::COLOR_FILTER_ENABLED, enabled);
                graph.params.set(ParamId::COLOR_FILTER_SWEEP, sweep);
                graph.params.set(ParamId::COLOR_FILTER_RESONANCE, 2.0);
                graph.set_track(sine_track_amp(1_000.0, 2.5, 0.2));
                graph.play();
                let _ = graph.render_seconds(0.5); // settle the sweep and colour blend
                let output = graph.render_seconds(0.75);
                let _ = graph.meters();
                output
            }

            let bypass = render_color(false, 0.0);
            let centre = render_color(true, 0.0);
            let low_pass = render_color(true, -1.0);
            let high_pass = render_color(true, 1.0);

            let bypass_rms = rms(&bypass);
            let centre_rms = rms(&centre);
            assert!(
                (centre_rms - bypass_rms).abs() < 1.0e-5,
                "the colour filter must be neutral at centre: bypass {bypass_rms} vs centre {centre_rms}"
            );

            let low_rms = rms(&low_pass);
            let high_rms = rms(&high_pass);
            assert!(
                low_rms < centre_rms * 0.2,
                "LP 80 Hz should strongly attenuate 1 kHz: {low_rms} vs {centre_rms}"
            );
            assert!(
                high_rms < centre_rms * 0.3,
                "HP 4 kHz should attenuate 1 kHz: {high_rms} vs {centre_rms}"
            );
            for output in [&bypass, &centre, &low_pass, &high_pass] {
                assert_finite_bounded(output, "colour filter sweep");
            }
        }

        // Color filter mid sweep is fully wet not a dry blend.
        {
            let frequency = 1_000.0f32;
            let amplitude = 0.2f32;
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
            graph.params.set(ParamId::COLOR_FILTER_SWEEP, -0.5);
            graph.params.set(ParamId::COLOR_FILTER_RESONANCE, 2.0);
            graph.set_track(sine_track_amp(frequency, 2.0, amplitude));
            graph.play();
            let _ = graph.render_seconds(0.5); // settle the sweep and the wet ramp
            let output = graph.render_seconds(0.75);
            let engine_rms = rms(&output);

            let (low_hz, _) = crate::audio::inserts::color_cutoffs(-0.5);
            let g = crate::audio::svf::svf_g(ENGINE_RATE as f32, low_hz);
            let k = 0.5; // COLOR_FILTER_RESONANCE = 2.0
            let mut filter = crate::audio::svf::StateVariableFilter::default();
            let start = (0.5 * ENGINE_RATE as f32) as usize;
            let end = ((0.5 + 0.75) * ENGINE_RATE as f32) as usize;
            let mut wet = Vec::with_capacity(end - start);
            let mut half_dry = Vec::with_capacity(end - start);
            for frame in 0..end {
                let dry = (TAU * frequency * frame as f32 / ENGINE_RATE as f32).sin() * amplitude;
                let (low, _, _) = filter.process(dry, g, k);
                if frame >= start {
                    wet.push(low);
                    half_dry.push((dry + low) * 0.5);
                }
            }
            let wet_rms = rms(&wet);
            let half_dry_rms = rms(&half_dry);
            assert!(
                (engine_rms - wet_rms).abs() < wet_rms * 0.03,
                "mid-sweep should match a 100% wet LP: engine {engine_rms} vs wet {wet_rms}"
            );
            assert!(
                (engine_rms - half_dry_rms).abs() > half_dry_rms * 0.05,
                "mid-sweep must not be a 50/50 dry blend: engine {engine_rms} vs blend {half_dry_rms}"
            );
            assert_finite_bounded(&output, "mid-sweep colour filter");
        }
    }

    /// Deck A alone through the crossfader with high sends and returns; Deck B carries no signal.
    fn deck_a_fx_graph(fx_a: bool, fx_b: bool, hold_a: bool) -> OfflineGraph {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set_bool(ParamId::ECHO_ENABLED, true);
        graph.params.set_bool(ParamId::REVERB_ENABLED, true);
        graph.params.set(ParamId::ECHO_TIME_MS, 30.0);
        graph.params.set(ParamId::ECHO_FEEDBACK, 0.5);
        graph.params.set(ParamId::ECHO_RETURN, 1.0);
        graph.params.set(ParamId::REVERB_RETURN, 1.0);
        graph.params.set(ParamId::REVERB_DECAY, 0.8);
        graph.params.set_bool(ParamId::DECK_A_FX_ENABLED, fx_a);
        graph.params.set_bool(ParamId::DECK_B_FX_ENABLED, fx_b);
        graph.params.set(ParamId::DECK_ECHO_SENDS[0], 1.0);
        graph.params.set(ParamId::DECK_REVERB_SENDS[0], 1.0);
        graph.set_deck_fx_hold(0, hold_a);
        graph.set_deck_track(0, sine_track_amp(330.0, 6.0, 0.25));
        graph.play_deck(0);
        graph
    }

    #[test]
    fn long_and_extreme_sessions_stay_finite() {
        // Long session stays finite and bounded.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.load_demo().unwrap();
            graph.params.set(ParamId::ECHO_FEEDBACK, 1.05);
            graph.params.set(ParamId::ECHO_MODULATION, 1.0);
            graph.params.set(ParamId::REVERB_DECAY, 0.95);
            graph.params.set_bool(ParamId::FILTER_ENABLED, true);
            graph.params.set(ParamId::FILTER_CUTOFF_HZ, 4_000.0);
            graph.params.set(ParamId::FILTER_RESONANCE, 1.5);
            for deck in 0..2 {
                graph.params.set(ParamId::DECK_ECHO_SENDS[deck], 0.6);
                graph.params.set(ParamId::DECK_REVERB_SENDS[deck], 0.4);
            }
            graph.set_sample(0, sine_track_amp(220.0, 8.0, 0.30));
            graph.set_sample(1, sine_track_amp(440.0, 8.0, 0.25));
            graph.set_deck_track(1, sine_track_amp(660.0, 30.0, 0.20));
            graph.play();
            graph.play_deck(1);

            let presets = factory_presets();
            let block_frames = 512;
            let blocks = (20.0 * ENGINE_RATE as f32 / block_frames as f32) as usize;
            let mut output = vec![0.0f32; block_frames * 2];

            for block in 0..blocks {
                if block % 3 == 0 {
                    let index = (block / 3) % 4;
                    let next = !graph.params.get_bool(ParamId::BAND_KILL[index]);
                    graph.params.set_bool(ParamId::BAND_KILL[index], next);
                }
                if block % 5 == 0 {
                    for index in 0..4 {
                        graph
                            .params
                            .set_bool(ParamId::BAND_KILL_MOMENTARY[index], false);
                    }
                    let index = (block / 5) % 4;
                    graph
                        .params
                        .set_bool(ParamId::BAND_KILL_MOMENTARY[index], true);
                }
                if block % 4 == 0 {
                    let index = (block / 4) % 4;
                    let next = !graph.params.get_bool(ParamId::BAND_KILL_B[index]);
                    graph.params.set_bool(ParamId::BAND_KILL_B[index], next);
                }
                if block % 6 == 0 {
                    for index in 0..4 {
                        graph
                            .params
                            .set_bool(ParamId::BAND_KILL_MOMENTARY_B[index], false);
                    }
                    let index = (block / 6) % 4;
                    graph
                        .params
                        .set_bool(ParamId::BAND_KILL_MOMENTARY_B[index], true);
                }
                if block % 9 == 0 {
                    graph
                        .params
                        .set(ParamId::DECK_ECHO_SENDS[1], ((block / 9) % 2) as f32 * 0.5);
                    graph.params.set(
                        ParamId::DECK_REVERB_SENDS[1],
                        ((block / 9 + 1) % 2) as f32 * 0.4,
                    );
                }
                if block % 4 == 0 {
                    graph.trigger_sample((block / 4) % 2);
                }
                if block % 11 == 0 {
                    let next = !graph.params.get_bool(ParamId::SIREN_TRIGGER);
                    graph.params.set_bool(ParamId::SIREN_TRIGGER, next);
                }
                if block % 7 == 0 {
                    let cutoff = 80.0 * 200.0f32.powf((block % 37) as f32 / 36.0);
                    graph.params.set(ParamId::FILTER_CUTOFF_HZ, cutoff);
                }
                if block % 13 == 0 {
                    graph.params.set(ParamId::ECHO_FEEDBACK, 0.95);
                }
                if block % 17 == 0 {
                    presets[block % presets.len()].apply(&graph.params).unwrap();
                }

                graph.render_into(&mut output);
                assert!(
                    output
                        .iter()
                        .all(|sample| sample.is_finite() && sample.abs() <= 1.0),
                    "stress block {block} escaped the limiter or produced a non-finite sample"
                );

                if block % 32 == 0 {
                    let frame = graph.meters();
                    assert!(
                        frame
                            .bands
                            .iter()
                            .chain(frame.bands_b.iter())
                            .all(|peak| peak.is_finite() && *peak >= 0.0)
                    );
                    assert!(
                        frame
                            .pads
                            .iter()
                            .all(|peak| peak.is_finite() && *peak >= 0.0)
                    );
                    assert!(frame.siren.is_finite() && frame.siren >= 0.0);
                    assert!(frame.gain_reduction_db.is_finite());
                }
            }

            let frame = graph.meters();
            assert!(frame.peak_l.is_finite() && frame.peak_r.is_finite());
            assert!(frame.rms_l.is_finite() && frame.rms_r.is_finite());
            assert!(graph.position_seconds() > 1.0);
            assert_eq!(output.len(), block_frames * 2);
        }

        // Backspin with active echo and reverb sends stays finite.
        {
            let mut graph = backspin_graph(0.0);
            graph.params.set(ParamId::ECHO_SEND, 1.0);
            graph.params.set(ParamId::ECHO_RETURN, 1.0);
            graph.params.set(ParamId::ECHO_FEEDBACK, 0.9);
            graph.params.set(ParamId::ECHO_TIME_MS, 60.0);
            graph.params.set(ParamId::REVERB_SEND, 1.0);
            graph.params.set(ParamId::REVERB_RETURN, 1.0);
            graph.params.set(ParamId::REVERB_DECAY, 0.9);
            for deck in 0..2 {
                graph.params.set(ParamId::DECK_ECHO_SENDS[deck], 0.8);
                graph.params.set(ParamId::DECK_REVERB_SENDS[deck], 0.8);
            }
            graph.set_deck_track(0, sine_track_amp(220.0, 10.0, 0.25));
            graph.set_deck_position(0, 4 * u64::from(ENGINE_RATE));
            graph.play_deck(0);
            let _ = graph.render_seconds(0.5); // prime both FX tails

            assert!(graph.request_backspin(0));
            let output = graph.render_seconds(1.0);
            assert_finite_bounded(&output, "backspin with echo and reverb sends");
            assert!(!graph.backspinning(0));
        }
    }

    fn backspin_graph(cue_seconds: f32) -> OfflineGraph {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, tone_track(0.2, 10.0));
        graph.set_deck_cue(0, cue_seconds);
        graph.set_deck_position(0, 4 * u64::from(ENGINE_RATE));
        graph
    }

    #[test]
    fn mic_talkover_and_fx_sends() {
        // Mic channel talkover ducks music and bypass but not siren or mic direct.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            // Deck A plays steady 440 Hz tone with FX OFF (clean bypass) to confirm even FX-OFF decks duck.
            graph.set_deck_track(0, sine_track_amp(440.0, 5.0, 0.2));
            graph.params.set_bool(ParamId::DECK_A_FX_ENABLED, false);
            graph.play_deck(0);

            // Enable Mic with HPF OFF, Talkover ON (-12 dB depth, -24 dB threshold).
            graph.params.set_bool(ParamId::MIC_ENABLED, true);
            graph.params.set(ParamId::MIC_HPF_HZ, 0.0);
            graph.params.set_bool(ParamId::MIC_MUTE, false);
            graph.params.set_bool(ParamId::MIC_TALKOVER_ENABLED, true);
            graph.params.set(ParamId::MIC_TALKOVER_DEPTH_DB, -12.0);
            graph.params.set(ParamId::MIC_TALKOVER_THRESHOLD_DB, -24.0);

            // Close the global Dub Filter aggressively to prove Mic Direct bypasses it.
            close_music_filter(&graph);

            // Push 2 seconds of 1 kHz stereo sine (0.3 peak) into Mic (orthogonal to Deck A's 440 Hz).
            graph.push_mic_input(&tone_samples(0.3, 2.0));
            let output = render_blocks(&mut graph, 24, 2_048);
            assert_finite_bounded(&output, "mic + talkover + bypass deck");
            let (left, _) = settled_levels(&output, 0.2);
            let expected_ducked_deck = 0.2 * 10.0f32.powf(-12.0 / 20.0);
            let expected_sum = expected_ducked_deck.hypot(0.3);
            assert!(
                (left - expected_sum).abs() < 0.02,
                "expected orthogonal sum of ducked deck ({expected_ducked_deck:.3}) + unducked mic (0.3) = {expected_sum:.3}, got {left:.3}"
            );

            let meter = graph.meters();
            assert!(
                meter.mic_peak > 0.25 && meter.mic_rms > 0.18,
                "mic meters should publish peak & RMS: peak={}, rms={}",
                meter.mic_peak,
                meter.mic_rms
            );
            assert!(
                (meter.talkover_duck_db - 12.0).abs() < 0.5,
                "talkover meter should report ~12 dB ducking, got {}",
                meter.talkover_duck_db
            );

            // Disable the 40 Hz music Dub Filter so the 440 Hz Siren passes cleanly,
            // then trigger Siren while Talkover is active: Siren dry is NOT ducked.
            graph.params.set_bool(ParamId::FILTER_ENABLED, false);
            graph.params.set(ParamId::SIREN_WAVEFORM, 0.0);
            graph.params.set(ParamId::SIREN_PITCH_HZ, 440.0);
            graph.params.set(ParamId::SIREN_RATE_HZ, 0.0);
            graph.params.set(ParamId::SIREN_DEPTH, 0.0);
            graph.params.set(ParamId::SIREN_DRY, 1.0);
            graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
            graph.push_mic_input(&tone_samples(0.3, 1.0));
            let with_siren = render_blocks(&mut graph, 10, 2_048);
            assert_finite_bounded(&with_siren, "mic talkover + siren");
            let siren_peak = with_siren
                .iter()
                .skip(with_siren.len() / 2)
                .fold(0.0f32, |acc, s| acc.max(s.abs()));
            assert!(
                siren_peak > expected_sum + 0.20,
                "siren must not be ducked by talkover, peak={siren_peak:.3}, base={expected_sum:.3}"
            );
        }

        // Mic fx sends feed echo and decay naturally on mute.
        {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.params.set_bool(ParamId::MIC_ENABLED, true);
            graph.params.set(ParamId::MIC_HPF_HZ, 0.0);
            graph.params.set_bool(ParamId::MIC_MUTE, true);
            graph.params.set(ParamId::MIC_ECHO_SEND, 1.0);
            graph.params.set(ParamId::ECHO_RETURN, 0.8);
            graph.params.set(ParamId::ECHO_TIME_MS, 40.0);
            graph.params.set(ParamId::ECHO_FEEDBACK, 0.65);

            // Hold PTT to send a vocal-band tone burst into Tape Echo.
            let mic_tone: Vec<f32> = (0..48_000)
                .flat_map(|i| {
                    let s = (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.4;
                    [s, s]
                })
                .collect();
            graph.set_mic_ptt_hold(true);
            graph.push_mic_input(&mic_tone);
            let _ = render_blocks(&mut graph, 12, 2_048);

            // Release PTT (mic returns to muted): direct mic goes silent, echo tail still rings.
            graph.set_mic_ptt_hold(false);
            graph.push_mic_input(&mic_tone);
            let tail = render_blocks(&mut graph, 8, 2_048);
            assert_finite_bounded(&tail, "mic echo tail after PTT release");
            let tail_rms = rms(&tail[tail.len() / 4..tail.len() / 2]);
            assert!(
                tail_rms > 0.01,
                "echo tail from mic send should ring out after PTT release, rms={tail_rms}"
            );
            let meter = graph.meters();
            assert!(
                meter.mic_rms < 1.0e-3,
                "direct mic RMS should be silent after PTT release, got {}",
                meter.mic_rms
            );
        }
    }

    /// Settles a unity graph with the given effect punched-to wet path: global send and return
    /// open, per-deck sends at zero, so only AUX PUNCH can feed the effect.
    fn punch_graph(rate: u32, echo: bool) -> OfflineGraph {
        let mut graph = OfflineGraph::at_rate(rate);
        set_unity(&graph);
        configure_punch_fx(&graph, echo);
        // Let the send and return smoothers settle before any audio exists.
        let _ = graph.render_seconds(0.5);
        graph
    }

    fn configure_punch_fx(graph: &OfflineGraph, echo: bool) {
        let params = &graph.params;
        params.set_bool(ParamId::AUX_PUNCH_ENABLED, true);
        params.set_bool(ParamId::ECHO_ENABLED, true);
        params.set_bool(ParamId::REVERB_ENABLED, true);
        params.set_bool(ParamId::ECHO_SYNC, false);
        params.set(ParamId::ECHO_TIME_MS, 150.0);
        params.set(ParamId::ECHO_FEEDBACK, 0.5);
        params.set(ParamId::ECHO_MODULATION, 0.0);
        params.set(ParamId::ECHO_SATURATION, 0.0);
        params.set(ParamId::ECHO_SEND, 1.0);
        params.set(ParamId::ECHO_SEND_BANDPASS_HZ, 220.0);
        params.set(ParamId::ECHO_SEND_BANDPASS_Q, 1.0);
        params.set(ParamId::REVERB_TYPE, 0.0);
        params.set(ParamId::REVERB_DECAY, 0.7);
        params.set(ParamId::REVERB_SEND, 1.0);
        params.set(ParamId::REVERB_SEND_BANDPASS_HZ, 220.0);
        params.set(ParamId::REVERB_SEND_BANDPASS_Q, 1.0);
        params.set(ParamId::ECHO_RETURN, if echo { 1.0 } else { 0.0 });
        params.set(ParamId::REVERB_RETURN, if echo { 0.0 } else { 1.0 });
    }

    fn punch_id(echo: bool) -> ParamId {
        if echo {
            ParamId::ECHO_PUNCH
        } else {
            ParamId::REVERB_PUNCH
        }
    }

    /// Largest sample-to-sample change on either channel of interleaved stereo.
    fn max_step(output: &[f32]) -> f32 {
        output
            .iter()
            .zip(output.iter().skip(2))
            .fold(0.0f32, |step, (a, b)| step.max((b - a).abs()))
    }

    /// The samples between two times, in interleaved stereo at `rate`.
    fn window(output: &[f32], rate: u32, from: f32, to: f32) -> &[f32] {
        let index = |seconds: f32| (seconds * rate as f32) as usize * 2;
        &output[index(from)..index(to).min(output.len())]
    }

    fn difference(a: &[f32], b: &[f32]) -> Vec<f32> {
        a.iter().zip(b).map(|(a, b)| a - b).collect()
    }

    #[test]
    fn aux_punch_release_cuts_the_send_and_lets_tails_ring_out() {
        for echo in [true, false] {
            let name = if echo { "echo" } else { "reverb" };
            let mut graph = punch_graph(ENGINE_RATE, echo);
            // Mute the dry bands: the punch taps ahead of the kills, so the output is all wet.
            for index in 0..4 {
                graph.params.set(ParamId::BAND_GAIN[index], -60.0);
            }
            graph.set_track(sine_track_amp(220.0, 6.0, 0.2));
            graph.play();
            // Let the band gains finish closing before listening for silence.
            let _ = graph.render_seconds(0.5);
            let before = graph.render_seconds(0.2);
            assert!(rms(&before) < 1.0e-6, "{name}: dry bus must be silent");

            graph.params.set_bool(punch_id(echo), true);
            let during = graph.render_seconds(0.8);
            graph.params.set_bool(punch_id(echo), false);
            let after = graph.render_seconds(2.5);

            let held = rms(window(&during, ENGINE_RATE, 0.7, 0.8));
            let released = rms(window(&after, ENGINE_RATE, 0.0, 0.1));
            let early = rms(window(&after, ENGINE_RATE, 0.15, 0.4));
            let late = rms(window(&after, ENGINE_RATE, 2.2, 2.5));
            assert!(
                held > 1.0e-3,
                "{name}: punch did not reach the effect: {held}"
            );
            assert!(
                released > held * 0.4,
                "{name}: tail cut off on release: {held} -> {released}"
            );
            assert!(early > 5.0e-4, "{name}: tail is inaudible: {early}");
            assert!(
                late < early * 0.5,
                "{name}: tail did not decay: {early} -> {late}"
            );

            let all: Vec<f32> = [before, during, after].concat();
            assert_finite_bounded(&all, name);
            assert!(
                max_step(&all) < 0.05,
                "{name}: punch press/release stepped by {}",
                max_step(&all)
            );
        }
    }

    #[test]
    fn echo_punch_rings_out_after_the_fader_or_crossfader_closes() {
        for (control, id, closed) in [
            (
                "channel fader",
                ParamId::DECK_FADERS[0],
                crate::params::GAIN_MIN_DB,
            ),
            ("crossfader", ParamId::CROSSFADER, 1.0),
        ] {
            // Identical graphs, one without the echo return: the difference is the wet signal.
            let render = |return_level: f32| {
                let mut graph = punch_graph(ENGINE_RATE, true);
                graph.params.set(ParamId::ECHO_RETURN, return_level);
                let _ = graph.render_seconds(0.2);
                graph.set_track(sine_track_amp(220.0, 6.0, 0.2));
                graph.play();
                graph.params.set_bool(ParamId::ECHO_PUNCH, true);
                let open = graph.render_seconds(0.8);
                graph.params.set(id, closed);
                (open, graph.render_seconds(2.0))
            };
            let (open, shut) = render(1.0);
            let (dry_open, dry_shut) = render(0.0);
            let wet_open = difference(&open, &dry_open);
            let wet_shut = difference(&shut, &dry_shut);

            let dry_before = rms(window(&dry_open, ENGINE_RATE, 0.65, 0.8));
            let dry_after = rms(window(&dry_shut, ENGINE_RATE, 0.15, 0.3));
            assert!(dry_before > 0.05, "{control}: no dry signal: {dry_before}");
            assert!(
                dry_after < 1.0e-4,
                "{control}: dry signal survived: {dry_after}"
            );

            let held = rms(window(&wet_open, ENGINE_RATE, 0.65, 0.8));
            let released = rms(window(&wet_shut, ENGINE_RATE, 0.0, 0.14));
            let early = rms(window(&wet_shut, ENGINE_RATE, 0.15, 0.4));
            let late = rms(window(&wet_shut, ENGINE_RATE, 1.7, 2.0));
            assert!(
                held > 1.0e-3,
                "{control}: punch did not reach the echo: {held}"
            );
            assert!(
                released > held * 0.4,
                "{control}: echo cut off: {held} -> {released}"
            );
            assert!(early > 1.0e-3, "{control}: echo tail is inaudible: {early}");
            assert!(
                late < early * 0.25,
                "{control}: echo tail did not decay: {early} -> {late}"
            );
            assert_finite_bounded(&shut, control);
            assert!(
                max_step(&[open, shut].concat()) < 0.05,
                "{control}: closing stepped"
            );
        }
    }

    #[test]
    fn disabling_aux_punch_still_honors_the_global_fx_sends() {
        for (echo, send, deck_send) in [
            (true, ParamId::ECHO_SEND, ParamId::DECK_ECHO_SENDS[0]),
            (false, ParamId::REVERB_SEND, ParamId::DECK_REVERB_SENDS[0]),
        ] {
            let name = if echo { "echo" } else { "reverb" };
            let render = |level: f32, returns: bool| {
                let mut graph = OfflineGraph::new();
                set_unity(&graph);
                configure_punch_fx(&graph, echo);
                graph.params.set_bool(ParamId::AUX_PUNCH_ENABLED, false);
                graph.params.set(send, level);
                graph.params.set(deck_send, 1.0);
                if !returns {
                    graph.params.set(ParamId::ECHO_RETURN, 0.0);
                    graph.params.set(ParamId::REVERB_RETURN, 0.0);
                }
                let _ = graph.render_seconds(0.5);
                graph.set_track(sine_track_amp(220.0, 2.0, 0.2));
                graph.play();
                graph.render_seconds(0.8)
            };
            let dry = render(1.0, false);
            let closed = difference(&render(0.0, true), &dry);
            let open = difference(&render(1.0, true), &dry);
            assert!(
                rms(&closed) < 1.0e-5,
                "{name}: a closed send must stay silent: {}",
                rms(&closed)
            );
            assert!(
                rms(&open) > 1.0e-3,
                "{name}: an open send must reach the effect: {}",
                rms(&open)
            );
        }
    }

    #[test]
    fn aux_punch_takes_the_mic_after_its_gate() {
        for echo in [true, false] {
            let name = if echo { "echo" } else { "reverb" };
            let render = |muted: bool, returns: bool| {
                let mut graph = punch_graph(ENGINE_RATE, echo);
                graph.params.set_bool(ParamId::MIC_ENABLED, true);
                graph.params.set_bool(ParamId::MIC_MUTE, muted);
                graph.params.set(ParamId::MIC_HPF_HZ, 0.0);
                graph.params.set(ParamId::MIC_ECHO_SEND, 0.0);
                graph.params.set(ParamId::MIC_REVERB_SEND, 0.0);
                graph.params.set_bool(punch_id(echo), true);
                if !returns {
                    graph.params.set(ParamId::ECHO_RETURN, 0.0);
                    graph.params.set(ParamId::REVERB_RETURN, 0.0);
                }
                let _ = graph.render_seconds(0.5);
                let tone: Vec<f32> = (0..ENGINE_RATE)
                    .flat_map(|frame| {
                        let sample = (TAU * 220.0 * frame as f32 / ENGINE_RATE as f32).sin() * 0.3;
                        [sample, sample]
                    })
                    .collect();
                graph.push_mic_input(&tone);
                render_blocks(&mut graph, 20, 2_048)
            };

            let wet = difference(&render(false, true), &render(false, false));
            assert!(
                rms(&wet) > 1.0e-3,
                "{name}: the open mic did not reach the punch: {}",
                rms(&wet)
            );
            let muted = render(true, true);
            assert!(
                rms(&muted) < 1.0e-6,
                "{name}: the muted mic bled into the punch: {}",
                rms(&muted)
            );
        }
    }

    #[test]
    fn aux_punch_stays_click_free_when_the_sample_rate_changes() {
        let mut graph = punch_graph(44_100, true);
        graph.params.set(ParamId::REVERB_RETURN, 1.0);
        for (index, rate) in [44_100u32, 96_000].into_iter().enumerate() {
            if index > 0 {
                graph.set_sample_rate(rate);
            }
            for band in 0..4 {
                graph.params.set(ParamId::BAND_GAIN[band], -60.0);
            }
            graph.set_deck_track(0, sine_at(rate, rate, 220.0, 4.0));
            graph.play();
            let mut output = graph.render_seconds(0.5);
            for engaged in [true, false, true, false] {
                graph.params.set_bool(ParamId::ECHO_PUNCH, engaged);
                graph.params.set_bool(ParamId::REVERB_PUNCH, engaged);
                output.extend(graph.render_seconds(0.3));
            }
            assert_finite_bounded(&output, "aux punch after a rate change");
            assert!(rms(&output) > 1.0e-3, "{rate} Hz: punch was silent");
            assert!(
                max_step(&output) < 0.08,
                "{rate} Hz: punch stepped by {}",
                max_step(&output)
            );
        }
    }

    /// Track-rate sine at any pairing of file, track and engine rate.
    fn sine_at(engine_rate: u32, pcm_rate: u32, frequency: f32, seconds: f32) -> Track {
        let frames = (seconds * pcm_rate as f32) as usize;
        let samples: Vec<f32> = (0..frames)
            .flat_map(|frame| {
                let phase = f64::from(frequency) * frame as f64 / f64::from(pcm_rate);
                let sample = (std::f64::consts::TAU * phase.fract()).sin() as f32 * 0.25;
                [sample, sample]
            })
            .collect();
        Track::from_pcm_at("sine", engine_rate, pcm_rate, 2, &samples).unwrap()
    }

    /// Frequency of the left channel from the time between its first and last rising zero crossing.
    fn frequency_of(output: &[f32], sample_rate: u32) -> f64 {
        let left: Vec<f64> = output.iter().step_by(2).map(|s| f64::from(*s)).collect();
        let crossings: Vec<f64> = left
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
            .map(|(index, pair)| index as f64 + pair[0] / (pair[0] - pair[1]))
            .collect();
        let (first, last) = (crossings[0], crossings[crossings.len() - 1]);
        (crossings.len() - 1) as f64 * f64::from(sample_rate) / (last - first)
    }
}
