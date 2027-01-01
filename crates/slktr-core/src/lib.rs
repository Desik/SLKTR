//! Pure-Rust domain logic, library persistence, analysis, importers, MIDI and audio DSP for SLKTR.
#![forbid(unsafe_code)]

pub mod actions;
pub mod analysis;
pub mod art_cache;
pub mod asio_detect;
pub mod audio;
pub mod backup;
pub mod crate_list;
pub mod db;
pub mod drop_files;
pub mod exchange;
pub mod health;
pub mod i18n;
pub mod importers;
pub mod library;
pub mod midi;
pub mod ops;
pub mod params;
pub mod portable;
pub mod preset;
pub mod recording;
pub mod relink;
mod reset;
pub mod sample_kit;
pub mod serato_tags;
pub mod smart_crate;
pub mod tooltips;
pub mod track_meta;
pub mod update_check;
pub mod usb_export;
pub mod waveform;
