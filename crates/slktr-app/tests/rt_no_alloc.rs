//! Phase 1 real-time audio contract & multi-channel routing integration tests.
//!
//! Exercises the pure-Rust audio-thread data paths (`OutputMatrix`, `CueReceiver`, and SPSC
//! `rtrb` rings) across wrap, underrun, overrun, non-finite inputs, and > 4,096-frame blocks,
//! and checks that the live mixer renders without touching the heap.
//!
//! This file does not forbid unsafe code: counting allocations needs `unsafe impl GlobalAlloc`.
//! It is an integration test binary of its own, not one of the workspace crate roots that
//! `repo_invariants.rs` checks, and nothing here ships.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use rtrb::RingBuffer;
use slktr::audio::engine::LiveMixerProbe;
use slktr_core::audio::graph::{CueReceiver, cue_ring};
use slktr_core::audio::output_matrix::{BUS_CHANNELS, output_matrix};
use slktr_core::audio::routing::{
    AudioRoutingConfig, ChannelPair, DeviceRef, OutputAssignment, OutputPlan,
};
use slktr_core::audio::track::{ENGINE_RATES, Track};
use slktr_core::params::{GAIN_MIN_DB, IsolatorMode, ParamId, ParamStore};
use slktr_core::preset::{AppSettings, PhonesOutput};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

/// The system allocator, counting heap traffic on threads that asked for it. Other tests running
/// in parallel are not counted.
struct CountingAllocator;

impl CountingAllocator {
    fn record() {
        // `try_with`: a thread being torn down still frees memory.
        if COUNTING.try_with(Cell::get).unwrap_or(false) {
            let _ = ALLOC_COUNT.try_with(|count| count.set(count.get() + 1));
        }
    }
}

// SAFETY: every call goes unchanged to `System`; counting itself never allocates.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::record();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::record();
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        Self::record();
        // SAFETY: the caller upholds `GlobalAlloc::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        Self::record();
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Runs `work` and fails if this thread allocated or freed anything meanwhile.
fn assert_zero_allocs(work: impl FnOnce()) {
    ALLOC_COUNT.set(0);
    COUNTING.set(true);
    work();
    COUNTING.set(false);
    assert_eq!(ALLOC_COUNT.get(), 0, "heap traffic on the render path");
}

const BLOCK_FRAMES: usize = 256;
type Block = [f32; BLOCK_FRAMES * BUS_CHANNELS];

/// A mixer with a tone in every isolator band on both decks, already past its first block.
fn live_mixer(rate: u32) -> (LiveMixerProbe, Block) {
    let mut mixer = LiveMixerProbe::new(rate);
    let samples: Vec<f32> = (0..rate * 4)
        .flat_map(|frame| {
            let t = frame as f32 / rate as f32;
            let sample: f32 = [50.0, 200.0, 1_000.0, 6_000.0]
                .iter()
                .map(|hz| (std::f32::consts::TAU * hz * t).sin() * 0.15)
                .sum();
            [sample, sample]
        })
        .collect();
    for deck in 0..2 {
        let track = Track::from_pcm_at("tones", rate, rate, 2, &samples).unwrap();
        mixer.load_track(deck, track);
        // Long sweeps outlast the track.
        mixer.params().set_bool(ParamId::DECK_LOOPS[deck], true);
    }
    let mut block = [0.0; BLOCK_FRAMES * BUS_CHANNELS];
    // The first block may set up thread-local state.
    for _ in 0..8 {
        mixer.render_block(&mut block);
    }
    (mixer, block)
}

/// Renders a few blocks and returns the peak of each bus channel, checking every sample.
fn render_peaks(mixer: &mut LiveMixerProbe, block: &mut Block) -> [f32; BUS_CHANNELS] {
    let mut peaks = [0.0f32; BUS_CHANNELS];
    for _ in 0..16 {
        mixer.render_block(block);
        for frame in block.as_chunks::<BUS_CHANNELS>().0 {
            for (peak, sample) in peaks.iter_mut().zip(frame) {
                assert!(sample.is_finite());
                *peak = peak.max(sample.abs());
            }
        }
    }
    peaks
}

/// Renders one block, asserting every sample is finite, and returns each bus channel peak.
fn render_finite(mixer: &mut LiveMixerProbe, block: &mut Block) -> [f32; BUS_CHANNELS] {
    mixer.render_block(block);
    let mut peaks = [0.0f32; BUS_CHANNELS];
    for frame in block.as_chunks::<BUS_CHANNELS>().0 {
        for (peak, sample) in peaks.iter_mut().zip(frame) {
            assert!(sample.is_finite(), "non-finite mixer sample {sample}");
            *peak = peak.max(sample.abs());
        }
    }
    peaks
}

/// Every AUX PUNCH path: press and release with punch enabled and disabled while the global
/// sends move, the Mic open and muted, and a post-fader echo-out with the punch still held.
fn aux_punch_tick(mixer: &mut LiveMixerProbe, block: &mut Block, params: &ParamStore) {
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set_bool(ParamId::MIC_ENABLED, true);
    for muted in [false, true] {
        params.set_bool(ParamId::MIC_MUTE, muted);
        for enabled in [true, false] {
            params.set_bool(ParamId::AUX_PUNCH_ENABLED, enabled);
            for (engaged, send) in [(true, 1.0), (false, 0.25), (true, 0.0), (false, 1.0)] {
                params.set_bool(ParamId::ECHO_PUNCH, engaged);
                params.set_bool(ParamId::REVERB_PUNCH, engaged);
                params.set(ParamId::ECHO_SEND, send);
                params.set(ParamId::REVERB_SEND, send);
                render_finite(mixer, block);
            }
        }
    }

    params.set_bool(ParamId::MIC_MUTE, false);
    params.set_bool(ParamId::AUX_PUNCH_ENABLED, true);
    params.set_bool(ParamId::ECHO_PUNCH, true);
    params.set_bool(ParamId::REVERB_PUNCH, true);
    render_finite(mixer, block);
    for deck in 0..2 {
        params.set(ParamId::DECK_FADERS[deck], GAIN_MIN_DB);
    }
    render_peaks(mixer, block);
    params.set_bool(ParamId::ECHO_PUNCH, false);
    params.set_bool(ParamId::REVERB_PUNCH, false);
    render_peaks(mixer, block);

    for deck in 0..2 {
        params.set(ParamId::DECK_FADERS[deck], 0.0);
    }
    params.set_bool(ParamId::MIC_ENABLED, false);
}

/// Drives every listed full-mixer/FX subsystem through its live parameter paths while the
/// allocation counter is on: Isolator (System/Club/Standard), Aux Punch, Tape Echo, Spring/Room
/// Reverb, Dub Filter, Dub Siren, Mic DSP, deck filters/pitch/live inputs, master inserts,
/// master DC blocker, 0-latency limiter and headphone cue.
fn full_graph_tick(mixer: &mut LiveMixerProbe, block: &mut Block, params: &ParamStore) {
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set_bool(ParamId::AUX_PUNCH_ENABLED, true);

    // Isolator across all three modes with gains, kills and momentary kills.
    for mode in IsolatorMode::ALL {
        params.apply_isolator_mode(mode);
        for (band, gain_db) in [12.0f32, -12.0, 6.0, -6.0].into_iter().enumerate() {
            for deck in 0..2 {
                params.set(ParamId::BAND_GAINS[deck][band], gain_db);
            }
        }
        for deck in 0..2 {
            params.set_bool(ParamId::BAND_KILLS[deck][0], true);
            params.set_bool(ParamId::BAND_KILL_MOMENTARIES[deck][3], true);
        }
        let peaks = render_finite(mixer, block);
        assert!(peaks[0] > 0.001 || peaks[1] > 0.001, "{mode:?}");
        for deck in 0..2 {
            params.set_bool(ParamId::BAND_KILLS[deck][0], false);
            params.set_bool(ParamId::BAND_KILL_MOMENTARIES[deck][3], false);
            for band in 0..4 {
                params.set(ParamId::BAND_GAINS[deck][band], 0.0);
            }
        }
        render_finite(mixer, block);
    }
    params.apply_isolator_mode(IsolatorMode::SoundSystem);

    // Tape Echo and Spring/Room Reverb across feedback, sync, tone, modulation, saturation,
    // ping-pong, pre-delay, return HPF/level/kill, sends and cross-feed.
    params.set(ParamId::DECK_A_ECHO_SEND, 0.8);
    params.set(ParamId::DECK_B_ECHO_SEND, 0.8);
    params.set(ParamId::DECK_A_REVERB_SEND, 0.8);
    params.set(ParamId::DECK_B_REVERB_SEND, 0.8);
    params.set(ParamId::ECHO_SEND, 1.0);
    params.set(ParamId::REVERB_SEND, 1.0);
    params.set(ParamId::ECHO_RETURN, 1.0);
    params.set(ParamId::REVERB_RETURN, 1.0);
    params.set(ParamId::FX_RETURN_LEVEL, 1.0);
    params.set(ParamId::FX_RETURN_HPF_HZ, 80.0);
    params.set_bool(ParamId::FX_RETURN_KILL, false);
    params.set(ParamId::ECHO_TO_REVERB_SEND, 0.5);
    params.set(ParamId::REVERB_PRE_DELAY_MS, 12.0);
    params.set(ParamId::ECHO_TONE, 0.55);
    params.set(ParamId::ECHO_SATURATION, 0.25);
    params.set(ParamId::ECHO_MODULATION, 0.2);
    params.set_bool(ParamId::ECHO_PING_PONG, false);
    for reverb_type in 0..=1u8 {
        params.set(ParamId::REVERB_TYPE, f32::from(reverb_type));
        for feedback in [0.55f32, 1.05, 0.0] {
            params.set(ParamId::ECHO_FEEDBACK, feedback);
            params.set(ParamId::ECHO_TIME_MS, 200.0);
            render_finite(mixer, block);
        }
        params.set(ParamId::ECHO_FEEDBACK, 0.55);
        params.set_bool(ParamId::ECHO_SYNC, true);
        params.set(ParamId::TEMPO_BPM, 130.0);
        for division in 0..=2u8 {
            params.set(ParamId::ECHO_DIVISION, f32::from(division));
            render_finite(mixer, block);
        }
        params.set_bool(ParamId::ECHO_CLOCK_SYNC, true);
        render_finite(mixer, block);
        params.set_bool(ParamId::ECHO_CLOCK_SYNC, false);
        params.set_bool(ParamId::ECHO_SYNC, false);
        params.set(ParamId::REVERB_DECAY, 0.9);
        params.set(ParamId::REVERB_DAMPING, 0.3);
        params.set(ParamId::REVERB_TONE, 0.6);
        params.set(ParamId::REVERB_PRE_DELAY_MS, 60.0);
        params.set(ParamId::FX_RETURN_HPF_HZ, 400.0);
        params.set(ParamId::ECHO_TONE, 1.0);
        params.set(ParamId::ECHO_MODULATION, 1.0);
        params.set(ParamId::ECHO_SATURATION, 1.0);
        params.set_bool(ParamId::ECHO_PING_PONG, true);
        render_finite(mixer, block);
    }
    for enabled in [false, true] {
        params.set_bool(ParamId::ECHO_ENABLED, enabled);
        params.set_bool(ParamId::REVERB_ENABLED, enabled);
        render_finite(mixer, block);
    }
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set_bool(ParamId::ECHO_PING_PONG, false);

    // Aux Punch momentary toggles with narrowed send bandpasses and return kill.
    params.set(ParamId::ECHO_SEND_BANDPASS_HZ, 1_200.0);
    params.set(ParamId::ECHO_SEND_BANDPASS_Q, 2.0);
    params.set(ParamId::REVERB_SEND_BANDPASS_HZ, 1_500.0);
    params.set(ParamId::REVERB_SEND_BANDPASS_Q, 1.5);
    for engaged in [true, false, true, false] {
        params.set_bool(ParamId::AUX_PUNCH_ENABLED, engaged);
        params.set_bool(ParamId::ECHO_PUNCH, engaged);
        params.set_bool(ParamId::REVERB_PUNCH, engaged);
        params.set_bool(ParamId::FX_RETURN_KILL, engaged);
        render_finite(mixer, block);
    }
    params.set_bool(ParamId::FX_RETURN_KILL, false);
    aux_punch_tick(mixer, block, params);
    params.set(ParamId::ECHO_SEND, 1.0);
    params.set(ParamId::REVERB_SEND, 1.0);

    // Dub Filter: both routings, all modes, all LFO waves and sync, drive/depth/mix.
    params.set_bool(ParamId::FILTER_ENABLED, true);
    params.set(ParamId::FILTER_DRIVE, 1.0);
    params.set(ParamId::FILTER_LFO_DEPTH, 1.0);
    params.set(ParamId::FILTER_MIX, 0.5);
    params.set(ParamId::FILTER_LFO_RATE_HZ, 2.0);
    params.set(ParamId::FILTER_RESONANCE, 4.0);
    for routing in 0..=1u8 {
        params.set(ParamId::DUB_FILTER_ROUTING, f32::from(routing));
        for mode_choice in 0..=2u8 {
            params.set(ParamId::FILTER_MODE, f32::from(mode_choice));
            for wave in 0..=3u8 {
                params.set(ParamId::FILTER_LFO_WAVE, f32::from(wave));
                params.set_bool(ParamId::FILTER_LFO_SYNC, wave % 2 == 1);
                let cutoff = if wave % 2 == 0 { 8_000.0 } else { 250.0 };
                params.set(ParamId::FILTER_CUTOFF_HZ, cutoff);
                render_finite(mixer, block);
            }
        }
    }
    params.set_bool(ParamId::FILTER_ENABLED, false);
    render_finite(mixer, block);

    // Dub Siren: every waveform and LFO shape with trigger on/off.
    params.set_bool(ParamId::SIREN_ENABLED, true);
    params.set_bool(ParamId::SIREN_TRIGGER, true);
    params.set(ParamId::SIREN_PITCH_HZ, 330.0);
    params.set(ParamId::SIREN_RATE_HZ, 2.8);
    params.set(ParamId::SIREN_DEPTH, 1.0);
    params.set(ParamId::SIREN_DRY, 1.0);
    params.set(ParamId::SIREN_ECHO_SEND, 0.5);
    params.set(ParamId::SIREN_REVERB_SEND, 0.3);
    for waveform in 0..=4u8 {
        params.set(ParamId::SIREN_WAVEFORM, f32::from(waveform));
        for shape in 0..=5u8 {
            params.set(ParamId::SIREN_LFO_SHAPE, f32::from(shape));
            render_finite(mixer, block);
        }
    }
    params.set_bool(ParamId::SIREN_TRIGGER, false);
    render_finite(mixer, block);

    // Mic DSP: enable/mute/PTT gate, gain, HPF, EQ shelves, talkover and FX sends.
    params.set_bool(ParamId::MIC_ENABLED, true);
    params.set_bool(ParamId::MIC_MUTE, false);
    params.set(ParamId::MIC_ECHO_SEND, 0.7);
    params.set(ParamId::MIC_REVERB_SEND, 0.4);
    params.set_bool(ParamId::MIC_TALKOVER_ENABLED, true);
    params.set(ParamId::MIC_TALKOVER_DEPTH_DB, -12.0);
    params.set(ParamId::MIC_TALKOVER_THRESHOLD_DB, -28.0);
    for (gain_db, hpf_hz, eq_low, eq_high) in [
        (0.0f32, 0.0f32, 0.0f32, 0.0f32),
        (6.0, 90.0, -6.0, 6.0),
        (-12.0, 300.0, 12.0, -12.0),
    ] {
        params.set(ParamId::MIC_GAIN_DB, gain_db);
        params.set(ParamId::MIC_HPF_HZ, hpf_hz);
        params.set(ParamId::MIC_EQ_LOW_DB, eq_low);
        params.set(ParamId::MIC_EQ_HIGH_DB, eq_high);
        for muted in [false, true] {
            params.set_bool(ParamId::MIC_MUTE, muted);
            render_finite(mixer, block);
        }
    }
    params.set_bool(ParamId::MIC_MUTE, false);
    params.set_bool(ParamId::MIC_TALKOVER_ENABLED, false);

    // Deck filters, pitch/nudge and live input buses (silent capture rings).
    for deck in 0..2 {
        params.set(ParamId::DECK_SOURCES[deck], 1.0);
        params.set(ParamId::DECK_FILTERS[deck], 250.0);
        params.set(ParamId::DECK_RESONANCES[deck], 4.0);
        params.set(ParamId::DECK_PITCHES[deck], 8.0);
        params.set(ParamId::DECK_NUDGES[deck], 2.0);
    }
    render_finite(mixer, block);
    for deck in 0..2 {
        params.set(ParamId::DECK_SOURCES[deck], 0.0);
        params.set(ParamId::DECK_FILTERS[deck], 20_000.0);
        params.set(ParamId::DECK_RESONANCES[deck], 0.7);
        params.set(ParamId::DECK_PITCHES[deck], 0.0);
        params.set(ParamId::DECK_NUDGES[deck], 0.0);
    }

    // Master color filter, bus glue, master trim, limiter ceiling and cue monitor.
    params.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
    params.set(ParamId::COLOR_FILTER_RESONANCE, 4.0);
    for sweep in [-1.0f32, -0.25, 0.0, 0.25, 1.0] {
        params.set(ParamId::COLOR_FILTER_SWEEP, sweep);
        render_finite(mixer, block);
    }
    params.set(ParamId::COLOR_FILTER_SWEEP, -0.4);
    params.set_bool(ParamId::BUS_GLUE_ENABLED, true);
    params.set(ParamId::BUS_GLUE_MIX, 1.0);
    params.set(ParamId::BUS_GLUE_THRESHOLD_DB, -30.0);
    render_finite(mixer, block);
    for ceiling in [-12.0f32, -1.0, -0.3, 0.0] {
        params.set(ParamId::LIMITER_CEILING, ceiling);
        params.set(ParamId::MASTER_GAIN, 12.0);
        let peaks = render_finite(mixer, block);
        assert!(
            peaks[0] <= 1.0 + 1.0e-4 && peaks[1] <= 1.0 + 1.0e-4,
            "{ceiling}: {peaks:?}"
        );
        render_finite(mixer, block);
    }
    // Hot overdrive at the -1.0 dBFS default ceiling drives the limiter's fast path and
    // soft-clip safety ceiling (and the master DC blocker) without allocating. Bypass the
    // bus glue first so it cannot compress the signal back below the ceiling.
    params.set_bool(ParamId::BUS_GLUE_ENABLED, false);
    params.set(
        ParamId::LIMITER_CEILING,
        ParamId::LIMITER_CEILING.spec().default,
    );
    params.set(ParamId::MASTER_GAIN, 12.0);
    for deck in 0..2 {
        for band in 0..4 {
            params.set(ParamId::BAND_GAINS[deck][band], 12.0);
        }
    }
    for _ in 0..4 {
        let peaks = render_finite(mixer, block);
        assert!(
            peaks[0] > 0.5 && peaks[1] > 0.5,
            "hot overdrive must drive the limiter: {peaks:?}"
        );
        assert!(
            peaks[0] <= 1.0 + 1.0e-4 && peaks[1] <= 1.0 + 1.0e-4,
            "hot overdrive exceeded the ceiling: {peaks:?}"
        );
    }
    for deck in 0..2 {
        for band in 0..4 {
            params.set(ParamId::BAND_GAINS[deck][band], 0.0);
        }
    }
    params.set(ParamId::MASTER_GAIN, 0.0);
    params.set(
        ParamId::LIMITER_CEILING,
        ParamId::LIMITER_CEILING.spec().default,
    );
    params.set_bool(ParamId::CUE_SPLIT_MONO, true);
    params.set(ParamId::CUE_MIX, 0.4);
    params.set(ParamId::PHONES_LEVEL, 0.8);
    params.set_bool(ParamId::DECK_MONITOR_CUES[0], true);
    params.set_bool(ParamId::DECK_MONITOR_CUES[1], true);
    render_finite(mixer, block);
    render_peaks(mixer, block);
}

/// Phase 3 Tape Echo and Reverb paths: TAPE and CLEAN time and sync jumps, Spring <-> Room
/// switches held long enough for the idle tank to be cleared, and 100%/105% feedback with the
/// echo disabled (feedback drain) and enabled again.
fn echo_and_reverb_tick(
    mixer: &mut LiveMixerProbe,
    block: &mut Block,
    params: &ParamStore,
    rate: u32,
) {
    // Half a second outlasts the time, type and gate smoothers and the CLEAN crossfade.
    let settle = |mixer: &mut LiveMixerProbe, block: &mut Block| {
        for _ in 0..(rate as usize / 2).div_ceil(BLOCK_FRAMES) {
            render_finite(mixer, block);
        }
    };
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set(ParamId::DECK_A_ECHO_SEND, 0.8);
    params.set(ParamId::DECK_A_REVERB_SEND, 0.8);
    params.set(ParamId::ECHO_SEND, 1.0);
    params.set(ParamId::REVERB_SEND, 1.0);
    params.set(ParamId::ECHO_TO_REVERB_SEND, 0.5);

    for time_mode in [0.0f32, 1.0] {
        params.set(ParamId::ECHO_TIME_MODE, time_mode);
        params.set_bool(ParamId::ECHO_SYNC, false);
        for time_ms in [40.0f32, 600.0, 20.0, 800.0] {
            params.set(ParamId::ECHO_TIME_MS, time_ms);
            // A short render, so the next jump can land inside a running transition.
            render_finite(mixer, block);
            render_finite(mixer, block);
        }
        settle(mixer, block);
        params.set_bool(ParamId::ECHO_SYNC, true);
        params.set(ParamId::TEMPO_BPM, 140.0);
        for division in [0u8, 2, 1, 0] {
            params.set(ParamId::ECHO_DIVISION, f32::from(division));
            render_peaks(mixer, block);
        }
    }
    // Switch modes while the delay time is moving.
    for time_mode in [0.0f32, 1.0, 0.0] {
        params.set(ParamId::ECHO_TIME_MODE, time_mode);
        params.set(ParamId::ECHO_DIVISION, time_mode + 1.0);
        render_finite(mixer, block);
    }

    for reverb_type in [0.0f32, 1.0, 0.0, 1.0] {
        params.set(ParamId::REVERB_TYPE, reverb_type);
        settle(mixer, block);
    }

    for feedback in [1.0f32, 1.05] {
        params.set(ParamId::ECHO_FEEDBACK, feedback);
        render_peaks(mixer, block);
        params.set_bool(ParamId::ECHO_ENABLED, false);
        settle(mixer, block);
        params.set_bool(ParamId::ECHO_ENABLED, true);
        render_peaks(mixer, block);
    }
}

/// Phase 4 paths, each change held for 16 blocks so ramps, crossfades and the pitch shifter's
/// delay line run in steady state: Mic PITCH and VOICE, Q = 10 Dub Filter sweeps, and Dub Siren
/// sweeps with live waveform switches. The probe's Mic capture ring is silent.
fn phase4_tick(mixer: &mut LiveMixerProbe, block: &mut Block, params: &ParamStore) {
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set_bool(ParamId::MIC_ENABLED, true);
    params.set_bool(ParamId::MIC_MUTE, false);
    params.set(ParamId::MIC_ECHO_SEND, 0.5);
    params.set(ParamId::MIC_REVERB_SEND, 0.3);
    for pitch_st in [-4.0f32, 7.0, 0.0, -12.0, 12.0, 0.0] {
        params.set(ParamId::MIC_PITCH_ST, pitch_st);
        render_peaks(mixer, block);
    }
    for voice in [0.0f32, 1.0, 0.0, 0.5, 1.0, 0.0] {
        params.set(ParamId::MIC_VOICE_FILTER, voice);
        render_peaks(mixer, block);
    }
    // Both effects together, moving every block so changes land inside running transitions.
    for (pitch_st, voice) in [(-4.0f32, 1.0f32), (0.0, 0.0), (7.0, 0.5), (0.0, 1.0)] {
        params.set(ParamId::MIC_PITCH_ST, pitch_st);
        params.set(ParamId::MIC_VOICE_FILTER, voice);
        render_finite(mixer, block);
    }
    params.set(ParamId::MIC_PITCH_ST, 0.0);
    params.set(ParamId::MIC_VOICE_FILTER, 0.0);

    params.set_bool(ParamId::FILTER_ENABLED, true);
    params.set(ParamId::FILTER_RESONANCE, 10.0);
    params.set(ParamId::FILTER_MIX, 1.0);
    for routing in [0.0f32, 1.0] {
        params.set(ParamId::DUB_FILTER_ROUTING, routing);
        for mode in [0.0f32, 1.0, 2.0] {
            params.set(ParamId::FILTER_MODE, mode);
            for (cutoff, drive, depth) in [
                (80.0f32, 0.0f32, 0.0f32),
                (250.0, 0.5, 0.0),
                (1_000.0, 1.0, 1.0),
                (6_000.0, 0.25, 0.5),
                (18_000.0, 0.0, 0.0),
            ] {
                params.set(ParamId::FILTER_CUTOFF_HZ, cutoff);
                params.set(ParamId::FILTER_DRIVE, drive);
                params.set(ParamId::FILTER_LFO_DEPTH, depth);
                let peaks = render_finite(mixer, block);
                assert!(
                    peaks[0] <= 1.0 + 1.0e-4 && peaks[1] <= 1.0 + 1.0e-4,
                    "high-Q filter exceeded the ceiling: {peaks:?}"
                );
                render_finite(mixer, block);
            }
        }
    }
    params.set_bool(ParamId::FILTER_ENABLED, false);
    render_peaks(mixer, block);

    params.set_bool(ParamId::SIREN_ENABLED, true);
    params.set_bool(ParamId::SIREN_TRIGGER, true);
    params.set(ParamId::SIREN_DRY, 1.0);
    params.set(ParamId::SIREN_ECHO_SEND, 0.5);
    params.set(ParamId::SIREN_REVERB_SEND, 0.3);
    for (pitch_hz, rate_hz, depth) in [
        (60.0f32, 0.08f32, 0.0f32),
        (1_200.0, 20.0, 1.0),
        (330.0, 2.8, 0.45),
    ] {
        params.set(ParamId::SIREN_PITCH_HZ, pitch_hz);
        params.set(ParamId::SIREN_RATE_HZ, rate_hz);
        params.set(ParamId::SIREN_DEPTH, depth);
        render_peaks(mixer, block);
    }
    // Live waveform switches on a held note, one per block and then held.
    for waveform in [0u8, 1, 2, 3, 4, 0, 4, 2] {
        params.set(ParamId::SIREN_WAVEFORM, f32::from(waveform));
        render_finite(mixer, block);
    }
    for waveform in 0..=4u8 {
        params.set(ParamId::SIREN_WAVEFORM, f32::from(waveform));
        render_peaks(mixer, block);
    }
    // Retrigger while the previous note is still releasing.
    for triggered in [false, true, false, true, false] {
        params.set_bool(ParamId::SIREN_TRIGGER, triggered);
        render_finite(mixer, block);
    }
    render_peaks(mixer, block);
}

#[test]
fn the_allocation_counter_sees_this_thread() {
    ALLOC_COUNT.set(0);
    COUNTING.set(true);
    drop(std::hint::black_box(Box::new(1u64)));
    COUNTING.set(false);
    assert_eq!(ALLOC_COUNT.get(), 2);
}

#[test]
fn isolator_modes_with_gains_and_kills_render_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        assert_zero_allocs(|| {
            for mode in IsolatorMode::ALL {
                mixer.params().apply_isolator_mode(mode);
                for (band, gain_db) in [-12.0, 6.0, -3.0, 3.0].into_iter().enumerate() {
                    mixer.params().set(ParamId::BAND_GAINS[0][band], gain_db);
                    mixer.params().set(ParamId::BAND_GAINS[1][band], -gain_db);
                }
                mixer.params().set_bool(ParamId::BAND_KILLS[0][0], true);
                mixer
                    .params()
                    .set_bool(ParamId::BAND_KILL_MOMENTARIES[1][3], true);
                assert!(render_peaks(&mut mixer, &mut block)[0] > 0.01, "{mode:?}");
                mixer.params().set_bool(ParamId::BAND_KILLS[0][0], false);
                mixer
                    .params()
                    .set_bool(ParamId::BAND_KILL_MOMENTARIES[1][3], false);
                assert!(render_peaks(&mut mixer, &mut block)[0] > 0.01, "{mode:?}");
            }
        });
    }
}

#[test]
fn deck_gains_and_faders_render_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        assert_zero_allocs(|| {
            for (gain_db, fader) in [(-12.0, 1.0), (6.0, 0.5), (0.0, 0.0), (0.0, 1.0)] {
                mixer.params().set(ParamId::DECK_GAINS[0], gain_db);
                mixer.params().set(ParamId::DECK_GAINS[1], -gain_db);
                mixer.params().set(ParamId::DECK_FADERS[0], fader);
                mixer.params().set(ParamId::DECK_FADERS[1], 1.0 - fader);
                assert!(render_peaks(&mut mixer, &mut block)[0] > 0.01);
            }
        });
    }
}

#[test]
fn crossfader_curves_sweep_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        assert_zero_allocs(|| {
            // Exercise vinyl ramp parameter updates alongside crossfader cut-in sweeps.
            mixer.params().set(ParamId::VINYL_START_MS, 250.0);
            mixer.params().set(ParamId::VINYL_BRAKE_MS, 400.0);
            // Blend, Cut, Linear across cut-in lag values.
            for cut_in in [0.0f32, 1.0, 10.0, 25.0] {
                mixer.params().set(ParamId::CROSSFADER_CUT_IN_PCT, cut_in);
                for curve in 0..3u8 {
                    mixer
                        .params()
                        .set(ParamId::CROSSFADER_CURVE, f32::from(curve));
                    for step in -10i8..=10 {
                        mixer
                            .params()
                            .set(ParamId::CROSSFADER, f32::from(step) / 10.0);
                        assert!(render_peaks(&mut mixer, &mut block)[0] > 0.01);
                    }
                }
            }
        });
    }
}

#[test]
fn cue_bus_renders_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        assert_zero_allocs(|| {
            for deck in 0..2 {
                mixer
                    .params()
                    .set_bool(ParamId::DECK_MONITOR_CUES[deck], true);
            }
            mixer.params().set(ParamId::CUE_MIX, 0.25);
            mixer.params().set(ParamId::PHONES_LEVEL, 0.8);

            // A phones route of its own: cue on channels 3/4.
            mixer.set_dedicated_cue(true);
            let peaks = render_peaks(&mut mixer, &mut block);
            assert!(peaks.iter().all(|&peak| peak > 0.01), "{peaks:?}");

            // Split mono: master on the left ear, cue on the right.
            mixer.set_dedicated_cue(false);
            mixer.params().set_bool(ParamId::CUE_SPLIT_MONO, true);
            let peaks = render_peaks(&mut mixer, &mut block);
            assert!(peaks[0] > 0.01 && peaks[1] > 0.01, "{peaks:?}");
        });
    }
}

#[test]
fn aux_punch_engaged_and_released_renders_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        assert_zero_allocs(|| {
            for engaged in [true, false, true, false] {
                mixer.params().set_bool(ParamId::AUX_PUNCH_ENABLED, engaged);
                mixer.params().set_bool(ParamId::ECHO_PUNCH, engaged);
                mixer.params().set_bool(ParamId::REVERB_PUNCH, engaged);
                assert!(render_peaks(&mut mixer, &mut block)[0] > 0.01);
            }
        });
    }
}

#[test]
fn aux_punch_sends_mic_and_fader_paths_render_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        let params = mixer.params().clone();
        assert_zero_allocs(|| aux_punch_tick(&mut mixer, &mut block, &params));
    }
}

#[test]
fn tape_echo_and_reverb_phase3_render_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        let params = mixer.params().clone();
        assert_zero_allocs(|| echo_and_reverb_tick(&mut mixer, &mut block, &params, rate));
    }
}

#[test]
fn dub_filter_drive_and_synced_sweep_render_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        mixer.params().set_bool(ParamId::FILTER_ENABLED, true);
        mixer.params().set(ParamId::FILTER_DRIVE, 1.0);
        mixer.params().set(ParamId::FILTER_LFO_DEPTH, 1.0);
        mixer.params().set(ParamId::FILTER_MIX, 0.5);
        assert_zero_allocs(|| {
            for wave in 0..4 {
                mixer.params().set(ParamId::FILTER_LFO_WAVE, wave as f32);
                mixer
                    .params()
                    .set_bool(ParamId::FILTER_LFO_SYNC, wave % 2 == 1);
                mixer
                    .params()
                    .set(ParamId::DUB_FILTER_ROUTING, (wave / 2) as f32);
                assert!(render_peaks(&mut mixer, &mut block)[0] > 0.01);
            }
        });
    }
}

#[test]
fn rt_no_alloc_full_mixer_and_fx_tick_renders_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        let params = mixer.params().clone();
        assert_zero_allocs(|| full_graph_tick(&mut mixer, &mut block, &params));
    }
}

#[test]
fn mic_voice_fx_high_q_filter_and_siren_switches_render_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        let params = mixer.params().clone();
        assert_zero_allocs(|| phase4_tick(&mut mixer, &mut block, &params));
    }
}

/// Pushes one block of a loud stereo tone into the Mic capture ring and renders it.
fn render_with_mic(
    mixer: &mut LiveMixerProbe,
    block: &mut Block,
    capture: &[f32; BLOCK_FRAMES * 2],
) -> [f32; BUS_CHANNELS] {
    mixer.push_mic(capture);
    render_finite(mixer, block)
}

/// A live mixer whose only source is an open Mic fed from its capture ring: deck faders down
/// and FX returns up.
fn mic_only_mixer(rate: u32) -> (LiveMixerProbe, Block, [f32; BLOCK_FRAMES * 2]) {
    let (mixer, block) = live_mixer(rate);
    let params = mixer.params();
    for deck in 0..2 {
        params.set(ParamId::DECK_FADERS[deck], GAIN_MIN_DB);
    }
    params.set_bool(ParamId::MIC_ENABLED, true);
    params.set_bool(ParamId::MIC_MUTE, false);
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set(ParamId::MIC_ECHO_SEND, 0.8);
    params.set(ParamId::MIC_REVERB_SEND, 0.8);
    params.set(ParamId::ECHO_SEND, 1.0);
    params.set(ParamId::REVERB_SEND, 1.0);
    params.set(ParamId::ECHO_RETURN, 1.0);
    params.set(ParamId::REVERB_RETURN, 1.0);
    params.set(ParamId::ECHO_TIME_MS, 80.0);
    params.set(ParamId::ECHO_FEEDBACK, 0.8);
    let capture = std::array::from_fn(|index| {
        // A whole number of cycles per block, so consecutive blocks join without a step.
        let phase = (index / 2) as f32 / BLOCK_FRAMES as f32;
        (std::f32::consts::TAU * 4.0 * phase).sin() * 0.5
    });
    (mixer, block, capture)
}

#[test]
fn live_mic_voice_fx_and_aux_punch_render_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block, capture) = mic_only_mixer(rate);
        let params = mixer.params().clone();
        let blocks = rate as usize / 4 / BLOCK_FRAMES;
        assert_zero_allocs(|| {
            for (pitch_st, voice, punch) in [
                (0.0f32, 0.0f32, false),
                (7.0, 0.0, true),
                (-12.0, 1.0, true),
                (0.0, 0.5, false),
            ] {
                params.set(ParamId::MIC_PITCH_ST, pitch_st);
                params.set(ParamId::MIC_VOICE_FILTER, voice);
                params.set_bool(ParamId::AUX_PUNCH_ENABLED, punch);
                params.set_bool(ParamId::ECHO_PUNCH, punch);
                params.set_bool(ParamId::REVERB_PUNCH, punch);
                let mut peak = 0.0f32;
                for _ in 0..blocks {
                    peak = peak.max(render_with_mic(&mut mixer, &mut block, &capture)[0]);
                }
                assert!(peak > 0.05, "the live Mic must be audible: {peak}");
            }
        });
    }
}

#[test]
fn global_stop_flushes_tails_without_allocating() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block, capture) = mic_only_mixer(rate);
        let params = mixer.params().clone();
        let blocks = rate as usize / 2 / BLOCK_FRAMES;
        assert_zero_allocs(|| {
            for _ in 0..blocks {
                render_with_mic(&mut mixer, &mut block, &capture);
            }
            params.set_bool(ParamId::MIC_ENABLED, false);
            let mut tail = 0.0f32;
            for _ in 0..blocks {
                tail = render_finite(&mut mixer, &mut block)[0];
            }
            assert!(tail > 0.001, "there must be a tail to flush: {tail}");

            mixer.clear_fx_tails();
            for _ in 0..blocks {
                let peaks = render_finite(&mut mixer, &mut block);
                assert!(
                    peaks[0] < 1.0e-6 && peaks[1] < 1.0e-6,
                    "stale tail after Global Stop: {peaks:?}"
                );
            }
        });
    }
}

/// The live render loop must never take a blocking mutex: optional key-lock slots and the
/// recorder use `try_lock`, and the core DSP has no locks at all.
#[test]
fn rt_no_alloc_render_path_uses_only_non_blocking_locks() {
    let source = include_str!("../src/audio/engine.rs");
    let start = source
        .find("pub(crate) fn render(&mut self, shared: &Shared")
        .expect("engine render method moved; update this lock audit");
    let rest = &source[start..];
    let end = rest
        .find("\n    }\n")
        .expect("engine render method end not found");
    let body = &rest[..end];
    assert!(
        !body.contains(".lock("),
        "Dsp::render must not take a blocking Mutex lock"
    );
    assert!(
        body.contains(".try_lock()"),
        "Dsp::render should keep its non-blocking try_lock adapter access"
    );
}

#[test]
fn output_matrix_handles_large_blocks_multi_bus_and_non_finite_samples() {
    for engine_rate in ENGINE_RATES {
        let plan = OutputPlan::build(
            6,
            ChannelPair::CH_1_2,
            Some(ChannelPair::CH_3_4),
            Some(ChannelPair::CH_5_6),
            false,
            false,
            false,
        );
        let (_control, mut matrix) = output_matrix(plan, 0.5);
        matrix.set_sample_rate(engine_rate);

        // Exercise a block larger than 4,096 frames to verify arbitrary host callback sizes.
        let frames = 5_120usize;
        let mut bus = vec![0.0f32; frames * BUS_CHANNELS];
        for frame in 0..frames {
            let base = frame * BUS_CHANNELS;
            bus[base] = if frame == 100 { f32::NAN } else { 0.4 };
            bus[base + 1] = if frame == 101 { f32::INFINITY } else { -0.2 };
            bus[base + 2] = 0.6;
            bus[base + 3] = -0.5;
        }
        let mut out = vec![99.0f32; frames * 6];
        matrix.begin_block(6, false);
        matrix.write_block(&bus, &mut out, 6);

        assert!(out.iter().all(|s| s.is_finite()));
        // Check steady-state frame near the end.
        let tail = (frames - 1) * 6;
        assert!((out[tail] - 0.4).abs() < 1e-6);
        assert!((out[tail + 1] - (-0.2)).abs() < 1e-6);
        assert!((out[tail + 2] - 0.6).abs() < 1e-6);
        assert!((out[tail + 3] - (-0.5)).abs() < 1e-6);
        assert!((out[tail + 4] - 0.2).abs() < 1e-5);
        assert!((out[tail + 5] - (-0.1)).abs() < 1e-5);
    }
}

#[test]
fn cue_receiver_spsc_wrap_underrun_and_custom_channel_pair() {
    for engine_rate in ENGINE_RATES {
        let (mut producer, consumer) = cue_ring();
        let mut receiver =
            CueReceiver::with_pair(consumer, engine_rate, 44_100, ChannelPair::CH_3_4);

        // Underrun on empty ring yields clean silence without panicking.
        let mut out = vec![1.0f32; 512 * 6];
        receiver.render(&mut out, 6);
        assert!(out.iter().all(|&s| s == 0.0));

        // Push > 1 ring capacity across multiple cycles to force SPSC wraparound.
        for cycle in 0..6 {
            let frames = 12_000usize;
            for f in 0..frames {
                if producer.slots() >= 2 {
                    let sample = ((cycle * frames + f) as f32 * 0.01).sin() * 0.5;
                    let _ = producer.push(sample);
                    let _ = producer.push(-sample);
                }
            }
            out.fill(0.0);
            receiver.render(&mut out, 6);
            assert!(out.iter().all(|s| s.is_finite()));
            for frame in out.as_chunks::<6>().0 {
                assert_eq!(frame[0], 0.0, "ch 1 must stay silent");
                assert_eq!(frame[1], 0.0, "ch 2 must stay silent");
                assert_eq!(frame[4], 0.0, "ch 5 must stay silent");
                assert_eq!(frame[5], 0.0, "ch 6 must stay silent");
            }
        }
        assert!(
            out.as_chunks::<6>()
                .0
                .iter()
                .any(|f| f[2].abs() > 0.001 || f[3].abs() > 0.001),
            "target pair 3/4 must carry resampled audio"
        );
    }
}

#[test]
fn dvs_spsc_ring_preserves_stereo_alignment_across_wrap_and_overflow() {
    // 250 ms at 96 kHz stereo = 48,000 f32 samples.
    let capacity = 96_000 / 4 * 2;
    let (mut prod, mut cons) = RingBuffer::<f32>::new(capacity);

    let mut dropped_blocks = 0u64;
    let block_frames = 256usize;
    let block_samples = block_frames * 2;

    // Overfill deliberately to verify paired alignment is never broken.
    for block in 0..200usize {
        if prod.slots() >= block_samples {
            for f in 0..block_frames {
                let tag = (block * block_frames + f) as f32;
                prod.push(tag).unwrap();
                prod.push(-tag).unwrap();
            }
        } else {
            dropped_blocks += 1;
        }
    }
    assert!(dropped_blocks > 0);
    assert_eq!(
        cons.slots() % 2,
        0,
        "ring must always hold whole stereo pairs"
    );

    // Drain half, push more (forcing wraparound), then verify every remaining pair matches (x, -x).
    for _ in 0..(capacity / 4) {
        let l = cons.pop().unwrap();
        let r = cons.pop().unwrap();
        assert_eq!(l, -r);
    }
    for f in 0..1024usize {
        if prod.slots() >= 2 {
            let v = (f + 1) as f32;
            prod.push(v).unwrap();
            prod.push(-v).unwrap();
        }
    }
    while cons.slots() >= 2 {
        let l = cons.pop().unwrap();
        let r = cons.pop().unwrap();
        assert_eq!(l, -r);
    }
    assert_eq!(cons.slots(), 0);
}

#[test]
fn routing_settings_migration_and_validation_invariants() {
    let mut settings = AppSettings {
        output_device: Some("Xone:96".to_owned()),
        phones_output: PhonesOutput::MainCh34,
        ..AppSettings::default()
    };
    settings.sync_legacy_routing_fields();
    assert_eq!(
        settings.audio_routing.master.device,
        Some(DeviceRef::from_name("Xone:96"))
    );
    assert_eq!(
        settings.audio_routing.cue,
        Some(OutputAssignment {
            device: None,
            pair: ChannelPair::CH_3_4,
        })
    );
    assert!(settings.validate().is_ok());

    let colliding = AudioRoutingConfig {
        cue: Some(OutputAssignment {
            device: None,
            pair: ChannelPair::CH_1_2,
        }),
        ..AudioRoutingConfig::default()
    };
    assert!(colliding.validate().is_err());
}
