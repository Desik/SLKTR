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
use std::time::Instant;

use rtrb::RingBuffer;
use slktr::audio::engine::LiveMixerProbe;
use slktr_core::audio::graph::{CueReceiver, cue_ring};
use slktr_core::audio::master::MasterDcBlocker;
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
    (mixer, block, mic_tone())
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

/// A loud stereo tone for one block of the Mic capture ring. A whole number of cycles per block,
/// so consecutive blocks join without a step.
fn mic_tone() -> [f32; BLOCK_FRAMES * 2] {
    std::array::from_fn(|index| {
        let phase = (index / 2) as f32 / BLOCK_FRAMES as f32;
        (std::f32::consts::TAU * 4.0 * phase).sin() * 0.5
    })
}

/// Every stage that can be on at once: effects, filters, inserts, Mic with talkover and voice FX,
/// Aux Punch, siren, and Deck B with FX off.
fn busy_graph(params: &ParamStore) {
    for id in [
        ParamId::ECHO_ENABLED,
        ParamId::REVERB_ENABLED,
        ParamId::FILTER_ENABLED,
        ParamId::COLOR_FILTER_ENABLED,
        ParamId::BUS_GLUE_ENABLED,
        ParamId::MIC_ENABLED,
        ParamId::MIC_TALKOVER_ENABLED,
        ParamId::AUX_PUNCH_ENABLED,
        ParamId::ECHO_PUNCH,
        ParamId::REVERB_PUNCH,
        ParamId::SIREN_ENABLED,
        ParamId::SIREN_TRIGGER,
    ] {
        params.set_bool(id, true);
    }
    params.set_bool(ParamId::MIC_MUTE, false);
    params.set_bool(ParamId::DECK_B_FX_ENABLED, false);
    for (id, value) in [
        (ParamId::DECK_A_ECHO_SEND, 0.5),
        (ParamId::DECK_B_ECHO_SEND, 0.5),
        (ParamId::DECK_A_REVERB_SEND, 0.5),
        (ParamId::DECK_B_REVERB_SEND, 0.5),
        (ParamId::ECHO_SEND, 1.0),
        (ParamId::REVERB_SEND, 1.0),
        (ParamId::ECHO_TIME_MS, 80.0),
        (ParamId::ECHO_FEEDBACK, 0.7),
        (ParamId::MIC_ECHO_SEND, 0.6),
        (ParamId::MIC_REVERB_SEND, 0.4),
        (ParamId::MIC_TALKOVER_DEPTH_DB, -12.0),
        (ParamId::MIC_TALKOVER_THRESHOLD_DB, -28.0),
        (ParamId::MIC_PITCH_ST, 5.0),
        (ParamId::MIC_VOICE_FILTER, 0.5),
        (ParamId::SIREN_DRY, 0.5),
        (ParamId::SIREN_ECHO_SEND, 0.3),
        (ParamId::COLOR_FILTER_SWEEP, -0.3),
        (ParamId::FILTER_CUTOFF_HZ, 2_000.0),
    ] {
        params.set(id, value);
    }
}

/// Renders blocks with the Mic tone arriving and appends the master pair to `master`, which must
/// already have the room.
fn render_take(
    mixer: &mut LiveMixerProbe,
    block: &mut Block,
    mic: &[f32],
    master: &mut Vec<f32>,
    blocks: usize,
) {
    for _ in 0..blocks {
        mixer.push_mic(mic);
        render_finite(mixer, block);
        for frame in block.as_chunks::<BUS_CHANNELS>().0 {
            master.extend_from_slice(&frame[..2]);
        }
    }
}

/// One stereo pair of a six-channel capture: 0 Master, 2 Music Only, 4 Mic.
fn stem(frames: &[f32], first: usize) -> Vec<f32> {
    frames
        .as_chunks::<6>()
        .0
        .iter()
        .flat_map(|frame| [frame[first], frame[first + 1]])
        .collect()
}

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|sample| sample.to_bits()).collect()
}

#[test]
fn stereo_capture_is_the_rendered_master_and_never_allocates() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        mixer.set_dedicated_cue(true);
        mixer.params().set_bool(ParamId::DECK_MONITOR_CUES[0], true);
        let mic = mic_tone();
        let blocks = 32;
        let mut master = Vec::with_capacity((blocks + 1) * BLOCK_FRAMES * 2);
        let mut capture = mixer.begin_capture(false, (blocks + 1) * BLOCK_FRAMES);
        // The tap arrives, records, stops and leaves.
        assert_zero_allocs(|| {
            render_take(&mut mixer, &mut block, &mic, &mut master, blocks);
            assert!(!capture.closed());
            capture.stop();
            render_finite(&mut mixer, &mut block);
        });
        assert!(capture.closed());
        let frames = (blocks * BLOCK_FRAMES) as u64;
        assert_eq!(capture.counts(), (frames, 0));
        assert!(capture.gaps().is_empty());
        let recorded = capture.read();
        assert!(recorded.iter().any(|sample| sample.abs() > 0.01));
        assert!(bits(&recorded) == bits(&master), "not the master at {rate}");
    }
}

#[test]
fn multitrack_capture_renders_without_allocating_and_has_three_stems() {
    for rate in ENGINE_RATES {
        let (mut mixer, mut block) = live_mixer(rate);
        mixer.set_dedicated_cue(true);
        busy_graph(mixer.params());
        let params = mixer.params().clone();
        let mic = mic_tone();
        let phase = rate as usize / 8 / BLOCK_FRAMES;
        let total = phase * 3;
        let mut master = Vec::with_capacity(total * BLOCK_FRAMES * 2);
        let mut capture = mixer.begin_capture(true, (total + 1) * BLOCK_FRAMES);
        assert_zero_allocs(|| {
            params.set_bool(ParamId::MIC_ENABLED, false);
            render_take(&mut mixer, &mut block, &mic, &mut master, phase);
            params.set_bool(ParamId::MIC_ENABLED, true);
            render_take(&mut mixer, &mut block, &mic, &mut master, phase);
            // Global Stop: the effect tails are flushed on both paths.
            params.set_bool(ParamId::MIC_ENABLED, false);
            mixer.clear_fx_tails();
            render_take(&mut mixer, &mut block, &mic, &mut master, phase);
            capture.stop();
            render_finite(&mut mixer, &mut block);
        });
        assert!(capture.closed());
        assert_eq!(capture.counts(), ((total * BLOCK_FRAMES) as u64, 0));
        let recorded = capture.read();
        assert_eq!(recorded.len(), total * BLOCK_FRAMES * 6);
        assert!(recorded.iter().all(|sample| sample.is_finite()));
        let (music, voice) = (stem(&recorded, 2), stem(&recorded, 4));
        assert!(bits(&stem(&recorded, 0)) == bits(&master), "Master pair");
        assert!(music.iter().any(|sample| sample.abs() > 0.01));
        assert!(bits(&music) != bits(&master), "Music Only pair");
        let first = phase * BLOCK_FRAMES * 2;
        assert!(voice[..first].iter().all(|&sample| sample == 0.0));
        assert!(
            voice[first..first * 2]
                .iter()
                .any(|sample| sample.abs() > 0.01)
        );
    }
}

#[test]
fn stalled_writer_loses_whole_frames_and_capture_resumes() {
    let (mut mixer, mut block) = live_mixer(48_000);
    mixer.set_dedicated_cue(true);
    let silence = [0.0; BLOCK_FRAMES * 2];
    let mut master = Vec::with_capacity(12 * BLOCK_FRAMES * 2);
    // Four blocks of room, so capture resumes once two are free.
    let mut capture = mixer.begin_capture(false, 4 * BLOCK_FRAMES);
    assert_zero_allocs(|| render_take(&mut mixer, &mut block, &silence, &mut master, 10));
    assert_eq!(capture.counts(), (2_560, 1_536));
    assert!(capture.gaps().is_empty(), "a running gap is not sent yet");
    let before = capture.read();
    assert_zero_allocs(|| render_take(&mut mixer, &mut block, &silence, &mut master, 2));
    assert_eq!(capture.counts(), (3_072, 1_536));
    assert_eq!(capture.gaps(), [(1_024, 1_536)]);
    let after = capture.read();
    assert_eq!((before.len(), after.len()), (1_024 * 2, 512 * 2));
    assert!(bits(&before) == bits(&master[..1_024 * 2]));
    assert!(bits(&after) == bits(&master[2_560 * 2..]));
    assert!(!capture.closed());

    // A drive that stalls again and again ends the take by itself.
    let (mut mixer, mut block) = live_mixer(48_000);
    let mut capture = mixer.begin_capture(false, 2 * BLOCK_FRAMES);
    let mut pushed = 0;
    let mut stalls = 0;
    while !capture.closed() {
        assert!(stalls < 40, "the take never stopped");
        assert_zero_allocs(|| {
            for _ in 0..3 {
                render_finite(&mut mixer, &mut block);
            }
        });
        pushed += capture.read().len() as u64 / 2;
        stalls += 1;
    }
    // Twenty gaps are allowed, and the next one stops the take.
    assert_eq!(capture.gaps().len(), 21);
    let (timeline, lost) = capture.counts();
    assert_eq!(timeline, pushed + lost);
}

#[test]
fn recording_does_not_change_the_master() {
    let mic = mic_tone();
    let mut mixers = [(); 3].map(|()| live_mixer(48_000));
    for (mixer, _) in &mut mixers {
        mixer.set_dedicated_cue(true);
    }
    let _stereo = mixers[1].0.begin_capture(false, 48_000);
    let _multitrack = mixers[2].0.begin_capture(true, 48_000);
    for step in 0..6u8 {
        for (mixer, _) in &mixers {
            let params = mixer.params();
            busy_graph(params);
            params.set(ParamId::DUB_FILTER_ROUTING, f32::from(step % 2));
            params.set(ParamId::FILTER_MODE, f32::from(step % 3));
            params.set(ParamId::FILTER_CUTOFF_HZ, 300.0 + 900.0 * f32::from(step));
            params.set_bool(ParamId::MIC_TALKOVER_ENABLED, step != 3);
            params.set_bool(ParamId::ECHO_PUNCH, step % 2 == 0);
            params.set_bool(ParamId::BAND_KILLS[0][0], step == 4);
        }
        for _ in 0..16 {
            let [off, stereo, multitrack] = mixers.each_mut().map(|(mixer, block)| {
                mixer.push_mic(&mic);
                render_finite(mixer, block);
                bits(&block[..])
            });
            assert!(off == stereo, "stereo changed the output in step {step}");
            assert!(
                off == multitrack,
                "multitrack changed the output in step {step}"
            );
        }
    }
}

#[test]
fn music_only_stem_never_hears_the_mic() {
    let mic = mic_tone();
    let mut mixers = [(); 2].map(|()| live_mixer(48_000));
    let mut captures = mixers.each_mut().map(|(mixer, _)| {
        mixer.set_dedicated_cue(true);
        busy_graph(mixer.params());
        mixer.begin_capture(true, 48_000)
    });
    mixers[1].0.params().set_bool(ParamId::MIC_ENABLED, false);
    // Routing per step, and whether the Mic is still open.
    for (routing, open) in [
        (0.0, true),
        (1.0, true),
        (0.0, true),
        (0.0, false),
        (1.0, false),
        (0.0, false),
    ] {
        for (mixer, block) in &mut mixers {
            mixer.params().set(ParamId::DUB_FILTER_ROUTING, routing);
            mixer.params().set_bool(ParamId::MIC_MUTE, !open);
            for _ in 0..24 {
                mixer.push_mic(&mic);
                render_finite(mixer, block);
            }
        }
    }
    let [with_mic, without] = captures.each_mut().map(|capture| capture.read());
    assert_eq!(with_mic.len(), 6 * 24 * BLOCK_FRAMES * 6);
    assert_eq!(with_mic.len(), without.len());
    let music = stem(&with_mic, 2);
    assert!(music.iter().any(|sample| sample.abs() > 0.01));
    assert!(bits(&music) == bits(&stem(&without, 2)), "the Mic leaked");
    assert!(
        stem(&with_mic, 0)
            .iter()
            .zip(stem(&without, 0))
            .any(|(a, b)| (a - b).abs() > 0.01),
        "the Mic must change the master"
    );
    assert!(stem(&with_mic, 4).iter().any(|sample| sample.abs() > 0.01));
    assert!(stem(&without, 4).iter().all(|&sample| sample == 0.0));
}

#[test]
fn music_only_stem_matches_the_master_while_the_mic_is_off() {
    let rate = 48_000;
    let mut mixer = LiveMixerProbe::new(rate);
    let params = mixer.params().clone();
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set(ParamId::ECHO_MODULATION, 0.0);
    params.set(ParamId::ECHO_SEND, 1.0);
    params.set(ParamId::REVERB_SEND, 1.0);
    params.set(ParamId::DECK_A_ECHO_SEND, 0.3);
    params.set(ParamId::DECK_A_REVERB_SEND, 0.3);
    let mut block = [0.0; BLOCK_FRAMES * BUS_CHANNELS];
    // Settle on silence, so both paths start with empty effects and still controls.
    for _ in 0..(rate as usize / 2).div_ceil(BLOCK_FRAMES) {
        mixer.render_block(&mut block);
    }
    let blocks = rate as usize / 2 / BLOCK_FRAMES;
    let mut capture = mixer.begin_capture(true, (blocks + 1) * BLOCK_FRAMES);
    let tone: Vec<f32> = (0..rate)
        .flat_map(|frame| {
            let t = frame as f32 / rate as f32;
            let sample = (std::f32::consts::TAU * 1_000.0 * t).sin() * 0.1;
            [sample, sample]
        })
        .collect();
    for deck in 0..2 {
        let track = Track::from_pcm_at("tone", rate, rate, 2, &tone).unwrap();
        mixer.load_track(deck, track);
    }
    for _ in 0..blocks {
        render_finite(&mut mixer, &mut block);
    }
    let recorded = capture.read();
    let (master, music) = (stem(&recorded, 0), stem(&recorded, 2));
    assert!(master.iter().any(|sample| sample.abs() > 0.05));
    // The stem ends before the DC blocker. Everything else after it does nothing here: Bus Glue
    // is off, the gain is 0 dB and the limiter is below its knee. So the blocker applied to the
    // stem gives the master, apart from the last bits of controls that are still gliding.
    let mut blocker = MasterDcBlocker::new(rate as f32);
    for (index, (out, stem)) in master
        .as_chunks::<2>()
        .0
        .iter()
        .zip(music.as_chunks::<2>().0)
        .enumerate()
    {
        let (left, right) = blocker.process(stem[0], stem[1]);
        assert!(
            (out[0] - left).abs() < 1.0e-4 && (out[1] - right).abs() < 1.0e-4,
            "frame {index}: master {out:?}, stem {left} {right}"
        );
    }
}

/// Prints a cost to read. It cannot fail:
/// `verify.ps1 -Measure -Package slktr -Filter measure_multitrack_cost`.
#[test]
#[ignore = "timing measurement"]
fn measure_multitrack_cost() {
    const BLOCKS: usize = 96;
    const ROUNDS: usize = 5;
    let mic = mic_tone();
    let names = ["off", "stereo", "multitrack"];
    let mut mixers = [(); 3].map(|()| live_mixer(48_000));
    for (mixer, _) in &mixers {
        busy_graph(mixer.params());
    }
    let ring = 2 * BLOCKS * BLOCK_FRAMES;
    let mut captures = [
        None,
        Some(mixers[1].0.begin_capture(false, ring)),
        Some(mixers[2].0.begin_capture(true, ring)),
    ];
    let mut times = [(); 3].map(|()| Vec::with_capacity(ROUNDS));
    for _ in 0..ROUNDS {
        for (mode, (mixer, block)) in mixers.iter_mut().enumerate() {
            let start = Instant::now();
            for _ in 0..BLOCKS {
                mixer.push_mic(&mic);
                mixer.render_block(block);
            }
            times[mode]
                .push(start.elapsed().as_secs_f64() * 1.0e9 / (BLOCKS * BLOCK_FRAMES) as f64);
            if let Some(capture) = &mut captures[mode] {
                capture.read();
            }
        }
    }
    for (name, mut rounds) in names.into_iter().zip(times) {
        rounds.sort_by(f64::total_cmp);
        let ns = rounds[ROUNDS / 2];
        println!(
            "capture {name}: {ns:.0} ns per frame, {:.2} % of real time at 48 kHz",
            ns * 48_000.0 / 1.0e9 * 100.0
        );
    }
}

/// Mixes at the speed of a real sound card: alone, and while a multitrack take goes to the drive and
/// another take is exported. SLKTR itself does not record during an export, so this is harder than
/// a real set. `scripts/verify.ps1 -Package slktr -Filter measure_mixing_next_to -Measure`
#[test]
#[ignore = "timing, run it with -Measure"]
fn measure_mixing_next_to_a_recording_and_an_export() {
    use slktr_core::recording::export::{
        ExportChoices, ExportControl, ExportRequest, Mp3Preset, export,
    };
    use slktr_core::recording::{ActiveTake, NewTake, TakeFormat};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    const SECONDS: u64 = 20;
    let dir = std::env::temp_dir().join(format!("slktr-mixing-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("out")).unwrap();
    let take = |channels: u16| {
        ActiveTake::create(NewTake {
            manifest_dir: dir.clone(),
            audio_dir: dir.clone(),
            format: TakeFormat {
                sample_rate: 48_000,
                channels,
            },
        })
        .unwrap()
    };
    let mut old = take(2);
    let mut noise = 0x2545_F491_u32;
    for _ in 0..600 {
        let second: Vec<f32> = (0..96_000)
            .map(|_| {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                (noise as f32 / u32::MAX as f32 - 0.5) * 0.5
            })
            .collect();
        old.write(&second).unwrap();
    }
    let (old, error) = old.finish();
    assert_eq!(error, None);

    let period = Duration::from_secs_f64(BLOCK_FRAMES as f64 / 48_000.0);
    let blocks = SECONDS as usize * 48_000 / BLOCK_FRAMES;
    for busy in [false, true] {
        let (mut mixer, mut block) = live_mixer(48_000);
        busy_graph(mixer.params());
        let mic = mic_tone();
        let done = AtomicBool::new(false);
        let control = ExportControl::gentle();
        let mut times = Vec::with_capacity(blocks);
        let mut capture = busy.then(|| mixer.begin_capture(true, 480_000));
        std::thread::scope(|scope| {
            let writer = capture.as_mut().map(|capture| {
                let (done, mut new) = (&done, take(6));
                scope.spawn(move || {
                    let mut frames = 0;
                    loop {
                        let last = done.load(Ordering::Acquire);
                        let samples = capture.read();
                        new.write(&samples).unwrap();
                        frames += samples.len() / 6;
                        new.checkpoint().unwrap();
                        if last {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                    assert_eq!(capture.counts(), (frames as u64, 0), "nothing is lost");
                    let (new, error) = new.finish();
                    assert_eq!((new.frames(), error), (frames as u64, None));
                    new.discard().unwrap();
                })
            });
            let exporter = busy.then(|| {
                let request = ExportRequest {
                    folder: dir.join("out"),
                    name: "long".into(),
                    choices: ExportChoices {
                        mp3: Some(Mp3Preset::V0),
                        ..ExportChoices::default()
                    },
                    encoder: Default::default(),
                    replace: true,
                };
                let (source, control, done) = (old.source(), &control, &done);
                // Again and again, so that an export runs the whole time.
                scope.spawn(move || {
                    let mut finished = 0;
                    while !done.load(Ordering::Acquire) {
                        match export(&source, &request, control) {
                            Ok(_) => finished += 1,
                            Err(error) => {
                                assert!(done.load(Ordering::Acquire), "{error:?}");
                            }
                        }
                    }
                    finished
                })
            });
            let started = Instant::now();
            for n in 0..blocks {
                let due = started + period * n as u32;
                while Instant::now() < due {
                    std::thread::sleep(Duration::from_micros(200));
                }
                mixer.push_mic(&mic);
                let start = Instant::now();
                mixer.render_block(&mut block);
                times.push(start.elapsed());
            }
            // No check before this: the other threads wait for it.
            done.store(true, Ordering::Release);
            control.cancel();
            if let Some(exporter) = exporter {
                println!("exports finished meanwhile: {}", exporter.join().unwrap());
            }
            if let Some(writer) = writer {
                writer.join().unwrap();
            }
        });
        let late = times.iter().filter(|time| **time > period).count();
        times.sort();
        let at = |part: f64| times[((blocks - 1) as f64 * part) as usize].as_secs_f64() * 1e3;
        println!(
            "{}: middle {:.3} ms, 99.9 % {:.3} ms, slowest {:.3} ms of {:.3} ms, {late} late of {blocks}",
            if busy {
                "recording and exporting"
            } else {
                "alone"
            },
            at(0.5),
            at(0.999),
            at(1.0),
            period.as_secs_f64() * 1e3,
        );
    }
    drop(old);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The live render loop must never take a blocking mutex: optional key-lock slots use
/// `try_lock`, the recorder uses lock-free rings, and the core DSP has no locks at all.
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
    let tap = include_str!("../src/audio/recorder.rs")
        .split_once("impl CaptureTap {")
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .expect("the recording tap moved; update this lock audit")
        .0;
    for source in [tap, include_str!("../src/audio/music_only.rs")] {
        assert!(!source.contains("lock()"), "recording must not take a lock");
    }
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
