//! Performance dub filter routing and the band-pass filters used by the FX punch sends.
//!
//! The dub filter is a topology-preserving state-variable filter. Cutoff, resonance and mode are
//! smoothed per sample, and switching between low-pass, high-pass and band-pass crossfades the
//! three simultaneous outputs instead of resetting the filter state.

use super::biquad::{Biquad, Smoothed, coeff_for_seconds};
use super::svf::{StateVariableFilter, svf_g};

const FILTER_GLIDE_SECONDS: f32 = 0.004;
const MODE_GLIDE_SECONDS: f32 = 0.003;
const SEND_BYPASS_HZ: f32 = 19_000.0;
/// Glide of the punch band-pass cutoff, Q and bypass crossfade.
const SEND_GLIDE_SECONDS: f32 = 0.004;
/// Distance at which a smoother that nobody can hear counts as arrived.
const SETTLE_EPSILON: f32 = 1.0e-6;
/// How far a full-depth LFO moves the cutoff to each side.
const LFO_OCTAVES: f32 = 2.5;
/// Rounds off the SAW and SQR jumps so they do not click.
const LFO_SLEW_SECONDS: f32 = 0.002;
/// Input gain added at full drive.
const DRIVE_GAIN: f32 = 5.0;
/// Soft-knee headroom above unity for the driven signal, divided by `drive`. Zero drive is an
/// infinite headroom (no limiting); a drive of `0.1` and above holds the input under `2.0`.
const DRIVE_HEADROOM: f32 = 0.1;
/// Resonance at and below which the output is not attenuated.
const REFERENCE_Q: f32 = 0.7;
/// Gain trim is `(REFERENCE_Q / q) ^ RESONANCE_TRIM_POWER`: -8.6 dB at Q 12, +12.9 dB net peak.
const RESONANCE_TRIM_POWER: f32 = 0.35;
/// Resonance at which the output soft limit is fully in.
const LIMIT_FULL_Q: f32 = 4.0;
/// Musical LFO lengths in beats, slowest first, with their labels.
const LFO_DIVISIONS: [(f32, &str); 7] = [
    (4.0, "4B"),
    (2.0, "2B"),
    (1.0, "1B"),
    (0.5, "1/2B"),
    (0.25, "1/4B"),
    (0.125, "1/8B"),
    (0.0625, "1/16B"),
];

/// The division a synced LFO snaps to. `position` is the rate knob's travel, `0..1`.
fn lfo_division(position: f32) -> (f32, &'static str) {
    let last = LFO_DIVISIONS.len() - 1;
    LFO_DIVISIONS[(position.clamp(0.0, 1.0) * last as f32).round() as usize]
}

/// Label of the division at the rate knob's travel, such as `1/2B`.
pub fn lfo_division_label(position: f32) -> &'static str {
    lfo_division(position).1
}

/// LFO frequency in Hz when locked to `bpm`.
pub fn lfo_synced_hz(position: f32, bpm: f32) -> f32 {
    bpm.clamp(40.0, 240.0) / 60.0 / lfo_division(position).0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LfoWave {
    #[default]
    Sine,
    Triangle,
    Saw,
    Square,
}

impl LfoWave {
    pub fn from_choice(choice: usize) -> Self {
        match choice {
            1 => Self::Triangle,
            2 => Self::Saw,
            3 => Self::Square,
            _ => Self::Sine,
        }
    }
}

/// Phase accumulator for the dub filter sweep. One instance drives both routing paths, so
/// switching between MUSIC and MASTER does not jump the sweep.
pub struct FilterLfo {
    phase: f64,
    step: f64,
    wave: LfoWave,
    value: f32,
    slew: f32,
    sample_rate: f32,
}

impl FilterLfo {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            phase: 0.0,
            step: 0.0,
            wave: LfoWave::Sine,
            value: 0.0,
            slew: coeff_for_seconds(LFO_SLEW_SECONDS, sample_rate),
            sample_rate: sample_rate.max(1.0),
        }
    }

    pub fn set(&mut self, rate_hz: f32, wave: LfoWave) {
        self.step = f64::from(rate_hz.max(0.0) / self.sample_rate);
        self.wave = wave;
    }

    /// The next sweep value, `-1..=1`.
    #[inline]
    pub fn advance(&mut self) -> f32 {
        let phase = self.phase as f32;
        let target = match self.wave {
            LfoWave::Sine => (std::f32::consts::TAU * phase).sin(),
            LfoWave::Triangle => 4.0 * ((phase + 0.75).fract() - 0.5).abs() - 1.0,
            LfoWave::Saw => 2.0 * phase - 1.0,
            LfoWave::Square => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
        };
        self.phase = (self.phase + self.step).fract();
        self.value += (target - self.value) * self.slew;
        self.value
    }
}

/// Transparent up to `1.0`, then bends towards `1.0 + headroom`.
#[inline]
fn soft_knee(input: f32, headroom: f32) -> f32 {
    let size = input.abs();
    if size <= 1.0 {
        input
    } else {
        (1.0 + headroom * ((size - 1.0) / headroom).tanh()).copysign(input)
    }
}

/// Output gain trim and soft-limit amount for a resonance of `q`.
#[inline]
fn resonance_compensation(q: f32) -> (f32, f32) {
    let trim = if q > REFERENCE_Q {
        (REFERENCE_Q / q).powf(RESONANCE_TRIM_POWER)
    } else {
        1.0
    };
    let limit = ((q - REFERENCE_Q) / (LIMIT_FULL_Q - REFERENCE_Q)).clamp(0.0, 1.0);
    (trim, limit)
}

/// Warm `tanh` saturation that fades in with `drive`. Zero drive returns the input untouched.
#[inline]
fn saturate(input: f32, drive: f32) -> f32 {
    if drive <= 1.0e-5 {
        return input;
    }
    let gain = 1.0 + DRIVE_GAIN * drive;
    let shaped = (input * gain).tanh() / gain.sqrt();
    // The clean share is limited too, or a hot resonant peak would pass straight through it.
    let clean = soft_knee(input, DRIVE_HEADROOM / drive);
    clean + (shaped - clean) * drive
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterMode {
    Low = 0,
    High = 1,
    Band = 2,
}

impl FilterMode {
    pub fn from_choice(choice: usize) -> Self {
        match choice {
            1 => Self::High,
            2 => Self::Band,
            _ => Self::Low,
        }
    }
}

/// Stereo dub filter with a click-free bypass and mode crossfade.
pub struct DubFilter {
    left: StateVariableFilter,
    right: StateVariableFilter,
    log_cutoff: Smoothed,
    q: Smoothed,
    mode_weights: [Smoothed; 3],
    enabled: Smoothed,
    drive: Smoothed,
    depth: Smoothed,
    mix: Smoothed,
    sample_rate: f32,
    cached_log_cutoff: f32,
    cached_g: f32,
    cached_q: f32,
    cached_compensation: (f32, f32),
    bypassed: bool,
    /// Switched off with every smoother on its target, so `process` has nothing to tick.
    parked: bool,
}

impl DubFilter {
    pub fn new(sample_rate: f32) -> Self {
        let cutoff = 18_000.0f32;
        let log_cutoff = cutoff.ln();
        let glide = |value| Smoothed::seconds(value, FILTER_GLIDE_SECONDS, sample_rate);
        let mode = |value| Smoothed::seconds(value, MODE_GLIDE_SECONDS, sample_rate);
        Self {
            left: StateVariableFilter::default(),
            right: StateVariableFilter::default(),
            log_cutoff: glide(log_cutoff),
            q: glide(0.7),
            mode_weights: [mode(1.0), mode(0.0), mode(0.0)],
            enabled: glide(0.0),
            drive: glide(0.0),
            depth: glide(0.0),
            mix: glide(1.0),
            sample_rate,
            cached_log_cutoff: log_cutoff,
            cached_g: svf_g(sample_rate, cutoff),
            cached_q: 0.7,
            cached_compensation: resonance_compensation(0.7),
            bypassed: true,
            parked: false,
        }
    }

    fn smoothers(&mut self) -> [&mut Smoothed; 9] {
        let [low, high, band] = &mut self.mode_weights;
        [
            &mut self.log_cutoff,
            &mut self.q,
            low,
            high,
            band,
            &mut self.enabled,
            &mut self.drive,
            &mut self.depth,
            &mut self.mix,
        ]
    }

    /// Wakes a parked filter when a new target has to be glided to.
    fn unpark_if_retargeted(&mut self) {
        if self.parked {
            self.parked = self
                .smoothers()
                .iter()
                .all(|smoother| smoother.current() == smoother.target());
        }
    }

    /// Sets block-rate targets. The audio keeps gliding for a few milliseconds.
    pub fn set_targets(&mut self, cutoff_hz: f32, q: f32, mode: FilterMode, enabled: bool) {
        let cutoff = cutoff_hz.clamp(20.0, self.sample_rate * 0.49);
        self.log_cutoff.set(cutoff.ln());
        self.q.set(q.clamp(0.2, 12.0));
        for (index, weight) in self.mode_weights.iter_mut().enumerate() {
            weight.set(if index == mode as usize { 1.0 } else { 0.0 });
        }
        self.enabled.set(if enabled { 1.0 } else { 0.0 });
        self.unpark_if_retargeted();
    }

    /// Sets the drive, LFO depth and wet/dry targets, each `0..=1`. A filter that never gets
    /// this call stays clean, static and fully wet.
    pub fn set_dub_targets(&mut self, drive: f32, depth: f32, mix: f32) {
        self.drive.set(drive.clamp(0.0, 1.0));
        self.depth.set(depth.clamp(0.0, 1.0));
        self.mix.set(mix.clamp(0.0, 1.0));
        self.unpark_if_retargeted();
    }

    /// Clears stale integrator energy when this routing path is settled at zero weight.
    #[inline]
    pub fn reset_if_active(&mut self) {
        if !self.bypassed {
            self.left.reset();
            self.right.reset();
            self.bypassed = true;
        }
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        self.process_swept(input, 0.0)
    }

    /// [`Self::process`] with the cutoff swept by `lfo` (`-1..=1`, from [`FilterLfo`]).
    #[inline]
    pub fn process_swept(&mut self, input: [f32; 2], lfo: f32) -> [f32; 2] {
        if self.parked {
            return input;
        }
        let log_cutoff = self.log_cutoff.next();
        let q = self.q.next();
        let low = self.mode_weights[0].next();
        let high = self.mode_weights[1].next();
        let band = self.mode_weights[2].next();
        let enabled = self.enabled.next();
        let drive = self.drive.next();
        let depth = self.depth.next();
        let mix = self.mix.next();

        if enabled <= 1.0e-5 {
            self.reset_if_active();
            // Keep gliding until everything has arrived, so re-enabling starts where an
            // always-ticking filter would. The enable fade only arrives while switching off.
            let settled = self
                .smoothers()
                .into_iter()
                .all(|smoother| smoother.settle_within(SETTLE_EPSILON));
            self.parked = settled;
            return input;
        }
        self.bypassed = false;

        let g = if depth > 1.0e-5 {
            let octaves = lfo * depth * LFO_OCTAVES;
            let ceiling = (self.sample_rate * 0.49).min(20_000.0);
            let hz = (log_cutoff + octaves * std::f32::consts::LN_2).exp();
            svf_g(self.sample_rate, hz.clamp(20.0, ceiling))
        } else {
            if (log_cutoff - self.cached_log_cutoff).abs() > 1.0e-4 {
                self.cached_log_cutoff = log_cutoff;
                self.cached_g = svf_g(self.sample_rate, log_cutoff.exp());
            }
            self.cached_g
        };
        let k = 1.0 / q;

        // One NaN or infinite sample would otherwise stay in the integrators for good.
        let input = input.map(|sample| if sample.is_finite() { sample } else { 0.0 });
        let (low_l, high_l, band_l) = self.left.process(saturate(input[0], drive), g, k);
        let (low_r, high_r, band_r) = self.right.process(saturate(input[1], drive), g, k);

        let mut filtered_l = low_l * low + high_l * high + band_l * band;
        let mut filtered_r = low_r * low + high_r * high + band_r * band;
        if !(filtered_l.is_finite()
            && filtered_r.is_finite()
            && self.left.energy().is_finite()
            && self.right.energy().is_finite())
        {
            self.left.reset();
            self.right.reset();
            filtered_l = 0.0;
            filtered_r = 0.0;
        }

        if (q - self.cached_q).abs() > 1.0e-4 {
            self.cached_q = q;
            self.cached_compensation = resonance_compensation(q);
        }
        let (trim, limit) = self.cached_compensation;
        let [filtered_l, filtered_r] = [filtered_l, filtered_r].map(|sample| {
            let trimmed = sample * trim;
            trimmed + (soft_knee(trimmed, 1.0) - trimmed) * limit
        });

        // The wet/dry mix and the power fade both blend back to the clean input.
        let wet = enabled * mix;
        [
            input[0] + (filtered_l - input[0]) * wet,
            input[1] + (filtered_r - input[1]) * wet,
        ]
    }
}

/// Band-pass used on the punch send inputs. `19 kHz` and above means wide open.
///
/// Cutoff and Q glide, and opening or closing the filter crossfades, so live sweeps do not click.
/// Settings made before the first sample apply at once.
pub struct SendBandpass {
    left: Biquad,
    right: Biquad,
    hz: f32,
    q: f32,
    log_hz: Smoothed,
    glided_q: Smoothed,
    /// Share of the filtered signal: `0` is wide open.
    wet: Smoothed,
    sample_rate: f32,
    started: bool,
}

impl SendBandpass {
    pub fn new(sample_rate: f32) -> Self {
        let glide = |value| Smoothed::seconds(value, SEND_GLIDE_SECONDS, sample_rate);
        Self {
            left: Biquad::identity(),
            right: Biquad::identity(),
            hz: SEND_BYPASS_HZ,
            q: 0.707,
            log_hz: glide(SEND_BYPASS_HZ.ln()),
            glided_q: glide(0.707),
            wet: glide(0.0),
            sample_rate,
            started: false,
        }
    }

    pub fn set(&mut self, hz: f32, q: f32) {
        let hz = hz.clamp(20.0, self.sample_rate * 0.49);
        let q = q.clamp(0.2, 12.0);
        if (hz - self.hz).abs() < 0.01 && (q - self.q).abs() < 0.0001 {
            return;
        }
        self.hz = hz;
        self.q = q;
        if hz >= SEND_BYPASS_HZ {
            // The last band-pass stays in place while it fades out.
            self.wet.set(0.0);
        } else {
            self.wet.set(1.0);
            self.log_hz.set(hz.ln());
            self.glided_q.set(q);
            // Nothing of the old band is audible, so there is nothing to glide from.
            if !self.started || self.wet.current() == 0.0 {
                self.log_hz.snap(hz.ln());
                self.glided_q.snap(q);
                self.redesign(hz, q);
            }
        }
        if !self.started {
            self.wet.snap(self.wet.target());
        }
    }

    fn redesign(&mut self, hz: f32, q: f32) {
        self.left.set_bandpass(self.sample_rate, hz, q);
        self.right.set_bandpass(self.sample_rate, hz, q);
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        self.started = true;
        if self.wet.current() == 0.0 && self.wet.target() == 0.0 {
            return input;
        }

        // Coefficients are only redesigned while the cutoff or Q is still moving.
        if self.log_hz.current() != self.log_hz.target()
            || self.glided_q.current() != self.glided_q.target()
        {
            self.log_hz.next();
            self.glided_q.next();
            let hz = if self.log_hz.settle_within(1.0e-4) {
                self.log_hz.target().exp()
            } else {
                self.log_hz.current().exp()
            };
            self.glided_q.settle_within(1.0e-4);
            self.redesign(hz, self.glided_q.current());
        }

        let filtered = [self.left.process(input[0]), self.right.process(input[1])];
        if self.wet.current() == 1.0 && self.wet.target() == 1.0 {
            return filtered;
        }
        self.wet.next();
        self.wet.settle_within(1.0e-4);
        let wet = self.wet.current();
        if wet == 0.0 {
            self.left.reset();
            self.right.reset();
        }
        [
            input[0] + (filtered[0] - input[0]) * wet,
            input[1] + (filtered[1] - input[1]) * wet,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn dub_filter_modes_drive_lfo_and_mix() {
        {
            // Dub filter modes crossfade without a jump.
            let mut filter = DubFilter::new(48_000.0);
            filter.set_targets(900.0, 1.2, FilterMode::Low, true);
            let mut previous = 0.0f32;
            for index in 0..4_800 {
                let x = (TAU * 440.0 * index as f32 / 48_000.0).sin() * 0.5;
                previous = filter.process([x, x])[0];
            }
            filter.set_targets(900.0, 1.2, FilterMode::High, true);
            let mut peak_step = 0.0f32;
            for index in 4_800..9_600 {
                let x = (TAU * 440.0 * index as f32 / 48_000.0).sin() * 0.5;
                let output = filter.process([x, x]);
                peak_step = peak_step.max((output[0] - previous).abs());
                previous = output[0];
            }
            assert!(peak_step < 0.2, "mode switch stepped by {peak_step}");
        }
        {
            // Dub filter drive saturates and zero drive is exact.
            assert_eq!(saturate(0.73, 0.0), 0.73);
            assert!((saturate(0.5, 1.0e-4) - 0.5).abs() < 1.0e-3);
            let clean = swept_tone(100.0, 0.0, 0.0, 1.0, LfoWave::Sine);
            let driven = swept_tone(100.0, 1.0, 0.0, 1.0, LfoWave::Sine);
            let crest = |x: &[f32]| x.iter().fold(0.0f32, |p, s| p.max(s.abs())) / rms(x);
            assert!(
                crest(&driven[24_000..]) < crest(&clean[24_000..]) - 0.1,
                "full drive should flatten the peaks"
            );
        }
        {
            // Dub filter lfo sweeps the cutoff for every wave.
            for wave in [
                LfoWave::Sine,
                LfoWave::Triangle,
                LfoWave::Saw,
                LfoWave::Square,
            ] {
                let output = swept_tone(3_000.0, 0.0, 1.0, 1.0, wave);
                let levels: Vec<f32> = output[24_000..].chunks(1_200).map(rms).collect();
                let low = levels.iter().copied().fold(f32::MAX, f32::min);
                let high = levels.iter().copied().fold(0.0, f32::max);
                assert!(high > low * 8.0, "{wave:?} did not sweep: {low}..{high}");
            }
        }
        {
            // Dub filter mix crossfades between dry and filtered.
            let wet = swept_tone(3_000.0, 0.0, 0.0, 1.0, LfoWave::Sine);
            let half = swept_tone(3_000.0, 0.0, 0.0, 0.5, LfoWave::Sine);
            let dry = swept_tone(3_000.0, 0.0, 0.0, 0.0, LfoWave::Sine);
            for index in 24_000..48_000 {
                let x = (TAU * 3_000.0 * index as f32 / 48_000.0).sin() * 0.8;
                assert!((dry[index] - x).abs() < 1.0e-4);
                assert!((half[index] - (x + wet[index]) * 0.5).abs() < 1.0e-4);
            }
        }
        {
            // Send bandpass is wide open at the default.
            let mut filter = SendBandpass::new(48_000.0);
            for index in 0..128 {
                let x = index as f32 / 128.0;
                assert_eq!(filter.process([x, x]), [x, x]);
            }
            filter.set(1_000.0, 1.0);
            assert!(filter.process([0.5, 0.5])[0].is_finite());
        }
    }

    #[test]
    fn dub_filter_is_stable_and_matches_across_rates() {
        {
            // Dub filter bandpass center and stability.
            let mut filter = DubFilter::new(48_000.0);
            filter.set_targets(1_000.0, 2.0, FilterMode::Band, true);
            let mut energy = 0.0f32;
            for index in 0..48_000 {
                let x = (TAU * 1_000.0 * index as f32 / 48_000.0).sin() * 0.5;
                let output = filter.process([x, x]);
                if index > 9_600 {
                    energy += output[0] * output[0];
                }
            }
            let center_rms = (energy / (48_000.0 - 9_600.0)).sqrt();
            assert!(
                center_rms > 0.1,
                "band-pass output RMS was only {center_rms}"
            );

            let mut filter = DubFilter::new(48_000.0);
            filter.set_targets(120.0, 8.0, FilterMode::Band, true);
            let mut output = Vec::new();
            for index in 0..48_000 {
                let x = (TAU * 1_000.0 * index as f32 / 48_000.0).sin() * 0.5;
                output.push(filter.process([x, x])[0]);
            }
            assert!(
                output.iter().all(|sample| sample.is_finite()),
                "low-passed resonant band output must stay finite"
            );
            assert!(
                rms(&output[24_000..]) > 0.001,
                "band-pass at 120 Hz with Q 8 should pass some signal"
            );
        }
        {
            // Dub filter cutoff and stability match across rates.
            let gain_44 = dub_lowpass_gain(44_100.0, 1_000.0);
            let gain_48 = dub_lowpass_gain(48_000.0, 1_000.0);
            let target = std::f32::consts::FRAC_1_SQRT_2;
            assert!(
                (gain_44 - target).abs() < 0.03 && (gain_48 - target).abs() < 0.03,
                "cutoff gain should be -3 dB: 44.1k={gain_44}, 48k={gain_48}"
            );
            let relative = (gain_44 - gain_48).abs() / gain_48;
            assert!(
                relative < 0.02,
                "-3 dB point differed by {:.2}% between rates: 44.1k={gain_44}, 48k={gain_48}",
                relative * 100.0
            );

            let mut filter = DubFilter::new(44_100.0);
            filter.set_targets(20_000.0, 8.0, FilterMode::Low, true);
            for index in 0..4_410 {
                let x = (TAU * 1_000.0 * index as f32 / 44_100.0).sin() * 0.8;
                let output = filter.process([x, x]);
                assert!(
                    output[0].is_finite() && output[1].is_finite(),
                    "20 kHz cutoff at 44.1 kHz must stay finite"
                );
                assert!(
                    output[0].abs() < 20.0 && output[1].abs() < 20.0,
                    "20 kHz cutoff at 44.1 kHz ran away: {output:?}"
                );
            }
        }
    }

    /// Steady-state peak of a tone through the dub filter, after it settles.
    fn settled_peak(q: f32, cutoff: f32, mode: FilterMode, freq: f32, amp: f32) -> f32 {
        let mut filter = DubFilter::new(48_000.0);
        filter.set_targets(cutoff, q, mode, true);
        let mut peak = 0.0f32;
        for index in 0..48_000 {
            let x = (TAU * freq * index as f32 / 48_000.0).sin() * amp;
            let y = filter.process([x, x])[0];
            if index >= 24_000 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn dub_filter_resonance_keeps_headroom() {
        let db = |gain: f32| 20.0 * gain.log10();
        // The reference resonance keeps a unity passband, also for a hot mix.
        for amp in [0.1f32, 1.2] {
            let gain = settled_peak(0.7, 4_000.0, FilterMode::Low, 100.0, amp) / amp;
            assert!(db(gain).abs() < 0.1, "Q 0.7 passband was {} dB", db(gain));
        }
        for q in [10.0f32, 12.0] {
            for mode in [FilterMode::Low, FilterMode::High, FilterMode::Band] {
                // Small signal: the linear resonant peak.
                let small = db(settled_peak(q, 1_000.0, mode, 1_000.0, 0.05) / 0.05);
                assert!((9.0..13.5).contains(&small), "Q {q} {mode:?}: {small} dB");
                // Full scale: the soft limit holds the peak at +6 dB.
                let loud = db(settled_peak(q, 1_000.0, mode, 1_000.0, 1.0));
                assert!((3.0..=6.03).contains(&loud), "Q {q} {mode:?}: {loud} dB");
            }
            let passband = db(settled_peak(q, 4_000.0, FilterMode::Low, 100.0, 0.5) / 0.5);
            assert!(passband > -9.0, "Q {q} crushed the passband: {passband} dB");
        }
    }

    #[test]
    fn dub_filter_drive_is_bounded_and_continuous() {
        assert_eq!(saturate(12.0, 0.0), 12.0);
        for input in [0.8f32, 3.0, 12.0] {
            assert!((saturate(input, 2.0e-5) - input).abs() < input * 0.01);
        }
        let mut previous = saturate(12.0, 0.0);
        for step in 1..=10_000 {
            let drive = step as f32 / 10_000.0;
            let output = saturate(12.0, drive);
            assert!((previous - output).abs() < 0.05, "jump at drive {drive}");
            previous = output;
            if drive >= 0.1 {
                assert!(output <= 2.0 && saturate(-12.0, drive) >= -2.0);
            }
        }
    }

    #[test]
    fn dub_filter_resonant_sweeps_and_mode_switches_do_not_click() {
        let mut filter = DubFilter::new(48_000.0);
        filter.set_targets(200.0, 12.0, FilterMode::Low, true);
        let mut previous = 0.0f32;
        for index in 0..48_000usize {
            if index % 256 == 0 {
                let block = index / 256;
                let cutoff = 200.0 * 2.0f32.powf(block as f32 / 40.0);
                let q = if block % 40 < 20 { 12.0 } else { 0.7 };
                let mode = FilterMode::from_choice(block / 16 % 3);
                filter.set_targets(cutoff, q, mode, true);
            }
            let x = (TAU * 440.0 * index as f32 / 48_000.0).sin() * 0.5;
            let output = filter.process([x, x])[0];
            assert!(output.abs() <= 2.0, "sweep peaked at {output}");
            assert!(
                (output - previous).abs() < 0.35,
                "sweep stepped from {previous} to {output} at {index}"
            );
            previous = output;
        }
    }

    #[test]
    fn send_bandpass_cutoff_and_q_jumps_do_not_click() {
        let tone = |index: usize| {
            let x = (TAU * 440.0 * index as f32 / 48_000.0).sin() * 0.5;
            [x, x]
        };
        // Open, narrow on the tone, far above it, wide, open again and straight back.
        let jumps = [
            (20_000.0, 0.707),
            (440.0, 12.0),
            (8_000.0, 12.0),
            (120.0, 0.2),
            (440.0, 8.0),
            (20_000.0, 8.0),
            (2_000.0, 2.0),
        ];
        let mut filter = SendBandpass::new(48_000.0);
        let mut previous = 0.0f32;
        for index in 0..48_000usize {
            if index % 4_800 == 0 {
                let (hz, q) = jumps[index / 4_800 % jumps.len()];
                filter.set(hz, q);
            }
            let output = filter.process(tone(index))[0];
            assert!(
                (output - previous).abs() < 0.06,
                "stepped from {previous} to {output} at {index}"
            );
            previous = output;
        }

        // Once settled, a glided filter matches one that started on the same settings.
        let mut glided = SendBandpass::new(48_000.0);
        glided.set(200.0, 1.0);
        let _ = glided.process([0.0, 0.0]);
        glided.set(1_000.0, 2.0);
        let mut fresh = SendBandpass::new(48_000.0);
        fresh.set(1_000.0, 2.0);
        for index in 0..48_000 {
            let (moved, direct) = (glided.process(tone(index)), fresh.process(tone(index)));
            if index >= 24_000 {
                assert!((moved[0] - direct[0]).abs() < 1.0e-4, "at {index}");
            }
        }

        // Closing fades out and then passes the input through untouched.
        glided.set(20_000.0, 2.0);
        for index in 0..4_800 {
            let _ = glided.process(tone(index));
        }
        assert_eq!(glided.process([0.25, -0.5]), [0.25, -0.5]);
    }

    #[test]
    fn bypassed_dub_filter_parks_and_reenables_without_a_click() {
        let tone = |index: usize| {
            let x = (TAU * 440.0 * index as f32 / 48_000.0).sin() * 0.5;
            [x, x]
        };
        let mut filter = DubFilter::new(48_000.0);
        filter.set_targets(900.0, 4.0, FilterMode::Low, true);
        for index in 0..4_800 {
            let _ = filter.process(tone(index));
        }
        filter.set_targets(900.0, 4.0, FilterMode::Low, false);
        for index in 0..9_600 {
            let _ = filter.process(tone(index));
        }
        assert!(filter.parked);
        assert_eq!(filter.process([0.25, -0.5]), [0.25, -0.5]);
        // Unchanged block targets keep it parked; a new one glides before it parks again.
        filter.set_targets(900.0, 4.0, FilterMode::Low, false);
        assert!(filter.parked);
        filter.set_targets(3_000.0, 1.0, FilterMode::High, false);
        assert!(!filter.parked);
        for index in 0..9_600 {
            assert_eq!(filter.process(tone(index)), tone(index));
        }
        assert!(filter.parked);
        assert_eq!(filter.log_cutoff.current(), 3_000.0f32.ln());

        filter.set_targets(3_000.0, 1.0, FilterMode::High, true);
        let mut previous = tone(0)[0];
        for index in 1..4_800 {
            let output = filter.process(tone(index))[0];
            assert!(
                (output - previous).abs() < 0.06,
                "stepped from {previous} to {output} at {index}"
            );
            previous = output;
        }
    }

    /// Runs a tone through a low-pass and returns the left output.
    fn swept_tone(freq: f32, drive: f32, depth: f32, mix: f32, wave: LfoWave) -> Vec<f32> {
        let mut filter = DubFilter::new(48_000.0);
        filter.set_targets(1_000.0, 0.707, FilterMode::Low, true);
        filter.set_dub_targets(drive, depth, mix);
        let mut lfo = FilterLfo::new(48_000.0);
        lfo.set(2.0, wave);
        (0..48_000)
            .map(|index| {
                let x = (TAU * freq * index as f32 / 48_000.0).sin() * 0.8;
                let y = filter.process_swept([x, x], lfo.advance());
                assert!(y[0].is_finite() && y[1].is_finite());
                y[0]
            })
            .collect()
    }

    fn dub_lowpass_gain(sample_rate: f32, freq: f32) -> f32 {
        let mut filter = DubFilter::new(sample_rate);
        filter.set_targets(
            1_000.0,
            std::f32::consts::FRAC_1_SQRT_2,
            FilterMode::Low,
            true,
        );
        let settle = (sample_rate * 0.1) as usize;
        for _ in 0..settle {
            let _ = filter.process([0.0, 0.0]);
        }
        let frames = (sample_rate * 0.1) as usize;
        let amp = 0.5f32;
        let mut energy = 0.0f32;
        for index in 0..frames {
            let x = (TAU * freq * index as f32 / sample_rate).sin() * amp;
            let y = filter.process([x, x])[0];
            if index >= frames / 2 {
                energy += y * y;
            }
        }
        let rms = (energy / (frames / 2) as f32).sqrt();
        rms / (amp / std::f32::consts::SQRT_2)
    }
}
