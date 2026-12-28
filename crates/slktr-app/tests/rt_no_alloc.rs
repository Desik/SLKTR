//! Phase 1 real-time audio contract & multi-channel routing integration tests.
//!
//! Exercises the pure-Rust audio-thread data paths (`OutputMatrix`, `CueReceiver`, and SPSC
//! `rtrb` rings) across wrap, underrun, overrun, non-finite inputs, and > 4,096-frame blocks
//! under `#![forbid(unsafe_code)]`.
#![forbid(unsafe_code)]

use rtrb::RingBuffer;
use slktr_core::audio::graph::{CueReceiver, cue_ring};
use slktr_core::audio::output_matrix::{BUS_CHANNELS, output_matrix};
use slktr_core::audio::routing::{
    AudioRoutingConfig, ChannelPair, DeviceRef, OutputAssignment, OutputPlan,
};
use slktr_core::audio::track::ENGINE_RATES;
use slktr_core::preset::{AppSettings, PhonesOutput};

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
