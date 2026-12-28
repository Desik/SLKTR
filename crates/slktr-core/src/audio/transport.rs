//! Lock-free deck transport state shared between the audio thread and readers.
//!
//! The audio thread is the sole writer of [`AtomicDeckTransport`]; UI, MIDI feedback and
//! persistence read a consistent [`DeckTransportSnapshot`] without locks or allocations. The
//! beat-jump helpers keep the transport math pure so it can be shared by the engine and tests.

use crate::track_meta::TrackAnalysis;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicU32, AtomicU64, Ordering, fence};

/// One deck's transport state as published across threads.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeckTransportSnapshot {
    pub playhead_samples: u64,
    pub playback_rate: f32,
    /// `1` forward, `-1` reverse, `0` stopped/parked.
    pub direction: i8,
    pub is_playing: bool,
}

impl Default for DeckTransportSnapshot {
    fn default() -> Self {
        Self {
            playhead_samples: 0,
            playback_rate: 1.0,
            direction: 0,
            is_playing: false,
        }
    }
}

/// Lock-free transport cell. The audio thread is the only writer; any thread may read.
///
/// A sequence counter guards the fields, so a snapshot never mixes two stores.
pub struct AtomicDeckTransport {
    /// Even = stable snapshot; odd = write in progress.
    sequence: AtomicU64,
    playhead_samples: AtomicU64,
    playback_rate: AtomicU32,
    direction: AtomicI8,
    is_playing: AtomicBool,
}

impl Default for AtomicDeckTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl AtomicDeckTransport {
    pub fn new() -> Self {
        Self {
            sequence: AtomicU64::new(0),
            playhead_samples: AtomicU64::new(0),
            playback_rate: AtomicU32::new(1.0_f32.to_bits()),
            direction: AtomicI8::new(0),
            is_playing: AtomicBool::new(false),
        }
    }

    /// Publishes a snapshot. Non-finite rates fall back to `1.0` and direction is clamped to
    /// `-1..=1`. Wait-free and allocation-free. Call from one thread only.
    pub fn store(&self, snapshot: DeckTransportSnapshot) {
        let rate = if snapshot.playback_rate.is_finite() {
            snapshot.playback_rate
        } else {
            1.0
        };
        // `| 1` keeps the counter ending on an even value, so readers cannot wait forever.
        let writing = self.sequence.load(Ordering::Relaxed) | 1;
        self.sequence.store(writing, Ordering::Relaxed);
        fence(Ordering::Release);

        self.playback_rate.store(rate.to_bits(), Ordering::Relaxed);
        self.direction
            .store(snapshot.direction.clamp(-1, 1), Ordering::Relaxed);
        self.is_playing
            .store(snapshot.is_playing, Ordering::Relaxed);
        self.playhead_samples
            .store(snapshot.playhead_samples, Ordering::Relaxed);

        self.sequence
            .store(writing.wrapping_add(1), Ordering::Release);
    }

    /// Reads a tear-free transport snapshot without locking or allocating.
    ///
    /// Retries while a store is in progress. A store is only a few instructions long, so this
    /// normally succeeds first time. It yields if the writer was interrupted mid-store, so call
    /// it from UI, IPC and MIDI threads, not from the audio thread.
    pub fn snapshot(&self) -> DeckTransportSnapshot {
        let mut attempts = 0_u32;
        loop {
            let before = self.sequence.load(Ordering::Acquire);
            if before & 1 == 0 {
                let snapshot = DeckTransportSnapshot {
                    playhead_samples: self.playhead_samples.load(Ordering::Relaxed),
                    playback_rate: f32::from_bits(self.playback_rate.load(Ordering::Relaxed)),
                    direction: self.direction.load(Ordering::Relaxed),
                    is_playing: self.is_playing.load(Ordering::Relaxed),
                };
                fence(Ordering::Acquire);
                if self.sequence.load(Ordering::Relaxed) == before {
                    return snapshot;
                }
            }
            attempts = attempts.saturating_add(1);
            if attempts < 64 {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
    }

    pub fn playhead_samples(&self) -> u64 {
        self.playhead_samples.load(Ordering::Acquire)
    }

    pub fn playback_rate(&self) -> f32 {
        f32::from_bits(self.playback_rate.load(Ordering::Relaxed))
    }

    pub fn direction(&self) -> i8 {
        self.direction.load(Ordering::Relaxed)
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::Relaxed)
    }
}

/// Beat-jump sizes offered by the transport controls.
pub const BEAT_JUMP_STEPS: [i32; 6] = [-16, -8, -4, 4, 8, 16];

/// Target playhead for a beat jump of `beats` at `bpm`, clamped to `[0, track_len_samples]`.
///
/// Returns `None` for an empty track, a zero sample rate or an invalid/non-positive BPM.
pub fn beat_jump_target_samples(
    current_samples: u64,
    track_len_samples: u64,
    beats: i32,
    bpm: f64,
    sample_rate: u32,
) -> Option<u64> {
    if track_len_samples == 0 || sample_rate == 0 || !bpm.is_finite() || bpm <= 0.0 {
        return None;
    }
    let samples_per_beat = (f64::from(sample_rate) * 60.0) / bpm;
    let delta = (f64::from(beats) * samples_per_beat).round();
    let target = (current_samples as f64 + delta).clamp(0.0, track_len_samples as f64);
    Some(target as u64)
}

/// Beat jump using the analysis' effective BPM when available, else `fallback_bpm`. `sample_rate`
/// is the track's own, because the positions count its frames.
pub fn beat_jump_target_for_analysis(
    current_samples: u64,
    track_len_samples: u64,
    beats: i32,
    analysis: Option<&TrackAnalysis>,
    fallback_bpm: Option<f64>,
    sample_rate: u32,
) -> Option<u64> {
    let bpm = analysis
        .and_then(TrackAnalysis::effective_bpm)
        .or(fallback_bpm)?;
    beat_jump_target_samples(current_samples, track_len_samples, beats, bpm, sample_rate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::BpmMultiplier;

    #[test]
    fn atomic_transport_round_trips_and_sanitizes() {
        let transport = AtomicDeckTransport::new();
        assert_eq!(transport.snapshot(), DeckTransportSnapshot::default());
        assert_eq!(transport.playhead_samples(), 0);
        assert_eq!(transport.playback_rate(), 1.0);
        assert_eq!(transport.direction(), 0);
        assert!(!transport.is_playing());

        for direction in [-1_i8, 0, 1] {
            let snapshot = DeckTransportSnapshot {
                playhead_samples: 123_456,
                playback_rate: 1.08,
                direction,
                is_playing: direction != 0,
            };
            transport.store(snapshot);
            assert_eq!(transport.snapshot(), snapshot);
            let json = serde_json::to_string(&snapshot).unwrap();
            let decoded: DeckTransportSnapshot = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, snapshot);
        }
        assert_eq!(transport.playhead_samples(), 123_456);
        assert_eq!(transport.playback_rate(), 1.08);
        assert_eq!(transport.direction(), 1);
        assert!(transport.is_playing());

        transport.store(DeckTransportSnapshot {
            playhead_samples: 42,
            playback_rate: f32::NAN,
            direction: 9,
            is_playing: true,
        });
        assert_eq!(
            transport.snapshot(),
            DeckTransportSnapshot {
                playhead_samples: 42,
                playback_rate: 1.0,
                direction: 1,
                is_playing: true,
            }
        );
        transport.store(DeckTransportSnapshot {
            playhead_samples: 43,
            playback_rate: f32::INFINITY,
            direction: -7,
            is_playing: false,
        });
        assert_eq!(transport.playback_rate(), 1.0);
        assert_eq!(transport.direction(), -1);
        assert!(!transport.is_playing());
    }

    #[test]
    fn concurrent_snapshots_never_mix_two_stores() {
        let transport = AtomicDeckTransport::new();
        let stop = AtomicBool::new(false);
        // Every field is derived from the playhead, so a torn read breaks the relationship.
        let state = |n: u64| DeckTransportSnapshot {
            playhead_samples: n,
            playback_rate: (n % 4_096) as f32,
            direction: (n % 3) as i8 - 1,
            is_playing: n.is_multiple_of(2),
        };
        transport.store(state(0));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut n = 0;
                while !stop.load(Ordering::Relaxed) {
                    n += 1;
                    transport.store(state(n));
                }
            });
            let mut torn = None;
            for _ in 0..200_000 {
                let seen = transport.snapshot();
                if seen != state(seen.playhead_samples) {
                    torn = Some(seen);
                    break;
                }
            }
            stop.store(true, Ordering::Relaxed);
            assert_eq!(torn, None, "snapshot mixed two stores");
        });
    }

    #[test]
    fn beat_jump_targets_cover_steps_bpm_boundaries_and_invalid_inputs() {
        assert_eq!(BEAT_JUMP_STEPS, [-16, -8, -4, 4, 8, 16]);

        let start = 1_000_000_u64;
        let len = 2_000_000_u64;
        // 120 BPM at 48 kHz = 24_000 samples per beat.
        let expected_120 = [
            (-16, 616_000),
            (-8, 808_000),
            (-4, 904_000),
            (4, 1_096_000),
            (8, 1_192_000),
            (16, 1_384_000),
        ];
        for (beats, expected) in expected_120 {
            assert_eq!(
                beat_jump_target_samples(start, len, beats, 120.0, 48_000),
                Some(expected),
                "120 BPM beat jump {beats}"
            );
        }

        // 140 BPM at 48 kHz = 20_571.428571... samples per beat, rounded per jump.
        let expected_140 = [
            (-16, 670_857),
            (-8, 835_429),
            (-4, 917_714),
            (4, 1_082_286),
            (8, 1_164_571),
            (16, 1_329_143),
        ];
        for (beats, expected) in expected_140 {
            assert_eq!(
                beat_jump_target_samples(start, len, beats, 140.0, 48_000),
                Some(expected),
                "140 BPM beat jump {beats}"
            );
        }

        // Clamps to the track boundaries rather than wrapping or underflowing.
        assert_eq!(
            beat_jump_target_samples(1_000, 10_000, -4, 120.0, 48_000),
            Some(0)
        );
        assert_eq!(
            beat_jump_target_samples(9_500, 10_000, 4, 120.0, 48_000),
            Some(10_000)
        );
        assert_eq!(
            beat_jump_target_samples(0, 10_000, -16, 120.0, 48_000),
            Some(0)
        );
        assert_eq!(
            beat_jump_target_samples(10_000, 10_000, 16, 120.0, 48_000),
            Some(10_000)
        );

        // Missing BPM, zero-length tracks and zero sample rates are rejected.
        assert_eq!(beat_jump_target_samples(0, 0, 4, 120.0, 48_000), None);
        assert_eq!(beat_jump_target_samples(100, 10_000, 4, 120.0, 0), None);
        assert_eq!(beat_jump_target_samples(100, 10_000, 4, 0.0, 48_000), None);
        assert_eq!(
            beat_jump_target_samples(100, 10_000, 4, -120.0, 48_000),
            None
        );
        assert_eq!(
            beat_jump_target_samples(100, 10_000, 4, f64::NAN, 48_000),
            None
        );
        assert_eq!(
            beat_jump_target_samples(100, 10_000, 4, f64::INFINITY, 48_000),
            None
        );

        let mut analysis = TrackAnalysis::default();
        analysis.set_bpm(120.0, 1.0);
        assert_eq!(
            beat_jump_target_for_analysis(100_000, 500_000, 4, Some(&analysis), None, 48_000),
            Some(196_000)
        );
        analysis.bpm_multiplier = BpmMultiplier::Double;
        assert_eq!(
            beat_jump_target_for_analysis(100_000, 500_000, 4, Some(&analysis), Some(90.0), 48_000),
            Some(148_000)
        );

        // Four beats at 120 BPM are two seconds of a 44.1 kHz track too.
        assert_eq!(
            beat_jump_target_for_analysis(44_100, 500_000, 4, None, Some(120.0), 44_100),
            Some(132_300)
        );

        let empty = TrackAnalysis::default();
        assert_eq!(
            beat_jump_target_for_analysis(100_000, 500_000, 4, Some(&empty), Some(120.0), 48_000),
            Some(196_000)
        );
        assert_eq!(
            beat_jump_target_for_analysis(100_000, 500_000, 4, None, Some(120.0), 48_000),
            Some(196_000)
        );
        assert_eq!(
            beat_jump_target_for_analysis(100_000, 500_000, 4, Some(&empty), None, 48_000),
            None
        );
        assert_eq!(
            beat_jump_target_for_analysis(100_000, 0, 4, Some(&analysis), None, 48_000),
            None
        );
    }
}
