//! Guided tests of SLKTR with real equipment.
//!
//! [`catalog`] defines the tests. [`Engine`] walks through them one step at a time and never
//! blocks, so the terminal, `--json` and MCP can all drive it. SLKTR itself is reached through
//! [`App`]; tests of this crate use a simulated one and never touch a real device.
//!
//! Three rules hold everywhere:
//! - Only a real measurement or a person's answer can lead to [`Outcome::Passed`].
//! - Every change to SLKTR is written to the undo list before it is made.
//! - Results never hold track names, paths, user names or network addresses.
#![forbid(unsafe_code)]

pub mod catalog;
mod checks;
mod engine;
mod live;
mod model;
mod readiness;
mod report;
mod sandbox;
mod store;
mod undo;

pub use engine::{Choice, Engine, Input, Phase, View};
pub use live::{App, AppError, IpcApp};
pub use model::*;
pub use readiness::{Found, Question, Readiness, TestReadiness, busy, readiness, told_before};
pub use report::{Report, build_report};
pub use store::{Store, default_dir};
pub use undo::{Restored, UndoEntry, UndoList};
