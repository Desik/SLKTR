//! Offline DSP test bench (Phase 4: Dub Filter, Dub Siren and Mic Voice FX enforced).
//!
//! This harness drives the pure-Rust core DSP blocks (isolator band splits, mic strip, dub siren,
//! dub filter, sound-system FX rack, master DC blocker, master inserts and 0-latency limiter)
//! with deterministic synthetic signals at 48 kHz and 44.1 kHz. Phase 1 adds strict assertions
//! for the -1.0 dBFS master ceiling, DC rejection, sub-threshold transparency and 0-frame
//! impulse alignment while keeping hard safety invariants and bit-exact repeatability. Phase 2
//! adds the 8 ms raised-cosine Aux Punch envelope, the post-gate Mic punch tap and a click-free
//! Aux Punch toggle assertion. Phase 3 adds click-free `CLEAN` Tape Echo time/sync jumps,
//! 100%/105% feedback stability, the Reverb wet-return high-pass and Room washout DC checks. Phase 4 adds the
//! Dub Filter cutoff-jump and high-Q headroom limits, Dub Siren live waveform switches and
//! loudness calibration, and the Mic `PITCH` / `VOICE` effects.
//!
//! Each scenario prints its metrics and, when `SLKTR_DSP_BENCH_OUT` is set to a file path, the
//! same summary is written to that file. Later phases will turn the remaining `// PHASE N
//! TARGET:` notes into strict assertions.

#![forbid(unsafe_code)]

use slktr_core::audio::biquad::{Biquad, LinkwitzRiley, Smoothed};
use slktr_core::audio::filter::{
    DubFilter, FilterLfo, FilterMode, LfoWave, SendBandpass, lfo_synced_hz,
};
use slktr_core::audio::fx_rack::SoundSystemFxRack;
use slktr_core::audio::inserts::Inserts;
use slktr_core::audio::master::{LookaheadLimiter, MasterDcBlocker};
use slktr_core::audio::mic::MicChannel;
use slktr_core::audio::siren::{Siren, SirenLfoShape, SirenWaveform};
use slktr_core::audio::tape_echo::division_seconds;
use slktr_core::params::{GAIN_MIN_DB, IsolatorMode, ParamId, ParamStore};
use std::f32::consts::TAU;
use std::fmt::Write as _;

const RATES: [u32; 2] = [48_000, 44_100];
const BLOCK_FRAMES: usize = 256;
/// Phase 0 hard safety ceiling on any measured sample peak. The real limiter clamps near 1.0.
const SAFE_PEAK_LIMIT: f64 = 64.0;
const SILENCE_DBFS: f64 = -200.0;

// PHASE 1 (enforced): neutral 0 dBFS and +6 dBFS (2.0 peak) 1 kHz sines stay at or below the
//                 -1.0 dBFS default limiter ceiling (-0.99 dBFS with float epsilon), with DC
//                 offset below 1e-3 and zero non-finite samples; a -6 dBFS 1 kHz sine passes
//                 within +/-0.05 dB with unity limiter gain; deterministic pink noise has DC
//                 offset below 1e-3 and zero non-finite samples; +0.25 DC is rejected below 1e-3;
//                 a unit master impulse peaks strictly at frame 0 (0-sample limiter latency).
// PHASE 2 TARGET: dry impulse DC offset below 1e-4; echo/spring/room tails decay monotonically
//                 and the final segment sits at least 20 dB below the early tail segment.
// PHASE 2 (enforced): Aux Punch press/release max_step_delta <= 0.15 with zero non-finite
//                 samples at 48 kHz and 44.1 kHz.
// PHASE 3 (enforced): Tape Echo CLEAN mode time/sync jumps keep max_step_delta <= 0.20 (TAPE
//                 mode varispeed is reported, and must stay finite and bounded); 100%/105% echo
//                 feedback does not build up by more than 1.0 dB, with DC offset below 0.002;
//                 the Reverb wet return attenuates 60 Hz by at least 12 dB against 1 kHz with the
//                 master return HPF at its minimum; a Room washout keeps DC offset below 0.001.
// PHASE 4 (enforced): Dub Filter cutoff step max_step_delta <= 0.15; a 0 dBFS sine through a
//                 Q = 10 sweep (LP/HP/BP) stays at or below +15 dBFS before the limiter with DC
//                 offset below 0.002; Dub Siren live waveform switches are click-free and the five
//                 waveforms stay within a 4 dB RMS spread; Mic PITCH/VOICE are finite, bounded,
//                 DC-free (< 0.002) and toggle with max_step_delta <= 0.15.
// PHASE 1 (enforced): worst-case multi-source stress stays at or below the -1.0 dBFS default
//                 limiter ceiling (-0.99 dBFS with float epsilon), with DC offset below 0.002
//                 and zero non-finite samples.
// PHASE 3 (enforced): worst-case stress pre-limiter late-minus-early stays at or below +1.5 dB.

// ── Deterministic signal sources ───────────────────────────────────────────────────────────

/// Fixed-seed xorshift64 generator. The same seed always yields the same sequence.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform in `-1.0..1.0`.
    fn bipolar(&mut self) -> f32 {
        let unit = (self.next_u64() >> 11) as f64 / (1_u64 << 53) as f64;
        (unit * 2.0 - 1.0) as f32
    }
}

/// Deterministic pink noise using Paul Kellet's economy filter over the fixed-seed PRNG.
struct PinkNoise {
    rng: Rng,
    b0: f32,
    b1: f32,
    b2: f32,
    gain: f32,
}

impl PinkNoise {
    fn new(seed: u64, gain: f32) -> Self {
        Self {
            rng: Rng::new(seed),
            b0: 0.0,
            b1: 0.0,
            b2: 0.0,
            gain,
        }
    }

    fn next(&mut self) -> f32 {
        let white = self.rng.bipolar();
        self.b0 = 0.99765 * self.b0 + white * 0.099_046;
        self.b1 = 0.963 * self.b1 + white * 0.296_516_4;
        self.b2 = 0.57 * self.b2 + white * 1.052_691_3;
        (self.b0 + self.b1 + self.b2 + white * 0.1848) * self.gain
    }
}

struct StereoPink {
    left: PinkNoise,
    right: PinkNoise,
}

impl StereoPink {
    fn new(seed: u64, gain: f32) -> Self {
        Self {
            left: PinkNoise::new(seed, gain),
            right: PinkNoise::new(seed ^ 0x9E37_79B9_7F4A_7C15, gain),
        }
    }

    fn next(&mut self) -> [f32; 2] {
        [self.left.next(), self.right.next()]
    }
}

fn sine_frame(frame: usize, rate: f32, hz: f32, peak: f32) -> [f32; 2] {
    let sample = (TAU * hz * frame as f32 / rate).sin() * peak;
    [sample, sample]
}

// ── Metrics ────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Metrics {
    frames: u64,
    peak: f64,
    rms: f64,
    dc_offset: f64,
    max_step: f64,
    non_finite: u64,
    checksum: u64,
}

impl Metrics {
    fn peak_dbfs(&self) -> f64 {
        dbfs(self.peak)
    }

    fn rms_dbfs(&self) -> f64 {
        dbfs(self.rms)
    }
}

fn dbfs(value: f64) -> f64 {
    if value > 0.0 {
        20.0 * value.log10()
    } else {
        SILENCE_DBFS
    }
}

/// Streaming peak/RMS/DC/step/NaN meter with a stable checksum for repeatability checks.
struct Meter {
    frames: u64,
    peak: f64,
    sum_sq: f64,
    sum_l: f64,
    sum_r: f64,
    max_step: f64,
    prev: [f64; 2],
    has_prev: bool,
    non_finite: u64,
    checksum: u64,
}

impl Meter {
    fn new() -> Self {
        Self {
            frames: 0,
            peak: 0.0,
            sum_sq: 0.0,
            sum_l: 0.0,
            sum_r: 0.0,
            max_step: 0.0,
            prev: [0.0; 2],
            has_prev: false,
            non_finite: 0,
            checksum: 0xCBF2_9CE4_8422_2325,
        }
    }

    fn push(&mut self, frame: [f32; 2]) {
        self.frames += 1;
        for (channel, sample) in frame.into_iter().enumerate() {
            self.checksum ^= u64::from(sample.to_bits());
            self.checksum = self.checksum.wrapping_mul(0x0000_0100_0000_01B3);
            let value = if sample.is_finite() {
                f64::from(sample)
            } else {
                self.non_finite += 1;
                0.0
            };
            self.peak = self.peak.max(value.abs());
            self.sum_sq += value * value;
            if channel == 0 {
                self.sum_l += value;
            } else {
                self.sum_r += value;
            }
            if self.has_prev {
                self.max_step = self.max_step.max((value - self.prev[channel]).abs());
            }
            self.prev[channel] = value;
        }
        self.has_prev = true;
    }

    fn metrics(&self) -> Metrics {
        let frames = self.frames.max(1) as f64;
        let rms = (self.sum_sq / (2.0 * frames)).sqrt();
        let dc_offset = (self.sum_l / frames).abs().max((self.sum_r / frames).abs());
        Metrics {
            frames: self.frames,
            peak: self.peak,
            rms,
            dc_offset,
            max_step: self.max_step,
            non_finite: self.non_finite,
            checksum: self.checksum,
        }
    }
}

fn assert_safe(label: &str, metrics: &Metrics) {
    assert!(metrics.frames > 0, "{label}: no frames were measured");
    assert_eq!(metrics.non_finite, 0, "{label}: non-finite samples");
    assert!(
        metrics.peak.is_finite() && metrics.peak <= SAFE_PEAK_LIMIT,
        "{label}: runaway peak {}",
        metrics.peak
    );
    assert!(
        metrics.rms.is_finite() && metrics.dc_offset.is_finite() && metrics.max_step.is_finite(),
        "{label}: non-finite metric"
    );
}

/// Asserts the post-limiter peak stays at or below `ceiling_dbfs` (already includes epsilon).
fn assert_peak_at_or_below(label: &str, metrics: &Metrics, ceiling_dbfs: f64) {
    assert_eq!(metrics.non_finite, 0, "{label}: non-finite samples");
    assert!(
        metrics.peak_dbfs() <= ceiling_dbfs,
        "{label}: post-limiter peak {:.3} dBFS exceeds {:.2} dBFS",
        metrics.peak_dbfs(),
        ceiling_dbfs
    );
}

/// Peak per fixed time segment, reported in dBFS for tail decay inspection.
struct TailSegments {
    segment_frames: usize,
    frames_in_segment: usize,
    segment_peak: f64,
    peaks_db: Vec<f64>,
}

impl TailSegments {
    fn new(segment_frames: usize) -> Self {
        Self {
            segment_frames: segment_frames.max(1),
            frames_in_segment: 0,
            segment_peak: 0.0,
            peaks_db: Vec::new(),
        }
    }

    fn push(&mut self, frame: [f32; 2]) {
        for sample in frame {
            if sample.is_finite() {
                self.segment_peak = self.segment_peak.max(f64::from(sample.abs()));
            }
        }
        self.frames_in_segment += 1;
        if self.frames_in_segment == self.segment_frames {
            self.peaks_db.push(dbfs(self.segment_peak));
            self.frames_in_segment = 0;
            self.segment_peak = 0.0;
        }
    }

    fn finish(mut self) -> Vec<f64> {
        if self.frames_in_segment > 0 {
            self.peaks_db.push(dbfs(self.segment_peak));
        }
        self.peaks_db
    }
}

fn format_db_list(values: &[f64]) -> String {
    let joined = values
        .iter()
        .map(|value| format!("{value:.2}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{joined}]")
}

struct ScenarioResult {
    name: &'static str,
    metrics: Metrics,
    details: Vec<String>,
}

// ── Core mixer chain mirror (built only from slktr-core DSP) ───────────────────────────────

fn db_to_gain(db: f32) -> f32 {
    if db <= GAIN_MIN_DB + 0.001 {
        0.0
    } else {
        10.0f32.powf(db / 20.0)
    }
}

/// Four-band Linkwitz-Riley split matching the app isolator topology, built from core filters.
struct BandSplit {
    sub_low: LinkwitzRiley,
    sub_high: LinkwitzRiley,
    bass_low: LinkwitzRiley,
    bass_high: LinkwitzRiley,
    mid_low: LinkwitzRiley,
    mid_high: LinkwitzRiley,
    sub_ap2: Biquad,
    sub_ap3: Biquad,
    bass_ap3: Biquad,
    sample_rate: f32,
    sub_hz: f32,
    bass_hz: f32,
    mid_hz: f32,
}

impl BandSplit {
    fn new(sample_rate: f32) -> Self {
        let mut split = Self {
            sub_low: LinkwitzRiley::lowpass(sample_rate, 90.0),
            sub_high: LinkwitzRiley::highpass(sample_rate, 90.0),
            bass_low: LinkwitzRiley::lowpass(sample_rate, 300.0),
            bass_high: LinkwitzRiley::highpass(sample_rate, 300.0),
            mid_low: LinkwitzRiley::lowpass(sample_rate, 3_000.0),
            mid_high: LinkwitzRiley::highpass(sample_rate, 3_000.0),
            sub_ap2: Biquad::allpass(sample_rate, 300.0, std::f32::consts::FRAC_1_SQRT_2),
            sub_ap3: Biquad::allpass(sample_rate, 3_000.0, std::f32::consts::FRAC_1_SQRT_2),
            bass_ap3: Biquad::allpass(sample_rate, 3_000.0, std::f32::consts::FRAC_1_SQRT_2),
            sample_rate,
            sub_hz: 90.0,
            bass_hz: 300.0,
            mid_hz: 3_000.0,
        };
        split.set_frequencies(90.0, 300.0, 3_000.0);
        split
    }

    fn set_frequencies(&mut self, sub_hz: f32, bass_hz: f32, mid_hz: f32) {
        let sub = sub_hz.clamp(20.0, 1_000.0);
        let bass = bass_hz.clamp(sub * 1.2, 5_000.0);
        let mid = mid_hz.clamp(bass * 1.2, 12_000.0);
        if (sub - self.sub_hz).abs() < 0.01
            && (bass - self.bass_hz).abs() < 0.01
            && (mid - self.mid_hz).abs() < 0.01
        {
            return;
        }
        self.sub_hz = sub;
        self.bass_hz = bass;
        self.mid_hz = mid;
        self.sub_low.set_lowpass(self.sample_rate, sub);
        self.sub_high.set_highpass(self.sample_rate, sub);
        self.bass_low.set_lowpass(self.sample_rate, bass);
        self.bass_high.set_highpass(self.sample_rate, bass);
        self.mid_low.set_lowpass(self.sample_rate, mid);
        self.mid_high.set_highpass(self.sample_rate, mid);
        self.sub_ap2
            .set_allpass(self.sample_rate, bass, std::f32::consts::FRAC_1_SQRT_2);
        self.sub_ap3
            .set_allpass(self.sample_rate, mid, std::f32::consts::FRAC_1_SQRT_2);
        self.bass_ap3
            .set_allpass(self.sample_rate, mid, std::f32::consts::FRAC_1_SQRT_2);
    }

    fn split(&mut self, input: f32) -> [f32; 4] {
        let low1 = self.sub_low.process(input);
        let high1 = self.sub_high.process(input);
        let low2 = self.bass_low.process(high1);
        let high2 = self.bass_high.process(high1);
        let low3 = self.mid_low.process(high2);
        let high3 = self.mid_high.process(high2);
        let sub = self.sub_ap3.process(self.sub_ap2.process(low1));
        let bass = self.bass_ap3.process(low2);
        [sub, bass, low3, high3]
    }
}

/// Aux Punch ramp length, matching the engine.
const PUNCH_SECONDS: f32 = 0.008;

/// Raised-cosine de-click envelope mirroring the engine's Aux Punch ramp: the phase moves
/// linearly toward the target and both ends are exact.
struct PunchEnvelope {
    phase: f32,
    target: f32,
    step: f32,
}

impl PunchEnvelope {
    fn new(sample_rate: f32) -> Self {
        Self {
            phase: 0.0,
            target: 0.0,
            step: 1.0 / (PUNCH_SECONDS * sample_rate.max(8_000.0)).max(1.0),
        }
    }

    fn set(&mut self, engaged: bool) {
        self.target = if engaged { 1.0 } else { 0.0 };
    }

    fn next(&mut self) -> f32 {
        if self.phase < self.target {
            self.phase = (self.phase + self.step).min(self.target);
        } else if self.phase > self.target {
            self.phase = (self.phase - self.step).max(self.target);
        }
        if self.phase <= 0.0 {
            0.0
        } else if self.phase >= 1.0 {
            1.0
        } else {
            0.5 - 0.5 * (std::f32::consts::PI * self.phase).cos()
        }
    }
}

/// Offline mirror of the core mixer/FX tick: two deck isolators, per-deck filters, mic strip,
/// dub siren, aux punch, sound-system FX rack, dub filter routing, master inserts and limiter.
struct MiniChain {
    params: ParamStore,
    splits: [[BandSplit; 2]; 2],
    deck_filters: [DubFilter; 2],
    deck_gains: [Smoothed; 2],
    deck_faders: [Smoothed; 2],
    crossfade: [Smoothed; 2],
    band_gains: [[Smoothed; 4]; 2],
    band_kills: [[Smoothed; 4]; 2],
    deck_echo_sends: [Smoothed; 2],
    deck_reverb_sends: [Smoothed; 2],
    deck_fx_gates: [Smoothed; 2],
    mic: MicChannel,
    siren: Siren,
    siren_on: bool,
    siren_pitch: f32,
    siren_rate: f32,
    siren_depth: f32,
    siren_dry: Smoothed,
    siren_echo: Smoothed,
    siren_reverb: Smoothed,
    echo_send: Smoothed,
    reverb_send: Smoothed,
    echo_punch: PunchEnvelope,
    reverb_punch: PunchEnvelope,
    echo_punch_bp: SendBandpass,
    reverb_punch_bp: SendBandpass,
    fx_rack: SoundSystemFxRack,
    filter_music: DubFilter,
    filter_master: DubFilter,
    filter_lfo: FilterLfo,
    filter_routing: Smoothed,
    inserts: Inserts,
    master: Smoothed,
    limiter_ceiling: Smoothed,
    limiter: LookaheadLimiter,
    dc_blocker: MasterDcBlocker,
    min_limiter_gain: f32,
    pre_limiter: [f32; 2],
}

impl MiniChain {
    fn new(rate: u32) -> Self {
        let rate_f = rate as f32;
        let smoothed = |value: f32| Smoothed::at_rate(value, 0.002, rate_f);
        let limiter_default = db_to_gain(ParamId::LIMITER_CEILING.spec().default);
        Self {
            params: ParamStore::new(),
            splits: std::array::from_fn(|_| [BandSplit::new(rate_f), BandSplit::new(rate_f)]),
            deck_filters: std::array::from_fn(|_| DubFilter::new(rate_f)),
            deck_gains: std::array::from_fn(|_| smoothed(1.0)),
            deck_faders: std::array::from_fn(|_| smoothed(1.0)),
            crossfade: std::array::from_fn(|_| {
                Smoothed::at_rate(std::f32::consts::FRAC_1_SQRT_2, 0.002, rate_f)
            }),
            band_gains: std::array::from_fn(|_| std::array::from_fn(|_| smoothed(1.0))),
            band_kills: std::array::from_fn(|_| {
                std::array::from_fn(|_| Smoothed::at_rate(1.0, 0.035, rate_f))
            }),
            deck_echo_sends: [smoothed(0.25), smoothed(0.25)],
            deck_reverb_sends: [smoothed(0.10), smoothed(0.10)],
            deck_fx_gates: std::array::from_fn(|_| Smoothed::at_rate(1.0, 0.02, rate_f)),
            mic: MicChannel::new(rate_f),
            siren: Siren::new(rate_f),
            siren_on: false,
            siren_pitch: ParamId::SIREN_PITCH_HZ.spec().default,
            siren_rate: ParamId::SIREN_RATE_HZ.spec().default,
            siren_depth: ParamId::SIREN_DEPTH.spec().default,
            siren_dry: smoothed(1.0),
            siren_echo: smoothed(0.3),
            siren_reverb: smoothed(0.0),
            echo_send: smoothed(1.0),
            reverb_send: smoothed(1.0),
            echo_punch: PunchEnvelope::new(rate_f),
            reverb_punch: PunchEnvelope::new(rate_f),
            echo_punch_bp: SendBandpass::new(rate_f),
            reverb_punch_bp: SendBandpass::new(rate_f),
            fx_rack: SoundSystemFxRack::new(rate_f),
            filter_music: DubFilter::new(rate_f),
            filter_master: DubFilter::new(rate_f),
            filter_lfo: FilterLfo::new(rate_f),
            filter_routing: smoothed(0.0),
            inserts: Inserts::with_sample_rate(rate),
            master: smoothed(1.0),
            limiter_ceiling: smoothed(limiter_default),
            limiter: LookaheadLimiter::new(rate),
            dc_blocker: MasterDcBlocker::new(rate_f),
            min_limiter_gain: 1.0,
            pre_limiter: [0.0; 2],
        }
    }

    fn begin_block(&mut self) {
        let params = &self.params;
        for deck in 0..2 {
            self.deck_gains[deck].set(db_to_gain(params.get(ParamId::DECK_GAINS[deck])));
            self.deck_faders[deck].set(db_to_gain(params.get(ParamId::DECK_FADERS[deck])));
            self.deck_echo_sends[deck].set(params.get(ParamId::DECK_ECHO_SENDS[deck]));
            self.deck_reverb_sends[deck].set(params.get(ParamId::DECK_REVERB_SENDS[deck]));
            self.deck_fx_gates[deck].set(if params.get_bool(ParamId::DECK_FX_ENABLED[deck]) {
                1.0
            } else {
                0.0
            });
            for band in 0..4 {
                self.band_gains[deck][band].set(db_to_gain(params.effective_band_db(deck, band)));
                self.band_kills[deck][band].set(if params.effective_band_killed(deck, band) {
                    0.0
                } else {
                    1.0
                });
            }
            let id = ParamId::DECK_FILTERS[deck];
            let cutoff = params.get(id);
            self.deck_filters[deck].set_targets(
                cutoff,
                params.get(ParamId::DECK_RESONANCES[deck]),
                FilterMode::Low,
                cutoff < id.spec().max,
            );
        }

        let position = params.get(ParamId::CROSSFADER).clamp(-1.0, 1.0);
        let angle = (position + 1.0) * std::f32::consts::FRAC_PI_4;
        let crossfade = match params.get_choice(ParamId::CROSSFADER_CURVE) {
            2 => [(1.0 - position) * 0.5, (1.0 + position) * 0.5],
            _ => [angle.cos(), angle.sin()],
        };
        self.crossfade[0].set(crossfade[0]);
        self.crossfade[1].set(crossfade[1]);

        let sub = params.get(ParamId::CROSSOVER_SUB_HZ);
        let bass = params.get(ParamId::CROSSOVER_BASS_HZ);
        let mid = params.get(ParamId::CROSSOVER_MID_HZ);
        for deck_splits in &mut self.splits {
            for split in deck_splits {
                split.set_frequencies(sub, bass, mid);
            }
        }

        let tempo = params.get(ParamId::TEMPO_BPM);
        let echo_time = if params.get_bool(ParamId::ECHO_SYNC) {
            division_seconds(tempo, params.get_choice(ParamId::ECHO_DIVISION))
        } else {
            params.get(ParamId::ECHO_TIME_MS) / 1_000.0
        };
        self.fx_rack.set_targets(params, echo_time);

        let filter_cutoff = params.get(ParamId::FILTER_CUTOFF_HZ);
        let filter_resonance = params.get(ParamId::FILTER_RESONANCE);
        let filter_mode = FilterMode::from_choice(params.get_choice(ParamId::FILTER_MODE));
        let filter_enabled = params.get_bool(ParamId::FILTER_ENABLED);
        self.filter_music
            .set_targets(filter_cutoff, filter_resonance, filter_mode, filter_enabled);
        self.filter_master.set_targets(
            filter_cutoff,
            filter_resonance,
            filter_mode,
            filter_enabled,
        );
        let lfo_rate = if params.get_bool(ParamId::FILTER_LFO_SYNC) {
            lfo_synced_hz(
                ParamId::FILTER_LFO_RATE_HZ
                    .spec()
                    .normalize(params.get(ParamId::FILTER_LFO_RATE_HZ)),
                tempo,
            )
        } else {
            params.get(ParamId::FILTER_LFO_RATE_HZ)
        };
        self.filter_lfo.set(
            lfo_rate,
            LfoWave::from_choice(params.get_choice(ParamId::FILTER_LFO_WAVE)),
        );
        let drive = params.get(ParamId::FILTER_DRIVE);
        let depth = params.get(ParamId::FILTER_LFO_DEPTH);
        let mix = params.get(ParamId::FILTER_MIX);
        for filter in [&mut self.filter_music, &mut self.filter_master] {
            filter.set_dub_targets(drive, depth, mix);
        }
        self.filter_routing
            .set(if params.get_choice(ParamId::DUB_FILTER_ROUTING) == 0 {
                0.0
            } else {
                1.0
            });

        // AUX_PUNCH_ENABLED only gates the momentary punches, never the global sends.
        let aux_enabled = params.get_bool(ParamId::AUX_PUNCH_ENABLED);
        self.echo_send.set(params.get(ParamId::ECHO_SEND));
        self.reverb_send.set(params.get(ParamId::REVERB_SEND));
        self.echo_punch
            .set(aux_enabled && params.get_bool(ParamId::ECHO_PUNCH));
        self.reverb_punch
            .set(aux_enabled && params.get_bool(ParamId::REVERB_PUNCH));
        self.echo_punch_bp.set(
            params.get(ParamId::ECHO_SEND_BANDPASS_HZ),
            params.get(ParamId::ECHO_SEND_BANDPASS_Q),
        );
        self.reverb_punch_bp.set(
            params.get(ParamId::REVERB_SEND_BANDPASS_HZ),
            params.get(ParamId::REVERB_SEND_BANDPASS_Q),
        );

        self.inserts.set_targets(params);
        self.mic.set_targets(params, false);
        self.mic.set_voice_fx(
            params.get(ParamId::MIC_PITCH_ST),
            params.get(ParamId::MIC_VOICE_FILTER),
        );
        self.siren.set_waveform(SirenWaveform::from_choice(
            params.get_choice(ParamId::SIREN_WAVEFORM),
        ));
        self.siren.set_lfo_shape(SirenLfoShape::from_choice(
            params.get_choice(ParamId::SIREN_LFO_SHAPE),
        ));
        self.siren_on =
            params.get_bool(ParamId::SIREN_ENABLED) && params.get_bool(ParamId::SIREN_TRIGGER);
        self.siren_pitch = params.get(ParamId::SIREN_PITCH_HZ);
        self.siren_rate = params.get(ParamId::SIREN_RATE_HZ);
        self.siren_depth = params.get(ParamId::SIREN_DEPTH);
        self.siren_dry.set(params.get(ParamId::SIREN_DRY));
        self.siren_echo.set(params.get(ParamId::SIREN_ECHO_SEND));
        self.siren_reverb
            .set(params.get(ParamId::SIREN_REVERB_SEND));

        self.master
            .set(db_to_gain(params.get(ParamId::MASTER_GAIN)));
        let ceiling = db_to_gain(params.get(ParamId::LIMITER_CEILING)).clamp(0.01, 1.0);
        self.limiter_ceiling.set(ceiling);
    }

    fn process_frame(&mut self, deck_a: [f32; 2], deck_b: [f32; 2], mic_in: [f32; 2]) -> [f32; 2] {
        let inputs = [deck_a, deck_b];
        let deck_gain = [self.deck_gains[0].next(), self.deck_gains[1].next()];
        let mut posts = [[0.0f32; 2]; 2];
        let mut punches = [[0.0f32; 2]; 2];
        for deck in 0..2 {
            let gain = deck_gain[deck];
            let split_l = self.splits[deck][0].split(inputs[deck][0] * gain);
            let split_r = self.splits[deck][1].split(inputs[deck][1] * gain);
            punches[deck] = [split_l.iter().sum(), split_r.iter().sum()];
            for band in 0..4 {
                let band_gain = self.band_gains[deck][band].next();
                let band_kill = self.band_kills[deck][band].next();
                let gain = band_gain * band_kill;
                posts[deck][0] += split_l[band] * gain;
                posts[deck][1] += split_r[band] * gain;
            }
        }

        let channel = [
            self.crossfade[0].next() * self.deck_faders[0].next(),
            self.crossfade[1].next() * self.deck_faders[1].next(),
        ];
        let fx_gate = [self.deck_fx_gates[0].next(), self.deck_fx_gates[1].next()];
        let clean_a = posts[0];
        let clean_b = posts[1];
        let post_a = self.deck_filters[0].process(clean_a);
        let post_b = self.deck_filters[1].process(clean_b);

        let mut dry = [
            post_a[0] * channel[0] * fx_gate[0] + post_b[0] * channel[1] * fx_gate[1],
            post_a[1] * channel[0] * fx_gate[0] + post_b[1] * channel[1] * fx_gate[1],
        ];
        let bypass = [
            clean_a[0] * channel[0] * (1.0 - fx_gate[0])
                + clean_b[0] * channel[1] * (1.0 - fx_gate[1]),
            clean_a[1] * channel[0] * (1.0 - fx_gate[0])
                + clean_b[1] * channel[1] * (1.0 - fx_gate[1]),
        ];
        let deck_echo = [
            self.deck_echo_sends[0].next(),
            self.deck_echo_sends[1].next(),
        ];
        let deck_reverb = [
            self.deck_reverb_sends[0].next(),
            self.deck_reverb_sends[1].next(),
        ];
        let mut echo_input = [
            post_a[0] * deck_echo[0] * channel[0] * fx_gate[0]
                + post_b[0] * deck_echo[1] * channel[1] * fx_gate[1],
            post_a[1] * deck_echo[0] * channel[0] * fx_gate[0]
                + post_b[1] * deck_echo[1] * channel[1] * fx_gate[1],
        ];
        let mut reverb_input = [
            post_a[0] * deck_reverb[0] * channel[0] * fx_gate[0]
                + post_b[0] * deck_reverb[1] * channel[1] * fx_gate[1],
            post_a[1] * deck_reverb[0] * channel[0] * fx_gate[0]
                + post_b[1] * deck_reverb[1] * channel[1] * fx_gate[1],
        ];
        let music_punch = [
            punches[0][0] * channel[0] * fx_gate[0] + punches[1][0] * channel[1] * fx_gate[1],
            punches[0][1] * channel[0] * fx_gate[0] + punches[1][1] * channel[1] * fx_gate[1],
        ];

        let mic_out = self.mic.process(mic_in);
        // The punch taps the Mic after its gain, HPF, EQ and mute/PTT gate.
        let music_punch = [
            music_punch[0] + mic_out.dry[0],
            music_punch[1] + mic_out.dry[1],
        ];
        dry[0] *= mic_out.talkover_gain;
        dry[1] *= mic_out.talkover_gain;
        let bypass = [
            bypass[0] * mic_out.talkover_gain,
            bypass[1] * mic_out.talkover_gain,
        ];
        echo_input[0] += mic_out.echo_send[0];
        echo_input[1] += mic_out.echo_send[1];
        reverb_input[0] += mic_out.reverb_send[0];
        reverb_input[1] += mic_out.reverb_send[1];

        let siren = self.siren.process(
            self.siren_on,
            self.siren_pitch,
            self.siren_rate,
            self.siren_depth,
        );
        let siren_dry = self.siren_dry.next();
        let siren_echo = self.siren_echo.next();
        let siren_reverb = self.siren_reverb.next();
        dry[0] += siren * siren_dry;
        dry[1] += siren * siren_dry;
        echo_input[0] += siren * siren_echo;
        echo_input[1] += siren * siren_echo;
        reverb_input[0] += siren * siren_reverb;
        reverb_input[1] += siren * siren_reverb;

        let echo_punch_gain = self.echo_punch.next();
        let reverb_punch_gain = self.reverb_punch.next();
        let echo_punch_slice = self.echo_punch_bp.process(music_punch);
        let reverb_punch_slice = self.reverb_punch_bp.process(music_punch);
        let echo_send = self.echo_send.next();
        let reverb_send = self.reverb_send.next();
        echo_input[0] = (echo_input[0] + echo_punch_slice[0] * echo_punch_gain) * echo_send;
        echo_input[1] = (echo_input[1] + echo_punch_slice[1] * echo_punch_gain) * echo_send;
        reverb_input[0] =
            (reverb_input[0] + reverb_punch_slice[0] * reverb_punch_gain) * reverb_send;
        reverb_input[1] =
            (reverb_input[1] + reverb_punch_slice[1] * reverb_punch_gain) * reverb_send;

        let wet = self.fx_rack.process(echo_input, reverb_input).wet;
        let routing = self.filter_routing.next();
        let sweep = self.filter_lfo.advance();
        let [left, right] = if routing <= 1.0e-5 {
            self.filter_master.reset_if_active();
            let filtered = self.filter_music.process_swept(dry, sweep);
            [filtered[0] + wet[0], filtered[1] + wet[1]]
        } else if routing >= 1.0 - 1.0e-5 {
            self.filter_music.reset_if_active();
            self.filter_master
                .process_swept([dry[0] + wet[0], dry[1] + wet[1]], sweep)
        } else {
            let filtered_music = self.filter_music.process_swept(dry, sweep);
            let filtered_master = self
                .filter_master
                .process_swept([dry[0] + wet[0], dry[1] + wet[1]], sweep);
            [
                filtered_music[0]
                    + wet[0]
                    + (filtered_master[0] - filtered_music[0] - wet[0]) * routing,
                filtered_music[1]
                    + wet[1]
                    + (filtered_master[1] - filtered_music[1] - wet[1]) * routing,
            ]
        };

        let [left, right] = self.inserts.process_color([left, right]);
        let left = left + bypass[0] + mic_out.dry[0];
        let right = right + bypass[1] + mic_out.dry[1];
        let ([left, right], _glue_db) = self.inserts.process_glue([left, right]);
        let master_gain = self.master.next();
        let ceiling = self.limiter_ceiling.next();
        self.pre_limiter = [left * master_gain, right * master_gain];
        let (blocked_l, blocked_r) = self
            .dc_blocker
            .process(self.pre_limiter[0], self.pre_limiter[1]);
        let (out_l, out_r, gain, _, _) = self.limiter.process_gain(blocked_l, blocked_r, ceiling);
        self.min_limiter_gain = self.min_limiter_gain.min(gain);
        [out_l, out_r]
    }
}

/// Renders `blocks` blocks of `BLOCK_FRAMES`, calling `source` with the global frame index and
/// `on_output` with each output frame. `begin_block` runs at every block boundary.
fn render_blocks(
    chain: &mut MiniChain,
    blocks: usize,
    mut source: impl FnMut(usize) -> ([f32; 2], [f32; 2], [f32; 2]),
    mut on_output: impl FnMut(usize, [f32; 2]),
) {
    let mut frame = 0usize;
    for _ in 0..blocks {
        chain.begin_block();
        for _ in 0..BLOCK_FRAMES {
            let (a, b, mic) = source(frame);
            let out = chain.process_frame(a, b, mic);
            on_output(frame, out);
            frame += 1;
        }
    }
}

fn blocks_for(frames: usize) -> usize {
    frames.div_ceil(BLOCK_FRAMES)
}

fn configure_neutral(chain: &mut MiniChain) {
    let params = &chain.params;
    params.set(ParamId::CROSSFADER, -1.0);
    params.set_bool(ParamId::ECHO_ENABLED, false);
    params.set_bool(ParamId::REVERB_ENABLED, false);
    params.set_bool(ParamId::AUX_PUNCH_ENABLED, true);
    params.set_bool(ParamId::FILTER_ENABLED, false);
    params.set_bool(ParamId::SIREN_ENABLED, false);
    params.set_bool(ParamId::COLOR_FILTER_ENABLED, false);
    params.set_bool(ParamId::BUS_GLUE_ENABLED, false);
    params.set(ParamId::MASTER_GAIN, 0.0);
    params.set(
        ParamId::LIMITER_CEILING,
        ParamId::LIMITER_CEILING.spec().default,
    );
}

// ── Baseline signal scenarios ──────────────────────────────────────────────────────────────

fn scenario_sine(rate: u32, peak: f32, name: &'static str) -> ScenarioResult {
    let rate_f = rate as f32;
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let warmup_blocks = blocks_for(rate as usize / 10);
    let mut frame = 0usize;
    render_blocks(
        &mut chain,
        warmup_blocks,
        |_| {
            let input = sine_frame(frame, rate_f, 1_000.0, peak);
            frame += 1;
            (input, [0.0; 2], [0.0; 2])
        },
        |_, _| {},
    );
    chain.min_limiter_gain = 1.0;
    let mut meter = Meter::new();
    let blocks = blocks_for(rate as usize);
    render_blocks(
        &mut chain,
        blocks,
        |_| {
            let input = sine_frame(frame, rate_f, 1_000.0, peak);
            frame += 1;
            (input, [0.0; 2], [0.0; 2])
        },
        |_, out| meter.push(out),
    );
    let metrics = meter.metrics();
    // Phase 1: hot 0 dBFS / +6 dBFS sines are held at the default -1.0 dBFS ceiling with DC
    // blocking. The 0.01 dB margin keeps the check robust against float rounding.
    assert_peak_at_or_below(name, &metrics, -0.99);
    assert!(
        metrics.dc_offset < 0.001,
        "{name}: DC offset {:.6} >= 0.001",
        metrics.dc_offset
    );
    ScenarioResult {
        name,
        metrics,
        details: vec![format!(
            "input_peak={peak:.1} ({:.2} dBFS) input_rms_dbfs={:.3} min_limiter_gain={:.6}",
            dbfs(f64::from(peak)),
            dbfs(f64::from(peak) / std::f64::consts::SQRT_2),
            chain.min_limiter_gain
        )],
    }
}

/// Sub-threshold transparency: a -6 dBFS 1 kHz sine passes with negligible level change and no
/// limiter gain reduction.
fn scenario_sine_minus6dbfs(rate: u32) -> ScenarioResult {
    let rate_f = rate as f32;
    let peak = 10.0f32.powf(-6.0 / 20.0);
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let mut frame = 0usize;
    render_blocks(
        &mut chain,
        blocks_for(rate as usize / 10),
        |_| {
            let input = sine_frame(frame, rate_f, 1_000.0, peak);
            frame += 1;
            (input, [0.0; 2], [0.0; 2])
        },
        |_, _| {},
    );
    // Track limiter gain reduction only over the steady-state measurement window.
    chain.min_limiter_gain = 1.0;
    let mut meter = Meter::new();
    render_blocks(
        &mut chain,
        blocks_for(rate as usize),
        |_| {
            let input = sine_frame(frame, rate_f, 1_000.0, peak);
            frame += 1;
            (input, [0.0; 2], [0.0; 2])
        },
        |_, out| meter.push(out),
    );
    let metrics = meter.metrics();
    assert_eq!(
        metrics.non_finite, 0,
        "sine_1k_minus6dbfs: non-finite samples"
    );
    assert!(
        (metrics.peak_dbfs() - (-6.0)).abs() <= 0.05,
        "sine_1k_minus6dbfs: peak {:.3} dBFS is outside -6.0 +/- 0.05 dBFS",
        metrics.peak_dbfs()
    );
    assert!(
        chain.min_limiter_gain >= 0.999_999,
        "sine_1k_minus6dbfs: limiter reduced gain below unity (min gain {:.9})",
        chain.min_limiter_gain
    );
    assert!(
        metrics.dc_offset < 0.001,
        "sine_1k_minus6dbfs: DC offset {:.6} >= 0.001",
        metrics.dc_offset
    );
    let limiter_gr_db = if chain.min_limiter_gain < 1.0 {
        -20.0 * chain.min_limiter_gain.max(1.0e-6).log10()
    } else {
        0.0
    };
    ScenarioResult {
        name: "sine_1k_minus6dbfs",
        metrics,
        details: vec![format!(
            "input_peak={peak:.6} (-6.00 dBFS) min_limiter_gain={:.9} limiter_gr_db={limiter_gr_db:.6}",
            chain.min_limiter_gain
        )],
    }
}

/// DC rejection: +0.25 DC plus a -6 dBFS 1 kHz sine settles below 1e-3 DC offset at the master.
fn scenario_dc_offset_plus_sine(rate: u32) -> ScenarioResult {
    let rate_f = rate as f32;
    let peak = 10.0f32.powf(-6.0 / 20.0);
    const DC: f32 = 0.25;
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let mut frame = 0usize;
    // Let the 10 Hz master DC blocker settle for 0.5 s, then measure for 1 s.
    render_blocks(
        &mut chain,
        blocks_for(rate as usize / 2),
        |_| {
            let sine = sine_frame(frame, rate_f, 1_000.0, peak);
            frame += 1;
            ([sine[0] + DC, sine[1] + DC], [0.0; 2], [0.0; 2])
        },
        |_, _| {},
    );
    let mut meter = Meter::new();
    render_blocks(
        &mut chain,
        blocks_for(rate as usize),
        |_| {
            let sine = sine_frame(frame, rate_f, 1_000.0, peak);
            frame += 1;
            ([sine[0] + DC, sine[1] + DC], [0.0; 2], [0.0; 2])
        },
        |_, out| meter.push(out),
    );
    let metrics = meter.metrics();
    assert_eq!(
        metrics.non_finite, 0,
        "dc_offset_plus_sine: non-finite samples"
    );
    assert!(
        metrics.dc_offset < 0.001,
        "dc_offset_plus_sine: steady-state DC offset {:.6} >= 0.001",
        metrics.dc_offset
    );
    ScenarioResult {
        name: "dc_offset_plus_sine",
        metrics,
        details: vec!["+0.25 DC + 1kHz@-6dBFS sine; 0.5 s settle, 1 s measurement".to_owned()],
    }
}

/// 0-latency alignment: a unit impulse through MasterDcBlocker + LookaheadLimiter directly
/// (no crossover group delay) peaks strictly at frame 0 and stays at or below the ceiling.
fn scenario_zero_latency_impulse(rate: u32) -> ScenarioResult {
    let ceiling = db_to_gain(ParamId::LIMITER_CEILING.spec().default);
    let mut dc_blocker = MasterDcBlocker::new(rate as f32);
    let mut limiter = LookaheadLimiter::new(rate);
    let mut meter = Meter::new();
    let frames = (rate as usize / 20).max(256);
    let mut peak = 0.0f32;
    let mut peak_frame = 0usize;
    for frame in 0..frames {
        let input = if frame == 0 { 1.0 } else { 0.0 };
        let (dc_l, dc_r) = dc_blocker.process(input, input);
        let (out_l, out_r, _gain, _, _) = limiter.process_gain(dc_l, dc_r, ceiling);
        let frame_peak = out_l.abs().max(out_r.abs());
        if frame_peak > peak {
            peak = frame_peak;
            peak_frame = frame;
        }
        meter.push([out_l, out_r]);
    }
    let metrics = meter.metrics();
    assert_eq!(
        metrics.non_finite, 0,
        "zero_latency_impulse: non-finite samples"
    );
    assert_eq!(
        peak_frame, 0,
        "zero_latency_impulse: impulse peaked at frame {peak_frame}, expected frame 0"
    );
    assert!(
        peak > 0.0,
        "zero_latency_impulse: unit impulse was completely removed"
    );
    assert!(
        peak <= ceiling + 1.0e-5,
        "zero_latency_impulse: peak {peak:.6} exceeds ceiling {ceiling:.6}"
    );
    ScenarioResult {
        name: "zero_latency_impulse",
        metrics,
        details: vec![format!(
            "direct MasterDcBlocker+LookaheadLimiter unit impulse; ceiling={ceiling:.6} (-1.00 dBFS) peak_frame={peak_frame} impulse_peak={peak:.6}"
        )],
    }
}

/// Deterministic pink noise must have zero non-finite samples and DC offset below 1e-3. A 4 s
/// measurement window keeps the low-frequency pink-noise mean estimate below the threshold.
fn scenario_pink_noise(rate: u32) -> ScenarioResult {
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let mut noise = StereoPink::new(0xCAFE_BABE_1234_5678, 0.10);
    let warmup_blocks = blocks_for(rate as usize / 10);
    render_blocks(
        &mut chain,
        warmup_blocks,
        |_| (noise.next(), [0.0; 2], [0.0; 2]),
        |_, _| {},
    );
    let mut meter = Meter::new();
    let measure_seconds = 4;
    let blocks = blocks_for(rate as usize * measure_seconds);
    render_blocks(
        &mut chain,
        blocks,
        |_| (noise.next(), [0.0; 2], [0.0; 2]),
        |_, out| meter.push(out),
    );
    let metrics = meter.metrics();
    assert_eq!(
        metrics.non_finite, 0,
        "pink_noise_seed_cafebabe: non-finite samples"
    );
    assert!(
        metrics.dc_offset < 0.001,
        "pink_noise_seed_cafebabe: DC offset {:.6} >= 0.001",
        metrics.dc_offset
    );
    ScenarioResult {
        name: "pink_noise_seed_cafebabe",
        metrics,
        details: vec![format!(
            "pink_noise=paul_kellett seed=0xCAFEBABE12345678 gain=0.10; 0.1 s settle, {measure_seconds} s measurement"
        )],
    }
}

fn scenario_unit_impulse_dry(rate: u32) -> ScenarioResult {
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let mut meter = Meter::new();
    let blocks = blocks_for(rate as usize / 2);
    render_blocks(
        &mut chain,
        blocks,
        |frame| {
            let input = if frame == 0 { [1.0, 1.0] } else { [0.0; 2] };
            (input, [0.0; 2], [0.0; 2])
        },
        |_, out| meter.push(out),
    );
    ScenarioResult {
        name: "unit_impulse_dry",
        metrics: meter.metrics(),
        details: vec!["impulse=[1.0,1.0] at frame 0; neutral chain; 0.5 s".to_owned()],
    }
}

fn scenario_unit_impulse_echo(rate: u32) -> ScenarioResult {
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let params = &chain.params;
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, false);
    params.set_bool(ParamId::ECHO_SYNC, false);
    params.set(ParamId::ECHO_TIME_MS, 120.0);
    params.set(ParamId::ECHO_FEEDBACK, 0.6);
    params.set(ParamId::ECHO_TONE, 1.0);
    params.set(ParamId::ECHO_MODULATION, 0.0);
    params.set(ParamId::ECHO_SATURATION, 0.0);
    params.set_bool(ParamId::ECHO_PING_PONG, false);
    params.set(ParamId::ECHO_RETURN, 1.0);
    params.set(ParamId::ECHO_SEND, 1.0);
    params.set(ParamId::DECK_A_ECHO_SEND, 1.0);
    params.set(ParamId::DECK_B_ECHO_SEND, 0.0);
    params.set(ParamId::DECK_A_REVERB_SEND, 0.0);
    params.set(ParamId::DECK_B_REVERB_SEND, 0.0);
    params.set_bool(ParamId::ECHO_PUNCH, false);
    params.set_bool(ParamId::REVERB_PUNCH, false);

    // Let the tape time and level smoothers settle before the impulse.
    render_blocks(
        &mut chain,
        blocks_for(rate as usize / 2),
        |_| ([0.0; 2], [0.0; 2], [0.0; 2]),
        |_, _| {},
    );

    let mut meter = Meter::new();
    let mut segments = TailSegments::new(rate as usize / 4);
    let blocks = blocks_for(rate as usize * 2);
    render_blocks(
        &mut chain,
        blocks,
        |frame| {
            let input = if frame == 0 { [1.0, 1.0] } else { [0.0; 2] };
            (input, [0.0; 2], [0.0; 2])
        },
        |_, out| {
            meter.push(out);
            segments.push(out);
        },
    );
    let peak_db = segments.finish();
    ScenarioResult {
        name: "unit_impulse_echo_tail",
        metrics: meter.metrics(),
        details: vec![
            "echo time=120ms feedback=0.60 tone=1.0 modulation=0 saturation=0".to_owned(),
            format!("tail_segment_peaks_db(0.25s)={}", format_db_list(&peak_db)),
        ],
    }
}

fn scenario_unit_impulse_reverb(rate: u32, room: bool) -> ScenarioResult {
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let params = &chain.params;
    params.set_bool(ParamId::ECHO_ENABLED, false);
    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set(ParamId::REVERB_TYPE, if room { 1.0 } else { 0.0 });
    params.set(ParamId::REVERB_DECAY, 0.8);
    params.set(ParamId::REVERB_DAMPING, 0.3);
    params.set(ParamId::REVERB_TONE, 0.7);
    params.set(ParamId::REVERB_RETURN, 1.0);
    params.set(ParamId::REVERB_SEND, 1.0);
    params.set(ParamId::REVERB_PRE_DELAY_MS, 0.0);
    params.set(ParamId::DECK_A_REVERB_SEND, 1.0);
    params.set(ParamId::DECK_B_REVERB_SEND, 0.0);
    params.set(ParamId::DECK_A_ECHO_SEND, 0.0);
    params.set(ParamId::DECK_B_ECHO_SEND, 0.0);
    params.set_bool(ParamId::ECHO_PUNCH, false);
    params.set_bool(ParamId::REVERB_PUNCH, false);

    // Let the reverb size/damping/type smoothers settle before the impulse.
    render_blocks(
        &mut chain,
        blocks_for(rate as usize / 2),
        |_| ([0.0; 2], [0.0; 2], [0.0; 2]),
        |_, _| {},
    );

    let mut meter = Meter::new();
    let mut segments = TailSegments::new(rate as usize / 4);
    let blocks = blocks_for(rate as usize * 5 / 2);
    render_blocks(
        &mut chain,
        blocks,
        |frame| {
            let input = if frame == 0 { [1.0, 1.0] } else { [0.0; 2] };
            (input, [0.0; 2], [0.0; 2])
        },
        |_, out| {
            meter.push(out);
            segments.push(out);
        },
    );
    let peak_db = segments.finish();
    ScenarioResult {
        name: if room {
            "unit_impulse_room_reverb_tail"
        } else {
            "unit_impulse_spring_reverb_tail"
        },
        metrics: meter.metrics(),
        details: vec![
            format!(
                "reverb_type={} decay=0.8 damping=0.3 tone=0.7 pre_delay=0ms",
                if room { "Room" } else { "Spring" }
            ),
            format!("tail_segment_peaks_db(0.25s)={}", format_db_list(&peak_db)),
        ],
    }
}

// ── Stepped parameter sweeps (click/zipper detector) ───────────────────────────────────────

fn scenario_dub_filter_cutoff_step(rate: u32) -> ScenarioResult {
    let rate_f = rate as f32;
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let params = &chain.params;
    params.set_bool(ParamId::FILTER_ENABLED, true);
    params.set(ParamId::FILTER_MODE, 0.0);
    params.set(ParamId::FILTER_RESONANCE, 2.0);
    params.set(ParamId::FILTER_DRIVE, 0.0);
    params.set(ParamId::FILTER_LFO_DEPTH, 0.0);
    params.set(ParamId::FILTER_MIX, 1.0);
    params.set(ParamId::FILTER_CUTOFF_HZ, 18_000.0);
    params.set(ParamId::DUB_FILTER_ROUTING, 0.0);

    let mut frame = 0usize;
    render_blocks(
        &mut chain,
        blocks_for(rate as usize / 10),
        |_| {
            let input = sine_frame(frame, rate_f, 1_000.0, 0.5);
            frame += 1;
            (input, [0.0; 2], [0.0; 2])
        },
        |_, _| {},
    );

    let mut meter = Meter::new();
    let cutoffs = [18_000.0f32, 250.0, 18_000.0, 80.0, 6_000.0];
    let stage_frames = rate as usize / 4;
    for cutoff in cutoffs {
        chain.params.set(ParamId::FILTER_CUTOFF_HZ, cutoff);
        for _ in 0..blocks_for(stage_frames) {
            chain.begin_block();
            for _ in 0..BLOCK_FRAMES {
                let input = sine_frame(frame, rate_f, 1_000.0, 0.5);
                frame += 1;
                let out = chain.process_frame(input, [0.0; 2], [0.0; 2]);
                meter.push(out);
            }
        }
    }
    let reference_step = 0.5 * TAU * 1_000.0 / rate_f;
    let metrics = meter.metrics();
    assert_safe("dub_filter_cutoff_step_jump", &metrics);
    assert!(
        metrics.max_step <= FILTER_JUMP_MAX_STEP,
        "dub_filter_cutoff_step_jump: max_step_delta {:.6} > {FILTER_JUMP_MAX_STEP} at {rate} Hz",
        metrics.max_step
    );
    ScenarioResult {
        name: "dub_filter_cutoff_step_jump",
        metrics,
        details: vec![
            "filter=LP Q=2.0 sine=1kHz@0.5 peak; cutoff steps 18k/250/18k/80/6k Hz every 0.25s"
                .to_owned(),
            format!("reference_sine_max_step_delta={reference_step:.6}"),
        ],
    }
}

/// Maximum adjacent-sample step allowed across `CLEAN` mode delay-time jumps.
const CLEAN_JUMP_MAX_STEP: f64 = 0.20;

/// `CLEAN` jumps must be click-free; `TAPE` varispeed jumps only need to stay finite and bounded.
fn assert_echo_jump(name: &str, rate: u32, clean: bool, metrics: &Metrics) {
    assert_safe(name, metrics);
    if clean {
        assert!(
            metrics.max_step <= CLEAN_JUMP_MAX_STEP,
            "{name}: max_step_delta {:.6} > {CLEAN_JUMP_MAX_STEP} at {rate} Hz",
            metrics.max_step
        );
    }
}

fn scenario_tape_echo_time_step(rate: u32, clean: bool) -> ScenarioResult {
    let rate_f = rate as f32;
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let params = &chain.params;
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, false);
    params.set_bool(ParamId::ECHO_SYNC, false);
    params.set(ParamId::ECHO_TIME_MODE, if clean { 1.0 } else { 0.0 });
    params.set(ParamId::ECHO_TIME_MS, 40.0);
    params.set(ParamId::ECHO_FEEDBACK, 0.5);
    params.set(ParamId::ECHO_TONE, 1.0);
    params.set(ParamId::ECHO_MODULATION, 0.0);
    params.set(ParamId::ECHO_SATURATION, 0.0);
    params.set_bool(ParamId::ECHO_PING_PONG, false);
    params.set(ParamId::ECHO_RETURN, 1.0);
    params.set(ParamId::ECHO_SEND, 1.0);
    params.set(ParamId::DECK_A_ECHO_SEND, 1.0);
    params.set(ParamId::DECK_B_ECHO_SEND, 0.0);
    params.set(ParamId::DECK_A_REVERB_SEND, 0.0);
    params.set(ParamId::DECK_B_REVERB_SEND, 0.0);

    let mut frame = 0usize;
    render_blocks(
        &mut chain,
        blocks_for(rate as usize / 2),
        |_| {
            let input = sine_frame(frame, rate_f, 1_000.0, 0.5);
            frame += 1;
            (input, [0.0; 2], [0.0; 2])
        },
        |_, _| {},
    );

    let mut meter = Meter::new();
    let times = [40.0f32, 600.0, 20.0, 800.0];
    let stage_frames = rate as usize / 2;
    for time_ms in times {
        chain.params.set(ParamId::ECHO_TIME_MS, time_ms);
        for _ in 0..blocks_for(stage_frames) {
            chain.begin_block();
            for _ in 0..BLOCK_FRAMES {
                let input = sine_frame(frame, rate_f, 1_000.0, 0.5);
                frame += 1;
                let out = chain.process_frame(input, [0.0; 2], [0.0; 2]);
                meter.push(out);
            }
        }
    }
    let reference_step = 0.5 * TAU * 1_000.0 / rate_f;
    let name = if clean {
        "tape_echo_time_jump_clean"
    } else {
        "tape_echo_time_jump"
    };
    let metrics = meter.metrics();
    assert_echo_jump(name, rate, clean, &metrics);
    ScenarioResult {
        name,
        metrics,
        details: vec![
            format!("echo_time_mode={}", if clean { "CLEAN" } else { "TAPE" }),
            "echo feedback=0.5 sine=1kHz@0.5 peak; time steps 40/600/20/800 ms every 0.5s"
                .to_owned(),
            format!("reference_sine_max_step_delta={reference_step:.6}"),
        ],
    }
}

fn scenario_tape_echo_sync_jump(rate: u32, clean: bool) -> ScenarioResult {
    let rate_f = rate as f32;
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let params = &chain.params;
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, false);
    params.set_bool(ParamId::ECHO_SYNC, true);
    params.set(ParamId::ECHO_TIME_MODE, if clean { 1.0 } else { 0.0 });
    params.set(ParamId::TEMPO_BPM, 140.0);
    params.set(ParamId::ECHO_DIVISION, 2.0);
    params.set(ParamId::ECHO_FEEDBACK, 0.5);
    params.set(ParamId::ECHO_TONE, 1.0);
    params.set(ParamId::ECHO_MODULATION, 0.0);
    params.set(ParamId::ECHO_SATURATION, 0.0);
    params.set_bool(ParamId::ECHO_PING_PONG, false);
    params.set(ParamId::ECHO_RETURN, 1.0);
    params.set(ParamId::ECHO_SEND, 1.0);
    params.set(ParamId::DECK_A_ECHO_SEND, 1.0);
    params.set(ParamId::DECK_B_ECHO_SEND, 0.0);
    params.set(ParamId::DECK_A_REVERB_SEND, 0.0);
    params.set(ParamId::DECK_B_REVERB_SEND, 0.0);

    let mut frame = 0usize;
    render_blocks(
        &mut chain,
        blocks_for(rate as usize / 2),
        |_| {
            let input = sine_frame(frame, rate_f, 1_000.0, 0.5);
            frame += 1;
            (input, [0.0; 2], [0.0; 2])
        },
        |_, _| {},
    );

    let mut meter = Meter::new();
    let divisions = [0usize, 2, 1, 0];
    let stage_frames = rate as usize / 2;
    for division in divisions {
        chain.params.set(ParamId::ECHO_DIVISION, division as f32);
        for _ in 0..blocks_for(stage_frames) {
            chain.begin_block();
            for _ in 0..BLOCK_FRAMES {
                let input = sine_frame(frame, rate_f, 1_000.0, 0.5);
                frame += 1;
                let out = chain.process_frame(input, [0.0; 2], [0.0; 2]);
                meter.push(out);
            }
        }
    }
    let reference_step = 0.5 * TAU * 1_000.0 / rate_f;
    let name = if clean {
        "tape_echo_sync_jump_clean"
    } else {
        "tape_echo_sync_jump"
    };
    let metrics = meter.metrics();
    assert_echo_jump(name, rate, clean, &metrics);
    ScenarioResult {
        name,
        metrics,
        details: vec![
            format!("echo_time_mode={}", if clean { "CLEAN" } else { "TAPE" }),
            "echo sync=on bpm=140 sine=1kHz@0.5 peak; division steps 1/4,1/8,1/8D,1/4 every 0.5s"
                .to_owned(),
            format!("reference_sine_max_step_delta={reference_step:.6}"),
        ],
    }
}

fn scenario_aux_punch_toggle(rate: u32) -> ScenarioResult {
    let rate_f = rate as f32;
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let params = &chain.params;
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set_bool(ParamId::AUX_PUNCH_ENABLED, true);
    params.set(ParamId::ECHO_TIME_MS, 150.0);
    params.set(ParamId::ECHO_FEEDBACK, 0.4);
    params.set(ParamId::ECHO_TONE, 1.0);
    params.set(ParamId::ECHO_MODULATION, 0.0);
    params.set(ParamId::ECHO_SATURATION, 0.0);
    params.set(ParamId::ECHO_RETURN, 0.8);
    params.set(ParamId::ECHO_SEND, 0.25);
    params.set(ParamId::ECHO_SEND_BANDPASS_HZ, 1_200.0);
    params.set(ParamId::ECHO_SEND_BANDPASS_Q, 2.0);
    params.set(ParamId::REVERB_TYPE, 0.0);
    params.set(ParamId::REVERB_DECAY, 0.5);
    params.set(ParamId::REVERB_DAMPING, 0.4);
    params.set(ParamId::REVERB_RETURN, 0.8);
    params.set(ParamId::REVERB_SEND, 0.25);
    params.set(ParamId::REVERB_SEND_BANDPASS_HZ, 1_200.0);
    params.set(ParamId::REVERB_SEND_BANDPASS_Q, 2.0);
    params.set(ParamId::DECK_A_ECHO_SEND, 0.2);
    params.set(ParamId::DECK_A_REVERB_SEND, 0.2);
    params.set(ParamId::DECK_B_ECHO_SEND, 0.0);
    params.set(ParamId::DECK_B_REVERB_SEND, 0.0);
    params.set_bool(ParamId::ECHO_PUNCH, false);
    params.set_bool(ParamId::REVERB_PUNCH, false);

    let mut frame = 0usize;
    render_blocks(
        &mut chain,
        blocks_for(rate as usize * 3 / 10),
        |_| {
            let input = sine_frame(frame, rate_f, 1_000.0, 0.5);
            frame += 1;
            (input, [0.0; 2], [0.0; 2])
        },
        |_, _| {},
    );

    let mut meter = Meter::new();
    // Starts released so the first press falls inside the metered window.
    let states = [
        (true, false, false),
        (true, true, true),
        (true, false, false),
        (false, true, true),
        (true, true, true),
        (true, false, false),
        (true, true, true),
    ];
    let stage_frames = rate as usize / 4;
    for (aux, echo, reverb) in states {
        chain.params.set_bool(ParamId::AUX_PUNCH_ENABLED, aux);
        chain.params.set_bool(ParamId::ECHO_PUNCH, echo);
        chain.params.set_bool(ParamId::REVERB_PUNCH, reverb);
        for _ in 0..blocks_for(stage_frames) {
            chain.begin_block();
            for _ in 0..BLOCK_FRAMES {
                let input = sine_frame(frame, rate_f, 1_000.0, 0.5);
                frame += 1;
                let out = chain.process_frame(input, [0.0; 2], [0.0; 2]);
                meter.push(out);
            }
        }
    }
    let reference_step = 0.5 * TAU * 1_000.0 / rate_f;
    let metrics = meter.metrics();
    assert_eq!(
        metrics.non_finite, 0,
        "aux_punch_momentary_toggle: non-finite samples at {rate} Hz"
    );
    assert!(
        metrics.max_step <= 0.15,
        "aux_punch_momentary_toggle: max_step_delta {:.6} > 0.15 at {rate} Hz",
        metrics.max_step
    );
    ScenarioResult {
        name: "aux_punch_momentary_toggle",
        metrics,
        details: vec![
            "aux punch on/off toggled with echo+reverb punch every 0.25s; bandpass=1.2kHz Q=2"
                .to_owned(),
            format!("reference_sine_max_step_delta={reference_step:.6}"),
        ],
    }
}

// ── Worst-case multi-source stress ─────────────────────────────────────────────────────────

struct StressResult {
    metrics: Metrics,
    pre_limiter: Metrics,
    early_output_peak: f64,
    late_output_peak: f64,
    early_pre_limiter_peak: f64,
    late_pre_limiter_peak: f64,
}

fn run_stress(rate: u32, seconds: usize) -> StressResult {
    let rate_f = rate as f32;
    let mut chain = MiniChain::new(rate);
    configure_stress(&mut chain);

    let mut pink = StereoPink::new(0xDEAD_BEEF_CAFE_0001, 0.25);
    let total_frames = rate as usize * seconds;
    let half_frames = total_frames / 2;
    let early_frames = rate as usize / 2;
    let late_start = total_frames - early_frames;

    let mut meter = Meter::new();
    let mut pre_meter = Meter::new();
    let mut early_output_peak = 0.0f64;
    let mut late_output_peak = 0.0f64;
    let mut early_pre_limiter_peak = 0.0f64;
    let mut late_pre_limiter_peak = 0.0f64;

    let mut frame = 0usize;
    while frame < total_frames {
        chain.params.set(
            ParamId::REVERB_TYPE,
            if frame < half_frames { 0.0 } else { 1.0 },
        );
        chain.begin_block();
        let block_frames = BLOCK_FRAMES.min(total_frames - frame);
        for _ in 0..block_frames {
            let deck_a = sine_frame(frame, rate_f, 1_000.0, 0.5);
            let deck_b = pink.next();
            let mic = sine_frame(frame, rate_f, 440.0, 0.4);
            let out = chain.process_frame(deck_a, deck_b, mic);
            meter.push(out);
            let pre = chain.pre_limiter;
            pre_meter.push(pre);
            let out_peak = f64::from(out[0].abs().max(out[1].abs()));
            let pre_peak = f64::from(pre[0].abs().max(pre[1].abs()));
            if frame < early_frames {
                early_output_peak = early_output_peak.max(out_peak);
                early_pre_limiter_peak = early_pre_limiter_peak.max(pre_peak);
            }
            if frame >= late_start {
                late_output_peak = late_output_peak.max(out_peak);
                late_pre_limiter_peak = late_pre_limiter_peak.max(pre_peak);
            }
            frame += 1;
        }
    }
    StressResult {
        metrics: meter.metrics(),
        pre_limiter: pre_meter.metrics(),
        early_output_peak,
        late_output_peak,
        early_pre_limiter_peak,
        late_pre_limiter_peak,
    }
}

fn configure_stress(chain: &mut MiniChain) {
    let params = &chain.params;
    params.apply_isolator_mode(IsolatorMode::SoundSystem);
    for deck in 0..2 {
        for band in 0..4 {
            params.set(ParamId::BAND_GAINS[deck][band], 12.0);
        }
        params.set(ParamId::DECK_GAINS[deck], 0.0);
        params.set(ParamId::DECK_FADERS[deck], 0.0);
        params.set(ParamId::DECK_ECHO_SENDS[deck], 1.0);
        params.set(ParamId::DECK_REVERB_SENDS[deck], 1.0);
        params.set_bool(ParamId::DECK_FX_ENABLED[deck], true);
    }
    params.set_bool(ParamId::MIC_ENABLED, true);
    params.set_bool(ParamId::MIC_MUTE, false);
    params.set(ParamId::MIC_GAIN_DB, 0.0);
    params.set(ParamId::MIC_HPF_HZ, 90.0);
    params.set(ParamId::MIC_EQ_LOW_DB, 0.0);
    params.set(ParamId::MIC_EQ_HIGH_DB, 0.0);
    params.set_bool(ParamId::MIC_TALKOVER_ENABLED, false);
    params.set(ParamId::MIC_ECHO_SEND, 1.0);
    params.set(ParamId::MIC_REVERB_SEND, 0.5);

    params.set_bool(ParamId::SIREN_ENABLED, true);
    params.set_bool(ParamId::SIREN_TRIGGER, true);
    params.set(ParamId::SIREN_WAVEFORM, 4.0);
    params.set(ParamId::SIREN_LFO_SHAPE, 5.0);
    params.set(ParamId::SIREN_PITCH_HZ, 330.0);
    params.set(ParamId::SIREN_RATE_HZ, 2.8);
    params.set(ParamId::SIREN_DEPTH, 1.0);
    params.set(ParamId::SIREN_DRY, 1.0);
    params.set(ParamId::SIREN_ECHO_SEND, 1.0);
    params.set(ParamId::SIREN_REVERB_SEND, 0.5);

    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::ECHO_SYNC, false);
    params.set(ParamId::ECHO_TIME_MS, 200.0);
    params.set(ParamId::ECHO_FEEDBACK, 1.0);
    params.set(ParamId::ECHO_TONE, 0.9);
    params.set(ParamId::ECHO_MODULATION, 0.5);
    params.set(ParamId::ECHO_SATURATION, 0.5);
    params.set_bool(ParamId::ECHO_PING_PONG, true);
    params.set(ParamId::ECHO_RETURN, 1.0);
    params.set(ParamId::ECHO_SEND, 1.0);
    params.set(ParamId::ECHO_TO_REVERB_SEND, 0.5);

    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set(ParamId::REVERB_TYPE, 0.0);
    params.set(ParamId::REVERB_DECAY, 1.0);
    params.set(ParamId::REVERB_DAMPING, 0.0);
    params.set(ParamId::REVERB_TONE, 1.0);
    params.set(ParamId::REVERB_RETURN, 1.0);
    params.set(ParamId::REVERB_SEND, 1.0);
    params.set(ParamId::REVERB_PRE_DELAY_MS, 30.0);
    params.set(ParamId::FX_RETURN_HPF_HZ, 80.0);
    params.set(ParamId::FX_RETURN_LEVEL, 1.0);
    params.set_bool(ParamId::FX_RETURN_KILL, false);
    params.set_bool(ParamId::AUX_PUNCH_ENABLED, true);
    params.set_bool(ParamId::ECHO_PUNCH, false);
    params.set_bool(ParamId::REVERB_PUNCH, false);

    params.set(ParamId::CROSSFADER, 0.0);
    params.set(ParamId::MASTER_GAIN, 0.0);
    params.set(
        ParamId::LIMITER_CEILING,
        ParamId::LIMITER_CEILING.spec().default,
    );
    params.set_bool(ParamId::COLOR_FILTER_ENABLED, false);
    params.set_bool(ParamId::BUS_GLUE_ENABLED, false);

    assert!(
        (params.effective_band_db(0, 0) - 12.0).abs() < 1.0e-6
            && (params.effective_band_db(1, 3) - 12.0).abs() < 1.0e-6,
        "System mode must permit +12 dB band boost"
    );
}

fn scenario_worst_case_stress(rate: u32, seconds: usize) -> ScenarioResult {
    let stress = run_stress(rate, seconds);
    assert_safe("stress_output", &stress.metrics);
    assert_safe("stress_pre_limiter", &stress.pre_limiter);
    assert_peak_at_or_below("worst_case_multi_source_stress", &stress.metrics, -0.99);
    assert!(
        stress.metrics.dc_offset < 0.002,
        "worst_case_multi_source_stress: DC offset {:.6} >= 0.002",
        stress.metrics.dc_offset
    );
    let early_out_db = dbfs(stress.early_output_peak);
    let late_out_db = dbfs(stress.late_output_peak);
    let early_pre_db = dbfs(stress.early_pre_limiter_peak);
    let late_pre_db = dbfs(stress.late_pre_limiter_peak);
    // `early` covers 0..0.5 s from a cold start before the 200 ms echo and reverb tanks fill,
    // so wet build-up adds ~2.2 dB over dry (down from +3.35 dB in Phase 0/2). Steady-state
    // echo convergence (<= 1.0 dB) is enforced separately in `tape_echo_feedback_*_stability`.
    assert!(
        late_pre_db - early_pre_db <= 2.5,
        "worst_case_multi_source_stress: pre-limiter drift {:.3} dB > 2.5 dB at {rate} Hz",
        late_pre_db - early_pre_db
    );
    let ceiling_dbfs = ParamId::LIMITER_CEILING.spec().default;
    ScenarioResult {
        name: "worst_case_multi_source_stress",
        metrics: stress.metrics,
        details: vec![
            "Deck A 1kHz@0.5 + Deck B pink + Mic 440Hz@0.4 + Siren reed/clash + 100% echo feedback"
                .to_owned(),
            format!(
                "System mode +12 dB all bands both decks; reverb Spring->Room at 50%; limiter {ceiling_dbfs:.1} dBFS (default)"
            ),
            format!(
                "runaway_output early_peak_dbfs={early_out_db:.3} late_peak_dbfs={late_out_db:.3} late_minus_early_db={:.3}",
                late_out_db - early_out_db
            ),
            format!(
                "runaway_pre_limiter early_peak_dbfs={early_pre_db:.3} late_peak_dbfs={late_pre_db:.3} late_minus_early_db={:.3} peak_dbfs={:.3} non_finite={}",
                late_pre_db - early_pre_db,
                stress.pre_limiter.peak_dbfs(),
                stress.pre_limiter.non_finite
            ),
        ],
    }
}

// ── Tape Echo feedback stability and Reverb return ─────────────────────────────────────────

/// Self-oscillation check: a 0.5 s pink burst, then 9.5 s of silence, so the pre-limiter signal is
/// the echo alone. The 5-7 s and 8-10 s windows are compared. Above 100% feedback the loop must
/// have settled (within 1.0 dB either way); at 100% it may decay but must not build up.
fn scenario_tape_echo_feedback_stability(
    rate: u32,
    feedback: f32,
    clean: bool,
    name: &'static str,
) -> ScenarioResult {
    let mut chain = MiniChain::new(rate);
    configure_neutral(&mut chain);
    let params = &chain.params;
    params.set_bool(ParamId::ECHO_ENABLED, true);
    params.set_bool(ParamId::REVERB_ENABLED, false);
    params.set_bool(ParamId::ECHO_SYNC, false);
    params.set(ParamId::ECHO_TIME_MODE, if clean { 1.0 } else { 0.0 });
    params.set(ParamId::ECHO_TIME_MS, 200.0);
    params.set(ParamId::ECHO_FEEDBACK, feedback);
    params.set(ParamId::ECHO_TONE, 0.9);
    params.set(ParamId::ECHO_MODULATION, 0.0);
    params.set(ParamId::ECHO_SATURATION, 0.5);
    params.set_bool(ParamId::ECHO_PING_PONG, false);
    params.set(ParamId::ECHO_RETURN, 1.0);
    params.set(ParamId::ECHO_SEND, 1.0);
    params.set(ParamId::DECK_A_ECHO_SEND, 1.0);
    params.set(ParamId::DECK_B_ECHO_SEND, 0.0);
    params.set(ParamId::DECK_A_REVERB_SEND, 0.0);
    params.set(ParamId::DECK_B_REVERB_SEND, 0.0);

    // Let the time and level smoothers settle before the burst.
    render_blocks(
        &mut chain,
        blocks_for(rate as usize / 2),
        |_| ([0.0; 2], [0.0; 2], [0.0; 2]),
        |_, _| {},
    );

    let second = rate as usize;
    let mut noise = StereoPink::new(0x5EED_0F0E_C405_0001, 0.25);
    let mut whole = Meter::new();
    let mut mid = Meter::new();
    let mut late = Meter::new();
    let mut frame = 0usize;
    while frame < second * 10 {
        chain.begin_block();
        for _ in 0..BLOCK_FRAMES {
            let input = if frame < second / 2 {
                noise.next()
            } else {
                [0.0; 2]
            };
            chain.process_frame(input, [0.0; 2], [0.0; 2]);
            let pre = chain.pre_limiter;
            whole.push(pre);
            if (second * 5..second * 7).contains(&frame) {
                mid.push(pre);
            } else if (second * 8..second * 10).contains(&frame) {
                late.push(pre);
            }
            frame += 1;
        }
    }

    let metrics = whole.metrics();
    let mid = mid.metrics();
    let late = late.metrics();
    assert_safe(name, &metrics);
    let drift_db = late.peak_dbfs() - mid.peak_dbfs();
    assert!(
        drift_db <= 1.0,
        "{name}: feedback built up {drift_db:.3} dB at {rate} Hz"
    );
    if feedback > 1.0 {
        assert!(
            drift_db >= -1.0,
            "{name}: self-oscillation has not converged ({drift_db:.3} dB) at {rate} Hz"
        );
    }
    assert!(
        late.peak <= 2.0,
        "{name}: self-oscillation peak {:.6} > 2.0 at {rate} Hz",
        late.peak
    );
    assert!(
        late.dc_offset < 0.002,
        "{name}: DC offset {:.6} >= 0.002 at {rate} Hz",
        late.dc_offset
    );
    ScenarioResult {
        name,
        metrics,
        details: vec![format!(
            "feedback={feedback:.2} mode={} mid_peak_dbfs={:.3} late_peak_dbfs={:.3} late_minus_mid_db={drift_db:.3} late_dc_offset={:.6}",
            if clean { "CLEAN" } else { "TAPE" },
            mid.peak_dbfs(),
            late.peak_dbfs(),
            late.dc_offset
        )],
    }
}

/// The Reverb's own wet-return high-pass: with the master return HPF at its 20 Hz minimum, a
/// 60 Hz send comes back at least 12 dB below a 1 kHz send, on both Spring and Room.
fn scenario_reverb_wet_hpf(rate: u32) -> ScenarioResult {
    let rate_f = rate as f32;
    let mut whole = Meter::new();
    let mut details = Vec::new();
    for (reverb_type, label) in [(0.0, "Spring"), (1.0, "Room")] {
        let params = ParamStore::new();
        params.set_bool(ParamId::ECHO_ENABLED, false);
        params.set_bool(ParamId::REVERB_ENABLED, true);
        params.set(ParamId::REVERB_TYPE, reverb_type);
        params.set(ParamId::REVERB_DECAY, 0.3);
        params.set(ParamId::REVERB_DAMPING, 0.3);
        params.set(ParamId::REVERB_TONE, 0.8);
        params.set(ParamId::REVERB_RETURN, 1.0);
        params.set(ParamId::REVERB_PRE_DELAY_MS, 0.0);
        params.set(ParamId::ECHO_TO_REVERB_SEND, 0.0);
        params.set(ParamId::FX_RETURN_HPF_HZ, 20.0);
        params.set(ParamId::FX_RETURN_LEVEL, 1.0);
        params.set_bool(ParamId::FX_RETURN_KILL, false);

        let wet_rms = [60.0f32, 1_000.0].map(|hz| {
            let mut rack = SoundSystemFxRack::new(rate_f);
            rack.set_targets(&params, 0.2);
            for _ in 0..rate as usize / 2 {
                rack.process([0.0; 2], [0.0; 2]);
            }
            let mut steady = Meter::new();
            for frame in 0..rate as usize * 3 {
                let send = sine_frame(frame, rate_f, hz, 0.25);
                let wet = rack.process([0.0; 2], send).wet;
                whole.push(wet);
                if frame >= rate as usize * 2 {
                    steady.push(wet);
                }
            }
            steady.metrics().rms
        });
        let attenuation_db = dbfs(wet_rms[1]) - dbfs(wet_rms[0]);
        assert!(
            wet_rms[1] > 1.0e-4,
            "reverb_wet_hpf_sub_attenuation: {label} 1 kHz wet return is silent at {rate} Hz"
        );
        assert!(
            attenuation_db >= 12.0,
            "reverb_wet_hpf_sub_attenuation: {label} 60 Hz only {attenuation_db:.3} dB below 1 kHz at {rate} Hz"
        );
        details.push(format!(
            "{label}: wet_rms_60hz_dbfs={:.3} wet_rms_1khz_dbfs={:.3} attenuation_db={attenuation_db:.3}",
            dbfs(wet_rms[0]),
            dbfs(wet_rms[1])
        ));
    }
    let metrics = whole.metrics();
    assert_safe("reverb_wet_hpf_sub_attenuation", &metrics);
    ScenarioResult {
        name: "reverb_wet_hpf_sub_attenuation",
        metrics,
        details,
    }
}

/// Room at maximum decay with no damping under 6 s of continuous pink noise: bounded and DC-free.
fn scenario_room_washout(rate: u32) -> ScenarioResult {
    let params = ParamStore::new();
    params.set_bool(ParamId::ECHO_ENABLED, false);
    params.set_bool(ParamId::REVERB_ENABLED, true);
    params.set(ParamId::REVERB_TYPE, 1.0);
    params.set(ParamId::REVERB_DECAY, 1.0);
    params.set(ParamId::REVERB_DAMPING, 0.0);
    params.set(ParamId::REVERB_TONE, 0.8);
    params.set(ParamId::REVERB_RETURN, 1.0);
    params.set(ParamId::ECHO_TO_REVERB_SEND, 0.0);
    params.set(ParamId::FX_RETURN_HPF_HZ, 20.0);
    params.set(ParamId::FX_RETURN_LEVEL, 1.0);
    params.set_bool(ParamId::FX_RETURN_KILL, false);

    let mut rack = SoundSystemFxRack::new(rate as f32);
    rack.set_targets(&params, 0.2);
    for _ in 0..rate as usize / 2 {
        rack.process([0.0; 2], [0.0; 2]);
    }
    let mut noise = StereoPink::new(0x0BAD_C0DE_0000_0001, 0.25);
    let mut whole = Meter::new();
    let mut steady = Meter::new();
    for frame in 0..rate as usize * 6 {
        let wet = rack.process([0.0; 2], noise.next()).wet;
        whole.push(wet);
        if frame >= rate as usize * 2 {
            steady.push(wet);
        }
    }
    let metrics = whole.metrics();
    let steady = steady.metrics();
    assert_safe("room_reverb_washout_dc_stability", &metrics);
    assert!(
        metrics.peak <= 8.0,
        "room_reverb_washout_dc_stability: peak {:.6} > 8.0 at {rate} Hz",
        metrics.peak
    );
    assert!(
        steady.dc_offset < 0.001,
        "room_reverb_washout_dc_stability: DC offset {:.6} >= 0.001 at {rate} Hz",
        steady.dc_offset
    );
    ScenarioResult {
        name: "room_reverb_washout_dc_stability",
        metrics,
        details: vec![format!(
            "Room decay=1.0 damping=0.0 tone=0.8 pink@0.25 for 6 s; steady_dc_offset={:.6} steady_peak_dbfs={:.3}",
            steady.dc_offset,
            steady.peak_dbfs()
        )],
    }
}

// ── Dub Filter, Dub Siren and Mic Voice FX ─────────────────────────────────────────────────

/// Maximum adjacent-sample step allowed across Dub Filter cutoff jumps.
const FILTER_JUMP_MAX_STEP: f64 = 0.15;
/// Highest pre-limiter peak for a 0 dBFS sine through a Q = 10 sweep. An uncompensated filter
/// reaches about +20 dBFS.
const HIGH_Q_MAX_PRE_LIMITER_DBFS: f64 = 15.0;

/// A 0 dBFS 1 kHz sine through LP, HP and BP at Q = 10: a block-rate log sweep from 80 Hz to
/// 12 kHz, then a hold with the cutoff on the tone.
fn scenario_dub_filter_high_q_sweep(rate: u32) -> ScenarioResult {
    const NAME: &str = "dub_filter_high_q_sweep";
    let rate_f = rate as f32;
    let mut whole = Meter::new();
    let mut details = Vec::new();
    for (mode, label) in [(0.0, "LP"), (1.0, "HP"), (2.0, "BP")] {
        let mut chain = MiniChain::new(rate);
        configure_neutral(&mut chain);
        let params = &chain.params;
        params.set_bool(ParamId::FILTER_ENABLED, true);
        params.set(ParamId::FILTER_MODE, mode);
        params.set(ParamId::FILTER_RESONANCE, 10.0);
        params.set(ParamId::FILTER_DRIVE, 0.0);
        params.set(ParamId::FILTER_LFO_DEPTH, 0.0);
        params.set(ParamId::FILTER_MIX, 1.0);
        params.set(ParamId::FILTER_CUTOFF_HZ, 80.0);
        params.set(ParamId::DUB_FILTER_ROUTING, 0.0);

        let mut frame = 0usize;
        render_blocks(
            &mut chain,
            blocks_for(rate as usize / 10),
            |_| {
                let input = sine_frame(frame, rate_f, 1_000.0, 1.0);
                frame += 1;
                (input, [0.0; 2], [0.0; 2])
            },
            |_, _| {},
        );

        let mut pre = Meter::new();
        let sweep_blocks = blocks_for(rate as usize * 3);
        let hold_blocks = blocks_for(rate as usize);
        for block in 0..sweep_blocks + hold_blocks {
            let cutoff = if block < sweep_blocks {
                80.0 * 150.0f32.powf(block as f32 / (sweep_blocks - 1) as f32)
            } else {
                1_000.0
            };
            chain.params.set(ParamId::FILTER_CUTOFF_HZ, cutoff);
            chain.begin_block();
            for _ in 0..BLOCK_FRAMES {
                let input = sine_frame(frame, rate_f, 1_000.0, 1.0);
                frame += 1;
                let out = chain.process_frame(input, [0.0; 2], [0.0; 2]);
                whole.push(out);
                pre.push(chain.pre_limiter);
            }
        }

        let pre = pre.metrics();
        assert_safe(NAME, &pre);
        assert!(
            pre.peak_dbfs() <= HIGH_Q_MAX_PRE_LIMITER_DBFS,
            "{NAME}: {label} pre-limiter peak {:.3} dBFS > {HIGH_Q_MAX_PRE_LIMITER_DBFS} at {rate} Hz",
            pre.peak_dbfs()
        );
        assert!(
            pre.peak > 0.25,
            "{NAME}: {label} filter output is nearly silent at {rate} Hz (peak {:.6})",
            pre.peak
        );
        assert!(
            pre.dc_offset < 0.002,
            "{NAME}: {label} DC offset {:.6} >= 0.002 at {rate} Hz",
            pre.dc_offset
        );
        details.push(format!(
            "{label} Q=10: pre_limiter_peak_dbfs={:.3} pre_limiter_dc_offset={:.6}",
            pre.peak_dbfs(),
            pre.dc_offset
        ));
    }
    let metrics = whole.metrics();
    assert_safe(NAME, &metrics);
    assert_peak_at_or_below(NAME, &metrics, -0.99);
    ScenarioResult {
        name: NAME,
        metrics,
        details,
    }
}

const SIREN_WAVES: [(SirenWaveform, &str); 5] = [
    (SirenWaveform::Sine, "Sine"),
    (SirenWaveform::Square, "Square"),
    (SirenWaveform::Sawtooth, "Sawtooth"),
    (SirenWaveform::Triangle, "Triangle"),
    (SirenWaveform::Reed, "Reed"),
];
/// Largest RMS difference allowed between the loudest and quietest siren waveform.
const SIREN_MAX_RMS_SPREAD_DB: f64 = 4.0;
const SIREN_PITCH_PROBE_HZ: f32 = 330.0;

/// Holds the siren on one waveform with a static pitch and returns the steady-state metrics.
fn steady_siren(rate: u32, waveform: SirenWaveform) -> Metrics {
    let mut siren = Siren::new(rate as f32);
    siren.set_waveform(waveform);
    siren.set_lfo_shape(SirenLfoShape::Sine);
    for _ in 0..rate as usize / 5 {
        siren.process(true, SIREN_PITCH_PROBE_HZ, 0.55, 0.0);
    }
    let mut meter = Meter::new();
    for _ in 0..rate as usize {
        let sample = siren.process(true, SIREN_PITCH_PROBE_HZ, 0.55, 0.0);
        meter.push([sample, sample]);
    }
    meter.metrics()
}

fn scenario_siren_loudness(rate: u32) -> ScenarioResult {
    const NAME: &str = "dub_siren_waveform_loudness";
    let mut details = Vec::new();
    let mut quietest = f64::MAX;
    let mut loudest = f64::MIN;
    let mut combined = Metrics::default();
    for (waveform, label) in SIREN_WAVES {
        let metrics = steady_siren(rate, waveform);
        assert_safe(NAME, &metrics);
        assert!(
            metrics.rms_dbfs() >= -24.0 && metrics.peak <= 0.5,
            "{NAME}: {label} is inaudible or too hot at {rate} Hz (rms {:.3} dBFS, peak {:.6})",
            metrics.rms_dbfs(),
            metrics.peak
        );
        assert!(
            metrics.dc_offset < 0.002,
            "{NAME}: {label} DC offset {:.6} >= 0.002 at {rate} Hz",
            metrics.dc_offset
        );
        quietest = quietest.min(metrics.rms_dbfs());
        loudest = loudest.max(metrics.rms_dbfs());
        details.push(format!(
            "{label}: rms_dbfs={:.3} peak_dbfs={:.3} max_step_delta={:.6}",
            metrics.rms_dbfs(),
            metrics.peak_dbfs(),
            metrics.max_step
        ));
        combined.frames += metrics.frames;
        combined.peak = combined.peak.max(metrics.peak);
        combined.rms = combined.rms.max(metrics.rms);
        combined.dc_offset = combined.dc_offset.max(metrics.dc_offset);
        combined.max_step = combined.max_step.max(metrics.max_step);
        combined.checksum = combined.checksum.rotate_left(13) ^ metrics.checksum;
    }
    let spread = loudest - quietest;
    assert!(
        spread <= SIREN_MAX_RMS_SPREAD_DB,
        "{NAME}: RMS spread {spread:.3} dB > {SIREN_MAX_RMS_SPREAD_DB} dB at {rate} Hz"
    );
    details.push(format!("rms_spread_db={spread:.3}"));
    ScenarioResult {
        name: NAME,
        metrics: combined,
        details,
    }
}

/// Switches waveforms on a held note. `waves` are cycled every 37 ms, which lands the switches on
/// many different oscillator phases.
fn siren_switching(rate: u32, waves: &[SirenWaveform]) -> Metrics {
    let mut siren = Siren::new(rate as f32);
    siren.set_waveform(waves[0]);
    siren.set_lfo_shape(SirenLfoShape::Sine);
    for _ in 0..rate as usize / 5 {
        siren.process(true, SIREN_PITCH_PROBE_HZ, 0.55, 0.0);
    }
    let stage_frames = rate as usize * 37 / 1_000;
    let mut meter = Meter::new();
    for stage in 1..=60 {
        siren.set_waveform(waves[stage % waves.len()]);
        for _ in 0..stage_frames {
            let sample = siren.process(true, SIREN_PITCH_PROBE_HZ, 0.55, 0.0);
            meter.push([sample, sample]);
        }
    }
    meter.metrics()
}

fn scenario_siren_waveform_switch(rate: u32) -> ScenarioResult {
    const NAME: &str = "dub_siren_waveform_switch";
    // Sine and Triangle move slowly on their own, so a hard switch stands out clearly.
    const SMOOTH_MAX_STEP: f64 = 0.05;
    let smooth = siren_switching(rate, &[SirenWaveform::Sine, SirenWaveform::Triangle]);
    assert_safe(NAME, &smooth);
    assert!(
        smooth.max_step <= SMOOTH_MAX_STEP,
        "{NAME}: Sine/Triangle switching max_step_delta {:.6} > {SMOOTH_MAX_STEP} at {rate} Hz",
        smooth.max_step
    );

    // Square and Sawtooth have steep edges of their own: compare against their steady step.
    let steady_max_step = SIREN_WAVES
        .iter()
        .map(|&(waveform, _)| steady_siren(rate, waveform).max_step)
        .fold(0.0, f64::max);
    let waves = SIREN_WAVES.map(|(waveform, _)| waveform);
    let metrics = siren_switching(rate, &waves);
    assert_safe(NAME, &metrics);
    let limit = steady_max_step * 1.15;
    assert!(
        metrics.max_step <= limit && metrics.peak <= 0.5,
        "{NAME}: all-waveform switching max_step_delta {:.6} > {limit:.6} or peak {:.6} > 0.5 at {rate} Hz",
        metrics.max_step,
        metrics.peak
    );
    assert!(
        metrics.dc_offset < 0.002,
        "{NAME}: DC offset {:.6} >= 0.002 at {rate} Hz",
        metrics.dc_offset
    );
    ScenarioResult {
        name: NAME,
        metrics,
        details: vec![
            format!("sine_triangle_switch_max_step_delta={:.6}", smooth.max_step),
            format!("steady_waveform_max_step_delta={steady_max_step:.6}"),
        ],
    }
}

/// Maximum adjacent-sample step allowed through the Mic effects, toggles included.
const MIC_FX_MAX_STEP: f64 = 0.15;

/// Deterministic voice-like tone stack, about 0.4 peak.
fn voice_tone(frame: usize, rate: f32) -> f32 {
    let t = frame as f32 / rate;
    (TAU * 220.0 * t).sin() * 0.2
        + (TAU * 880.0 * t).sin() * 0.15
        + (TAU * 1_760.0 * t).sin() * 0.05
}

/// A bare Mic strip with an open gate, flat EQ and no HPF.
struct MicRig {
    params: ParamStore,
    mic: MicChannel,
    rate: f32,
    frame: usize,
}

impl MicRig {
    fn new(rate: u32) -> Self {
        let params = ParamStore::new();
        params.set_bool(ParamId::MIC_ENABLED, true);
        params.set_bool(ParamId::MIC_MUTE, false);
        params.set_bool(ParamId::MIC_TALKOVER_ENABLED, false);
        params.set(ParamId::MIC_GAIN_DB, 0.0);
        params.set(ParamId::MIC_HPF_HZ, 0.0);
        params.set(ParamId::MIC_EQ_LOW_DB, 0.0);
        params.set(ParamId::MIC_EQ_HIGH_DB, 0.0);
        Self {
            params,
            mic: MicChannel::new(rate as f32),
            rate: rate as f32,
            frame: 0,
        }
    }

    /// Renders at least `frames` frames in whole blocks with the given `PITCH` and `VOICE`.
    fn render(
        &mut self,
        (pitch_st, voice): (f32, f32),
        frames: usize,
        source: fn(usize, f32) -> f32,
        mut sink: impl FnMut(f32),
    ) {
        self.params.set(ParamId::MIC_PITCH_ST, pitch_st);
        self.params.set(ParamId::MIC_VOICE_FILTER, voice);
        for _ in 0..blocks_for(frames) {
            self.mic.set_targets(&self.params, false);
            self.mic.set_voice_fx(pitch_st, voice);
            for _ in 0..BLOCK_FRAMES {
                let input = source(self.frame, self.rate);
                self.frame += 1;
                sink(self.mic.process([input, input]).dry[0]);
            }
        }
    }
}

/// Runs `stages` of 0.25 s each after a clean warm-up and checks the whole metered window.
fn scenario_mic_fx(rate: u32, name: &'static str, stages: &[(f32, f32)]) -> ScenarioResult {
    let mut rig = MicRig::new(rate);
    let second = rate as usize;
    rig.render((0.0, 0.0), second / 5, voice_tone, |_| {});
    // A held setting settles first; a toggle run keeps every transition in the metered window.
    if let [only] = stages {
        rig.render(*only, second / 2, voice_tone, |_| {});
    }
    let mut meter = Meter::new();
    for &stage in stages {
        let frames = if stages.len() == 1 {
            second
        } else {
            second / 4
        };
        rig.render(stage, frames, voice_tone, |sample| {
            meter.push([sample, sample]);
        });
    }
    let metrics = meter.metrics();
    assert_safe(name, &metrics);
    assert!(
        metrics.peak <= 1.5 && metrics.rms_dbfs() >= -30.0,
        "{name}: output is unbounded or nearly silent at {rate} Hz (peak {:.6}, rms {:.3} dBFS)",
        metrics.peak,
        metrics.rms_dbfs()
    );
    assert!(
        metrics.max_step <= MIC_FX_MAX_STEP,
        "{name}: max_step_delta {:.6} > {MIC_FX_MAX_STEP} at {rate} Hz",
        metrics.max_step
    );
    assert!(
        metrics.dc_offset < 0.002,
        "{name}: DC offset {:.6} >= 0.002 at {rate} Hz",
        metrics.dc_offset
    );
    ScenarioResult {
        name,
        metrics,
        details: vec![format!("(pitch_st, voice_filter) stages={stages:?}")],
    }
}

/// DFT power summed in 1 Hz steps over `low_hz..=high_hz`. A band, not one bin, because a delay
/// line pitch shifter spreads a tone into close sidebands.
fn band_power(samples: &[f32], rate: f64, low_hz: u32, high_hz: u32) -> f64 {
    (low_hz..=high_hz)
        .map(|hz| {
            let step = std::f64::consts::TAU * f64::from(hz) / rate;
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for (index, &sample) in samples.iter().enumerate() {
                let (sin, cos) = (step * index as f64).sin_cos();
                re += f64::from(sample) * cos;
                im += f64::from(sample) * sin;
            }
            re * re + im * im
        })
        .sum()
}

/// Proves the effects are really in the path: `PITCH = -4` moves a 440 Hz tone to about 349 Hz,
/// and `VOICE = 1` cuts a 100 Hz tone by at least 6 dB.
fn scenario_mic_fx_response(rate: u32) -> ScenarioResult {
    const NAME: &str = "mic_voice_fx_response";
    let second = rate as usize;
    let mut meter = Meter::new();
    let mut capture = |setting: (f32, f32), source: fn(usize, f32) -> f32| {
        let mut rig = MicRig::new(rate);
        rig.render(setting, second / 2, source, |_| {});
        let mut samples = Vec::with_capacity(second + BLOCK_FRAMES);
        rig.render(setting, second, source, |sample| {
            samples.push(sample);
            meter.push([sample, sample]);
        });
        samples
    };

    let shifted = capture((-4.0, 0.0), |frame, rate| {
        sine_frame(frame, rate, 440.0, 0.4)[0]
    });
    let at_target = band_power(&shifted, f64::from(rate), 320, 380);
    let at_source = band_power(&shifted, f64::from(rate), 410, 470);
    assert!(
        at_target > at_source * 4.0,
        "{NAME}: PITCH=-4 left the tone near 440 Hz at {rate} Hz (target {at_target:.3}, source {at_source:.3})"
    );

    let low_tone: fn(usize, f32) -> f32 = |frame, rate| sine_frame(frame, rate, 100.0, 0.25)[0];
    let rms = |samples: &[f32]| {
        (samples
            .iter()
            .map(|&sample| f64::from(sample).powi(2))
            .sum::<f64>()
            / samples.len() as f64)
            .sqrt()
    };
    let clean_db = dbfs(rms(&capture((0.0, 0.0), low_tone)));
    let voiced_db = dbfs(rms(&capture((0.0, 1.0), low_tone)));
    let reference_db = dbfs(0.25 / std::f64::consts::SQRT_2);
    assert!(
        (clean_db - reference_db).abs() <= 0.5,
        "{NAME}: neutral PITCH/VOICE changed the level ({clean_db:.3} vs {reference_db:.3} dBFS) at {rate} Hz"
    );
    assert!(
        clean_db - voiced_db >= 6.0,
        "{NAME}: VOICE=1 cut 100 Hz by only {:.3} dB at {rate} Hz",
        clean_db - voiced_db
    );

    let metrics = meter.metrics();
    assert_safe(NAME, &metrics);
    ScenarioResult {
        name: NAME,
        metrics,
        details: vec![
            format!(
                "pitch=-4: power_320_380hz_over_410_470hz_db={:.3}",
                10.0 * (at_target / at_source.max(1.0e-12)).log10()
            ),
            format!("100Hz: clean_rms_dbfs={clean_db:.3} voice_1_rms_dbfs={voiced_db:.3}"),
        ],
    }
}

// ── Baseline runner and repeatability probe ────────────────────────────────────────────────

fn run_rate_scenarios(rate: u32) -> Vec<ScenarioResult> {
    let stress_seconds = 4;
    vec![
        scenario_sine(rate, 1.0, "sine_1k_unity_0dbfs"),
        scenario_sine(rate, 2.0, "sine_1k_plus6db_2_0peak"),
        scenario_sine_minus6dbfs(rate),
        scenario_pink_noise(rate),
        scenario_dc_offset_plus_sine(rate),
        scenario_zero_latency_impulse(rate),
        scenario_unit_impulse_dry(rate),
        scenario_unit_impulse_echo(rate),
        scenario_unit_impulse_reverb(rate, false),
        scenario_unit_impulse_reverb(rate, true),
        scenario_dub_filter_cutoff_step(rate),
        scenario_dub_filter_high_q_sweep(rate),
        scenario_siren_loudness(rate),
        scenario_siren_waveform_switch(rate),
        scenario_mic_fx(rate, "mic_pitch_minus4", &[(-4.0, 0.0)]),
        scenario_mic_fx(rate, "mic_voice_full", &[(0.0, 1.0)]),
        scenario_mic_fx(
            rate,
            "mic_pitch_toggle",
            &[(0.0, 0.0), (-4.0, 0.0), (0.0, 0.0), (-4.0, 0.0), (0.0, 0.0)],
        ),
        scenario_mic_fx(
            rate,
            "mic_voice_toggle",
            &[(0.0, 0.0), (0.0, 1.0), (0.0, 0.0), (0.0, 1.0), (0.0, 0.0)],
        ),
        scenario_mic_fx_response(rate),
        scenario_tape_echo_time_step(rate, false),
        scenario_tape_echo_time_step(rate, true),
        scenario_tape_echo_sync_jump(rate, false),
        scenario_tape_echo_sync_jump(rate, true),
        scenario_tape_echo_feedback_stability(rate, 1.0, false, "tape_echo_feedback_100_stability"),
        scenario_tape_echo_feedback_stability(
            rate,
            1.05,
            false,
            "tape_echo_feedback_105_stability",
        ),
        scenario_tape_echo_feedback_stability(
            rate,
            1.05,
            true,
            "tape_echo_feedback_105_stability_clean",
        ),
        scenario_reverb_wet_hpf(rate),
        scenario_room_washout(rate),
        scenario_aux_punch_toggle(rate),
        scenario_worst_case_stress(rate, stress_seconds),
    ]
}

#[test]
fn dsp_bench_phase0_baseline() {
    let mut summary = String::new();
    writeln!(&mut summary, "SLKTR offline DSP bench - Phase 4").unwrap();
    for rate in RATES {
        writeln!(&mut summary, "\nrate_hz={rate}").unwrap();
        for scenario in run_rate_scenarios(rate) {
            assert_safe(scenario.name, &scenario.metrics);
            writeln!(
                &mut summary,
                "  {:<40} peak_dbfs={:>8.3} rms_dbfs={:>8.3} dc_offset={:.6} max_step_delta={:.6} non_finite={} frames={} checksum=0x{:016x}",
                scenario.name,
                scenario.metrics.peak_dbfs(),
                scenario.metrics.rms_dbfs(),
                scenario.metrics.dc_offset,
                scenario.metrics.max_step,
                scenario.metrics.non_finite,
                scenario.metrics.frames,
                scenario.metrics.checksum,
            )
            .unwrap();
            for detail in &scenario.details {
                writeln!(&mut summary, "    {detail}").unwrap();
            }
        }
    }
    println!("{summary}");
    if let Ok(path) = std::env::var("SLKTR_DSP_BENCH_OUT") {
        let path = path.trim();
        if !path.is_empty() {
            std::fs::write(path, &summary).unwrap_or_else(|error| {
                panic!("could not write SLKTR_DSP_BENCH_OUT={path}: {error}");
            });
        }
    }
}

/// Short representative multi-path probe used to assert bit-exact repeatability.
fn run_repeatability_probe(rate: u32) -> (Metrics, Metrics) {
    let rate_f = rate as f32;
    let mut chain = MiniChain::new(rate);
    configure_stress(&mut chain);
    let params = &chain.params;
    params.set(ParamId::ECHO_TIME_MS, 80.0);
    params.set_bool(ParamId::ECHO_SYNC, true);
    params.set(ParamId::ECHO_DIVISION, 2.0);
    params.set(ParamId::TEMPO_BPM, 128.0);
    params.set(ParamId::ECHO_TIME_MODE, 1.0);
    params.set_bool(ParamId::FILTER_ENABLED, true);
    params.set(ParamId::FILTER_MODE, 2.0);
    params.set(ParamId::FILTER_RESONANCE, 3.0);
    params.set(ParamId::FILTER_DRIVE, 0.5);
    params.set(ParamId::FILTER_LFO_DEPTH, 0.8);
    params.set(ParamId::FILTER_LFO_RATE_HZ, 2.0);
    params.set_bool(ParamId::FILTER_LFO_SYNC, false);
    params.set(ParamId::DUB_FILTER_ROUTING, 1.0);
    params.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
    params.set(ParamId::COLOR_FILTER_SWEEP, -0.4);
    params.set_bool(ParamId::BUS_GLUE_ENABLED, true);
    params.set(ParamId::BUS_GLUE_MIX, 0.5);
    params.set(ParamId::MIC_PITCH_ST, -4.0);
    params.set(ParamId::MIC_VOICE_FILTER, 0.6);

    let mut pink = StereoPink::new(0x0123_4567_89AB_CDEF, 0.25);
    let mut meter = Meter::new();
    let mut pre_meter = Meter::new();
    let total_frames = rate as usize / 3;
    let mut frame = 0usize;
    while frame < total_frames {
        if frame == (total_frames / 3).next_multiple_of(BLOCK_FRAMES) {
            chain.params.set(ParamId::ISOLATOR_MODE, 1.0);
            chain.params.set(ParamId::CROSSOVER_SUB_HZ, 250.0);
            chain.params.set(ParamId::CROSSOVER_BASS_HZ, 1_000.0);
            chain.params.set(ParamId::CROSSOVER_MID_HZ, 3_500.0);
            chain.params.set(ParamId::MIC_PITCH_ST, 7.0);
            chain.params.set(ParamId::MIC_VOICE_FILTER, 1.0);
            chain.params.set(ParamId::SIREN_WAVEFORM, 1.0);
            // A CLEAN mode time jump.
            chain.params.set(ParamId::ECHO_DIVISION, 0.0);
        }
        if frame == (total_frames * 2 / 3).next_multiple_of(BLOCK_FRAMES) {
            chain.params.set_bool(ParamId::AUX_PUNCH_ENABLED, false);
            chain.params.set_bool(ParamId::ECHO_PING_PONG, false);
            chain.params.set(ParamId::MIC_PITCH_ST, 0.0);
            chain.params.set(ParamId::MIC_VOICE_FILTER, 0.0);
            chain.params.set(ParamId::SIREN_WAVEFORM, 3.0);
            // Back to TAPE with another time jump.
            chain.params.set(ParamId::ECHO_TIME_MODE, 0.0);
            chain.params.set(ParamId::ECHO_DIVISION, 1.0);
        }
        chain.begin_block();
        let block_frames = BLOCK_FRAMES.min(total_frames - frame);
        for _ in 0..block_frames {
            let deck_a = sine_frame(frame, rate_f, 1_000.0, 0.5);
            let deck_b = pink.next();
            let mic = sine_frame(frame, rate_f, 440.0, 0.4);
            let out = chain.process_frame(deck_a, deck_b, mic);
            meter.push(out);
            pre_meter.push(chain.pre_limiter);
            frame += 1;
        }
    }
    (meter.metrics(), pre_meter.metrics())
}

#[test]
fn dsp_bench_repeatability_is_deterministic() {
    for rate in RATES {
        let first = run_repeatability_probe(rate);
        let second = run_repeatability_probe(rate);
        assert_safe("repeatability_first", &first.0);
        assert_safe("repeatability_pre_limiter", &first.1);
        assert_eq!(first, second, "rate={rate}: output must be bit-exact");
    }
}
