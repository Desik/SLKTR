//! In-engine master clock, tempo/phase sync and TapeEcho clock lock.
//!
//! The clock is evaluated once per audio block from the decks' playhead snapshots. It never
//! allocates: [`MasterClock`] keeps a fixed amount of state, [`ClockBus`] publishes a lock-free
//! latest-value frame for the UI, and [`beat_phase`] reads a shared track analysis in place.
//!
//! Tempo matching is octave-tolerant. A deck whose tempo is half or double the master locks at
//! `1.0x` with a `beat_ratio` of 2 or 0.5 instead of being pitched an octave, and a deck that is
//! genuinely off-tempo (for example 175 BPM against 140 BPM) takes the nearest rate inside
//! `0.5..=2.0`. Phase alignment then uses the master's absolute beat count scaled by that ratio,
//! one bounded alignment seek on sync enable and a small trim afterwards.

use crate::track_meta::{BeatGrid, TrackAnalysis};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

/// `ClockFrame::active_master` value when neither deck is driving the clock.
pub const MASTER_NONE: u8 = 2;

const ORDER: Ordering = Ordering::Relaxed;

/// Octave-constrained sync rate range.
const SYNC_RATE_MIN: f32 = 0.5;
const SYNC_RATE_MAX: f32 = 2.0;
/// Hard bound on the transient phase trim (about 2%).
const PHASE_TRIM_LIMIT: f32 = 0.02;
/// Phase error to trim gain: a 0.08-beat error asks for the full 2%.
const PHASE_TRIM_GAIN: f32 = 0.25;
/// Phase error above which enabling sync seeks instead of trimming.
const PHASE_SEEK_THRESHOLD: f32 = 0.125;
/// Phase error considered locked.
const PHASE_LOCK_THRESHOLD: f32 = 0.02;
/// Slowest forward speed that counts as movement. Below it, and in reverse, the tempo is held.
const MOVING_RATE_MIN: f32 = 0.05;
/// Speeds at which a timecode record can set the tempo.
const TIMECODE_TEMPO_RANGE: std::ops::RangeInclusive<f32> = 0.5..=2.0;
/// A record's speed must stay within this distance for this many blocks to set the tempo.
const TIMECODE_STEADY_RATE: f32 = 0.02;
const TIMECODE_STEADY_BLOCKS: u8 = 16;
/// Tolerance used to find the index of a beat the grid just returned.
const BEAT_MATCH_EPSILON: f64 = 1.0e-9;

// ── UI snapshot ─────────────────────────────────────────────────────────────────────────────

/// One audio-block snapshot of clock state, published for the UI.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClockFrame {
    /// True when a master tempo is available (a deck BPM or the fallback tempo).
    pub available: bool,
    /// 0 = Deck A, 1 = Deck B, [`MASTER_NONE`] = no master.
    pub active_master: u8,
    /// Effective output BPM of the master deck.
    pub master_bpm: f32,
    /// Master beat phase, `0..1`.
    pub master_beat_phase: f32,
    /// Master bar phase, `0..1`.
    pub master_bar_phase: f32,
    /// Effective output BPM per deck after sync.
    pub deck_bpm: [f32; 2],
    /// Per-deck sync intent, mirroring the deck's `SYNC` control.
    pub sync: [bool; 2],
    /// Per-deck key-lock intent, mirroring the deck's `KEY LOCK` control.
    pub key_lock: [bool; 2],
    /// Per-deck phase lock state reported by the clock.
    pub phase_locked: [bool; 2],
    /// Per-deck beat fraction `[0.0, 1.0)` regardless of sync/master election.
    pub deck_beat_phase: [f32; 2],
    /// Per-deck bar fraction `[0.0, 1.0)` regardless of sync/master election.
    pub deck_bar_phase: [f32; 2],
    /// True when the corresponding deck has an active finite beat phase.
    pub deck_phase_available: [bool; 2],
    /// Global TapeEcho clock lock, mirroring `ECHO_CLOCK_SYNC`.
    pub echo_clock_sync: bool,
}

/// Lock-free latest-value clock frame shared between the audio thread and the UI.
///
/// `publish` runs once per audio block with relaxed stores; `snapshot` is a set of relaxed loads
/// and never allocates. A reader can observe a mix of two adjacent blocks, which is harmless for
/// a display snapshot and matches [`super::meter::MeterBus`].
pub struct ClockBus {
    available: AtomicBool,
    active_master: AtomicU8,
    master_bpm: AtomicU32,
    master_beat_phase: AtomicU32,
    master_bar_phase: AtomicU32,
    deck_bpm: [AtomicU32; 2],
    sync: [AtomicBool; 2],
    key_lock: [AtomicBool; 2],
    phase_locked: [AtomicBool; 2],
    deck_beat_phase: [AtomicU32; 2],
    deck_bar_phase: [AtomicU32; 2],
    deck_phase_available: [AtomicBool; 2],
    echo_clock_sync: AtomicBool,
}

impl ClockBus {
    pub fn new() -> Self {
        Self {
            available: AtomicBool::new(false),
            active_master: AtomicU8::new(MASTER_NONE),
            master_bpm: AtomicU32::new(0.0f32.to_bits()),
            master_beat_phase: AtomicU32::new(0.0f32.to_bits()),
            master_bar_phase: AtomicU32::new(0.0f32.to_bits()),
            deck_bpm: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            sync: std::array::from_fn(|_| AtomicBool::new(false)),
            key_lock: std::array::from_fn(|_| AtomicBool::new(false)),
            phase_locked: std::array::from_fn(|_| AtomicBool::new(false)),
            deck_beat_phase: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            deck_bar_phase: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            deck_phase_available: std::array::from_fn(|_| AtomicBool::new(false)),
            echo_clock_sync: AtomicBool::new(false),
        }
    }

    /// Publishes the latest frame. Called once per audio block.
    pub fn publish(&self, frame: ClockFrame) {
        self.master_bpm.store(frame.master_bpm.to_bits(), ORDER);
        self.master_beat_phase
            .store(frame.master_beat_phase.to_bits(), ORDER);
        self.master_bar_phase
            .store(frame.master_bar_phase.to_bits(), ORDER);
        for (slot, bpm) in self.deck_bpm.iter().zip(frame.deck_bpm) {
            slot.store(bpm.to_bits(), ORDER);
        }
        for (slot, value) in self.sync.iter().zip(frame.sync) {
            slot.store(value, ORDER);
        }
        for (slot, value) in self.key_lock.iter().zip(frame.key_lock) {
            slot.store(value, ORDER);
        }
        for (slot, value) in self.phase_locked.iter().zip(frame.phase_locked) {
            slot.store(value, ORDER);
        }
        for (slot, value) in self.deck_beat_phase.iter().zip(frame.deck_beat_phase) {
            slot.store(value.to_bits(), ORDER);
        }
        for (slot, value) in self.deck_bar_phase.iter().zip(frame.deck_bar_phase) {
            slot.store(value.to_bits(), ORDER);
        }
        for (slot, value) in self
            .deck_phase_available
            .iter()
            .zip(frame.deck_phase_available)
        {
            slot.store(value, ORDER);
        }
        self.echo_clock_sync.store(frame.echo_clock_sync, ORDER);
        // The master selector and the availability flag go last so a display poll sees them
        // paired with the newest BPM and phases as often as relaxed ordering allows.
        self.active_master.store(frame.active_master, ORDER);
        self.available.store(frame.available, ORDER);
    }

    /// Reads the latest frame. Never allocates.
    pub fn snapshot(&self) -> ClockFrame {
        ClockFrame {
            available: self.available.load(ORDER),
            active_master: self.active_master.load(ORDER),
            master_bpm: f32::from_bits(self.master_bpm.load(ORDER)),
            master_beat_phase: f32::from_bits(self.master_beat_phase.load(ORDER)),
            master_bar_phase: f32::from_bits(self.master_bar_phase.load(ORDER)),
            deck_bpm: std::array::from_fn(|index| f32::from_bits(self.deck_bpm[index].load(ORDER))),
            sync: std::array::from_fn(|index| self.sync[index].load(ORDER)),
            key_lock: std::array::from_fn(|index| self.key_lock[index].load(ORDER)),
            phase_locked: std::array::from_fn(|index| self.phase_locked[index].load(ORDER)),
            deck_beat_phase: std::array::from_fn(|index| {
                f32::from_bits(self.deck_beat_phase[index].load(ORDER))
            }),
            deck_bar_phase: std::array::from_fn(|index| {
                f32::from_bits(self.deck_bar_phase[index].load(ORDER))
            }),
            deck_phase_available: std::array::from_fn(|index| {
                self.deck_phase_available[index].load(ORDER)
            }),
            echo_clock_sync: self.echo_clock_sync.load(ORDER),
        }
    }
}

impl Default for ClockBus {
    fn default() -> Self {
        Self::new()
    }
}

// ── Clock inputs and corrections ────────────────────────────────────────────────────────────

/// One deck's clock-relevant state at a block boundary.
#[derive(Clone, Copy, Debug)]
pub struct DeckClockInput<'a> {
    pub analysis: Option<&'a TrackAnalysis>,
    pub position_seconds: f64,
    /// Current varispeed including a manual nudge; `1.0` is normal speed.
    pub playback_rate: f32,
    pub playing: bool,
    pub master: bool,
    pub sync: bool,
    pub key_lock: bool,
    pub nudge_active: bool,
}

/// What the clock asks a deck to do for the next block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeckClockCorrection {
    /// Sync tempo multiplier applied in place of the pitch fader, `0.5..=2.0`.
    pub sync_rate: f32,
    /// Bounded transient phase trim added to the sync rate, `-0.02..=0.02`.
    pub phase_trim: f32,
    /// One-shot alignment seek on sync enable.
    pub seek_seconds: Option<f64>,
    /// Effective output BPM after sync (or after varispeed when unsynced).
    pub effective_bpm: f32,
    /// Deck beat phase minus the master-derived target, wrapped to `-0.5..=0.5`.
    pub phase_error_beats: f32,
    /// True when tempo sync is applied.
    pub synced: bool,
    /// True when sync, a beat grid, and a settled phase agree.
    pub phase_locked: bool,
}

impl Default for DeckClockCorrection {
    fn default() -> Self {
        Self {
            sync_rate: 1.0,
            phase_trim: 0.0,
            seek_seconds: None,
            effective_bpm: 0.0,
            phase_error_beats: 0.0,
            synced: false,
            phase_locked: false,
        }
    }
}

/// One block of clock decisions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClockOutput {
    pub frame: ClockFrame,
    pub deck: [DeckClockCorrection; 2],
}

/// Turns a deck's speed into a tempo multiplier that other decks can safely follow.
///
/// A record passes through every speed on its way to a stop. Following it down would leave the
/// synced deck at whatever speed was seen last, so a timecode deck changes the tempo only once
/// its speed is steady. Stopping, reversing and scratching keep the last steady tempo.
#[derive(Clone, Copy)]
struct DeckTempo {
    rate: f32,
    anchor: f32,
    steady_blocks: u8,
}

impl DeckTempo {
    const NORMAL: Self = Self {
        rate: 1.0,
        anchor: 1.0,
        steady_blocks: 0,
    };

    /// Takes one block's speed. Returns true while the tempo is held rather than followed.
    fn update(&mut self, rate: f32, timecode: bool) -> bool {
        if !rate.is_finite()
            || rate < MOVING_RATE_MIN
            || (timecode && !TIMECODE_TEMPO_RANGE.contains(&rate))
        {
            self.steady_blocks = 0;
            return true;
        }
        if !timecode {
            self.rate = rate.clamp(0.25, 4.0);
            self.anchor = self.rate;
            self.steady_blocks = TIMECODE_STEADY_BLOCKS;
            return false;
        }
        if (rate - self.anchor).abs() <= TIMECODE_STEADY_RATE {
            self.steady_blocks = (self.steady_blocks + 1).min(TIMECODE_STEADY_BLOCKS);
        } else {
            self.anchor = rate;
            self.steady_blocks = 0;
        }
        if self.steady_blocks < TIMECODE_STEADY_BLOCKS {
            return true;
        }
        self.rate = rate;
        false
    }
}

// ── Master clock ────────────────────────────────────────────────────────────────────────────

/// Master election, tempo sync and phase sync for both decks.
///
/// The clock owns no heap state. Election is stateless and recalculated every block. The carried
/// state is the previous tempo-sync state, used to detect the sync enable edge, each deck's last
/// usable tempo, and the cached values exposed by the getters.
pub struct MasterClock {
    active_master: u8,
    /// Previous block's applied tempo sync, i.e. the seek edge detector.
    sync_was_on: [bool; 2],
    timecode_driven: [bool; 2],
    tempo: [DeckTempo; 2],
    master_bpm: f32,
    echo_bpm: f32,
}

impl MasterClock {
    pub fn new() -> Self {
        Self {
            active_master: MASTER_NONE,
            sync_was_on: [false; 2],
            timecode_driven: [false; 2],
            tempo: [DeckTempo::NORMAL; 2],
            master_bpm: 0.0,
            echo_bpm: 0.0,
        }
    }

    /// Marks which decks a timecode record is moving. Call before [`Self::update`].
    ///
    /// A timecode deck can be the sync master but never follows another deck, whatever its
    /// `sync` input says.
    pub fn set_timecode_driven(&mut self, timecode_driven: [bool; 2]) {
        self.timecode_driven = timecode_driven;
    }

    /// Resolves the master, tempo sync and phase sync for one audio block.
    ///
    /// `fallback_bpm` is used when neither deck can supply a tempo (normally `TEMPO_BPM`).
    /// `echo_clock_sync` is mirrored into the frame; it selects the echo tempo source in the
    /// engine, not here.
    pub fn update(
        &mut self,
        inputs: [DeckClockInput<'_>; 2],
        fallback_bpm: f32,
        echo_clock_sync: bool,
    ) -> ClockOutput {
        let deck_bpm: [Option<f32>; 2] =
            std::array::from_fn(|index| analysis_bpm(inputs[index].analysis));
        let tempo_held: [bool; 2] = std::array::from_fn(|index| {
            self.tempo[index].update(inputs[index].playback_rate, self.timecode_driven[index])
        });
        let active_master = elect_master(&inputs, &deck_bpm);
        let master_held = tempo_held
            .get(usize::from(active_master))
            .is_some_and(|held| *held);
        let master_bpm = match active_master {
            MASTER_NONE => 0.0,
            index => match deck_bpm[index as usize] {
                Some(bpm) => bpm * self.tempo[index as usize].rate,
                None => sanitize_fallback_bpm(fallback_bpm),
            },
        };
        let master_phase = if active_master == MASTER_NONE {
            None
        } else {
            let input = &inputs[active_master as usize];
            input
                .analysis
                .and_then(|analysis| beat_phase(analysis, input.position_seconds))
        };

        let mut deck = [DeckClockCorrection::default(); 2];
        for index in 0..2 {
            let input = &inputs[index];
            let is_master = index as u8 == active_master;
            let base_bpm = deck_bpm[index];
            // An unsynced deck reports its own varispeed output; the master and every synced
            // deck report the tempo the clock matches them to.
            let mut correction = DeckClockCorrection {
                effective_bpm: base_bpm.map_or(0.0, |bpm| bpm * self.tempo[index].rate),
                ..DeckClockCorrection::default()
            };

            let mut synced = false;
            if !is_master
                && input.sync
                && !self.timecode_driven[index]
                && master_bpm > 0.0
                && let Some(base_bpm) = base_bpm.filter(|bpm| *bpm > 0.0)
            {
                let sync_rate = octave_sync_rate(master_bpm / base_bpm);
                correction.sync_rate = sync_rate;
                correction.effective_bpm = base_bpm * sync_rate;
                synced = true;
            }
            correction.synced = synced;

            // A stopped or scratching master has no usable phase: keep the tempo and wait.
            if synced
                && !master_held
                && let (Some(base_bpm), Some(master_phase), Some(deck_phase)) = (
                    base_bpm,
                    master_phase,
                    input
                        .analysis
                        .and_then(|analysis| beat_phase(analysis, input.position_seconds)),
                )
            {
                let beat_ratio = master_bpm / correction.effective_bpm;
                if beat_ratio.is_finite() && beat_ratio > 0.0 {
                    let target = fract(master_phase.absolute_beats / f64::from(beat_ratio)) as f32;
                    let phase_error = wrap_half(deck_phase.beat_fraction - target);
                    correction.phase_error_beats = phase_error;
                    if input.nudge_active {
                        // A manual bend owns the deck speed; the clock only keeps tempo.
                        correction.phase_trim = 0.0;
                    } else if !self.sync_was_on[index] && phase_error.abs() > PHASE_SEEK_THRESHOLD {
                        // One-shot alignment on sync enable: move by the wrapped error,
                        // which is the shortest way to the nearest phase-aligned beat.
                        let beat_seconds = 60.0 / f64::from(base_bpm);
                        let target_position =
                            input.position_seconds - f64::from(phase_error) * beat_seconds;
                        correction.seek_seconds = Some(target_position.max(0.0));
                    } else {
                        correction.phase_trim = (-phase_error * PHASE_TRIM_GAIN)
                            .clamp(-PHASE_TRIM_LIMIT, PHASE_TRIM_LIMIT);
                        correction.phase_locked = phase_error.abs() < PHASE_LOCK_THRESHOLD;
                    }
                }
            }

            // Sync switched on during a hold keeps its alignment seek for when the hold ends.
            self.sync_was_on[index] = synced && (self.sync_was_on[index] || !master_held);
            deck[index] = correction;
        }

        let deck_phases: [Option<BeatPhase>; 2] = std::array::from_fn(|index| {
            inputs[index]
                .analysis
                .and_then(|analysis| beat_phase(analysis, inputs[index].position_seconds))
        });

        let frame = ClockFrame {
            available: active_master != MASTER_NONE && master_bpm > 0.0,
            active_master,
            master_bpm,
            master_beat_phase: master_phase.map_or(0.0, |phase| phase.beat_fraction),
            master_bar_phase: master_phase.map_or(0.0, |phase| phase.bar_fraction),
            deck_bpm: [deck[0].effective_bpm, deck[1].effective_bpm],
            sync: [inputs[0].sync, inputs[1].sync],
            key_lock: [inputs[0].key_lock, inputs[1].key_lock],
            phase_locked: [deck[0].phase_locked, deck[1].phase_locked],
            deck_beat_phase: [
                deck_phases[0].map_or(0.0, |phase| phase.beat_fraction),
                deck_phases[1].map_or(0.0, |phase| phase.beat_fraction),
            ],
            deck_bar_phase: [
                deck_phases[0].map_or(0.0, |phase| phase.bar_fraction),
                deck_phases[1].map_or(0.0, |phase| phase.bar_fraction),
            ],
            deck_phase_available: [deck_phases[0].is_some(), deck_phases[1].is_some()],
            echo_clock_sync,
        };

        self.active_master = active_master;
        self.master_bpm = master_bpm;
        // Echo follows the mode it is in: with no master BPM the engine keeps TEMPO_BPM.
        self.echo_bpm = if frame.available { master_bpm } else { 0.0 };

        ClockOutput { frame, deck }
    }

    #[cfg(test)]
    pub fn reset(&mut self) {
        self.active_master = MASTER_NONE;
        self.sync_was_on = [false; 2];
        self.timecode_driven = [false; 2];
        self.tempo = [DeckTempo::NORMAL; 2];
        self.master_bpm = 0.0;
        self.echo_bpm = 0.0;
    }

    #[cfg(test)]
    pub fn active_master(&self) -> u8 {
        self.active_master
    }

    #[cfg(test)]
    pub fn master_bpm(&self) -> f32 {
        self.master_bpm
    }

    /// Master tempo for the TapeEcho, or `0.0` when no master is available.
    pub fn echo_bpm(&self) -> f32 {
        self.echo_bpm
    }
}

impl Default for MasterClock {
    fn default() -> Self {
        Self::new()
    }
}

/// Elects the deck that drives the clock.
///
/// Explicit `master` flags win. Two explicit flags prefer a playing deck with a BPM, then Deck A.
/// With no flags a playing deck with a BPM wins, then Deck A, then Deck B. When the elected deck
/// cannot supply a BPM the other deck takes over if it can; [`MASTER_NONE`] is only returned when
/// neither deck has anything loaded or playing.
fn elect_master(inputs: &[DeckClockInput<'_>; 2], deck_bpm: &[Option<f32>; 2]) -> u8 {
    let playing_with_bpm = [
        inputs[0].playing && deck_bpm[0].is_some(),
        inputs[1].playing && deck_bpm[1].is_some(),
    ];
    let has_analysis = [inputs[0].analysis.is_some(), inputs[1].analysis.is_some()];

    let mut active = if inputs[0].master && inputs[1].master {
        if playing_with_bpm[1] && !playing_with_bpm[0] {
            1
        } else {
            0
        }
    } else if inputs[0].master {
        0
    } else if inputs[1].master {
        1
    } else if playing_with_bpm[0] {
        0
    } else if playing_with_bpm[1] {
        1
    } else if has_analysis[0] {
        0
    } else if has_analysis[1] {
        1
    } else {
        MASTER_NONE
    };

    // An elected deck without a tempo cannot drive sync; hand the clock to the other deck rather
    // than reporting a master that has no beat grid to follow.
    if active != MASTER_NONE && deck_bpm[active as usize].is_none() {
        let other = 1 - active as usize;
        if deck_bpm[other].is_some() {
            active = other as u8;
        }
    }
    active
}

// ── Beat phase ──────────────────────────────────────────────────────────────────────────────

/// Beat and bar phase of a track at a playhead position.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BeatPhase {
    /// Signed beat count from the first beat.
    pub absolute_beats: f64,
    /// `0..1` phase inside the current beat.
    pub beat_fraction: f32,
    /// `0..1` phase inside the current bar.
    pub bar_fraction: f32,
    pub beats_per_bar: f32,
}

/// Beat and bar phase for `position_seconds`, using the analysis' effective BPM.
///
/// Returns `None` when the track has no valid tempo, no beat grid or a non-finite position.
/// Constant grids derive the phase from BPM plus `first_beat_seconds`; variable grids follow the
/// explicit beat times and their local interval. No allocation.
pub fn beat_phase(analysis: &TrackAnalysis, position_seconds: f64) -> Option<BeatPhase> {
    if !position_seconds.is_finite() {
        return None;
    }
    let bpm = analysis.effective_bpm()?;
    if !bpm.is_finite() || bpm <= 0.0 {
        return None;
    }
    let grid = analysis.beat_grid.as_ref()?;
    if grid.is_empty() {
        return None;
    }
    let beat_anchor = grid.first_beat_seconds;
    if !beat_anchor.is_finite() {
        return None;
    }

    let absolute_beats = beat_position(grid, bpm, position_seconds)?;
    let beats_per_bar = {
        let beats_per_bar = grid.beats_per_bar();
        if beats_per_bar.is_finite() && beats_per_bar >= 1.0 {
            beats_per_bar
        } else {
            4.0
        }
    };
    // A known downbeat offset defines the bar; otherwise the first beat is bar beat zero.
    let bar_anchor = if analysis.downbeat_offset.is_finite() {
        analysis.downbeat_offset
    } else {
        beat_anchor
    };
    let bar_beats = beat_position(grid, bpm, bar_anchor).unwrap_or(0.0);
    let beat_fraction = absolute_beats.rem_euclid(1.0);
    let bar_fraction = ((absolute_beats - bar_beats) / beats_per_bar).rem_euclid(1.0);

    Some(BeatPhase {
        absolute_beats,
        beat_fraction: clamp_unit(beat_fraction),
        bar_fraction: clamp_unit(bar_fraction),
        beats_per_bar: beats_per_bar as f32,
    })
}

/// Signed beat position at `seconds`, relative to the first beat.
fn beat_position(grid: &BeatGrid, bpm: f64, seconds: f64) -> Option<f64> {
    if !seconds.is_finite() {
        return None;
    }
    let anchored = |interval: f64| -> Option<f64> {
        if !interval.is_finite() || interval <= 0.0 {
            return None;
        }
        let anchor = grid.first_beat_seconds;
        if !anchor.is_finite() {
            return None;
        }
        let beats = (seconds - anchor) / interval;
        beats.is_finite().then_some(beats)
    };
    if grid.is_constant() || grid.beats.is_empty() {
        return anchored(60.0 / bpm);
    }

    // A variable grid is authoritative for both the beat index and the local interval.
    let beats = grid.beats.as_slice();
    let nearest = grid.nearest_beat_seconds(seconds)?;
    let index = beats
        .iter()
        .position(|beat| (*beat - nearest).abs() <= BEAT_MATCH_EPSILON)?;
    let interval = local_beat_interval(beats, index, 60.0 / bpm);
    let position = index as f64 + (seconds - nearest) / interval;
    position.is_finite().then_some(position)
}

/// Local beat interval around `index`, falling back to the tempo-derived interval.
fn local_beat_interval(beats: &[f64], index: usize, fallback: f64) -> f64 {
    let current = beats.get(index).copied();
    let previous = index
        .checked_sub(1)
        .and_then(|slot| beats.get(slot))
        .copied();
    let next = beats.get(index + 1).copied();
    let candidate = match (current, previous, next) {
        (Some(_), Some(previous), Some(next)) => (next - previous) / 2.0,
        (Some(current), Some(previous), None) => current - previous,
        (Some(current), None, Some(next)) => next - current,
        _ => 0.0,
    };
    if candidate.is_finite() && candidate > 0.0 {
        candidate
    } else {
        fallback
    }
}

// ── Helpers ─────────────────────────────────────────────────────────────────────────────────

/// Effective BPM of a deck's analysis, or `None` when it has no usable tempo.
fn analysis_bpm(analysis: Option<&TrackAnalysis>) -> Option<f32> {
    let bpm = analysis?.effective_bpm()?;
    if bpm.is_finite() && bpm > 0.0 {
        Some(bpm as f32)
    } else {
        None
    }
}

fn sanitize_fallback_bpm(bpm: f32) -> f32 {
    if bpm.is_finite() && bpm > 0.0 {
        bpm
    } else {
        0.0
    }
}

/// Picks the octave-shifted sync rate closest to `1.0x` inside `0.5..=2.0`.
///
/// Candidates are `raw * 2^k`. The comparison is on `|ln(rate)|`, so half-time and double-time
/// matches cost the same relative pitch shift. Ties resolve toward the lower rate because the
/// candidate scan walks `k` upwards and only a strictly faster candidate can win.
fn octave_sync_rate(raw: f32) -> f32 {
    if !raw.is_finite() || raw <= 0.0 {
        return 1.0;
    }
    let mut best = 1.0;
    let mut best_speed = f32::INFINITY;
    for octave in -6..=6 {
        let candidate = raw * 2.0_f32.powi(octave);
        if !(SYNC_RATE_MIN..=SYNC_RATE_MAX).contains(&candidate) {
            continue;
        }
        let speed = candidate.ln().abs();
        if speed < best_speed {
            best_speed = speed;
            best = candidate;
        }
    }
    best
}

/// Wraps a beat fraction difference into `-0.5..=0.5`.
fn wrap_half(value: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    // `round` rounds half away from zero, so an exact half beat lands on `0.5`; fold that one
    // back to `-0.5` instead of clamping, which would flip the sign of the correction.
    let mut wrapped = value - value.round();
    if wrapped >= 0.5 {
        wrapped -= 1.0;
    }
    wrapped
}

fn fract(value: f64) -> f64 {
    if value.is_finite() {
        value.rem_euclid(1.0)
    } else {
        0.0
    }
}

fn clamp_unit(value: f64) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::BpmMultiplier;

    fn analyzed(bpm: f64, first_beat: f64) -> TrackAnalysis {
        let mut analysis = TrackAnalysis::default();
        analysis.set_bpm(bpm, 0.9);
        analysis.beat_grid = BeatGrid::constant(bpm, first_beat);
        analysis
    }

    fn tempo_only(bpm: f64) -> TrackAnalysis {
        let mut analysis = TrackAnalysis::default();
        analysis.set_bpm(bpm, 0.9);
        analysis
    }

    fn input<'a>(
        analysis: Option<&'a TrackAnalysis>,
        position_seconds: f64,
        master: bool,
        sync: bool,
    ) -> DeckClockInput<'a> {
        DeckClockInput {
            analysis,
            position_seconds,
            playback_rate: 1.0,
            playing: true,
            master,
            sync,
            key_lock: false,
            nudge_active: false,
        }
    }

    fn sync_pair<'a>(
        deck: &'a TrackAnalysis,
        deck_position: f64,
        master: &'a TrackAnalysis,
        master_position: f64,
        sync: bool,
    ) -> [DeckClockInput<'a>; 2] {
        [
            input(Some(deck), deck_position, false, sync),
            input(Some(master), master_position, true, false),
        ]
    }

    #[test]
    fn beat_phase_maps_grids_and_rejects_missing_data() {
        {
            // Beat phase maps constant and variable grids.
            // 120 BPM, first beat at 0.1 s: one beat every 0.5 s. The downbeat sits on the first beat.
            let mut analysis = analyzed(120.0, 0.1);
            analysis.downbeat_offset = 0.1;
            let phase = beat_phase(&analysis, 0.35).unwrap();
            assert!(
                (phase.absolute_beats - 0.5).abs() < 1.0e-9,
                "constant grid absolute beats"
            );
            assert!(
                (phase.beat_fraction - 0.5).abs() < 1.0e-6,
                "constant grid beat fraction"
            );
            assert!(
                (phase.beats_per_bar - 4.0).abs() < 1.0e-9,
                "constant grid defaults to 4/4"
            );

            // A half beat before the anchor is still inside the previous beat.
            let before = beat_phase(&analysis, 0.0).unwrap();
            assert!(
                before.absolute_beats < 0.0,
                "before anchor should be negative beats"
            );
            assert!(
                (before.beat_fraction - 0.8).abs() < 1.0e-6,
                "before anchor beat fraction"
            );

            let second = beat_phase(&analysis, 1.35).unwrap();
            assert!(
                (second.absolute_beats - 2.5).abs() < 1.0e-9,
                "second anchor absolute beats"
            );
            assert!(
                (second.beat_fraction - 0.5).abs() < 1.0e-6,
                "second anchor beat fraction"
            );
            assert!(
                (second.bar_fraction - 0.625).abs() < 1.0e-6,
                "second anchor bar fraction"
            );

            let mut analysis = analyzed(60.0, 0.0);
            let normal = beat_phase(&analysis, 0.75).unwrap();
            assert!(
                (normal.absolute_beats - 0.75).abs() < 1.0e-9,
                "normal multiplier absolute beats"
            );
            assert!(
                (normal.beat_fraction - 0.75).abs() < 1.0e-6,
                "normal multiplier beat fraction"
            );

            analysis.bpm_multiplier = BpmMultiplier::Double;
            let doubled = beat_phase(&analysis, 0.75).unwrap();
            assert!(
                (doubled.absolute_beats - 1.5).abs() < 1.0e-9,
                "double-time multiplier absolute beats"
            );
            assert!(
                (doubled.beat_fraction - 0.5).abs() < 1.0e-6,
                "double-time multiplier beat fraction"
            );

            analysis.bpm_multiplier = BpmMultiplier::Half;
            let halved = beat_phase(&analysis, 0.75).unwrap();
            assert!(
                (halved.absolute_beats - 0.375).abs() < 1.0e-9,
                "half-time multiplier absolute beats"
            );

            let mut analysis = analyzed(120.0, 0.0);
            // Two beats in, a bar anchored 0.25 s (half a beat) after the first beat.
            analysis.downbeat_offset = 0.25;
            let phase = beat_phase(&analysis, 1.0).unwrap();
            assert!(
                (phase.absolute_beats - 2.0).abs() < 1.0e-9,
                "downbeat offset should not shift beats"
            );
            assert!(
                (phase.bar_fraction - 0.375).abs() < 1.0e-6,
                "downbeat offset should shift bar phase"
            );

            // No downbeat offset means the first beat is the bar anchor.
            analysis.downbeat_offset = f64::NAN;
            let anchored = beat_phase(&analysis, 1.0).unwrap();
            assert!(
                (anchored.bar_fraction - 0.5).abs() < 1.0e-6,
                "NaN downbeat offset should fall back to first beat"
            );

            let mut analysis = TrackAnalysis::default();
            analysis.set_bpm(120.0, 0.9);
            analysis.beat_grid = Some(BeatGrid::variable(
                120.0,
                0.0,
                vec![0.0, 0.51, 1.02, 1.55],
                vec![0.0, 2.04],
                vec![0.0],
            ));

            let on_beat = beat_phase(&analysis, 0.51).unwrap();
            assert!(
                (on_beat.absolute_beats - 1.0).abs() < 1.0e-9,
                "variable grid on-beat absolute beats"
            );
            assert!(
                on_beat.beat_fraction.abs() < 1.0e-6,
                "variable grid on-beat fraction"
            );
            assert!(
                (on_beat.beats_per_bar - 4.0).abs() < 1.0e-9,
                "variable grid meter"
            );

            let between = beat_phase(&analysis, 0.765).unwrap();
            assert!(
                (between.absolute_beats - 1.5).abs() < 1.0e-9,
                "variable grid between-beat absolute beats"
            );
            assert!(
                (between.beat_fraction - 0.5).abs() < 1.0e-6,
                "variable grid between-beat fraction"
            );
            assert!(
                (between.bar_fraction - 0.375).abs() < 1.0e-6,
                "variable grid between-beat bar fraction"
            );

            // Extrapolation past the end of the grid stays finite.
            let after = beat_phase(&analysis, 2.5).unwrap();
            assert!(
                after.absolute_beats.is_finite(),
                "extrapolated beats must stay finite"
            );
            assert!(
                (0.0..=1.0).contains(&after.beat_fraction),
                "extrapolated beat fraction out of range: {}",
                after.beat_fraction
            );
            assert!(
                (0.0..=1.0).contains(&after.bar_fraction),
                "extrapolated bar fraction out of range: {}",
                after.bar_fraction
            );

            // A single downbeat cannot imply a meter, so four beats per bar is used.
            let mut sparse = analysis.clone();
            sparse.beat_grid = Some(BeatGrid::variable(120.0, 0.0, vec![0.0], vec![0.0], vec![]));
            let meter = beat_phase(&sparse, 0.25).unwrap();
            assert!(
                (meter.beats_per_bar - 4.0).abs() < 1.0e-9,
                "sparse grid should default to four beats per bar"
            );
            assert!(
                (0.0..=1.0).contains(&meter.beat_fraction),
                "sparse grid beat fraction out of range: {}",
                meter.beat_fraction
            );
        }
        {
            // Beat phase rejects missing tempo grid and position.
            assert!(beat_phase(&TrackAnalysis::default(), 1.0).is_none());

            let mut no_grid = tempo_only(120.0);
            no_grid.beat_grid = None;
            assert!(beat_phase(&no_grid, 1.0).is_none());

            let grid = analyzed(120.0, 0.0);
            assert!(beat_phase(&grid, f64::NAN).is_none());
            assert!(beat_phase(&grid, f64::INFINITY).is_none());

            let mut zero = analyzed(120.0, 0.0);
            zero.bpm = Some(0.0);
            assert!(beat_phase(&zero, 1.0).is_none());

            // A blank grid still has no usable anchor interval.
            let mut empty = TrackAnalysis::default();
            empty.set_bpm(120.0, 0.9);
            empty.beat_grid = Some(BeatGrid::default());
            assert!(beat_phase(&empty, 1.0).is_none());
        }
    }

    #[test]
    fn sync_rate_and_master_election() {
        {
            // Sync rate locks half time double time and nearest octave.
            let deck = analyzed(70.0, 0.0);
            let master = analyzed(140.0, 0.0);
            let mut clock = MasterClock::new();
            // Both started together: 3 s is 7 master beats and 3.5 deck beats, i.e. one deck beat
            // every second master beat.
            let output = clock.update(sync_pair(&deck, 3.0, &master, 3.0, true), 120.0, false);

            assert_eq!(output.frame.active_master, 1);
            assert!(
                (output.frame.master_bpm - 140.0).abs() < 1.0e-6,
                "half-time master BPM"
            );
            assert!(
                (output.deck[0].sync_rate - 1.0).abs() < 1.0e-9,
                "half-time deck should lock at native speed"
            );
            assert!(
                (output.deck[0].effective_bpm - 70.0).abs() < 1.0e-6,
                "half-time effective BPM"
            );
            assert!(output.deck[0].synced, "half-time deck should be synced");
            assert_eq!(output.deck[0].seek_seconds, None);
            assert!(
                (output.deck[0].phase_error_beats).abs() < 1.0e-6,
                "half-time phase error"
            );
            // The beat ratio of 2 is the every-other-master-beat target.
            let beat_ratio = output.frame.master_bpm / output.deck[0].effective_bpm;
            assert!((beat_ratio - 2.0).abs() < 1.0e-6, "half-time beat ratio");
            assert!(output.deck[0].phase_locked, "half-time phase lock");

            let deck = analyzed(174.0, 0.0);
            let master = analyzed(87.0, 0.0);
            let mut clock = MasterClock::new();
            // 4 s is 5.8 master beats and 11.6 deck beats: half a master beat per deck beat.
            let output = clock.update(sync_pair(&deck, 4.0, &master, 4.0, true), 120.0, false);

            assert!(
                (output.deck[0].sync_rate - 1.0).abs() < 1.0e-9,
                "double-time deck should lock at native speed"
            );
            assert!(
                (output.deck[0].effective_bpm - 174.0).abs() < 1.0e-6,
                "double-time effective BPM"
            );
            let beat_ratio = output.frame.master_bpm / output.deck[0].effective_bpm;
            assert!((beat_ratio - 0.5).abs() < 1.0e-6, "double-time beat ratio");
            assert!(
                (output.deck[0].phase_error_beats).abs() < 1.0e-6,
                "double-time phase error"
            );
            // The target is fract(master_beats / 0.5) = fract(11.6) = 0.6, matching the deck.
            assert!(
                (output.frame.master_beat_phase - 0.8).abs() < 1.0e-6,
                "double-time master beat phase"
            );
            assert!(output.deck[0].phase_locked, "double-time phase lock");

            let mut clock = MasterClock::new();
            let deck = analyzed(175.0, 0.0);
            let master = analyzed(140.0, 0.0);
            let output = clock.update(sync_pair(&deck, 0.0, &master, 0.0, true), 120.0, false);
            assert!(
                (output.deck[0].sync_rate - 0.8).abs() < 1.0e-6,
                "nearest octave rate for 175 vs 140"
            );
            assert!(
                (output.deck[0].effective_bpm - 140.0).abs() < 1.0e-4,
                "effective BPM for 175 vs 140"
            );

            clock.reset();
            let deck = analyzed(60.0, 0.0);
            let master = analyzed(120.0, 0.0);
            let output = clock.update(sync_pair(&deck, 0.0, &master, 0.0, true), 120.0, false);
            assert!(
                (output.deck[0].sync_rate - 1.0).abs() < 1.0e-9,
                "nearest octave rate for 60 vs 120"
            );
            assert!(
                (output.deck[0].effective_bpm - 60.0).abs() < 1.0e-6,
                "effective BPM for 60 vs 120"
            );

            // 105 against 140 is exactly 0.75; 140 against 105 is 4/3, still inside the range.
            clock.reset();
            let deck = analyzed(105.0, 0.0);
            let master = analyzed(140.0, 0.0);
            let output = clock.update(sync_pair(&deck, 0.0, &master, 0.0, true), 120.0, false);
            assert!(
                (output.deck[0].sync_rate - 4.0 / 3.0).abs() < 1.0e-6,
                "nearest octave rate for 105 vs 140"
            );
        }
        {
            // Master election handles flags playback handoff and fallback.
            let a = analyzed(140.0, 0.0);
            let b = analyzed(128.0, 0.0);
            let mut clock = MasterClock::new();

            // Both explicit: the playing deck wins when only one is playing.
            let output = clock.update(
                [
                    DeckClockInput {
                        playing: false,
                        master: true,
                        ..input(Some(&a), 0.0, true, false)
                    },
                    input(Some(&b), 0.0, true, false),
                ],
                120.0,
                false,
            );
            assert_eq!(output.frame.active_master, 1, "playing deck should win");

            // Both explicit and only Deck A playing: Deck A.
            let output = clock.update(
                [
                    input(Some(&a), 0.0, true, false),
                    DeckClockInput {
                        playing: false,
                        ..input(Some(&b), 0.0, true, false)
                    },
                ],
                120.0,
                false,
            );
            assert_eq!(
                output.frame.active_master, 0,
                "only playing explicit deck should win"
            );

            // Both explicit and both playing: Deck A.
            let output = clock.update(
                [
                    input(Some(&a), 0.0, true, false),
                    input(Some(&b), 0.0, true, false),
                ],
                120.0,
                false,
            );
            assert_eq!(
                output.frame.active_master, 0,
                "both explicit playing falls back to deck A"
            );

            // A single explicit flag wins over a playing peer.
            let output = clock.update(
                [
                    input(Some(&a), 0.0, true, false),
                    input(Some(&b), 0.0, false, false),
                ],
                120.0,
                false,
            );
            assert_eq!(
                output.frame.active_master, 0,
                "single explicit flag should win over playing peer"
            );

            // No flags: a playing deck with a tempo wins even when it is Deck B.
            let output = clock.update(
                [
                    DeckClockInput {
                        playing: false,
                        ..input(Some(&a), 0.0, false, false)
                    },
                    input(Some(&b), 0.0, false, false),
                ],
                120.0,
                false,
            );
            assert_eq!(
                output.frame.active_master, 1,
                "playing deck B should win when unmarked"
            );
            assert!(
                (output.frame.master_bpm - 128.0).abs() < 1.0e-6,
                "playing deck B should supply master tempo"
            );

            // No flags and nothing playing: Deck A when it has analysis.
            let output = clock.update(
                [
                    DeckClockInput {
                        playing: false,
                        ..input(Some(&a), 0.0, false, false)
                    },
                    DeckClockInput {
                        playing: false,
                        ..input(Some(&b), 0.0, false, false)
                    },
                ],
                120.0,
                false,
            );
            assert_eq!(
                output.frame.active_master, 0,
                "idle decks should default to deck A"
            );

            // Nothing loaded at all: no master.
            let output = clock.update(
                [
                    DeckClockInput {
                        playing: false,
                        ..input(None, 0.0, false, false)
                    },
                    DeckClockInput {
                        playing: false,
                        ..input(None, 0.0, false, false)
                    },
                ],
                120.0,
                false,
            );
            assert_eq!(
                output.frame.active_master, MASTER_NONE,
                "no loaded deck means no master"
            );
            assert_eq!(output.frame.master_bpm, 0.0, "no master means zero BPM");
            assert!(!output.frame.available, "no master should be unavailable");
            assert_eq!(clock.echo_bpm(), 0.0, "no master means zero echo BPM");

            // Deck A is explicitly master but has no analysis; Deck B carries the tempo.
            let b = analyzed(140.0, 0.0);
            let mut clock = MasterClock::new();
            let output = clock.update(
                [
                    input(None, 0.0, true, false),
                    input(Some(&b), 0.0, false, false),
                ],
                120.0,
                false,
            );
            assert_eq!(
                output.frame.active_master, 1,
                "election should hand off when elected deck has no tempo"
            );
            assert!(
                (output.frame.master_bpm - 140.0).abs() < 1.0e-6,
                "handoff master BPM"
            );
            assert!(output.frame.available, "handoff clock should be available");
            assert_eq!(clock.active_master(), 1, "handoff active master");
            assert!(
                (clock.master_bpm() - 140.0).abs() < 1.0e-6,
                "handoff clock master BPM"
            );
            assert!(
                (clock.echo_bpm() - 140.0).abs() < 1.0e-6,
                "handoff echo BPM"
            );

            // Both decks are loaded but neither has a measured tempo.
            let a = TrackAnalysis::default();
            let b = TrackAnalysis::default();
            let mut clock = MasterClock::new();
            let output = clock.update(
                [
                    input(Some(&a), 0.0, false, false),
                    input(Some(&b), 0.0, false, false),
                ],
                126.0,
                true,
            );
            assert_eq!(
                output.frame.active_master, 0,
                "fallback tempo without measured BPM picks deck A"
            );
            assert!(
                (output.frame.master_bpm - 126.0).abs() < 1.0e-6,
                "fallback master BPM"
            );
            assert!(output.frame.available, "fallback clock should be available");
            assert!(
                output.frame.echo_clock_sync,
                "fallback should keep echo clock sync"
            );
            assert!(
                (clock.echo_bpm() - 126.0).abs() < 1.0e-6,
                "fallback echo BPM"
            );
            assert_eq!(
                output.deck[0].effective_bpm, 0.0,
                "deck without tempo has no effective BPM"
            );
            assert!(
                !output.deck[0].synced,
                "deck without tempo cannot sync to fallback"
            );

            // A nonsensical fallback leaves the clock unavailable.
            let output = clock.update(
                [
                    input(Some(&a), 0.0, false, false),
                    input(Some(&b), 0.0, false, false),
                ],
                0.0,
                false,
            );
            assert_eq!(
                output.frame.master_bpm, 0.0,
                "zero fallback leaves master BPM at zero"
            );
            assert!(
                !output.frame.available,
                "invalid fallback leaves clock unavailable"
            );

            clock.reset();
            assert_eq!(clock.active_master(), MASTER_NONE, "reset active master");
            assert_eq!(clock.master_bpm(), 0.0, "reset master BPM");
            assert_eq!(clock.echo_bpm(), 0.0, "reset echo BPM");
        }
    }

    #[test]
    fn phase_sync_corrects_only_when_it_is_safe() {
        {
            // Phase trim sign follows the beat error.
            let deck = analyzed(120.0, 0.0);
            let master = analyzed(120.0, 0.0);
            let mut clock = MasterClock::new();

            // 2.05 s is 4.1 beats against a 4.0-beat master target: the deck is ahead.
            clock.update(sync_pair(&deck, 2.05, &master, 2.0, false), 120.0, false);
            let ahead = clock.update(sync_pair(&deck, 2.05, &master, 2.0, true), 120.0, false);
            assert!(ahead.deck[0].phase_error_beats > 0.0);
            assert!(ahead.deck[0].phase_trim < 0.0, "{:?}", ahead.deck[0]);
            assert!(!ahead.deck[0].phase_locked);
            assert_eq!(ahead.deck[0].seek_seconds, None);

            // 1.95 s is 3.9 beats: the deck is behind and must speed up.
            clock.reset();
            clock.update(sync_pair(&deck, 1.95, &master, 2.0, false), 120.0, false);
            let behind = clock.update(sync_pair(&deck, 1.95, &master, 2.0, true), 120.0, false);
            assert!(behind.deck[0].phase_error_beats < 0.0);
            assert!(behind.deck[0].phase_trim > 0.0, "{:?}", behind.deck[0]);

            // Manual bending owns the speed: tempo sync stays, trim and lock are suspended.
            clock.reset();
            clock.update(sync_pair(&deck, 2.05, &master, 2.0, false), 120.0, false);
            let nudging = clock.update(
                [
                    DeckClockInput {
                        nudge_active: true,
                        ..input(Some(&deck), 2.05, false, true)
                    },
                    input(Some(&master), 2.0, true, false),
                ],
                120.0,
                false,
            );
            assert_eq!(nudging.deck[0].phase_trim, 0.0);
            assert!(!nudging.deck[0].phase_locked);
            assert!(nudging.deck[0].synced);
            assert!((nudging.deck[0].sync_rate - 1.0).abs() < 1.0e-9);
            assert_eq!(nudging.deck[0].seek_seconds, None);
        }
        {
            // Phase sync seeks once on a large initial error.
            let deck = analyzed(120.0, 0.0);
            let master = analyzed(120.0, 0.0);
            let mut clock = MasterClock::new();

            // 2.2 s is 4.4 beats: 0.4 beat ahead, well above the 0.125-beat seek threshold.
            clock.update(sync_pair(&deck, 2.2, &master, 2.0, false), 120.0, false);
            let first = clock.update(sync_pair(&deck, 2.2, &master, 2.0, true), 120.0, false);
            let seek = first.deck[0].seek_seconds.expect("sync enable seeks");
            // The phase fraction is f32, so the seek lands within well under a microsecond.
            assert!((seek - 2.0).abs() < 1.0e-6, "{seek}");
            assert_eq!(first.deck[0].phase_trim, 0.0);
            assert!(!first.deck[0].phase_locked);

            // The edge is consumed: the next block only trims.
            let second = clock.update(sync_pair(&deck, 2.2, &master, 2.0, true), 120.0, false);
            assert_eq!(second.deck[0].seek_seconds, None);
            assert!(second.deck[0].phase_trim < 0.0);

            // A small initial error never seeks; it trims from the first synced block.
            clock.reset();
            clock.update(sync_pair(&deck, 2.02, &master, 2.0, false), 120.0, false);
            let small = clock.update(sync_pair(&deck, 2.02, &master, 2.0, true), 120.0, false);
            assert_eq!(small.deck[0].seek_seconds, None);
            assert!((small.deck[0].phase_trim + 0.01).abs() < 1.0e-6);
        }
        {
            // Phase lock needs alignment a grid and no nudge.
            let deck = analyzed(120.0, 0.0);
            let master = analyzed(120.0, 0.0);
            let mut clock = MasterClock::new();

            let aligned = clock.update(sync_pair(&deck, 2.0, &master, 2.0, true), 120.0, false);
            assert!(aligned.deck[0].phase_locked);
            assert_eq!(aligned.frame.phase_locked, [true, false]);
            assert!(aligned.deck[0].phase_error_beats.abs() < 1.0e-6);

            clock.reset();
            let nudging = clock.update(
                [
                    DeckClockInput {
                        nudge_active: true,
                        ..input(Some(&deck), 2.0, false, true)
                    },
                    input(Some(&master), 2.0, true, false),
                ],
                120.0,
                false,
            );
            assert!(!nudging.deck[0].phase_locked);

            // Tempo sync still applies without a grid, but phase sync does not.
            let no_grid_deck = tempo_only(120.0);
            let no_grid_master = tempo_only(120.0);
            clock.reset();
            let gridless = clock.update(
                sync_pair(&no_grid_deck, 2.0, &no_grid_master, 2.0, true),
                120.0,
                false,
            );
            assert!(gridless.deck[0].synced);
            assert!((gridless.deck[0].sync_rate - 1.0).abs() < 1.0e-9);
            assert!(!gridless.deck[0].phase_locked);
            assert_eq!(gridless.deck[0].phase_error_beats, 0.0);
            assert_eq!(gridless.deck[0].phase_trim, 0.0);
            assert_eq!(gridless.deck[0].seek_seconds, None);
            assert_eq!(gridless.frame.master_beat_phase, 0.0);
        }
        {
            // Phase sync requires finite tempo and positions.
            let deck = analyzed(120.0, 0.0);
            let mut broken = analyzed(120.0, 0.0);
            broken.bpm = Some(f64::NAN);
            let mut clock = MasterClock::new();

            // The explicit master has no usable tempo; Deck A carries one, so the clock hands off.
            let output = clock.update(sync_pair(&deck, 2.0, &broken, 2.0, true), 120.0, false);
            assert_eq!(output.frame.active_master, 0);
            assert!((output.frame.master_bpm - 120.0).abs() < 1.0e-6);
            assert!(!output.deck[0].synced);
            assert!(!output.deck[1].synced);
            assert!(output.deck[0].phase_error_beats.is_finite());
            assert!(output.deck[1].phase_error_beats.is_finite());

            // A non-finite playhead keeps tempo sync but cannot produce a phase target.
            clock.reset();
            let master = analyzed(120.0, 0.0);
            let output = clock.update(
                [
                    input(Some(&deck), f64::NAN, false, true),
                    input(Some(&master), 2.0, true, false),
                ],
                120.0,
                false,
            );
            assert!(output.deck[0].synced);
            assert!((output.deck[0].sync_rate - 1.0).abs() < 1.0e-9);
            assert!(!output.deck[0].phase_locked);
            assert_eq!(output.deck[0].phase_error_beats, 0.0);
            assert_eq!(output.deck[0].seek_seconds, None);
            assert_eq!(output.frame.master_beat_phase, 0.0);
        }
    }

    #[test]
    fn held_record_and_timecode_decks_are_left_alone() {
        {
            // Stopping or scratching the master record holds the synced tempo.
            let slave = analyzed(120.0, 0.0);
            let master = analyzed(120.0, 0.0);
            let mut clock = MasterClock::new();
            clock.set_timecode_driven([false, true]);
            let mut step = |rate: f32| {
                let mut inputs = sync_pair(&slave, 2.05, &master, 2.0, true);
                inputs[1].playback_rate = rate;
                clock.update(inputs, 90.0, false)
            };
            for _ in 0..40 {
                step(1.05);
            }
            let output = step(1.05);
            assert!((output.deck[0].sync_rate - 1.05).abs() < 1.0e-5);
            assert!(output.deck[0].phase_trim < 0.0);

            // Brake over 20 blocks, rest, pull back, then scratch.
            let brake = (0..20).map(|block| 1.05 * (1.0 - block as f32 / 20.0));
            for rate in brake.chain([0.0, 0.04, -0.04, -1.0, -8.0, 6.0, 0.6, f32::NAN]) {
                let output = step(rate);
                assert!(
                    (output.frame.master_bpm - 126.0).abs() < 0.01,
                    "rate {rate}"
                );
                assert!(
                    (output.deck[0].sync_rate - 1.05).abs() < 1.0e-4,
                    "rate {rate}"
                );
                assert_eq!(output.deck[0].seek_seconds, None, "rate {rate}");
            }
            assert_eq!(step(0.0).deck[0].phase_trim, 0.0);

            for _ in 0..40 {
                step(0.98);
            }
            assert!((step(0.98).deck[0].sync_rate - 0.98).abs() < 1.0e-5);

            // A stopped internal deck also keeps its tempo instead of jumping to normal speed.
            clock.reset();
            let mut inputs = sync_pair(&slave, 2.0, &master, 2.0, true);
            inputs[1].playback_rate = 1.1;
            clock.update(inputs, 90.0, false);
            inputs[1].playback_rate = 0.0;
            let stopped = clock.update(inputs, 90.0, false);
            assert!((stopped.frame.master_bpm - 132.0).abs() < 0.01);
        }
        {
            // Timecode deck is never a sync slave.
            let deck = analyzed(100.0, 0.0);
            let master = analyzed(120.0, 0.0);
            let mut clock = MasterClock::new();
            clock.set_timecode_driven([true, false]);
            let output = clock.update(sync_pair(&deck, 2.2, &master, 2.0, true), 120.0, false);
            assert!(!output.deck[0].synced);
            assert_eq!(output.deck[0].seek_seconds, None);
            assert!((output.deck[0].effective_bpm - 100.0).abs() < 1.0e-4);
        }
    }

    #[test]
    fn clock_bus_publishes_the_whole_frame_with_independent_deck_phases() {
        let bus = ClockBus::new();
        let mut clock = MasterClock::new();
        let (deck_a, deck_b) = (analyzed(120.0, 0.0), analyzed(60.0, 0.0));

        // 120 BPM at 0.25 s is 0.5 beats; 60 BPM at 1.75 s is 1.75 beats.
        let output = clock.update(
            [
                input(Some(&deck_a), 0.25, true, false),
                input(Some(&deck_b), 1.75, false, true),
            ],
            120.0,
            true,
        );
        bus.publish(output.frame);
        let frame = bus.snapshot();
        assert_eq!(frame, output.frame);
        assert_eq!(
            frame.deck_bpm,
            [output.deck[0].effective_bpm, output.deck[1].effective_bpm]
        );
        assert_eq!(
            frame.phase_locked,
            [output.deck[0].phase_locked, output.deck[1].phase_locked]
        );
        assert_eq!(frame.sync, [false, true]);
        assert!(frame.echo_clock_sync && frame.available);
        assert_eq!(frame.deck_phase_available, [true, true]);
        for (phase, expected) in [
            (frame.deck_beat_phase[0], 0.5),
            (frame.deck_beat_phase[1], 0.75),
            (frame.deck_bar_phase[0], 0.125),
            (frame.deck_bar_phase[1], 0.4375),
        ] {
            assert!((phase - expected).abs() < 1.0e-5, "{phase} != {expected}");
        }

        let missing = clock.update(
            [
                input(Some(&deck_a), 0.25, false, false),
                input(None, 0.0, false, false),
            ],
            120.0,
            false,
        );
        assert_eq!(missing.frame.deck_phase_available, [true, false]);
        assert_eq!(missing.frame.deck_beat_phase[1], 0.0);
    }
}
