//! The backspin handshake between control code and the audio thread.

use std::sync::atomic::{AtomicU8, Ordering};

const IDLE: u8 = 0;
/// Asked for; the audio thread has not started it.
const REQUESTED: u8 = 1;
const SPINNING: u8 = 2;
/// PLAY was pressed mid-spin; the audio thread is ramping back to speed.
const CANCELLING: u8 = 3;

/// What the audio thread should do with a deck this block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BackspinOrder {
    /// No spin. One still running locally belongs to a track that is gone.
    Stop,
    Start,
    Continue,
    Cancel,
}

/// One deck's backspin, from request to landing, in a single word. Every step is one
/// compare-and-swap from the state it expects, so neither side can undo the other's newer one.
#[derive(Default)]
pub(super) struct BackspinCell(AtomicU8);

impl BackspinCell {
    fn step(&self, from: u8, to: u8) -> bool {
        self.0
            .compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Requested, spinning or being cancelled.
    pub fn is_active(&self) -> bool {
        self.0.load(Ordering::Acquire) != IDLE
    }

    /// Control: false when a spin is already under way.
    pub fn request(&self) -> bool {
        self.step(IDLE, REQUESTED)
    }

    /// Control: PLAY. A spin that has not started simply never does.
    pub fn cancel(&self) {
        if !self.step(REQUESTED, IDLE) {
            self.step(SPINNING, CANCELLING);
        }
    }

    /// Control: the deck got another track.
    pub fn reset(&self) {
        self.0.store(IDLE, Ordering::Release);
    }

    /// Audio, once per block. `can_spin` is false without a track or in LIVE, which ends any spin.
    pub fn order(&self, can_spin: bool, spinning: bool) -> BackspinOrder {
        if !can_spin {
            self.step(REQUESTED, IDLE);
            self.finish();
            return BackspinOrder::Stop;
        }
        if self.step(REQUESTED, SPINNING) {
            return BackspinOrder::Start;
        }
        match self.0.load(Ordering::Acquire) {
            CANCELLING if spinning => BackspinOrder::Cancel,
            SPINNING if spinning => BackspinOrder::Continue,
            _ => {
                self.finish();
                BackspinOrder::Stop
            }
        }
    }

    /// Audio: the spin landed or its cancel ramp ended. Leaves a newer request alone.
    pub fn finish(&self) {
        if !self.step(SPINNING, IDLE) {
            self.step(CANCELLING, IDLE);
        }
    }
}
