//! The audio engine and its DSP building blocks.

#[cfg(test)]
pub use slktr_core::audio::svf;
pub use slktr_core::audio::{
    biquad, clock, deck, demo, filter, fx_rack, graph, inserts, keylock, master, meter, mic,
    sampler, siren, tape_echo, track, transport,
};

mod asio_guard;
mod backspin;
pub(crate) mod capture;
pub(crate) mod control;
pub(crate) mod cpal_input;
pub(crate) mod deck_load;
pub(crate) mod devices;
pub(crate) mod dvs_bus;
pub mod engine;
#[cfg(test)]
pub(crate) mod harness;
pub mod input;
mod live_riaa;
mod music_only;
pub mod output;
mod recorder;

pub use engine::Engine;
pub use input::InputDeviceInfo;
pub use output::OutputDevice;
