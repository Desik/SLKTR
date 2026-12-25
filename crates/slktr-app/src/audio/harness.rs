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
        let params = Arc::new(ParamStore::new());
        let shared = Shared::new(params.clone());
        let (producer_a, consumer_a) = super::input::input_ring();
        let (producer_b, consumer_b) = super::input::input_ring();
        let (producer_mic, consumer_mic) = super::input::input_ring();
        let stats_a = Arc::new(InputStats::default());
        let stats_b = Arc::new(InputStats::default());
        let stats_mic = Arc::new(InputStats::default());
        let dsp = Dsp::new(
            [
                InputBus::new(consumer_a, stats_a.clone()),
                InputBus::new(consumer_b, stats_b.clone()),
            ],
            InputBus::new(consumer_mic, stats_mic),
        );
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

    pub(crate) fn pause(&mut self) {
        self.shared.set_playing(false);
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
        let frames = (seconds * ENGINE_RATE as f32).round().max(0.0) as usize;
        self.render_frames(frames)
    }

    pub(crate) fn position_seconds(&self) -> f64 {
        self.shared.position_frames() as f64 / f64::from(ENGINE_RATE)
    }

    pub(crate) fn position_deck_seconds(&self, deck: usize) -> f64 {
        self.shared.deck_position_frames(deck) as f64 / f64::from(ENGINE_RATE)
    }

    pub(crate) fn meters(&self) -> MeterFrame {
        self.shared.meter_values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AutoCrossfade;
    use crate::audio::siren::{Siren, SirenLfoShape, SirenWaveform};
    use crate::audio::track::TRACK_OVERVIEW_BUCKETS;
    use crate::params::ParamId;
    use crate::preset::SoundPreset;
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

    fn render_siren_module_preset(
        preset: &crate::preset::ModulePreset,
        echo_return: f32,
        reverb_return: f32,
    ) -> Vec<f32> {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set(ParamId::ECHO_RETURN, echo_return);
        graph.params.set(ParamId::REVERB_RETURN, reverb_return);
        graph.params.set(ParamId::ECHO_TIME_MS, 20.0);
        graph.params.set(ParamId::ECHO_FEEDBACK, 0.0);
        preset.apply(&graph.params);
        graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
        graph.render_seconds(0.4)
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
    fn offline_graph_renders_demo_finite_and_publishes_meters() {
        let mut graph = OfflineGraph::new();
        graph.load_demo().unwrap();
        graph.play();
        let output = graph.render_frames(4096);
        assert!(output.iter().any(|sample| sample.abs() > 0.0001));
        assert!(output.iter().all(|sample| sample.is_finite()));
        assert!(graph.position_seconds() > 0.0);
        assert!(graph.meters().bands.iter().any(|value| *value > 0.0));
    }

    #[test]
    fn master_smoothing_decays_instead_of_stepping() {
        let mut graph = OfflineGraph::new();
        let dc = Track::from_pcm("dc", ENGINE_RATE, 2, &[0.25; 48_000 * 2]).unwrap();
        graph.set_track(dc);
        graph.play();
        let _ = graph.render_frames(512);
        graph.params.set(ParamId::MASTER_GAIN, -60.0);
        let after = graph.render_frames(1_024);
        let first = after[0].abs();
        let last = after[after.len() - 2].abs();
        assert!(after.iter().all(|sample| sample.is_finite()));
        assert!(first > 0.0, "the first frame should not jump to silence");
        assert!(
            last < first,
            "the master smoother should decay: {first} -> {last}"
        );
    }

    #[test]
    fn paused_transport_keeps_fx_alive_without_advancing() {
        let mut graph = OfflineGraph::new();
        graph.load_demo().unwrap();
        graph.play();
        let _ = graph.render_seconds(0.05);
        let position = graph.position_seconds();
        graph.pause();
        let _ = graph.render_seconds(0.05);
        assert!((graph.position_seconds() - position).abs() < 1.0e-9);
    }

    #[test]
    fn crossover_sum_is_flat_for_master_and_both_decks() {
        let frequencies = [
            20.0f32, 50.0, 100.0, 300.0, 1_000.0, 3_000.0, 10_000.0, 20_000.0,
        ];
        for frequency in frequencies {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.set_track(sine_track(frequency, 3.0));
            graph.play();
            let output = graph.render_seconds(3.0);

            // Measure the last two seconds, after the crossover filters have settled.
            let start_frame = ENGINE_RATE as usize;
            let mut energy = 0.0f64;
            let mut frames = 0usize;
            for frame in start_frame..(3 * ENGINE_RATE as usize) {
                let sample = f64::from(output[frame * 2]);
                energy += sample * sample;
                frames += 1;
            }
            let output_rms = (energy / frames as f64).sqrt();
            let input_rms = 0.05 / f64::sqrt(2.0);
            let db = 20.0 * (output_rms / input_rms).log10();
            eprintln!("crossover {frequency:>6.0} Hz: {db:+.3} dB");
            assert!(
                db.abs() < 0.1,
                "crossover sum at {frequency} Hz deviated by {db:+.3} dB"
            );
        }

        for deck in 0..2 {
            for frequency in frequencies {
                let mut graph = OfflineGraph::new();
                set_unity(&graph);
                graph.set_deck_track(deck, sine_track(frequency, 3.0));
                graph
                    .params
                    .set(ParamId::CROSSFADER, if deck == 0 { -1.0 } else { 1.0 });
                graph.play_deck(deck);
                let output = graph.render_seconds(3.0);

                // Measure the last two seconds, after the crossover filters and crossfader settle.
                let start_frame = ENGINE_RATE as usize;
                let mut energy = 0.0f64;
                let mut frames = 0usize;
                for frame in start_frame..(3 * ENGINE_RATE as usize) {
                    let sample = f64::from(output[frame * 2]);
                    energy += sample * sample;
                    frames += 1;
                }
                let output_rms = (energy / frames as f64).sqrt();
                let input_rms = 0.05 / f64::sqrt(2.0);
                let db = 20.0 * (output_rms / input_rms).log10();
                eprintln!("deck {deck} crossover {frequency:>6.0} Hz: {db:+.3} dB");
                assert!(
                    db.abs() < 0.1,
                    "deck {deck} crossover sum at {frequency} Hz deviated by {db:+.3} dB"
                );
            }
        }
    }

    #[test]
    fn crossover_modulation_stays_finite_and_stable() {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_track(sine_track(1_000.0, 2.0));
        graph.play();

        let settings = [
            (90.0, 300.0, 3_000.0),
            (120.0, 400.0, 4_000.0),
            (70.0, 260.0, 2_600.0),
            (100.0, 350.0, 3_500.0),
        ];
        for index in 0..16 {
            let (sub, bass, mid) = settings[index % settings.len()];
            graph.params.set(ParamId::CROSSOVER_SUB_HZ, sub);
            graph.params.set(ParamId::CROSSOVER_BASS_HZ, bass);
            graph.params.set(ParamId::CROSSOVER_MID_HZ, mid);
            let output = graph.render_frames(512);
            assert!(output.iter().all(|sample| sample.is_finite()));
            assert!(output.iter().all(|sample| sample.abs() <= 1.0));
        }
    }

    #[test]
    fn band_gain_bottom_is_hard_mute() {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        for index in 0..4 {
            graph.params.set(ParamId::BAND_GAIN[index], -60.0);
        }
        graph.set_track(sine_track(1_000.0, 0.5));
        graph.play();
        let output = graph.render_seconds(0.5);
        let settled = &output[output.len() / 2..];
        let peak = settled
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        assert!(
            peak < 1.0e-7,
            "the bottom of every band fader should settle to a hard mute, peak {peak}"
        );
    }

    #[test]
    fn limiter_contains_hot_bus_and_impulse() {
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

    #[test]
    fn stereo_meters_are_independent() {
        let mut left_graph = OfflineGraph::new();
        set_unity(&left_graph);
        left_graph.set_track(panned_track(1_000.0, 0.1, 0.2, 0.0));
        left_graph.play();
        let _ = left_graph.render_seconds(0.1);
        let left = left_graph.meters();
        assert!(left.peak_l > 0.01, "left peak {}", left.peak_l);
        assert!(left.rms_l > 0.001, "left RMS {}", left.rms_l);
        assert!(left.peak_r < 1.0e-6, "right peak {}", left.peak_r);
        assert!(left.rms_r < 1.0e-6, "right RMS {}", left.rms_r);

        let mut right_graph = OfflineGraph::new();
        set_unity(&right_graph);
        right_graph.set_track(panned_track(1_000.0, 0.1, 0.0, 0.2));
        right_graph.play();
        let _ = right_graph.render_seconds(0.1);
        let right = right_graph.meters();
        assert!(right.peak_l < 1.0e-6, "left peak {}", right.peak_l);
        assert!(right.rms_l < 1.0e-6, "left RMS {}", right.rms_l);
        assert!(right.peak_r > 0.01, "right peak {}", right.peak_r);
        assert!(right.rms_r > 0.001, "right RMS {}", right.rms_r);
    }

    fn dc_track(value: f32, seconds: f32) -> Track {
        let frames = (seconds * ENGINE_RATE as f32) as usize;
        Track::from_pcm("dc", ENGINE_RATE, 2, &vec![value; frames * 2]).unwrap()
    }

    fn settled_levels(output: &[f32], seconds: f32) -> (f32, f32) {
        let frames = (seconds * ENGINE_RATE as f32) as usize;
        let start = output.len() / 2 - frames * 2;
        let mut left = 0.0f32;
        let mut right = 0.0f32;
        for frame in start..output.len() / 2 {
            left += output[frame * 2];
            right += output[frame * 2 + 1];
        }
        let count = (output.len() / 2 - start) as f32;
        (left / count, right / count)
    }

    fn crossfade_level(position: f32, curve: f32) -> (f32, f32) {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, dc_track(0.1, 2.0));
        graph.set_deck_track(1, dc_track(0.2, 2.0));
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
        graph.set_deck_track(0, dc_track(0.1, 2.0));
        graph.set_deck_track(1, dc_track(deck_b_level, 2.0));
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
    fn deck_a_live_follows_its_gain_isolator_kills_and_crossfader() {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_live(0, true);
        graph.set_deck_track(1, dc_track(0.05, 10.0));
        graph.play_deck(1);
        // Three seconds of stereo DC into Deck A's simulated capture ring.
        graph.push_deck_input(0, &vec![0.2f32; 48_000 * 2 * 3]);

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

    #[test]
    fn both_decks_live_capture_independently_without_nan() {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        for deck in 0..2 {
            graph.set_deck_live(deck, true);
        }
        graph.params.set(ParamId::CROSSFADER, 0.0);
        graph.push_deck_input(0, &vec![0.15f32; 48_000 * 2 * 2]);
        graph.push_deck_input(1, &vec![0.08f32; 48_000 * 2 * 2]);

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
            frame.bands[0] > 0.05 && frame.bands.iter().all(|peak| peak.is_finite()),
            "Deck A live meter should show energy: {:?}",
            frame.bands
        );
        assert!(
            frame.bands_b[0] > 0.02 && frame.bands_b.iter().all(|peak| peak.is_finite()),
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

    #[test]
    fn switching_a_deck_between_file_and_live_keeps_the_other_deck_moving() {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set(ParamId::CROSSFADER, 0.0);
        graph.set_deck_track(0, dc_track(0.1, 10.0));
        graph.set_deck_track(1, dc_track(0.06, 10.0));
        graph.play_deck(0);
        graph.play_deck(1);

        let mut output = render_blocks(&mut graph, 8, 1_024);
        let a_file = graph.position_deck_seconds(0);
        let b_file = graph.position_deck_seconds(1);
        assert!(a_file > 0.0 && b_file > 0.0);

        // FILE -> LIVE: the Deck A playhead freezes while its capture ring feeds the graph.
        graph.set_deck_live(0, true);
        graph.push_deck_input(0, &vec![0.2f32; 48_000 * 2]);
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

    #[test]
    fn crossfader_blend_and_cut_match_the_expected_gains() {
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
        let (blend_centre, _) = crossfade_level(0.0, 0.0);
        let (cut_centre, _) = crossfade_level(0.0, 1.0);
        assert!(
            (cut_centre - blend_centre).abs() > 0.08,
            "cut centre {cut_centre} should be clearly louder than blend {blend_centre}"
        );
    }

    /// Renders both decks through their own isolators, settles the smoothers, then reports the
    /// per-deck band peaks, Deck B's peaks and Deck A's settled master level.
    fn deck_isolation_case(
        deck_a_sub_db: f32,
        deck_b_sub_db: f32,
        latch_a: bool,
        momentary_a: bool,
        latch_b: bool,
        momentary_b: bool,
        crossfader: f32,
    ) -> ([f32; 4], [f32; 4], f32) {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, dc_track(0.1, 2.0));
        graph.set_deck_track(1, dc_track(0.2, 2.0));
        graph.params.set(ParamId::BAND_GAINS[0][0], deck_a_sub_db);
        graph.params.set(ParamId::BAND_GAINS[1][0], deck_b_sub_db);
        graph.params.set_bool(ParamId::BAND_KILLS[0][0], latch_a);
        graph
            .params
            .set_bool(ParamId::BAND_KILL_MOMENTARIES[0][0], momentary_a);
        graph.params.set_bool(ParamId::BAND_KILLS[1][0], latch_b);
        graph
            .params
            .set_bool(ParamId::BAND_KILL_MOMENTARIES[1][0], momentary_b);
        graph.params.set(ParamId::CROSSFADER, crossfader);
        graph.play_deck(0);
        graph.play_deck(1);
        let _ = graph.render_seconds(0.25); // settle gains, kills and the DC crossover
        let _ = graph.meters(); // drop the filter and de-click ramps from the peak hold
        let output = graph.render_seconds(0.3);
        let frame = graph.meters();
        let (left, _) = settled_levels(&output, 0.15);
        (frame.bands, frame.bands_b, left)
    }

    #[test]
    fn deck_isolators_are_independent() {
        let (a_flat, b_flat, left) = deck_isolation_case(0.0, 0.0, false, false, false, false, 0.0);
        assert!(
            (a_flat[0] - 0.1).abs() < 0.005,
            "Deck A flat sub: {a_flat:?}"
        );
        assert!(
            (b_flat[0] - 0.2).abs() < 0.005,
            "Deck B flat sub: {b_flat:?}"
        );
        let centre = 0.3 * std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (left - centre).abs() < 0.005,
            "centre sum should be {centre:.4}, got {left:.4}"
        );

        // Boosting Deck A's sub only lifts Deck A's meter and master contribution.
        let boost = 0.1 * 10.0f32.powf(12.0 / 20.0);
        let (a_boost, b_boost, left) =
            deck_isolation_case(12.0, 0.0, false, false, false, false, -1.0);
        assert!(
            (a_boost[0] - boost).abs() < 0.005,
            "Deck A boosted sub should be {boost:.4}, got {a_boost:?}"
        );
        assert!(
            (b_boost[0] - 0.2).abs() < 0.005,
            "Deck B sub should survive a Deck A boost, got {b_boost:?}"
        );
        assert!(
            (left - boost).abs() < 0.005,
            "Deck A master should be {boost:.4}, got {left:.4}"
        );

        // Cutting Deck B only shrinks Deck B's meter; Deck A's master is untouched.
        let cut = 0.2 * 10.0f32.powf(-12.0 / 20.0);
        let (a_cut, b_cut, left) =
            deck_isolation_case(0.0, -12.0, false, false, false, false, -1.0);
        assert!(
            (a_cut[0] - 0.1).abs() < 0.005,
            "Deck A sub should survive a Deck B cut, got {a_cut:?}"
        );
        assert!(
            (b_cut[0] - cut).abs() < 0.005,
            "Deck B cut sub should be {cut:.4}, got {b_cut:?}"
        );
        assert!(
            (left - 0.1).abs() < 0.005,
            "Deck A master should stay at 0.1, got {left:.4}"
        );

        // Latching kills are per deck and do not bleed into the other isolator.
        let (a_killed, b_alive, left) =
            deck_isolation_case(0.0, 0.0, true, false, false, false, -1.0);
        assert!(a_killed[0] < 1.0e-5, "Deck A latch kill: {a_killed:?}");
        assert!(
            (b_alive[0] - 0.2).abs() < 0.005,
            "Deck B meter: {b_alive:?}"
        );
        assert!(left < 1.0e-5, "Deck A latch kill should mute the master");

        // Momentary kills follow the same per-deck rule.
        let (a_killed, b_alive, left) =
            deck_isolation_case(0.0, 0.0, false, true, false, false, -1.0);
        assert!(a_killed[0] < 1.0e-5, "Deck A momentary kill: {a_killed:?}");
        assert!(
            (b_alive[0] - 0.2).abs() < 0.005,
            "Deck B meter should survive a Deck A momentary kill: {b_alive:?}"
        );
        assert!(
            left < 1.0e-5,
            "Deck A momentary kill should mute the master"
        );
        let (a_alive, b_killed, _) = deck_isolation_case(0.0, 0.0, false, false, false, true, 1.0);
        assert!(
            (a_alive[0] - 0.1).abs() < 0.005,
            "Deck A should stay alive: {a_alive:?}"
        );
        assert!(b_killed[0] < 1.0e-5, "Deck B momentary kill: {b_killed:?}");

        let (a_killed, b_killed, _) = deck_isolation_case(0.0, 0.0, true, false, true, false, 0.0);
        assert!(a_killed[0] < 1.0e-5 && b_killed[0] < 1.0e-5);
    }

    fn single_deck_level(single: bool, curve: f32) -> f32 {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, dc_track(0.1, 2.0));
        graph.set_deck_track(1, dc_track(0.2, 2.0));
        graph.params.set(ParamId::CROSSFADER, 1.0);
        graph.params.set(ParamId::CROSSFADER_CURVE, curve);
        graph.params.set_bool(ParamId::SINGLE_DECK_MODE, single);
        graph.play_deck(0);
        graph.play_deck(1);
        let output = graph.render_seconds(0.5);
        settled_levels(&output, 0.2).0
    }

    #[test]
    fn single_deck_mode_forces_deck_a_full() {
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

    #[test]
    fn crossfader_full_throws_mute_the_far_deck_dry_and_wet_but_keep_cue() {
        for curve in [0.0, 1.0] {
            let output = crossfader_edge_case(0, curve, 1.0);
            assert_crossfader_edge_isolated(&output, 0, curve, 1.0);
        }
        for curve in [0.0, 1.0] {
            let output = crossfader_edge_case(1, curve, -1.0);
            assert_crossfader_edge_isolated(&output, 1, curve, -1.0);
        }
    }

    #[test]
    fn meters_report_deck_a_and_deck_b_band_peaks_independently() {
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

    #[test]
    fn decks_transport_independently() {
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
        let _ = graph.render_seconds(0.2);
        let a2 = graph.position_deck_seconds(0);
        let b2 = graph.position_deck_seconds(1);
        assert!(a2 > a + 0.1, "Deck A should keep playing: {a} -> {a2}");
        assert!(
            (b2 - b).abs() < 1.0e-9,
            "Deck B should stay paused: {b} -> {b2}"
        );
    }

    #[test]
    fn deck_nudge_is_independent_additive_and_restores() {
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

    #[test]
    fn cue_monitor_routing_mix_and_phones_trim() {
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

        // The cue also follows the deck isolator: a killed Deck B band silences its cue.
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, dc_track(0.1, 2.0));
        graph.set_deck_track(1, dc_track(0.2, 2.0));
        graph.params.set(ParamId::CROSSFADER, -1.0);
        graph.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
        graph.params.set_bool(ParamId::DECK_B_CUE, true);
        graph.params.set(ParamId::BAND_GAINS[1][0], -60.0);
        graph.play_deck(0);
        graph.play_deck(1);
        let output = graph.render_seconds(0.5);
        let (_, right) = settled_levels(&output, 0.15);
        assert!(
            right < 1.0e-5,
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
        let (_, right) = cue_split_levels(true, false, true, 0.0, 8.0, -1.0);
        assert!(
            right <= crate::audio::engine::CUE_PROTECT_CEILING + 1.0e-4,
            "hot cue escaped the protective ceiling: {right}"
        );
        assert!(right.is_finite(), "hot cue monitor level must stay finite");

        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
        graph.params.set_bool(ParamId::DECK_A_CUE, true);
        graph.params.set(ParamId::CUE_MIX, 0.0);
        graph.params.set(ParamId::PHONES_LEVEL, 1.0);
        graph.set_track(dc_track(0.1, 5.0));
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

    #[test]
    fn deck_input_startup_silence_is_silent_without_false_drops() {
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

    #[test]
    fn ab_loop_keeps_the_playhead_in_range() {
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

    #[test]
    fn deck_pitch_advances_at_ratio_and_stays_finite_while_modulated() {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_track(sine_track(1_000.0, 3.0));
        graph.params.set(ParamId::DECK_PITCH, 12.0);
        graph.play();
        let _ = graph.render_seconds(1.0);
        let position = graph.position_seconds();
        assert!(
            (1.09..1.13).contains(&position),
            "expected about 1.12 s of playhead, got {position:.3}"
        );

        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_track(sine_track(1_000.0, 3.0));
        graph.play();
        for index in 0..24 {
            graph.params.set(
                ParamId::DECK_PITCH,
                if index % 2 == 0 { 12.0 } else { -12.0 },
            );
            let output = graph.render_frames(512);
            assert!(
                output.iter().all(|sample| sample.is_finite()),
                "pitch modulation block {index} produced a non-finite sample"
            );
            assert!(
                output.iter().all(|sample| sample.abs() <= 1.0),
                "pitch modulation block {index} escaped the limiter"
            );
        }
    }

    #[test]
    fn echo_and_reverb_tails_survive_kills_and_a_closed_music_filter() {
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

    #[test]
    fn master_routing_filters_the_fx_returns() {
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

    #[test]
    fn echo_and_reverb_punch_inject_filtered_music_without_clicks() {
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

    #[test]
    fn reverb_type_switching_stays_finite() {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set(ParamId::REVERB_SEND, 1.0);
        graph.params.set(ParamId::REVERB_RETURN, 1.0);
        graph.params.set(ParamId::REVERB_DECAY, 0.85);
        set_deck_sends(&graph, 0.0, 1.0);
        graph.set_track(sine_track_amp(440.0, 2.0, 0.2));
        graph.play();
        let _ = graph.render_seconds(0.2);
        for index in 0..12 {
            graph.params.set(ParamId::REVERB_TYPE, (index % 2) as f32);
            let output = graph.render_frames(512);
            assert!(output.iter().all(|sample| sample.is_finite()));
        }
    }

    #[test]
    fn maximum_echo_feedback_stays_bounded_in_the_graph() {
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

    #[test]
    fn sampler_direct_bypasses_and_through_follows_band_kills() {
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

    #[test]
    fn pad_gain_and_sends_are_independent_in_the_graph() {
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

    #[test]
    fn siren_waveforms_are_finite_bounded_and_feed_the_aux_buses() {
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

    #[test]
    fn siren_module_presets_fire_into_echo_and_reverb_buses() {
        for preset in ModuleKind::Siren.presets() {
            let dry = render_siren_module_preset(preset, 0.0, 0.0);
            let with_fx = render_siren_module_preset(preset, 1.0, 1.0);
            let dry_rms = rms(&dry[dry.len() / 2..]);
            // Delayed audio can cancel part of the dry signal at some pitches.
            let wet_only: Vec<_> = with_fx
                .iter()
                .zip(&dry)
                .skip(dry.len() / 2)
                .map(|(wet, dry)| wet - dry)
                .collect();
            let peak = with_fx
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!(
                with_fx.iter().all(|sample| sample.is_finite()),
                "siren preset {:?} produced a non-finite sample",
                preset.name
            );
            assert!(
                peak <= 1.0,
                "siren preset {:?} escaped the limiter at {peak}",
                preset.name
            );
            assert!(dry_rms > 0.001, "siren preset {:?} was silent", preset.name);
            assert!(
                rms(&wet_only) > dry_rms * 0.02,
                "siren preset {:?} did not feed the aux buses",
                preset.name
            );
        }
    }

    #[test]
    fn siren_sine_lfo_sweeps_plus_or_minus_one_and_a_half_octaves() {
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

    #[test]
    fn siren_square_lfo_is_a_smoothed_two_tone() {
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

    #[test]
    fn siren_ramps_attack_high_or_low_and_sweep_monotonically() {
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

    #[test]
    fn siren_chopper_gates_amplitude_without_moving_pitch() {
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

    #[test]
    fn siren_trigger_resets_lfo_phase_and_starts_at_shape_phase_zero() {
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

    #[test]
    fn siren_trigger_sequences_are_bit_identical() {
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

    #[test]
    fn every_siren_lfo_shape_renders_bounded_through_the_graph() {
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

    #[test]
    fn factory_presets_survive_a_two_second_siren_render() {
        let presets = factory_presets();
        assert_eq!(presets.len(), 5, "expected five global factory presets");
        for preset in &presets {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph.load_demo().unwrap();
            graph.play();
            preset.apply(&graph.params).unwrap();
            graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
            let output = graph.render_seconds(2.0);
            assert!(
                output
                    .iter()
                    .all(|sample| sample.is_finite() && sample.abs() <= 1.0),
                "factory preset {:?} produced a non-finite or limiter-breaking sample",
                preset.name
            );
            assert!(
                output.iter().any(|sample| sample.abs() > 1.0e-5),
                "factory preset {:?} produced silence",
                preset.name
            );
            let frame = graph.meters();
            assert!(
                !frame.gain_reduction_db.is_nan(),
                "factory preset {:?} published a NaN gain reduction",
                preset.name
            );
        }
    }

    #[test]
    fn module_presets_render_finite_limiter_bounded_and_audible() {
        assert_eq!(
            ModuleKind::Siren.presets().len(),
            20,
            "the Dub Siren bank should have twenty presets"
        );
        assert_eq!(
            ModuleKind::Echo.presets().len(),
            6,
            "the Tape Echo bank should have six presets"
        );
        assert_eq!(
            ModuleKind::Reverb.presets().len(),
            6,
            "the Reverb bank should have six presets"
        );
        assert_eq!(
            ModuleKind::Filter.presets().len(),
            6,
            "the Dub Filter bank should have six presets"
        );

        const MODULES: [ModuleKind; 4] = [
            ModuleKind::Siren,
            ModuleKind::Echo,
            ModuleKind::Reverb,
            ModuleKind::Filter,
        ];
        for module in MODULES {
            for preset in module.presets() {
                let mut graph = OfflineGraph::new();
                set_unity(&graph);
                graph.load_demo().unwrap();
                graph.play();
                preset.apply(&graph.params);
                if module == ModuleKind::Siren {
                    graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
                }
                let short = graph.render_seconds(0.3);
                let short_peak = short
                    .iter()
                    .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
                assert!(
                    short.iter().all(|sample| sample.is_finite()),
                    "{} preset {:?} produced a non-finite sample",
                    module.key(),
                    preset.name
                );
                assert!(
                    short_peak <= 1.0,
                    "{} preset {:?} escaped the limiter at {short_peak}",
                    module.key(),
                    preset.name
                );
                assert!(
                    short.iter().any(|sample| sample.abs() > 1.0e-5),
                    "{} preset {:?} produced silence",
                    module.key(),
                    preset.name
                );

                // Fire the siren for every bank: the whole console must stay safe after a recall.
                graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
                let output = graph.render_seconds(2.0);
                assert!(
                    output
                        .iter()
                        .all(|sample| sample.is_finite() && sample.abs() <= 1.0),
                    "{} preset {:?} produced a non-finite or limiter-breaking sample",
                    module.key(),
                    preset.name
                );
            }
        }
    }

    #[test]
    fn legacy_schema_one_preset_without_siren_lfo_shape_loads_as_sine() {
        // A pre-Phase-4 file: stable keys only, no `siren_lfo_shape` entry.
        let json = r#"{
            "schema_version": 1,
            "name": "Legacy 0.1.0 pre-Phase-4",
            "parameters": {
                "echo_feedback": 0.82,
                "master_gain": -6.0,
                "siren_pitch": 440.0,
                "siren_waveform": 1.0
            }
        }"#;
        let preset = SoundPreset::from_json(json).unwrap();
        let store = ParamStore::new();
        store.set(ParamId::SIREN_LFO_SHAPE, 4.0);
        store.set(ParamId::ECHO_FEEDBACK, 0.1);
        store.set(ParamId::MASTER_GAIN, 6.0);

        preset.apply(&store).unwrap();
        assert_eq!(store.get(ParamId::ECHO_FEEDBACK), 0.82);
        assert_eq!(
            store.get(ParamId::MASTER_GAIN),
            6.0,
            "FX-only sound preset recall must leave master gain untouched"
        );
        assert_eq!(store.get(ParamId::SIREN_PITCH_HZ), 440.0);
        assert_eq!(store.get_choice(ParamId::SIREN_WAVEFORM), 1);
        assert_eq!(
            store.get_choice(ParamId::SIREN_LFO_SHAPE),
            0,
            "legacy presets must load the historical Sine shape"
        );
        assert_eq!(store.get(ParamId::SIREN_LFO_SHAPE), 0.0);

        // The debug snapshot path still restores the full legacy snapshot, including non-FX keys.
        preset.apply_full(&store).unwrap();
        assert_eq!(store.get(ParamId::ECHO_FEEDBACK), 0.82);
        assert_eq!(store.get(ParamId::MASTER_GAIN), -6.0);
        assert_eq!(store.get(ParamId::SIREN_PITCH_HZ), 440.0);
        assert_eq!(store.get_choice(ParamId::SIREN_WAVEFORM), 1);
        assert_eq!(store.get_choice(ParamId::SIREN_LFO_SHAPE), 0);
    }

    #[test]
    fn phase_four_preset_round_trips_all_parameters() {
        let store = ParamStore::new();
        for id in ParamId::all() {
            let spec = id.spec();
            let fraction = 0.37f32;
            store.set(id, spec.min + (spec.max - spec.min) * fraction);
        }
        store.set(ParamId::SIREN_LFO_SHAPE, 4.0);

        let preset = SoundPreset::from_store(&store, "Phase 4");
        assert_eq!(preset.parameters.len(), ParamId::COUNT);
        let json = preset.to_json_pretty().unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(
            value["parameters"]
                .as_object()
                .unwrap()
                .contains_key("siren_lfo_shape"),
            "preset JSON is missing siren_lfo_shape"
        );

        let parsed = SoundPreset::from_json(&json).unwrap();
        let target = ParamStore::new();
        parsed.apply_full(&target).unwrap();
        assert_eq!(
            target.snapshot(),
            store.snapshot(),
            "all parameters must round-trip through preset JSON via apply_full"
        );
    }

    #[test]
    fn siren_momentary_release_is_click_free_and_silent() {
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

    #[test]
    fn siren_bypass_silences_a_held_trigger_without_changing_it() {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.params.set_bool(ParamId::SIREN_TRIGGER, true);
        assert!(rms(&graph.render_seconds(0.1)) > 0.01);

        graph.params.set_bool(ParamId::SIREN_ENABLED, false);
        graph.render_seconds(0.05);
        assert!(rms(&graph.render_seconds(0.05)) < 1.0e-5);
        assert!(graph.params.get_bool(ParamId::SIREN_TRIGGER));

        graph.params.set_bool(ParamId::SIREN_ENABLED, true);
        assert!(rms(&graph.render_seconds(0.1)) > 0.01);
    }

    #[test]
    fn echo_and_reverb_bypasses_fade_wet_returns_without_changing_music() {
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

    #[test]
    fn color_filter_sweep_lowers_tone_energy_and_centre_is_neutral() {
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

    #[test]
    fn color_filter_mid_sweep_is_fully_wet_not_a_dry_blend() {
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

    #[test]
    fn bus_glue_compresses_sets_master_gr_and_mix_zero_bypasses_cleanly() {
        fn render(fx_enabled: bool, glue: bool) -> (Vec<f32>, MeterFrame) {
            let mut graph = OfflineGraph::new();
            set_unity(&graph);
            graph
                .params
                .set_bool(ParamId::DECK_A_FX_ENABLED, fx_enabled);
            graph.set_track(sine_track_amp(220.0, 4.0, 0.3));
            graph.play();
            let _ = graph.render_seconds(0.5); // settle the FX gate and deck path
            if glue {
                graph.params.set_bool(ParamId::BUS_GLUE_ENABLED, true);
                graph.params.set(ParamId::BUS_GLUE_THRESHOLD_DB, -30.0);
                graph.params.set(ParamId::BUS_GLUE_MIX, 1.0);
                let _ = graph.render_seconds(1.0); // settle glue ballistics
            }
            let _ = graph.meters(); // start a fresh hold window
            let output = graph.render_seconds(0.5);
            (output, graph.meters())
        }

        let (dry, _) = render(false, false);
        let (glued, meters) = render(false, true);
        let dry_rms = rms(&dry);
        let glued_rms = rms(&glued);
        assert!(
            glued_rms < dry_rms * 0.75,
            "Bus Glue must compress an FX-OFF deck: dry {dry_rms} vs glued {glued_rms}"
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
        assert_finite_bounded(&glued, "bus glue on FX-OFF deck");

        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_track(sine_track_amp(220.0, 4.0, 0.3));
        graph.play();
        let _ = graph.render_seconds(0.5);
        let dry = rms(&graph.render_seconds(0.5));

        graph.params.set_bool(ParamId::BUS_GLUE_ENABLED, true);
        graph.params.set(ParamId::BUS_GLUE_THRESHOLD_DB, -30.0);
        graph.params.set(ParamId::BUS_GLUE_MIX, 1.0);
        let _ = graph.render_seconds(1.0); // settled ballistics
        let compressed = rms(&graph.render_seconds(0.5));
        assert!(
            compressed < dry * 0.6,
            "bus glue should lower a hot master: dry {dry} vs compressed {compressed}"
        );
        assert!(
            compressed > 0.0 && compressed.is_finite(),
            "bus glue output should stay alive and finite: {compressed}"
        );

        graph.params.set(ParamId::BUS_GLUE_MIX, 0.0);
        let _ = graph.render_seconds(1.0); // release the compressor and the mix smoother
        let bypassed = rms(&graph.render_seconds(0.5));
        assert!(
            (bypassed - dry).abs() < 2.0e-3,
            "mix 0 should restore the dry master: dry {dry} vs bypassed {bypassed}"
        );

        let output = graph.render_seconds(0.2);
        assert_finite_bounded(&output, "bus glue mix 0");
    }

    #[test]
    fn aux_return_meters_track_echo_and_reverb_and_clear_when_zeroed() {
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

    fn deck_a_fx_case(fx_a: bool, fx_b: bool) -> Vec<f32> {
        let mut graph = deck_a_fx_graph(fx_a, fx_b, false);
        let _ = graph.render_seconds(0.8); // settle the gate and prime the returns
        graph.render_seconds(0.5)
    }

    #[test]
    fn deck_fx_toggle_preserves_dry_and_gates_only_its_own_deck() {
        let fx_on = deck_a_fx_case(true, true);
        let fx_off = deck_a_fx_case(false, true);
        let on_rms = rms(&fx_on);
        let off_rms = rms(&fx_off);
        assert_finite_bounded(&fx_on, "Deck A FX on");
        assert_finite_bounded(&fx_off, "Deck A FX off");
        assert!(
            off_rms > 0.05,
            "FX OFF must still pass Deck A's dry signal, got {off_rms}"
        );
        assert!(
            on_rms > off_rms * 1.1,
            "FX ON should add wet energy: on {on_rms} vs off {off_rms}"
        );

        // Deck B's toggle cannot gate Deck A's dry or wet path.
        let deck_b_off = deck_a_fx_case(true, false);
        let deck_b_diff = deck_b_off
            .iter()
            .zip(&fx_on)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            deck_b_diff < 1.0e-6,
            "Deck B FX OFF changed Deck A's output by {deck_b_diff}"
        );

        // Repeated toggles on both decks stay finite and bounded.
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, sine_track_amp(440.0, 3.0, 0.2));
        graph.play_deck(0);
        for index in 0..16 {
            graph
                .params
                .set_bool(ParamId::DECK_A_FX_ENABLED, index % 2 == 0);
            graph
                .params
                .set_bool(ParamId::DECK_B_FX_ENABLED, index % 3 == 0);
            let output = graph.render_frames(512);
            assert_finite_bounded(&output, "deck FX toggle");
        }
    }

    #[test]
    fn deck_fx_hold_xor_punches_wet_and_dry_with_tails_after_release() {
        fn render(fx_on: bool, held: bool) -> Vec<f32> {
            let mut graph = deck_a_fx_graph(fx_on, true, held);
            let _ = graph.render_seconds(0.8); // settle the XOR gate and prime the returns
            graph.render_seconds(0.5)
        }

        let wet_on = render(true, false);
        let dry_off = render(false, false);
        let wet_punch = render(false, true);
        let dry_punch = render(true, true);
        assert_finite_bounded(&wet_punch, "FX OFF + HOLD wet punch");
        assert_finite_bounded(&dry_punch, "FX ON + HOLD dry punch");
        assert!(
            rms(&wet_punch) > rms(&dry_off) * 1.1,
            "FX OFF + HOLD should punch wet energy: hold {} vs dry {}",
            rms(&wet_punch),
            rms(&dry_off)
        );
        assert!(
            rms(&dry_punch) < rms(&wet_on) * 0.9,
            "FX ON + HOLD should punch dry: hold {} vs wet {}",
            rms(&dry_punch),
            rms(&wet_on)
        );
        assert!(
            rms(&dry_punch) > 0.05,
            "FX ON + HOLD must keep the dry deck audible, got {}",
            rms(&dry_punch)
        );

        // Deck B's hold is independent: it cannot change Deck A's output.
        let mut deck_b_hold = deck_a_fx_graph(true, true, false);
        deck_b_hold.set_deck_fx_hold(1, true);
        let _ = deck_b_hold.render_seconds(0.8);
        let b_hold = deck_b_hold.render_seconds(0.5);
        let diff = b_hold
            .iter()
            .zip(&wet_on)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(diff < 1.0e-6, "Deck B hold changed Deck A by {diff}");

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
    }

    #[test]
    fn deck_fx_bypass_skips_the_master_inserts() {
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

    #[test]
    fn waveform_overviews_for_silent_impulse_sine_and_short_tracks_render_through_graph() {
        let track = Track::from_pcm("silent", ENGINE_RATE, 2, &vec![0.0; 4_800 * 2]).unwrap();
        assert_eq!(track.overview().len(), TRACK_OVERVIEW_BUCKETS);
        assert!(
            track
                .overview()
                .iter()
                .all(|peak| peak.is_finite() && *peak == 0.0),
            "silence should produce an all-zero, finite overview"
        );
        assert_eq!(track.overview_arc().as_ref(), track.overview());

        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_track(track);
        graph.play();
        let output = graph.render_frames(1_024);
        assert_finite_bounded(&output, "silent waveform");
        assert!(
            output.iter().all(|sample| *sample == 0.0),
            "a silent track must reach the master as exact silence"
        );

        let mut impulse_samples = vec![0.0f32; 4_800 * 2];
        impulse_samples[0] = 0.9;
        impulse_samples[1] = 0.9;
        let impulse = Track::from_pcm("impulse", ENGINE_RATE, 2, &impulse_samples).unwrap();
        assert!(
            impulse.overview()[0] > 0.5,
            "the impulse bucket should carry its peak, got {}",
            impulse.overview()[0]
        );
        assert!(
            impulse.overview()[1..].iter().all(|peak| *peak == 0.0),
            "an impulse should not smear into later buckets"
        );

        let sine = sine_track_amp(220.0, 1.0, 0.5);
        assert!(
            sine.overview()
                .iter()
                .all(|peak| peak.is_finite() && *peak > 0.4 && *peak <= 1.0),
            "a full-length 220 Hz sine should fill every bucket near its amplitude"
        );

        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_track(impulse);
        graph.play();
        let impulse_output = graph.render_frames(2_048);
        assert_finite_bounded(&impulse_output, "impulse waveform");
        assert!(
            impulse_output.iter().any(|sample| sample.abs() > 1.0e-4),
            "impulse waveform should reach the master"
        );

        graph.set_track(sine);
        graph.play();
        let sine_output = graph.render_frames(2_048);
        assert_finite_bounded(&sine_output, "sine waveform");
        assert!(
            sine_output.iter().any(|sample| sample.abs() > 0.01),
            "sine waveform should reach the master"
        );

        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        for frames in [1usize, 2, 17, 191, 382, 383] {
            let track = Track::from_pcm("short", ENGINE_RATE, 2, &vec![0.5; frames * 2]).unwrap();
            let overview = track.overview();
            assert_eq!(
                overview.len(),
                TRACK_OVERVIEW_BUCKETS,
                "{frames} frames did not produce a fixed overview"
            );
            assert!(
                overview
                    .iter()
                    .all(|peak| peak.is_finite() && (0.0..=1.0).contains(peak)),
                "{frames} frames produced an invalid bucket"
            );
            assert!(
                overview.iter().all(|peak| (*peak - 0.5).abs() < 1.0e-6),
                "{frames} frames should stretch the constant signal across all buckets"
            );

            graph.set_track(track);
            graph.play();
            let output = graph.render_frames(256);
            assert_finite_bounded(&output, "short waveform");
            assert!(
                output.iter().any(|sample| sample.abs() > 1.0e-4),
                "{frames} frames should still play through the graph"
            );
            graph.pause();
        }
    }

    #[test]
    fn demo_waveform_overview_is_non_zero_and_the_graph_renders_it() {
        let track = crate::audio::demo::make().unwrap();
        let overview = track.overview_arc();
        assert_eq!(overview.len(), TRACK_OVERVIEW_BUCKETS);
        assert!(
            overview
                .iter()
                .all(|peak| peak.is_finite() && (0.0..=1.0).contains(peak)),
            "the demo overview should be finite and normalized"
        );
        assert!(
            overview.iter().any(|peak| *peak > 0.0),
            "the demo overview should contain signal"
        );

        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_track(track);
        graph.play();
        let output = graph.render_frames(4_096);
        assert_finite_bounded(&output, "demo waveform");
        assert!(output.iter().any(|sample| sample.abs() > 1.0e-4));
    }

    #[test]
    fn long_session_stays_finite_and_bounded() {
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

    #[test]
    fn kill_ramp_reaches_silence_and_meters_follow_post_gain() {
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
    }

    fn backspin_graph(cue_seconds: f32) -> OfflineGraph {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, dc_track(0.2, 10.0));
        graph.set_deck_cue(0, cue_seconds);
        graph.set_deck_position(0, 4 * u64::from(ENGINE_RATE));
        graph
    }

    #[test]
    fn backspin_reverses_boundedly_lands_on_cue_or_zero_and_parks() {
        let mut graph = backspin_graph(0.0);
        assert!(graph.request_backspin(0));
        let _ = graph.render_frames(256); // apply the seek and the first brake frames
        let start = graph.position_deck_seconds(0);
        assert!(graph.backspinning(0));
        let output = graph.render_seconds(0.3);
        let end = graph.position_deck_seconds(0);
        assert_finite_bounded(&output, "backspin");
        assert!(
            end < start - 0.05,
            "the platter should reverse: {start:.3} s -> {end:.3} s"
        );
        assert!(
            graph.backspinning(0),
            "the fixed-duration spin should still be running after 0.3 s"
        );

        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        graph.set_deck_track(0, dc_track(0.2, 2.0));
        graph.set_deck_position(0, 64);
        assert!(graph.request_backspin(0));
        let output = graph.render_seconds(1.0);
        assert_finite_bounded(&output, "backspin at frame zero");
        assert_eq!(
            graph.position_deck_seconds(0),
            0.0,
            "reverse playback must clamp at frame zero"
        );
        assert!(
            !graph.backspinning(0),
            "backspin near frame zero should finish"
        );

        let mut graph = backspin_graph(1.5);
        assert!(graph.request_backspin(0));
        let output = graph.render_seconds(1.0);
        assert_finite_bounded(&output, "backspin landing on cue");
        assert!(
            (graph.position_deck_seconds(0) - 1.5).abs() < 1.0e-3,
            "the spin should land on the cue point, got {:.4} s",
            graph.position_deck_seconds(0)
        );
        assert!(
            !graph.backspinning(0),
            "backspin landing on cue should stop"
        );
        assert!(
            !graph.deck_is_playing(0),
            "a landed deck must stay paused for the drop"
        );

        // A landed deck is paused: rendering more does not move the playhead.
        let held = graph.render_seconds(0.2);
        assert_finite_bounded(&held, "landed backspin hold");
        assert!(
            (graph.position_deck_seconds(0) - 1.5).abs() < 1.0e-9,
            "a landed deck should stay parked at the cue point"
        );

        let mut graph = backspin_graph(0.0);
        assert!(graph.request_backspin(0));
        let output = graph.render_seconds(1.0);
        assert_finite_bounded(&output, "backspin landing at zero");
        assert_eq!(
            graph.position_deck_seconds(0),
            0.0,
            "backspin without a cue should land at frame zero"
        );
        assert!(
            !graph.backspinning(0),
            "backspin without a cue should finish"
        );
    }

    #[test]
    fn play_cancel_mid_spin_resumes_forward_without_jumping_to_cue() {
        let mut graph = backspin_graph(0.0);
        assert!(graph.request_backspin(0));
        let _ = graph.render_seconds(0.2);
        let cancel_point = graph.position_deck_seconds(0);
        assert!(graph.backspinning(0));
        assert!(
            (cancel_point - 4.0).abs() < 0.05,
            "0.2 s into the envelope the playhead should be near the start: {cancel_point:.3} s"
        );

        graph.cancel_backspin(0);
        let output = graph.render_seconds(0.05);
        assert_finite_bounded(&output, "backspin PLAY cancel");
        let released = graph.position_deck_seconds(0);
        assert!(
            !graph.backspinning(0),
            "PLAY should end the backspin envelope"
        );
        assert!(
            graph.deck_is_playing(0),
            "PLAY should resume the transport after the cancel ramp"
        );
        assert!(
            released > cancel_point,
            "the 10 ms cancel ramp should hand back forward playback: {cancel_point:.3} -> {released:.3}"
        );
        assert!(
            (released - cancel_point).abs() < 0.1,
            "cancel should keep the playhead near the cancel point: {cancel_point:.3} -> {released:.3}"
        );
        assert!(
            released > 1.0,
            "cancel must not jump to the cue point: {released:.3} s"
        );
    }

    #[test]
    fn p01_backspin_cancelled_before_first_block() {
        let mut g = backspin_graph(0.0);
        assert!(g.request_backspin(0));
        g.cancel_backspin(0);
        let _ = g.render_seconds(3.0);
        assert!(!g.backspinning(0));
        assert!(g.deck_is_playing(0));
        assert!(
            (g.position_deck_seconds(0) - 7.0).abs() < 0.01,
            "PLAY won: the deck never spun back"
        );

        assert!(g.request_backspin(0), "the next backspin is accepted");
        assert!(!g.request_backspin(0), "but not a second one on top");
        let _ = g.render_seconds(0.2);
        assert!(g.backspinning(0));
        let _ = g.render_seconds(1.0);
        assert!(!g.backspinning(0) && !g.deck_is_playing(0), "landed paused");
    }

    #[test]
    fn backspin_with_active_echo_and_reverb_sends_stays_finite() {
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

    #[test]
    fn phase_one_five_parameter_indices_are_frozen_and_appended() {
        assert_eq!(ParamId::all().count(), ParamId::COUNT);
        assert_eq!(ParamId::DECK_GAIN.index(), 56);
        assert_eq!(ParamId::BAND_GAIN_B[3].index(), 112);
        assert_eq!(ParamId::DECK_A_ECHO_SEND.index(), 121);
        assert_eq!(ParamId::DECK_B_REVERB_SEND.index(), 124);
        assert_eq!(ParamId::SINGLE_DECK_MODE.index(), 125);
        assert_eq!(ParamId::INPUT_ROUTING.index(), 126);
        assert_eq!(ParamId::DECK_A_SOURCE.index(), 127);
        assert_eq!(ParamId::DECK_B_SOURCE.index(), 128);
        assert_eq!(ParamId::ECHO_ENABLED.index(), 129);
        assert_eq!(
            ParamId::DECK_SOURCES,
            [ParamId::DECK_A_SOURCE, ParamId::DECK_B_SOURCE]
        );

        let graph = OfflineGraph::new();
        assert_eq!(graph.params.get_choice(ParamId::DECK_A_SOURCE), 0);
        assert_eq!(graph.params.get_choice(ParamId::DECK_B_SOURCE), 0);
        assert_eq!(ParamId::DECK_A_SOURCE.key(), "deck_a_source");
        assert_eq!(ParamId::DECK_B_SOURCE.key(), "deck_b_source");
        assert_eq!(
            ParamId::DECK_A_SOURCE.spec().variants,
            &["File", "Live"],
            "Deck A source must stay a File/Live choice"
        );
        assert_eq!(
            ParamId::DECK_B_SOURCE.spec().variants,
            &["File", "Live"],
            "Deck B source must stay a File/Live choice"
        );
    }

    #[test]
    fn auto_crossfade_ramp_advances_and_cancels_on_manual_change() {
        let dt = 1.0 / 30.0;
        let mut ramp = AutoCrossfade::default();

        // A full throw from Deck A to Deck B: monotonic, smooth, exactly 1.5 s at 30 Hz.
        ramp.start(1.0);
        assert_eq!(ramp.target(), Some(1.0));
        let mut value = -1.0f32;
        let mut ticks = 0usize;
        let mut passed_centre = false;
        while let Some(next) = ramp.update(value, dt) {
            assert!(
                next > value,
                "ramp should advance toward B: {value} -> {next} (tick {ticks})"
            );
            assert!(
                next - value <= 0.2,
                "ramp step should stay smooth, got {}",
                next - value
            );
            passed_centre |= next.abs() < 0.05;
            value = next;
            ticks += 1;
            assert!(ticks <= 60, "ramp should finish");
        }
        assert_eq!(value, 1.0, "ramp should land exactly on Deck B");
        assert_eq!(ramp.target(), None, "arrival should clear the target");
        assert!(
            (40..=50).contains(&ticks),
            "1.5 s at 30 Hz, got {ticks} ticks"
        );
        assert!(passed_centre, "a full throw should pass through the centre");

        // The mirrored throw from Deck B to Deck A follows the same shape.
        ramp.start(-1.0);
        let mut value = 1.0f32;
        let mut ticks = 0usize;
        while let Some(next) = ramp.update(value, dt) {
            assert!(
                next < value,
                "ramp should advance toward A: {value} -> {next} (tick {ticks})"
            );
            assert!(
                value - next <= 0.2,
                "ramp step should stay smooth, got {}",
                value - next
            );
            value = next;
            ticks += 1;
            assert!(ticks <= 60, "ramp should finish");
        }
        assert_eq!(value, -1.0, "ramp should land exactly on Deck A");
        assert_eq!(ramp.target(), None, "arrival should clear the target");
        assert!(
            (40..=50).contains(&ticks),
            "1.5 s at 30 Hz, got {ticks} ticks"
        );

        // A direct write that differs from our own last ramp value is a manual takeover.
        ramp.start(1.0);
        let first = ramp.update(-1.0, dt).expect("ramp should start");
        let second = ramp.update(first, dt).expect("ramp should keep running");
        assert!(second > first);
        assert_eq!(
            ramp.update(0.25, dt),
            None,
            "manual takeovers should cancel the ramp"
        );
        assert_eq!(
            ramp.target(),
            None,
            "manual takeover should clear the target"
        );

        ramp.start(-1.0);
        ramp.cancel();
        assert_eq!(ramp.update(0.0, dt), None);
        assert_eq!(ramp.target(), None);
    }

    #[test]
    fn mic_channel_talkover_ducks_music_and_bypass_but_not_siren_or_mic_direct() {
        let mut graph = OfflineGraph::new();
        set_unity(&graph);
        // Deck A plays steady 0.2 DC with FX OFF (clean bypass) to confirm even FX-OFF decks duck.
        graph.set_deck_track(0, dc_track(0.2, 5.0));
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

        // Push 2 seconds of 0.3 DC into Mic.
        graph.push_mic_input(&vec![0.3f32; 48_000 * 2 * 2]);
        let output = render_blocks(&mut graph, 24, 2_048);
        assert_finite_bounded(&output, "mic + talkover + bypass deck");
        let (left, _) = settled_levels(&output, 0.2);
        let expected_ducked_deck = 0.2 * 10.0f32.powf(-12.0 / 20.0);
        let expected_sum = expected_ducked_deck + 0.3;
        assert!(
            (left - expected_sum).abs() < 0.02,
            "expected ducked deck ({expected_ducked_deck:.3}) + unducked mic (0.3) = {expected_sum:.3}, got {left:.3}"
        );

        let meter = graph.meters();
        assert!(
            meter.mic_peak > 0.25 && meter.mic_rms > 0.25,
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
        graph.push_mic_input(&vec![0.3f32; 48_000 * 2]);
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

    #[test]
    fn mic_fx_sends_feed_echo_and_decay_naturally_on_mute() {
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
