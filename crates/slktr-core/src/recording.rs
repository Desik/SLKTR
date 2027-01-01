//! Takes on disk: 32-bit float WAVE files with a small manifest, safe against a crash.
//!
//! An [`ActiveTake`] is written while it plays. A [`StoredTake`] waits to be saved or discarded.
//! [`find_unfinished`] brings back the takes that an earlier run left behind.

pub mod export;
pub mod plays;
mod session;
pub mod tracklist;
pub mod wav;

pub use session::{ActiveTake, NewTake, StoredTake, find_unfinished};

use serde::{Deserialize, Serialize};

/// The samples are 32-bit little-endian float, interleaved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl TakeFormat {
    fn frame_bytes(self) -> u64 {
        u64::from(self.channels) * 4
    }

    /// Guards the divisions and header fields against a nonsense format.
    fn is_usable(self) -> bool {
        (1..=64).contains(&self.channels) && (1..=1_000_000).contains(&self.sample_rate)
    }
}
