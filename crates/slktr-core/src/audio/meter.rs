//! Lock-free metering shared between the audio graph and the Rune UI.
//!
//! The audio thread publishes peaks, RMS and master gain reduction (Bus Glue + limiter) once
//! per block. The UI reads a snapshot and animates ballistics with `Live` bindings, so
//! metering never rebuilds the view.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const ORDER: Ordering = Ordering::Relaxed;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeterFrame {
    pub bands: [f32; 4],
    pub bands_b: [f32; 4],
    /// Peak of bands 0 and 1 together, per deck: the LOW band of the Standard isolator.
    pub low: [f32; 2],
    pub pads: [f32; super::sampler::PAD_COUNT],
    pub siren: f32,
    pub peak_l: f32,
    pub peak_r: f32,
    /// Cue bus peaks, after CUE MIX and PHONES.
    pub cue_peak_l: f32,
    pub cue_peak_r: f32,
    /// Booth bus peaks, after the booth trim.
    pub booth_peak_l: f32,
    pub booth_peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
    pub echo_return: f32,
    pub reverb_return: f32,
    /// Post-fader, post-mute Mic channel peak level.
    pub mic_peak: f32,
    /// Post-fader, post-mute Mic channel RMS level.
    pub mic_rms: f32,
    /// Current Talkover music ducking attenuation in dB (0.0 when idle).
    pub talkover_duck_db: f32,
    /// Combined master gain reduction, `max(glue, limiter)`, for the header GR readout.
    pub gain_reduction_db: f32,
    /// Bus Glue's applied gain reduction before/after the limiter.
    pub glue_gain_reduction_db: f32,
    /// Brickwall limiter gain reduction.
    pub limiter_gain_reduction_db: f32,
    pub clipped: bool,
    pub clipped_l: bool,
    pub clipped_r: bool,
}

pub struct MeterBus {
    bands: [AtomicU32; 4],
    bands_b: [AtomicU32; 4],
    low: [AtomicU32; 2],
    pads: [AtomicU32; super::sampler::PAD_COUNT],
    siren: AtomicU32,
    peak_l: AtomicU32,
    peak_r: AtomicU32,
    cue_peak_l: AtomicU32,
    cue_peak_r: AtomicU32,
    booth_peak_l: AtomicU32,
    booth_peak_r: AtomicU32,
    rms_l: AtomicU32,
    rms_r: AtomicU32,
    echo_return: AtomicU32,
    reverb_return: AtomicU32,
    mic_peak: AtomicU32,
    mic_rms: AtomicU32,
    talkover_duck_db: AtomicU32,
    gain_reduction_db: AtomicU32,
    glue_gain_reduction_db: AtomicU32,
    limiter_gain_reduction_db: AtomicU32,
    clipped_l: AtomicBool,
    clipped_r: AtomicBool,
}

impl MeterBus {
    pub fn new() -> Self {
        Self {
            bands: std::array::from_fn(|_| AtomicU32::new(0)),
            bands_b: std::array::from_fn(|_| AtomicU32::new(0)),
            low: std::array::from_fn(|_| AtomicU32::new(0)),
            pads: std::array::from_fn(|_| AtomicU32::new(0)),
            siren: AtomicU32::new(0),
            peak_l: AtomicU32::new(0),
            peak_r: AtomicU32::new(0),
            cue_peak_l: AtomicU32::new(0),
            cue_peak_r: AtomicU32::new(0),
            booth_peak_l: AtomicU32::new(0),
            booth_peak_r: AtomicU32::new(0),
            rms_l: AtomicU32::new(0),
            rms_r: AtomicU32::new(0),
            echo_return: AtomicU32::new(0),
            reverb_return: AtomicU32::new(0),
            mic_peak: AtomicU32::new(0),
            mic_rms: AtomicU32::new(0),
            talkover_duck_db: AtomicU32::new(0),
            gain_reduction_db: AtomicU32::new(0),
            glue_gain_reduction_db: AtomicU32::new(0),
            limiter_gain_reduction_db: AtomicU32::new(0),
            clipped_l: AtomicBool::new(false),
            clipped_r: AtomicBool::new(false),
        }
    }

    pub fn publish(&self, frame: MeterFrame) {
        for (meter, peak) in self.bands.iter().zip(frame.bands) {
            meter.fetch_max(peak.max(0.0).to_bits(), ORDER);
        }
        for (meter, peak) in self.bands_b.iter().zip(frame.bands_b) {
            meter.fetch_max(peak.max(0.0).to_bits(), ORDER);
        }
        for (meter, peak) in self.low.iter().zip(frame.low) {
            meter.fetch_max(peak.max(0.0).to_bits(), ORDER);
        }
        for (meter, peak) in self.pads.iter().zip(frame.pads) {
            meter.fetch_max(peak.max(0.0).to_bits(), ORDER);
        }
        self.siren.fetch_max(frame.siren.max(0.0).to_bits(), ORDER);
        self.peak_l
            .fetch_max(frame.peak_l.max(0.0).to_bits(), ORDER);
        self.peak_r
            .fetch_max(frame.peak_r.max(0.0).to_bits(), ORDER);
        self.publish_output_peaks(
            [frame.cue_peak_l, frame.cue_peak_r],
            [frame.booth_peak_l, frame.booth_peak_r],
        );
        self.rms_l.store(frame.rms_l.max(0.0).to_bits(), ORDER);
        self.rms_r.store(frame.rms_r.max(0.0).to_bits(), ORDER);
        self.echo_return
            .fetch_max(frame.echo_return.max(0.0).to_bits(), ORDER);
        self.reverb_return
            .fetch_max(frame.reverb_return.max(0.0).to_bits(), ORDER);
        self.mic_peak
            .fetch_max(frame.mic_peak.max(0.0).to_bits(), ORDER);
        self.mic_rms.store(frame.mic_rms.max(0.0).to_bits(), ORDER);
        self.talkover_duck_db
            .fetch_max(frame.talkover_duck_db.max(0.0).to_bits(), ORDER);
        self.gain_reduction_db
            .fetch_max(frame.gain_reduction_db.max(0.0).to_bits(), ORDER);
        self.glue_gain_reduction_db
            .fetch_max(frame.glue_gain_reduction_db.max(0.0).to_bits(), ORDER);
        self.limiter_gain_reduction_db
            .fetch_max(frame.limiter_gain_reduction_db.max(0.0).to_bits(), ORDER);
        let clip_l = frame.clipped_l || (frame.clipped && !frame.clipped_r);
        let clip_r = frame.clipped_r || (frame.clipped && !frame.clipped_l);
        if clip_l {
            self.clipped_l.store(true, ORDER);
        }
        if clip_r {
            self.clipped_r.store(true, ORDER);
        }
    }

    /// Publishes only the cue and booth peaks, for the output stage that runs after the mixer.
    pub fn publish_output_peaks(&self, cue: [f32; 2], booth: [f32; 2]) {
        for (meter, peak) in [
            (&self.cue_peak_l, cue[0]),
            (&self.cue_peak_r, cue[1]),
            (&self.booth_peak_l, booth[0]),
            (&self.booth_peak_r, booth[1]),
        ] {
            meter.fetch_max(peak.max(0.0).to_bits(), ORDER);
        }
    }

    /// Takes the accumulated peak/hold frame and clears the per-read hold values.
    pub fn take(&self) -> MeterFrame {
        let clipped_l = self.clipped_l.swap(false, ORDER);
        let clipped_r = self.clipped_r.swap(false, ORDER);
        MeterFrame {
            bands: std::array::from_fn(|index| f32::from_bits(self.bands[index].swap(0, ORDER))),
            bands_b: std::array::from_fn(|index| {
                f32::from_bits(self.bands_b[index].swap(0, ORDER))
            }),
            low: std::array::from_fn(|index| f32::from_bits(self.low[index].swap(0, ORDER))),
            pads: std::array::from_fn(|index| f32::from_bits(self.pads[index].swap(0, ORDER))),
            siren: f32::from_bits(self.siren.swap(0, ORDER)),
            peak_l: f32::from_bits(self.peak_l.swap(0, ORDER)),
            peak_r: f32::from_bits(self.peak_r.swap(0, ORDER)),
            cue_peak_l: f32::from_bits(self.cue_peak_l.swap(0, ORDER)),
            cue_peak_r: f32::from_bits(self.cue_peak_r.swap(0, ORDER)),
            booth_peak_l: f32::from_bits(self.booth_peak_l.swap(0, ORDER)),
            booth_peak_r: f32::from_bits(self.booth_peak_r.swap(0, ORDER)),
            rms_l: f32::from_bits(self.rms_l.load(ORDER)),
            rms_r: f32::from_bits(self.rms_r.load(ORDER)),
            echo_return: f32::from_bits(self.echo_return.swap(0, ORDER)),
            reverb_return: f32::from_bits(self.reverb_return.swap(0, ORDER)),
            mic_peak: f32::from_bits(self.mic_peak.swap(0, ORDER)),
            mic_rms: f32::from_bits(self.mic_rms.load(ORDER)),
            talkover_duck_db: f32::from_bits(self.talkover_duck_db.swap(0, ORDER)),
            gain_reduction_db: f32::from_bits(self.gain_reduction_db.swap(0, ORDER)),
            glue_gain_reduction_db: f32::from_bits(self.glue_gain_reduction_db.swap(0, ORDER)),
            limiter_gain_reduction_db: f32::from_bits(
                self.limiter_gain_reduction_db.swap(0, ORDER),
            ),
            clipped: clipped_l || clipped_r,
            clipped_l,
            clipped_r,
        }
    }

    pub fn clear_clip(&self) {
        self.clipped_l.store(false, ORDER);
        self.clipped_r.store(false, ORDER);
    }

    pub fn clear_clip_channel(&self, channel: usize) {
        if channel == 0 {
            self.clipped_l.store(false, ORDER);
        } else {
            self.clipped_r.store(false, ORDER);
        }
    }
}

impl Default for MeterBus {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_bus_retains_max_across_publishes_and_resets_on_take() {
        let bus = MeterBus::new();
        let first = MeterFrame {
            bands: [0.2, 0.8, 0.1, 0.3],
            peak_l: 0.4,
            peak_r: 0.9,
            rms_l: 0.25,
            rms_r: 0.5,
            gain_reduction_db: 3.5,
            clipped_l: true,
            ..MeterFrame::default()
        };
        let second = MeterFrame {
            bands: [0.6, 0.3, 0.5, 0.1],
            peak_l: 0.7,
            peak_r: 0.2,
            rms_l: 0.1,
            rms_r: 0.15,
            gain_reduction_db: 1.0,
            clipped_r: false,
            ..MeterFrame::default()
        };
        bus.publish(first);
        bus.publish(second);
        bus.publish_output_peaks([0.3, 0.2], [0.1, 0.6]);
        bus.publish_output_peaks([0.1, 0.4], [0.5, 0.2]);

        let taken = bus.take();
        assert_eq!(taken.bands, [0.6, 0.8, 0.5, 0.3]);
        assert_eq!(taken.peak_l, 0.7);
        assert_eq!(taken.peak_r, 0.9);
        assert_eq!([taken.cue_peak_l, taken.cue_peak_r], [0.3, 0.4]);
        assert_eq!([taken.booth_peak_l, taken.booth_peak_r], [0.5, 0.6]);
        assert_eq!(taken.rms_l, 0.1);
        assert_eq!(taken.rms_r, 0.15);
        assert_eq!(taken.gain_reduction_db, 3.5);
        assert!(taken.clipped);
        assert!(taken.clipped_l);
        assert!(!taken.clipped_r);

        bus.publish(MeterFrame {
            clipped_l: true,
            clipped_r: true,
            ..MeterFrame::default()
        });
        bus.clear_clip_channel(0);
        let channel_cleared = bus.take();
        assert!(!channel_cleared.clipped_l);
        assert!(channel_cleared.clipped_r);

        let cleared = bus.take();
        assert_eq!(cleared.peak_l, 0.0);
        assert_eq!(cleared.peak_r, 0.0);
        assert_eq!([cleared.cue_peak_l, cleared.booth_peak_r], [0.0, 0.0]);
        assert!(!cleared.clipped);
        assert!(!cleared.clipped_l);
        assert!(!cleared.clipped_r);
    }
}
