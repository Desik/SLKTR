//! The audio engine as a library, so integration tests can reach the live mixer. The app itself
//! is the `slktr` binary, which compiles the same modules from `main.rs`.
#![forbid(unsafe_code)]
// Most of the engine is used only by the binary.
#![allow(dead_code, unused_imports)]

pub(crate) use slktr_core::{crate_list, params, preset, track_meta};
// Unit tests run once, in the binary.
#[cfg(not(test))]
pub mod audio;
