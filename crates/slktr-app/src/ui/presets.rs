use crate::{DropdownId, PresetCommand, State};
use PresetCommand::*;
use rune::El;
pub(super) const COMMANDS: [PresetCommand; 6] = [New, Save, Load, Import, Export, Reset];
pub(crate) fn preset_strip(state: &State, compact: bool) -> El {
    let p = super::theme::palette(state.settings.theme);
    super::header::header_selector(
        state,
        p,
        DropdownId::SoundPreset,
        p.green,
        if compact { 26. } else { 62. },
    )
}
