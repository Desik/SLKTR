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
use slktr_core::params::{IsolatorMode, ParamId};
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
