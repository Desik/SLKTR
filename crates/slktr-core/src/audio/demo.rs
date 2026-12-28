//! A small, royalty-free demo loop generated at startup so the instrument is playable before
//! the user loads a track.

use super::track::{ENGINE_RATE, Track};
use std::f32::consts::TAU;

const BPM: f32 = 140.0;
const BARS: usize = 8;

struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(seed)
    }

    fn noise(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

fn note(name: &str) -> f32 {
    // Equal-tempered frequencies for the handful of notes the demo uses.
    match name {
        "G1" => 49.00,
        "A1" => 55.00,
        "C2" => 65.41,
        "D2" => 73.42,
        "E2" => 82.41,
        "G2" => 98.00,
        "A2" => 110.00,
        "C3" => 130.81,
        "A3" => 220.00,
        "C4" => 261.63,
        "E4" => 329.63,
        "G4" => 392.00,
        _ => 440.0,
    }
}

fn add(
    buffer: &mut [f32],
    sample_rate: f32,
    start: f32,
    duration: f32,
    gain: f32,
    pan: f32,
    mut voice: impl FnMut(f32) -> f32,
) {
    let start_frame = (start * sample_rate).max(0.0) as usize;
    let length = (duration * sample_rate) as usize;
    let left_gain = gain * (1.0 - pan).clamp(0.0, 1.0);
    let right_gain = gain * (1.0 + pan).clamp(0.0, 1.0);
    for i in 0..length {
        let frame = start_frame + i;
        let offset = frame * 2;
        if offset + 1 >= buffer.len() {
            break;
        }
        let t = i as f32 / sample_rate;
        let value = voice(t);
        buffer[offset] += value * left_gain;
        buffer[offset + 1] += value * right_gain;
    }
}

pub fn make() -> Result<Track, String> {
    make_at(ENGINE_RATE)
}

/// Builds the demo loop for an engine at `engine_rate`. Music, tempo and length in seconds are
/// the same at every supported rate.
pub fn make_at(engine_rate: u32) -> Result<Track, String> {
    let sample_rate = engine_rate as f32;
    let beat = 60.0 / BPM;
    let bar = beat * 4.0;
    let duration = bar * BARS as f32;
    let frames = (duration * sample_rate) as usize;
    let mut buffer = vec![0.0f32; frames * 2];

    for bar_index in 0..BARS {
        let bar_start = bar_index as f32 * bar;
        let final_bar = bar_index + 1 == BARS;

        // Steppers kick: four on the floor, with a short pitch drop.
        for beat_index in 0..4 {
            let start = bar_start + beat_index as f32 * beat;
            let skipped = final_bar && beat_index == 3;
            if !skipped {
                add(&mut buffer, sample_rate, start, 0.42, 0.72, 0.0, |t| {
                    let pitch = 48.0 + 70.0 * (-t * 45.0).exp();
                    let env = (-t * 9.0).exp();
                    (TAU * pitch * t).sin() * env
                });
            }
        }

        // One-drop snare on two and four, plus a ghost hit in the last bar.
        for beat_index in [1usize, 3] {
            let start = bar_start + beat_index as f32 * beat;
            let mut noise = Rng::new(0xA11CE + (bar_index * 17 + beat_index) as u32);
            add(
                &mut buffer,
                sample_rate,
                start,
                0.28,
                0.34,
                0.04,
                move |t| {
                    let env = (-t * 22.0).exp();
                    let body = (TAU * 185.0 * t).sin() * 0.45;
                    (noise.noise() * 0.65 + body) * env
                },
            );
        }

        // Offbeat skank: a short A-minor stab.
        for beat_index in [0usize, 1, 2, 3] {
            let start = bar_start + (beat_index as f32 + 0.5) * beat;
            add(&mut buffer, sample_rate, start, 0.16, 0.16, 0.28, |t| {
                let env = (-t * 18.0).exp() * (1.0 - (-t * 600.0).exp());
                let chord = [(note("A3"), 1.0), (note("C4"), 0.8), (note("E4"), 0.6)];
                chord
                    .iter()
                    .map(|&(freq, gain)| (TAU * freq * t).sin() * gain)
                    .sum::<f32>()
                    * env
            });
        }

        // Hats on every eighth, with a little swing on the offbeat.
        for eighth in 0..8 {
            let swing = if eighth % 2 == 1 { beat * 0.035 } else { 0.0 };
            let start = bar_start + eighth as f32 * beat * 0.5 + swing;
            let pan = if eighth % 2 == 0 { -0.22 } else { 0.22 };
            let mut noise = Rng::new(0xBEEF + (bar_index * 31 + eighth) as u32);
            add(&mut buffer, sample_rate, start, 0.07, 0.10, pan, move |t| {
                let env = (-t * 70.0).exp();
                let high = noise.noise() - noise.noise() * 0.5;
                high * env
            });
        }

        // Bass: a sparse A-minor dub line. The last bar leaves space for a dub throw.
        let line: &[(&str, f32, f32)] = match bar_index % 4 {
            0 => &[
                ("A1", 0.0, 0.9),
                ("A1", 1.5, 0.45),
                ("C2", 2.0, 0.7),
                ("G1", 3.0, 0.8),
            ],
            1 => &[
                ("A1", 0.0, 0.7),
                ("A1", 1.5, 0.4),
                ("D2", 2.5, 0.5),
                ("C2", 3.25, 0.5),
            ],
            2 => &[
                ("A1", 0.0, 0.9),
                ("G1", 1.5, 0.5),
                ("A1", 2.0, 0.5),
                ("E2", 3.0, 0.7),
            ],
            _ => &[
                ("A1", 0.0, 0.8),
                ("C2", 1.5, 0.5),
                ("D2", 2.0, 0.4),
                ("E2", 2.75, 0.6),
            ],
        };
        for &(name, offset, length) in line {
            if final_bar && offset >= 2.0 {
                continue;
            }
            let freq = note(name);
            let start = bar_start + offset * beat;
            let note_length = length * beat;
            add(
                &mut buffer,
                sample_rate,
                start,
                note_length,
                0.42,
                0.0,
                move |t| {
                    let env = (-t * 2.4).exp() * (1.0 - (-t * 900.0).exp());
                    let fundamental = (TAU * freq * t).sin();
                    let harmonic = (TAU * freq * 2.0 * t).sin() * 0.15;
                    (fundamental + harmonic).tanh() * env
                },
            );
        }
    }

    // Gentle edge fades so looping the demo does not click.
    let fade = (0.008 * sample_rate) as usize;
    for i in 0..fade {
        let gain = i as f32 / fade as f32;
        buffer[i * 2] *= gain;
        buffer[i * 2 + 1] *= gain;
        let end = frames - 1 - i;
        buffer[end * 2] *= gain;
        buffer[end * 2 + 1] *= gain;
    }

    let peak = buffer
        .iter()
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    if peak > 0.0 {
        let scale = 0.72 / peak;
        for sample in &mut buffer {
            *sample *= scale;
        }
    }

    Track::from_pcm_at("SLKTR demo riddim", engine_rate, engine_rate, 2, &buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_length_in_seconds_is_the_same_at_both_rates() {
        let cd = make_at(44_100).unwrap();
        let full = make_at(48_000).unwrap();
        assert_eq!(cd.sample_rate(), 44_100);
        assert_eq!(full.sample_rate(), 48_000);
        let expected = 60.0 / f64::from(BPM) * 4.0 * BARS as f64;
        assert!(
            (cd.duration() - expected).abs() < 0.001,
            "{}",
            cd.duration()
        );
        assert!(
            (full.duration() - expected).abs() < 0.001,
            "{}",
            full.duration()
        );
        assert!((cd.duration() - full.duration()).abs() < 0.001);
    }
}
