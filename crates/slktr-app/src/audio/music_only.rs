//! The music as it would sound with the mic off, for the Music Only stem of a multitrack take.
//!
//! It holds decks, live inputs, sampler, siren and all their effects, with no mic in the dry
//! signal, echo, reverb or punch, and no talkover ducking. It ends where the direct mic joins the
//! main path: before Bus Glue, master gain, DC blocker and limiter.
//!
//! Only what the mic reaches has its own state here: the FX rack, both dub filters, the colour
//! filter and both punch band-passes. Everything before that is shared with the main path, and so
//! are the per-frame controls, which the main path advances once.
//!
//! Warm-up: [`MusicPath::new`] sets every control and renders half a second of silence, so nothing
//! glides when capture starts. The effect memories start empty: tails from before the start of the
//! take are not in this stem.

use super::filter::{DubFilter, FilterMode, SendBandpass};
use super::fx_rack::SoundSystemFxRack;
use super::inserts::Inserts;
use super::tape_echo::division_seconds;
use crate::params::{ParamId, ParamStore};

/// The block-rate controls that the main path and this one set alike.
#[derive(Clone, Copy)]
pub(super) struct MusicTargets {
    pub(super) echo_time: f32,
    pub(super) filter_cutoff: f32,
    pub(super) filter_resonance: f32,
    pub(super) filter_mode: FilterMode,
    pub(super) filter_enabled: bool,
    pub(super) echo_punch_hz: f32,
    pub(super) echo_punch_q: f32,
    pub(super) reverb_punch_hz: f32,
    pub(super) reverb_punch_q: f32,
}

impl MusicTargets {
    /// `echo_time` is passed in, because a synced echo follows the clock.
    pub(super) fn read(params: &ParamStore, echo_time: f32) -> Self {
        Self {
            echo_time,
            filter_cutoff: params.get(ParamId::FILTER_CUTOFF_HZ),
            filter_resonance: params.get(ParamId::FILTER_RESONANCE),
            filter_mode: FilterMode::from_choice(params.get_choice(ParamId::FILTER_MODE)),
            filter_enabled: params.get_bool(ParamId::FILTER_ENABLED),
            echo_punch_hz: params.get(ParamId::ECHO_SEND_BANDPASS_HZ),
            echo_punch_q: params.get(ParamId::ECHO_SEND_BANDPASS_Q),
            reverb_punch_hz: params.get(ParamId::REVERB_SEND_BANDPASS_HZ),
            reverb_punch_q: params.get(ParamId::REVERB_SEND_BANDPASS_Q),
        }
    }
}

/// One frame of what the main path computed before the mic joined it.
#[derive(Clone, Copy)]
pub(super) struct MusicFrame {
    /// After sampler and siren, never ducked.
    pub(super) dry: [f32; 2],
    /// The FX-off decks, never ducked.
    pub(super) bypass: [f32; 2],
    /// Sends with sampler and siren, before the punch and the master send.
    pub(super) echo_input: [f32; 2],
    pub(super) reverb_input: [f32; 2],
    pub(super) music_punch: [f32; 2],
    pub(super) echo_punch_gain: f32,
    pub(super) reverb_punch_gain: f32,
    pub(super) echo_send: f32,
    pub(super) reverb_send: f32,
    /// Dub filter routing, `0` = music only, `1` = master.
    pub(super) routing: f32,
    /// This frame's filter LFO value.
    pub(super) sweep: f32,
}

pub(super) struct MusicPath {
    fx_rack: SoundSystemFxRack,
    dub_filter_music: DubFilter,
    dub_filter_master: DubFilter,
    inserts: Inserts,
    echo_punch_bp: SendBandpass,
    reverb_punch_bp: SendBandpass,
}

impl MusicPath {
    /// Allocates the effect memories: call it on a control thread.
    pub(super) fn new(sample_rate: u32, params: &ParamStore) -> Self {
        let rate = sample_rate as f32;
        let mut path = Self {
            fx_rack: SoundSystemFxRack::new(rate),
            dub_filter_music: DubFilter::new(rate),
            dub_filter_master: DubFilter::new(rate),
            inserts: Inserts::with_sample_rate(sample_rate),
            echo_punch_bp: SendBandpass::new(rate),
            reverb_punch_bp: SendBandpass::new(rate),
        };
        let echo_time = if params.get_bool(ParamId::ECHO_SYNC) {
            division_seconds(
                params.get(ParamId::TEMPO_BPM),
                params.get_choice(ParamId::ECHO_DIVISION),
            )
        } else {
            params.get(ParamId::ECHO_TIME_MS) / 1_000.0
        };
        path.set_targets(params, &MusicTargets::read(params, echo_time));
        let silence = [0.0; 2];
        for _ in 0..sample_rate / 2 {
            path.echo_punch_bp.process(silence);
            path.reverb_punch_bp.process(silence);
            path.fx_rack.process(silence, silence);
            path.dub_filter_music.process(silence);
            path.dub_filter_master.process(silence);
            path.inserts.process_color(silence);
        }
        path
    }

    /// Call once per block with the values of the main path.
    pub(super) fn set_targets(&mut self, params: &ParamStore, targets: &MusicTargets) {
        self.fx_rack.set_targets(params, targets.echo_time);
        for filter in [&mut self.dub_filter_music, &mut self.dub_filter_master] {
            filter.set_targets(
                targets.filter_cutoff,
                targets.filter_resonance,
                targets.filter_mode,
                targets.filter_enabled,
            );
            filter.set_dub_targets(
                params.get(ParamId::FILTER_DRIVE),
                params.get(ParamId::FILTER_LFO_DEPTH),
                params.get(ParamId::FILTER_MIX),
            );
        }
        self.inserts.set_targets(params);
        self.echo_punch_bp
            .set(targets.echo_punch_hz, targets.echo_punch_q);
        self.reverb_punch_bp
            .set(targets.reverb_punch_hz, targets.reverb_punch_q);
    }

    /// The Global Stop flush, as on the main path.
    pub(super) fn clear(&mut self) {
        self.fx_rack.clear();
        self.dub_filter_music.reset_if_active();
        self.dub_filter_master.reset_if_active();
    }

    /// The order of the float operations is that of the main path, so both give the same bits
    /// while the mic is silent.
    #[inline]
    pub(super) fn process(&mut self, input: MusicFrame) -> [f32; 2] {
        let MusicFrame {
            dry,
            bypass,
            echo_input,
            reverb_input,
            music_punch,
            echo_punch_gain,
            reverb_punch_gain,
            echo_send,
            reverb_send,
            routing,
            sweep,
        } = input;
        let echo_slice = self.echo_punch_bp.process(music_punch);
        let reverb_slice = self.reverb_punch_bp.process(music_punch);
        let echo_input = [
            (echo_input[0] + echo_slice[0] * echo_punch_gain) * echo_send,
            (echo_input[1] + echo_slice[1] * echo_punch_gain) * echo_send,
        ];
        let reverb_input = [
            (reverb_input[0] + reverb_slice[0] * reverb_punch_gain) * reverb_send,
            (reverb_input[1] + reverb_slice[1] * reverb_punch_gain) * reverb_send,
        ];
        let wet = self.fx_rack.process(echo_input, reverb_input).wet;

        let [left, right] = if routing <= 1.0e-5 {
            self.dub_filter_master.reset_if_active();
            let filtered_music = self.dub_filter_music.process_swept(dry, sweep);
            [filtered_music[0] + wet[0], filtered_music[1] + wet[1]]
        } else if routing >= 1.0 - 1.0e-5 {
            self.dub_filter_music.reset_if_active();
            self.dub_filter_master
                .process_swept([dry[0] + wet[0], dry[1] + wet[1]], sweep)
        } else {
            let filtered_music = self.dub_filter_music.process_swept(dry, sweep);
            let filtered_master = self
                .dub_filter_master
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
        [left + bypass[0], right + bypass[1]]
            .map(|sample| if sample.is_finite() { sample } else { 0.0 })
    }
}
