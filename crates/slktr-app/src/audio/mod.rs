//! The audio engine and its DSP building blocks.

#[cfg(test)]
pub use slktr_core::audio::svf;
pub use slktr_core::audio::{
    biquad, clock, deck, demo, filter, graph, inserts, keylock, master, meter, reverb, sampler,
    siren, spring_reverb, tape_echo, track, transport,
};

mod backspin;
pub(crate) mod capture;
pub(crate) mod deck_load;
pub mod engine;
#[cfg(test)]
pub(crate) mod harness;
pub mod input;
pub mod output;

pub use engine::{Band, Engine};
pub use input::InputDeviceInfo;
pub use output::OutputDevice;
