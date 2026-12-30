//! Key-lock block adapter around `timestretch::StreamSession`.
//!
//! The adapter is constructed off the audio thread and pulls fixed blocks internally while the
//! deck consumes one stereo frame at a time. `StreamSession` is a host-driven state machine:
//! source demand is satisfied through [`StreamSession::source_request`], rendered audio is
//! collected with [`StreamSession::read_output`], and playback position advances only when the
//! host acknowledges *consumption*. This adapter acknowledges each frame it hands to the deck, so
//! [`KeylockAdapter::position_frame`] is always the audible source frame (the library's startup
//! and seek-history alignment are already reflected in the acknowledged position).
//!
//! All hot-path storage is preallocated: the output ring, the collection block and the
//! interleaved source-supply buffer. `supply`, `advance`, `read_output` and `acknowledge` are
//! bounded and allocation-free, so `next_frame` never touches the allocator.

use super::track::Track;
use std::collections::VecDeque;
use std::sync::Arc;
use timestretch::{
    Epoch, OutputConsumption, Parameters, PreparedSession, ProcessStatus, SessionConfig,
    SessionError, SourceAccess, StreamSession, TempoRate, Transport,
};

/// Bypass/enable crossfade length in seconds. Five milliseconds is long enough to hide the switch
/// between the varispeed and key-locked source paths without being audible as a fade.
const FADE_SECONDS_DIVISOR: u32 = 200;

const MIN_RATE: f32 = 0.25;
const MAX_RATE: f32 = 4.0;

/// `StreamSession` asks for at most this many source frames at a time.
const SOURCE_BLOCK: usize = 2048;
/// Frames held in the adapter's output ring before serving the deck.
const RING_FRAMES: usize = 8192;
/// Buffered output the adapter tries to keep ahead of the deck.
const HIGH_WATER: usize = 2048;
/// A keylocked fade-in waits for this much reserve after a seek or underrun.
const RESUME_RESERVE: usize = 256;
/// Collection scratch. A session block is at most about 4096 frames at 44.1 or 48 kHz.
const OUTPUT_BLOCK: usize = 4096;

/// Fractional work tokens accrued per output frame. The session renders in atomic blocks, so the
/// adapter spreads a block's DSP stages over many callbacks instead of spending the whole block in
/// one `next_frame` call. 0.25 stage/frame covers the measured worst case at 4x tempo with margin;
/// the true average cost is lower because pumping stops at [`HIGH_WATER`].
const CREDIT_RATE: f32 = 0.25;
/// Hard cap on banked work so a refill cannot burst through a small host callback.
const CREDIT_CAP: f32 = 8.0;
/// Hard cap on stages per `next_frame` call. Individual stages can be FFTs, so keep bursts small.
const MAX_STAGES_PER_CALL: usize = 2;
const MAX_PRIME_STAGES: usize = 500_000;
/// Leave headroom in the session's 16-command queue for control changes.
const MAX_OUTSTANDING_COMMANDS: usize = 8;
const SESSION_COMMANDS: usize = 16;
const MAX_INFLIGHT_FRAMES: usize = 131_072;

#[derive(Clone, Copy, Debug)]
pub struct KeylockConfig {
    /// Track frames at the track's own sample rate.
    pub source_frames: u64,
    pub initial_position: u64,
    /// 1.0 = normal playback. Clamped to `0.25..=4.0`.
    pub initial_rate: f32,
    pub initially_enabled: bool,
    /// Engine rate of the rendered output frames. Zero means the track's own rate.
    pub output_sample_rate: u32,
}

/// Preallocated stereo adapter around a key-locked [`StreamSession`].
///
/// Construction primes the stream so the first deck frame is available immediately. The adapter
/// is [`Send`] and must be constructed and dropped off the audio thread; old instances travel
/// through the engine's `PcmRetirement` queue.
pub struct KeylockAdapter {
    /// Keeps the decoded track alive for the lifetime of the stream.
    _track: Arc<Track>,
    /// Cheap handle to the interleaved stereo PCM at the track's own rate used to satisfy source
    /// requests.
    samples: Arc<[f32]>,
    session: StreamSession,

    source_end: u64,
    epoch: Epoch,
    /// Frames collected from the session in the current epoch.
    collected: u64,
    /// Frames served to the deck (and acknowledged) in the current epoch.
    served: u64,
    /// Last audible source frame, rounded toward the next frame like `Deck::position_frames`.
    position: u64,
    audible: f64,

    ring: VecDeque<[f32; 2]>,
    block: Vec<f32>,
    supply: Vec<f32>,

    /// Linear 0..1 fade progress; the audible envelope is `smoothstep(phase)`.
    mix_phase: f32,
    /// Fade progress added per output frame (5 ms at the output rate).
    fade_step: f32,
    /// User/engine requested key-lock, independent of backspin and end-of-stream.
    enabled: bool,
    backspin: bool,
    /// Varispeed owns the deck because a timecode rate left the key-lock range.
    varispeed_bypass: bool,
    /// The deck moved without the session during a bypass, so its position is out of date.
    needs_anchor: bool,
    parked: bool,
    faulted: bool,
    /// The session has rendered every frame and the adapter has served the buffered tail.
    drained: bool,
    last_key: [f32; 2],

    credit: f32,
    outstanding: usize,
    next_command: u64,
    latency: usize,
    /// Last scheduled rate, used to drop redundant commands.
    rate: f32,
}

impl KeylockAdapter {
    /// Allocates and primes the stream session. Must run off the audio thread.
    pub fn new(track: Arc<Track>, config: KeylockConfig) -> Result<Self, String> {
        let track_frames = track.frames();
        if track_frames == 0 {
            return Err("the track contains no frames".to_owned());
        }
        // Never demand source frames past the decoded PCM. `source_frames == 0` means the caller
        // did not know the length, so use the whole track.
        let requested = if config.source_frames == 0 {
            track_frames
        } else {
            config.source_frames
        };
        let source_end = requested.min(track_frames);
        let initial_position = config.initial_position.min(source_end);
        let initial_rate = sanitize_rate(config.initial_rate);
        let source_sample_rate = track.sample_rate();
        let output_sample_rate = if config.output_sample_rate == 0 {
            source_sample_rate
        } else {
            config.output_sample_rate
        };
        let fade_frames = (output_sample_rate as usize / FADE_SECONDS_DIVISOR as usize).max(1);
        let parameters = Parameters::keylock(
            TempoRate::new(f64::from(initial_rate))
                .map_err(|error| format!("keylock rate {initial_rate}: {error}"))?,
        );
        let session = PreparedSession::new(SessionConfig {
            source_sample_rate,
            output_sample_rate,
            channels: 2,
            source_access: SourceAccess::Seekable,
            source_frames: Some(source_end),
            parameters,
            max_inflight_frames: MAX_INFLIGHT_FRAMES,
            max_commands: SESSION_COMMANDS,
            ..Default::default()
        })
        .map_err(|error| format!("keylock stream: {error}"))?
        .activate();
        let samples = track.samples_shared();
        let timing = session.timing();
        let latency = timing.startup_source_frames;

        let mut adapter = Self {
            _track: track,
            samples,
            session,
            source_end,
            epoch: Epoch(0),
            collected: 0,
            served: 0,
            position: initial_position,
            audible: initial_position as f64,
            ring: VecDeque::with_capacity(RING_FRAMES),
            block: vec![0.0; OUTPUT_BLOCK * 2],
            supply: vec![0.0; SOURCE_BLOCK * 2],
            mix_phase: 0.0,
            fade_step: 1.0 / fade_frames as f32,
            enabled: config.initially_enabled,
            backspin: false,
            varispeed_bypass: false,
            needs_anchor: false,
            parked: false,
            faulted: false,
            drained: false,
            last_key: [0.0; 2],
            credit: 0.0,
            outstanding: 0,
            next_command: 0,
            latency,
            rate: initial_rate,
        };
        if initial_position > 0 {
            adapter
                .session
                .seek(initial_position)
                .map_err(|error| format!("keylock seek: {error}"))?;
            adapter.epoch = adapter.session.epoch();
            adapter.audible = adapter.session.position();
        } else {
            adapter.epoch = adapter.session.epoch();
        }
        adapter.prime()?;
        if !adapter.enabled {
            adapter.park();
        }
        Ok(adapter)
    }

    /// True when key-lock can play `rate`. Stop, reverse and extreme speeds need varispeed: call
    /// [`Self::set_varispeed_bypass`] for those.
    pub fn supports_rate(rate: f32) -> bool {
        rate.is_finite() && (MIN_RATE..=MAX_RATE).contains(&rate)
    }

    /// Updates the tempo ratio. No allocation; returns false if the rate is invalid or the
    /// session's preallocated command queue is full. An unsupported rate leaves the session
    /// untouched at its last rate and never faults it.
    pub fn set_rate(&mut self, rate: f32) -> bool {
        if !Self::supports_rate(rate) {
            return false;
        }
        if rate.to_bits() == self.rate.to_bits() {
            return true;
        }
        let Ok(tempo) = TempoRate::new(f64::from(rate)) else {
            return false;
        };
        self.drain_applied();
        if self.outstanding >= MAX_OUTSTANDING_COMMANDS {
            return false;
        }
        let at = self.session.commit_horizon();
        self.next_command = self.next_command.wrapping_add(1);
        match self
            .session
            .schedule(self.next_command, at, Parameters::keylock(tempo))
        {
            Ok(()) => {
                self.rate = rate;
                self.outstanding += 1;
                true
            }
            Err(_) => false,
        }
    }

    /// Starts or stops the keylocked path with a 5 ms smoothstep crossfade.
    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if enabled {
            self.drained = false;
        } else if self.mix_phase == 0.0 {
            self.park_if_idle();
        }
    }

    /// Immediately hands back to varispeed for the backspin envelope and parks the session once
    /// the crossfade reaches zero.
    pub fn set_backspin(&mut self, active: bool) {
        if self.backspin == active {
            return;
        }
        self.backspin = active;
        if active {
            if self.mix_phase == 0.0 {
                self.park_if_idle();
            }
        } else {
            self.drained = false;
        }
    }

    /// Hands the deck to varispeed with the same 5 ms crossfade while a timecode rate is outside
    /// the key-lock range, then parks the session.
    ///
    /// The deck moves without the session during a bypass. To resume, call
    /// [`Self::set_position`] with the deck playhead, then [`Self::set_rate`], then this with
    /// `false`. Without a new position the adapter stays on varispeed instead of jumping the
    /// playhead back to where the bypass began.
    pub fn set_varispeed_bypass(&mut self, bypass: bool) {
        if self.varispeed_bypass == bypass {
            return;
        }
        self.varispeed_bypass = bypass;
        if bypass {
            self.needs_anchor = true;
            if self.mix_phase == 0.0 {
                self.park_if_idle();
            }
        } else {
            self.drained = false;
        }
    }

    /// Re-anchors the source cursor after a seek, cue jump, loop wrap, or backspin landing.
    ///
    /// A seek restarts the session and discards the algorithm history before `source_frame`; the
    /// adapter stays bypassed until enough fresh output is buffered, then fades back in. While a
    /// source loop is active the session rejects targets at or past the loop end, so clear or move
    /// the loop first when a cue jump leaves the region.
    pub fn set_position(&mut self, source_frame: u64) -> bool {
        let target = source_frame.min(self.source_end);
        match self.session.seek(target) {
            Ok(epoch) => {
                self.reanchor(epoch);
                true
            }
            Err(_) => false,
        }
    }

    /// Provides the stream session's optional source loop region.
    pub fn set_loop(&mut self, region: Option<(u64, u64)>) -> bool {
        match self.session.set_loop(region) {
            Ok(epoch) => {
                self.reanchor(epoch);
                true
            }
            Err(_) => false,
        }
    }

    /// Pulls one stereo output frame. `normal` is the varispeed sample at the same source position.
    pub fn next_frame(&mut self, normal: [f32; 2]) -> [f32; 2] {
        let normal = sanitize_frame(normal);
        if self.faulted {
            return normal;
        }
        if self.session.fault().is_some() {
            self.fail();
            return normal;
        }

        self.update_drained();
        if self.active() {
            self.ensure_playing();
            self.credit = (self.credit + CREDIT_RATE).min(CREDIT_CAP);
            if self.buffered() < HIGH_WATER {
                let budget = self.credit.floor().min(MAX_STAGES_PER_CALL as f32) as usize;
                if budget > 0 {
                    let used = self.pump_stages(budget);
                    self.credit = (self.credit - used as f32).max(0.0);
                }
            }
        }

        let Some(key) = self.ring.pop_front() else {
            if self.mix_phase > 0.0 {
                // An unexpected underrun mid-fade: hold the last delivered frame and ramp out
                // rather than cutting to the varispeed path in one sample.
                self.mix_phase = (self.mix_phase - self.fade_step).max(0.0);
                let output = blend(normal, self.last_key, self.mix_phase);
                if self.mix_phase == 0.0 {
                    self.park_if_idle();
                }
                return output;
            }
            self.park_if_idle();
            return normal;
        };

        let key = sanitize_frame(key);
        self.last_key = key;
        self.served = self.served.saturating_add(1);
        self.ack_served();

        let can_ramp_up =
            self.active() && (self.mix_phase > 0.0 || self.ring.len() + 1 >= RESUME_RESERVE);
        if can_ramp_up {
            self.mix_phase = (self.mix_phase + self.fade_step).min(1.0);
        } else if self.mix_phase > 0.0 {
            self.mix_phase = (self.mix_phase - self.fade_step).max(0.0);
        }

        let output = blend(normal, key, self.mix_phase);
        if !self.active() && self.mix_phase == 0.0 {
            self.park_if_idle();
        }
        output
    }

    /// Canonical audible source playhead while the keylocked path is active.
    ///
    /// The position comes from the session's acknowledged-consumption cursor, which already
    /// accounts for the library's startup discard and seek history. It therefore matches
    /// `Deck::position_frames` at the same tempo ratio and never needs a second latency
    /// subtraction (doing so would double-compensate and could underflow near frame zero).
    pub fn position_frame(&self) -> u64 {
        self.position
    }

    /// Uncompensated stream-session startup latency in source frames.
    ///
    /// This is the lookahead the session consumes before its first rendered block becomes
    /// available (`TimingInfo::startup_source_frames`, in the track's own frames).
    /// Construction prefills it off the audio thread, so it does not delay playback; it is
    /// exposed for clock alignment audits.
    pub fn latency_frames(&self) -> usize {
        self.latency
    }

    /// 0.0 = pure varispeed, 1.0 = pure keylocked.
    pub fn mix(&self) -> f32 {
        envelope(self.mix_phase)
    }

    /// True when fully bypassed and the stream session is parked.
    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        self.mix_phase == 0.0 && (self.parked || self.session.transport() != Transport::Playing)
    }

    /// Adapter-owned heap plus the session's native buffers, for allocation-regression tests.
    #[cfg(test)]
    pub fn owned_memory_bytes(&self) -> usize {
        let owned = self.session.owned_memory();
        std::mem::size_of::<Self>()
            + self.ring.capacity() * std::mem::size_of::<[f32; 2]>()
            + self.block.capacity() * std::mem::size_of::<f32>()
            + self.supply.capacity() * std::mem::size_of::<f32>()
            + owned.adapter_bytes
            + owned.native_buffer_bytes
            + owned.fft_plan_bytes.unwrap_or(0)
    }

    /// Frames decoded in the track backing this adapter.
    #[cfg(test)]
    pub fn track_frames(&self) -> u64 {
        self._track.frames()
    }

    /// Sticky stream fault, if any. A faulted adapter returns the varispeed frame unchanged.
    pub fn fault(&self) -> Option<SessionError> {
        self.session.fault()
    }

    /// True when enough fresh output is buffered for a click-free fade-in.
    #[cfg(test)]
    pub fn is_primed(&self) -> bool {
        self.ring.len() >= RESUME_RESERVE
    }

    /// Output frames a seek renders and discards to rebuild algorithm history before fresh audio
    /// is available. A callback-thread re-anchor therefore stays bypassed for at least this many
    /// frames; pre-roll a replacement adapter off-thread for sample-accurate re-entry.
    pub fn reprime_frames(&self) -> usize {
        let timing = self.session.timing();
        let config = self.session.config();
        let stretch = self.session.applied_parameters().achieved_stretch;
        (timing.seek_history_frames as f64 * stretch * f64::from(config.output_sample_rate)
            / f64::from(config.source_sample_rate)) as usize
    }

    fn prime(&mut self) -> Result<(), String> {
        self.session.set_transport(Transport::Playing);
        self.parked = false;
        let mut stages = 0usize;
        let mut idle_rounds = 0usize;
        while self.buffered() < HIGH_WATER
            && stages < MAX_PRIME_STAGES
            && idle_rounds < 4
            && !self.faulted
        {
            let used = self.pump_stages(256);
            stages += used;
            if self.session.fault().is_some() {
                self.fail();
            }
            if used == 0 {
                if self.session.rendered_finished() && self.session.output_ready() == 0 {
                    break;
                }
                idle_rounds += 1;
            } else {
                idle_rounds = 0;
            }
        }
        if self.faulted {
            return Err("the keylock stream reported a fault while priming".to_owned());
        }
        self.audible = self.session.position();
        self.position = frame_from_position(self.audible, self.source_end);
        self.credit = 0.0;
        Ok(())
    }

    fn reanchor(&mut self, epoch: Epoch) {
        self.epoch = epoch;
        self.collected = 0;
        self.served = 0;
        self.ring.clear();
        self.last_key = [0.0; 2];
        self.mix_phase = 0.0;
        self.audible = self.session.position();
        self.position = frame_from_position(self.audible, self.source_end);
        self.faulted = false;
        self.drained = false;
        self.needs_anchor = false;
        self.outstanding = 0;
        // The seek cleared pending commands; force the next `set_rate` to schedule again.
        self.rate = f32::NAN;
        self.credit = 0.0;
        self.parked = self.session.transport() != Transport::Playing;
    }

    fn active(&self) -> bool {
        self.enabled
            && !self.backspin
            && !self.varispeed_bypass
            && !self.needs_anchor
            && !self.faulted
            && !self.drained
    }

    fn update_drained(&mut self) {
        if !self.drained
            && self.session.rendered_finished()
            && self.session.output_ready() == 0
            && self.ring.is_empty()
        {
            self.drained = true;
        }
    }

    fn ensure_playing(&mut self) {
        if self.session.transport() != Transport::Playing {
            self.session.set_transport(Transport::Playing);
        }
        self.parked = false;
    }

    fn park(&mut self) {
        self.session.set_transport(Transport::Paused);
        self.parked = true;
        self.mix_phase = 0.0;
        self.credit = 0.0;
    }

    fn park_if_idle(&mut self) {
        if self.mix_phase != 0.0 || self.active() {
            return;
        }
        if self.session.transport() == Transport::Playing {
            self.session.set_transport(Transport::Paused);
        }
        self.parked = true;
    }

    fn fail(&mut self) {
        self.faulted = true;
        self.mix_phase = 0.0;
        self.last_key = [0.0; 2];
        self.ring.clear();
        self.session.set_transport(Transport::Paused);
        self.parked = true;
    }

    fn buffered(&self) -> usize {
        self.ring.len() + self.session.output_ready()
    }

    fn drain_applied(&mut self) {
        while self.session.next_applied().is_some() {
            self.outstanding = self.outstanding.saturating_sub(1);
        }
    }

    /// Runs at most `stages` scheduler stages and collects every available output block into the
    /// ring. Returns the number of stages actually executed. No allocation.
    fn pump_stages(&mut self, stages: usize) -> usize {
        if stages == 0 || self.faulted {
            return 0;
        }
        let mut used = 0usize;
        let mut iterations = 0usize;
        let mut idle = 0usize;
        while used < stages && iterations < 32 {
            iterations += 1;
            self.drain_applied();
            if self.session.fault().is_some() {
                self.fail();
                break;
            }
            self.fill_ring();
            if self.buffered() >= HIGH_WATER || self.ring.len() == self.ring.capacity() {
                break;
            }
            if self.session.rendered_finished()
                && self.session.output_ready() == 0
                && self.ring.is_empty()
            {
                break;
            }
            let quota = (stages - used).clamp(1, 16);
            let report = self.session.advance(quota);
            used += report.work_done;
            match report.status {
                ProcessStatus::NeedSource => {
                    let _ = self.supply_source();
                }
                ProcessStatus::NeedAcknowledgement => self.drain_applied(),
                ProcessStatus::Fault => {
                    self.fail();
                    break;
                }
                ProcessStatus::Paused => {
                    self.parked = true;
                    break;
                }
                ProcessStatus::Priming
                | ProcessStatus::Progress
                | ProcessStatus::NeedOutput
                | ProcessStatus::Rendered
                | ProcessStatus::Finished => {}
            }
            self.fill_ring();
            if report.work_done == 0 && self.session.output_ready() == 0 {
                idle += 1;
                if idle >= 2 {
                    break;
                }
            } else {
                idle = 0;
            }
        }
        used
    }

    /// Moves rendered output from the session into the adapter ring. `read_output` never advances
    /// the playhead; only `acknowledge` does.
    fn fill_ring(&mut self) {
        let free = self.ring.capacity() - self.ring.len();
        if free == 0 || self.faulted {
            return;
        }
        let frames = free.min(self.block.len() / 2);
        if frames == 0 {
            return;
        }
        let slice = &mut self.block[..frames * 2];
        match self.session.read_output(slice) {
            Ok(stamp) => {
                if stamp.frames == 0 {
                    return;
                }
                if stamp.epoch != self.epoch {
                    // Defensive resync: a re-anchor we did not observe resets the ledger.
                    self.ring.clear();
                    self.epoch = stamp.epoch;
                    self.served = 0;
                }
                self.collected = stamp.start_frame + stamp.frames as u64;
                for &[left, right] in slice[..stamp.frames * 2].as_chunks::<2>().0 {
                    if self.ring.len() == self.ring.capacity() {
                        self.fail();
                        return;
                    }
                    self.ring.push_back([sanitize(left), sanitize(right)]);
                }
            }
            Err(_) => self.fail(),
        }
    }

    /// Satisfies exactly one source request from the decoded track. A trailing request past the
    /// decoded PCM is padded with silence so a stream configured with a longer nominal length can
    /// still reach its end instead of faulting.
    fn supply_source(&mut self) -> bool {
        let Some(request) = self.session.source_request() else {
            return false;
        };
        let frames = request.frames.min(SOURCE_BLOCK);
        if frames == 0 {
            return false;
        }
        let total_frames = self.samples.len() / 2;
        let start = usize::try_from(request.start_frame)
            .unwrap_or(usize::MAX)
            .min(total_frames);
        let end = start.saturating_add(frames).min(total_frames);
        let available = end - start;
        let slice = &mut self.supply[..frames * 2];
        if available > 0 {
            slice[..available * 2].copy_from_slice(&self.samples[start * 2..end * 2]);
        }
        slice[available * 2..].fill(0.0);
        match self.session.supply(request, &self.supply[..frames * 2]) {
            Ok(_) => true,
            Err(_) => {
                self.fail();
                false
            }
        }
    }

    /// Acknowledges the frame just delivered to the deck and caches the audible source frame.
    fn ack_served(&mut self) {
        if self.served == 0 || self.served > self.collected {
            return;
        }
        let receipt = OutputConsumption {
            epoch: self.epoch,
            end_frame: self.served,
        };
        match self.session.acknowledge(receipt) {
            Ok(_) => {
                let audible = self.session.position();
                if audible.is_finite() {
                    self.audible = audible;
                    self.position = frame_from_position(audible, self.source_end);
                }
            }
            Err(_) => self.fail(),
        }
    }
}

#[inline]
fn sanitize(sample: f32) -> f32 {
    if sample.is_finite() {
        sample
    } else if sample.is_infinite() {
        sample.signum()
    } else {
        0.0
    }
}

#[inline]
fn sanitize_frame(frame: [f32; 2]) -> [f32; 2] {
    [sanitize(frame[0]), sanitize(frame[1])]
}

#[inline]
fn sanitize_rate(rate: f32) -> f32 {
    if rate.is_finite() {
        rate.clamp(MIN_RATE, MAX_RATE)
    } else {
        1.0
    }
}

#[inline]
fn envelope(phase: f32) -> f32 {
    let phase = phase.clamp(0.0, 1.0);
    phase * phase * (3.0 - 2.0 * phase)
}

#[inline]
fn blend(normal: [f32; 2], key: [f32; 2], phase: f32) -> [f32; 2] {
    if phase <= 0.0 {
        return normal;
    }
    if phase >= 1.0 {
        return key;
    }
    let mix = envelope(phase);
    [
        normal[0] + (key[0] - normal[0]) * mix,
        normal[1] + (key[1] - normal[1]) * mix,
    ]
}

#[inline]
fn frame_from_position(position: f64, source_end: u64) -> u64 {
    if !position.is_finite() || position <= 0.0 {
        return 0;
    }
    (position as u64).min(source_end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::track::ENGINE_RATE;

    fn sine_track_at(frames: usize, hz: f32, sample_rate: u32) -> Arc<Track> {
        let mut samples = Vec::with_capacity(frames * 2);
        let step = std::f32::consts::TAU * hz / sample_rate as f32;
        for index in 0..frames {
            let sample = (step * index as f32).sin() * 0.5;
            samples.push(sample);
            samples.push(sample * 0.75);
        }
        Arc::new(Track::from_pcm_at("keylock test", sample_rate, sample_rate, 2, &samples).unwrap())
    }

    fn sine_track(frames: usize, hz: f32) -> Arc<Track> {
        sine_track_at(frames, hz, ENGINE_RATE)
    }

    fn config(
        source_frames: u64,
        initial_position: u64,
        initial_rate: f32,
        initially_enabled: bool,
    ) -> KeylockConfig {
        KeylockConfig {
            source_frames,
            initial_position,
            initial_rate,
            initially_enabled,
            output_sample_rate: ENGINE_RATE,
        }
    }

    fn rising_zero_crossing_hz(samples: &[f32], sample_rate: u32) -> f64 {
        let mut first = None;
        let mut last = None;
        let mut count = 0usize;
        for (index, pair) in samples.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            if a <= 0.0 && b > 0.0 {
                let frac = f64::from(-a / (b - a));
                let time = (index as f64 + frac) / f64::from(sample_rate);
                first.get_or_insert(time);
                last = Some(time);
                count += 1;
            }
        }
        assert!(count > 4, "too few zero crossings");
        (count - 1) as f64 / (last.unwrap() - first.unwrap())
    }

    fn assert_finite(output: [f32; 2], context: &str) {
        assert!(
            output[0].is_finite() && output[1].is_finite(),
            "{context}: {output:?}"
        );
        assert!(
            output[0].abs() < 8.0 && output[1].abs() < 8.0,
            "{context}: {output:?}"
        );
    }

    #[test]
    fn keylock_handles_every_rate_and_odd_tracks() {
        {
            // Supported rates play audibly without changing owned memory.
            let frames = 96_000usize;
            let track = sine_track(frames, 220.0);
            let mut adapter =
                KeylockAdapter::new(track.clone(), config(frames as u64, 0, 1.0, true)).unwrap();
            let baseline = adapter.owned_memory_bytes();
            assert!(
                baseline > 1_000_000,
                "the engine buffers must be counted: {baseline}"
            );
            assert!(adapter.is_primed() && !adapter.is_idle());
            assert!(adapter.set_rate(1.0), "redundant rate must be accepted");

            let mut peak = 0.0f32;
            for index in 0..4_096 {
                let output = adapter.next_frame(track.interpolated_frame(index as f64));
                assert_finite(output, &format!("unity frame {index}"));
                peak = peak.max(output[0].abs()).max(output[1].abs());
            }
            assert!(peak > 0.1, "keylocked output is silent: {peak}");
            let position = adapter.position_frame();
            assert!((4_000..=4_200).contains(&position), "position {position}");

            let rates = [0.5f32, 0.75, 1.25, 2.0, 0.25, 1.0];
            let mut offset = 4_096usize;
            for rate in rates {
                assert!(adapter.set_rate(rate), "rate {rate} rejected");
                for index in 0..1_024 {
                    let normal = track.interpolated_frame((offset + index) as f64);
                    let output = adapter.next_frame(normal);
                    assert_finite(output, &format!("rate {rate} frame {index}"));
                }
                offset += 1_024;
                assert_eq!(
                    adapter.owned_memory_bytes(),
                    baseline,
                    "allocation while changing to {rate}"
                );
            }

            for _ in 0..512 {
                assert!(adapter.set_rate(1.0));
            }
            assert!(!adapter.set_rate(0.0));
            assert!(!adapter.set_rate(f32::NAN));
            assert!(!adapter.set_rate(f32::INFINITY));
            assert!(!adapter.set_rate(4.5));
            assert!(!adapter.set_rate(0.2));
            assert_eq!(adapter.owned_memory_bytes(), baseline);
            assert!(adapter.mix() > 0.999);
            assert!(adapter.fault().is_none());
        }
        {
            // Truncated short and empty tracks do not panic.
            for frames in [1usize, 16, 2_400] {
                let samples = vec![0.25f32; frames * 2];
                let track = Arc::new(Track::from_pcm("tiny", ENGINE_RATE, 2, &samples).unwrap());
                for source_frames in [0u64, 1, u64::MAX] {
                    let mut adapter = KeylockAdapter::new(
                        track.clone(),
                        config(source_frames, u64::MAX, 0.25, true),
                    )
                    .unwrap();
                    assert!(adapter.position_frame() <= track.frames());
                    for index in 0..2_048 {
                        let normal = track.interpolated_frame(index as f64);
                        let output = adapter.next_frame(normal);
                        assert_finite(output, &format!("{frames} frames, index {index}"));
                    }
                    assert!(adapter.position_frame() <= track.frames());
                    assert!(adapter.mix().is_finite());
                    assert!((0.0..=1.0).contains(&adapter.mix()));
                }
            }

            // Invalid initial controls are sanitized instead of panicking.
            let track = Arc::new(Track::from_pcm("short", ENGINE_RATE, 2, &[0.5, -0.5]).unwrap());
            let mut adapter =
                KeylockAdapter::new(track.clone(), config(0, u64::MAX, f32::NAN, true)).unwrap();
            for index in 0..512 {
                let output = adapter.next_frame(track.interpolated_frame(index as f64));
                assert_finite(output, &format!("sanitized frame {index}"));
            }
            assert!(adapter.position_frame() <= 1);
        }
    }

    #[test]
    fn keylock_transitions_are_click_free() {
        {
            // Disable and backspin crossfade without clicks and resume.
            type Bypass = fn(&mut KeylockAdapter, bool);
            let controls: [(&str, Bypass); 2] = [
                ("disable", |adapter, bypass| adapter.set_enabled(!bypass)),
                ("backspin", |adapter, bypass| adapter.set_backspin(bypass)),
            ];
            let frames = 96_000usize;
            let track = sine_track(frames, 220.0);
            for (name, bypass) in controls {
                let mut adapter =
                    KeylockAdapter::new(track.clone(), config(frames as u64, 0, 1.0, true))
                        .unwrap();
                let mut index = 0usize;
                let mut previous = [0.0f32; 2];
                // Plays on and returns the largest step between neighbouring samples.
                let mut play = |adapter: &mut KeylockAdapter, count: usize| {
                    let mut max_delta = 0.0f32;
                    for _ in 0..count {
                        let output = adapter.next_frame(track.interpolated_frame(index as f64));
                        assert_finite(output, &format!("{name} frame {index}"));
                        for channel in 0..2 {
                            max_delta = max_delta.max((output[channel] - previous[channel]).abs());
                        }
                        previous = output;
                        index += 1;
                    }
                    max_delta
                };
                play(&mut adapter, 1_024);
                assert!(adapter.mix() > 0.999, "{name}");

                bypass(&mut adapter, true);
                let delta = play(&mut adapter, 480);
                assert!(delta < 0.25, "{name} click: {delta}");
                assert_eq!(adapter.mix(), 0.0, "{name}");
                assert!(adapter.is_idle(), "{name}");
                assert_eq!(
                    adapter.next_frame([0.25, -0.125]),
                    [0.25, -0.125],
                    "{name}: a bypassed adapter must pass the normal frame through"
                );

                bypass(&mut adapter, false);
                let delta = play(&mut adapter, 480);
                assert!(delta < 0.25, "{name} release click: {delta}");
                assert!(adapter.mix() > 0.999, "{name}: mix {}", adapter.mix());
                assert!(!adapter.is_idle(), "{name}");

                // A landing moves the playhead and stays key-locked.
                assert!(adapter.set_position(48_000));
                assert_eq!(adapter.position_frame(), 48_000);
                for index in 0..4_096 {
                    let output =
                        adapter.next_frame(track.interpolated_frame(48_000.0 + index as f64));
                    assert_finite(output, &format!("{name} post-landing frame {index}"));
                }
                let position = adapter.position_frame();
                assert!(
                    (48_000..=53_000).contains(&position),
                    "{name}: post-landing position {position}"
                );
                assert!(adapter.mix() > 0.9, "{name}: mix {}", adapter.mix());
            }
        }
        {
            // Varispeed bypass is click free and needs a new position to resume.
            for rate in [0.0, -1.0, 0.249, 4.001, f32::NAN, f32::NEG_INFINITY] {
                assert!(!KeylockAdapter::supports_rate(rate), "{rate}");
            }
            assert!(KeylockAdapter::supports_rate(0.25) && KeylockAdapter::supports_rate(4.0));

            let frames = 96_000usize;
            let track = sine_track(frames, 220.0);
            let mut adapter =
                KeylockAdapter::new(track.clone(), config(frames as u64, 0, 1.0, true)).unwrap();
            let mut previous = [0.0; 2];
            for index in 0..1_024 {
                previous = adapter.next_frame(track.interpolated_frame(index as f64));
            }
            assert!(adapter.mix() > 0.999);

            // A scratch sends unsupported rates; none of them may fault the session.
            assert!(!adapter.set_rate(-3.0));
            adapter.set_varispeed_bypass(true);
            let mut max_delta = 0.0f32;
            for index in 0..600 {
                assert!(!adapter.set_rate(0.0));
                let output = adapter.next_frame(track.interpolated_frame((1_024 + index) as f64));
                max_delta = max_delta.max((output[0] - previous[0]).abs());
                previous = output;
            }
            assert!(max_delta < 0.25, "bypass click: {max_delta}");
            assert!(adapter.is_idle() && adapter.fault().is_none());

            // Ending the bypass alone must not bring back the old playhead.
            adapter.set_varispeed_bypass(false);
            for index in 0..600 {
                let normal = track.interpolated_frame((40_000 + index) as f64);
                assert_eq!(adapter.next_frame(normal), normal);
            }

            adapter.set_varispeed_bypass(true);
            assert!(adapter.set_position(48_000));
            assert!(adapter.set_rate(1.0));
            adapter.set_varispeed_bypass(false);
            for index in 0..4_096 {
                let _ = adapter.next_frame(track.interpolated_frame((48_000 + index) as f64));
            }
            assert!(adapter.mix() > 0.999, "mix {}", adapter.mix());
            assert!((48_000..=53_000).contains(&adapter.position_frame()));
        }
        {
            // Set rate reports back pressure when idle.
            let frames = 48_000usize;
            let track = sine_track(frames, 220.0);
            let mut adapter =
                KeylockAdapter::new(track, config(frames as u64, 0, 1.0, false)).unwrap();
            assert!(adapter.is_idle());
            assert_eq!(adapter.mix(), 0.0);

            // Without pumping, applied acknowledgements never drain; the adapter must report the
            // preallocated queue as full instead of growing it.
            let rates = [0.5f32, 0.6, 0.7, 0.8, 0.9, 1.1, 1.2, 1.3, 1.4, 1.5];
            let accepted = rates
                .into_iter()
                .filter(|rate| adapter.set_rate(*rate))
                .count();
            assert_eq!(accepted, MAX_OUTSTANDING_COMMANDS);
        }
    }

    #[test]
    fn keylock_position_and_tempo_stay_tight() {
        {
            // Position audit after seek is finite and compensated.
            let frames = 96_000usize;
            let track = sine_track(frames, 220.0);
            let mut adapter =
                KeylockAdapter::new(track.clone(), config(frames as u64, 12_345, 1.0, true))
                    .unwrap();
            assert_eq!(adapter.position_frame(), 12_345);
            assert!(adapter.latency_frames() > 0);

            assert!(adapter.set_position(0));
            assert_eq!(adapter.position_frame(), 0);
            assert!(adapter.set_position(123));
            // The session aligns startup/seek history itself; subtracting `latency_frames` again
            // would double-compensate and wrap a small position to zero.
            assert_eq!(adapter.position_frame(), 123);
            assert!(adapter.position_frame() <= 123 + adapter.latency_frames() as u64);

            for index in 0..4_096 {
                let normal = track.interpolated_frame((123 + index) as f64);
                let output = adapter.next_frame(normal);
                assert_finite(output, &format!("audit frame {index}"));
            }
            let position = adapter.position_frame();
            assert!(
                (123..=4_219).contains(&position),
                "audited position {position}"
            );

            let near_end = frames as u64 - 100;
            assert!(adapter.set_position(near_end));
            assert_eq!(adapter.position_frame(), near_end);
            assert!(adapter.set_position(u64::MAX));
            assert_eq!(adapter.position_frame(), frames as u64);

            assert!(adapter.set_loop(Some((10_000, 30_000))));
            assert_eq!(adapter.position_frame(), 10_000);
            for index in 0..40_000 {
                let normal = track.interpolated_frame((10_000 + index) as f64);
                let output = adapter.next_frame(normal);
                assert_finite(output, &format!("loop frame {index}"));
                let position = adapter.position_frame();
                assert!(
                    (10_000..=30_000).contains(&position),
                    "loop position {position}"
                );
            }
            assert!(adapter.set_loop(None));
            assert!(adapter.position_frame() <= frames as u64);
        }
        {
            // Keylocked position stays phase tight with varispeed.
            use crate::audio::deck::Deck;

            let frames = 96_000usize;
            let track = sine_track(frames, 220.0);
            for rate in [0.5f32, 0.75, 1.25, 2.0] {
                let mut deck = Deck::new();
                deck.set_pitch_percent((rate - 1.0) * 100.0);
                for _ in 0..20_000 {
                    let _ = deck.next_sample(&track);
                }
                let anchor = deck.position_frames();
                let mut adapter =
                    KeylockAdapter::new(track.clone(), config(frames as u64, anchor, rate, true))
                        .unwrap();
                assert_eq!(adapter.position_frame(), anchor);

                for _ in 0..4_096 {
                    let normal = deck.next_sample(&track);
                    let output = adapter.next_frame(normal);
                    assert_finite(output, "phase alignment");
                }
                let drift = adapter.position_frame() as i64 - deck.position_frames() as i64;
                assert!(
                    drift.abs() <= 8,
                    "rate {rate}: keylocked {} vs varispeed {} (drift {drift})",
                    adapter.position_frame(),
                    deck.position_frames()
                );
            }
        }
        {
            // Tempo advances source seconds and keeps pitch at every rate.
            for (track_rate, engine_rate) in [(44_100u32, 44_100u32), (48_000, 44_100)] {
                let track = sine_track_at(track_rate as usize * 4, 440.0, track_rate);
                for target_rate in [1.0_f32, 1.08] {
                    let context = format!(
                        "{track_rate} Hz track on {engine_rate} Hz engine at {target_rate}"
                    );
                    let mut adapter = KeylockAdapter::new(
                        Arc::clone(&track),
                        KeylockConfig {
                            source_frames: track.frames(),
                            initial_position: 0,
                            initial_rate: target_rate,
                            initially_enabled: true,
                            output_sample_rate: engine_rate,
                        },
                    )
                    .unwrap();
                    let count = engine_rate as usize / 2;
                    let mut rendered = Vec::with_capacity(count);
                    for _ in 0..count {
                        let output = adapter.next_frame([0.0, 0.0]);
                        assert_finite(output, &context);
                        rendered.push(output[0]);
                    }
                    assert!(adapter.mix() > 0.99, "{context}: mix {}", adapter.mix());
                    let elapsed = count as f64 / f64::from(engine_rate);
                    let advanced = adapter.position_frame() as f64 / f64::from(track_rate);
                    let tempo = advanced / elapsed;
                    assert!(
                        (tempo - f64::from(target_rate)).abs() < 0.02,
                        "{context}: advanced {advanced} s in {elapsed} s (tempo {tempo})"
                    );
                    // Skip the fade-in and measure the steady output pitch.
                    let window = &rendered[count / 10..count * 9 / 10];
                    let hz = rising_zero_crossing_hz(window, engine_rate);
                    assert!(
                        (hz - 440.0).abs() / 440.0 < 0.02,
                        "{context}: pitch {hz} Hz"
                    );
                }
            }
        }
        {
            // Long playback keeps its reserve at extreme rates.
            let frames = 192_000usize;
            let track = sine_track(frames, 110.0);
            let mut adapter =
                KeylockAdapter::new(track.clone(), config(frames as u64, 0, 1.0, true)).unwrap();
            let baseline = adapter.owned_memory_bytes();
            for index in 0..512 {
                let _ = adapter.next_frame(track.interpolated_frame(index as f64));
            }
            assert!(adapter.mix() > 0.999);

            let mut offset = 512usize;
            for rate in [0.5f32, 2.0, 0.25, 4.0] {
                assert!(adapter.set_rate(rate), "rate {rate} rejected");
                let block = 24_000usize;
                for index in 0..block {
                    let normal = track.interpolated_frame((offset + index) as f64);
                    let output = adapter.next_frame(normal);
                    assert_finite(output, &format!("stress rate {rate} frame {index}"));
                    if index > 2_048 {
                        assert!(
                            adapter.mix() > 0.999,
                            "reserve underrun at rate {rate}, frame {index}: {}",
                            adapter.mix()
                        );
                    }
                }
                offset = (offset + block).min(frames - 1);
                assert_eq!(adapter.owned_memory_bytes(), baseline);
            }
            assert!(adapter.position_frame() <= frames as u64);
            assert!(!adapter.is_idle());
        }
    }
}
