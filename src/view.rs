//! Rune view entry point. The rack is composed in `ui/` so controls and panels can be
//! iterated independently under `rune dev` hot patching.

use crate::State;
use rune::{Cx, El};

/// Top-level view passed to `AppSpec`. With Rune's `hot` feature, Rune dispatches this entry
/// through subsecond's jump table, so edits under `src/ui/` patch in place while `State` and the
/// audio engine stay alive.
#[inline(never)]
pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    crate::ui::view(state, cx)
}
