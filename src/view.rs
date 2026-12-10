//! Rune view entry point. The rack is composed in `ui/` so controls and panels can be
//! iterated independently under `rune dev` hot patching.

use crate::State;
use rune::{Cx, El};

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    crate::ui::view(state, cx)
}
