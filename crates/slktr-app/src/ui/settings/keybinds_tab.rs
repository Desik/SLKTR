//! Keyboard shortcuts: search, filters and one row per action. A row is armed by pressing its
//! key; the next key press is read by the window's key handler.

#![forbid(unsafe_code)]

use super::SettingsTab;
use super::hairline;
use crate::ui::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono};
use crate::{KeybindShow, State, preset};
use rune::{Color, Cursor, El, ScrollSpec, TextStyle, col, el, row, text_input};
use slktr_core::actions::{ActionCategory, ActionId, KeyChord, all_actions};
use slktr_core::i18n::TextKey;
use slktr_core::i18n::reason;
#[cfg(any(debug_assertions, test))]
use slktr_core::say;
use slktr_core::tooltips::Locale;
use slktr_ui::settings::KeybindCaptureSpec;

/// Pane header and bottom padding of the popup, around this tab.
const SHELL_CHROME_H: f32 = 46.0 + 12.0 + 2.0;
const CHIP_W: f32 = 92.0;
const RESET_W: f32 = 52.0;
const CHIP_H: f32 = 22.0;

const CATEGORY_PILLS: [(&str, TextKey, Option<ActionCategory>); 7] = [
    ("All", TextKey::KeybindGroupAll, None),
    (
        "Transport",
        TextKey::KeybindGroupTransport,
        Some(ActionCategory::Transport),
    ),
    (
        "Cues",
        TextKey::KeybindGroupCues,
        Some(ActionCategory::CuesAndLoops),
    ),
    (
        "FX",
        TextKey::KeybindGroupFx,
        Some(ActionCategory::FxAndSampler),
    ),
    (
        "Mixer",
        TextKey::KeybindGroupMixer,
        Some(ActionCategory::MixerAndEq),
    ),
    (
        "Library",
        TextKey::KeybindGroupLibrary,
        Some(ActionCategory::LibraryAndNav),
    ),
    (
        "View",
        TextKey::KeybindGroupView,
        Some(ActionCategory::ViewAndSettings),
    ),
];

const SHOW_PILLS: [(&str, TextKey, KeybindShow); 4] = [
    ("All keys", TextKey::KeybindShowAll, KeybindShow::All),
    (
        "Assigned",
        TextKey::KeybindShowAssigned,
        KeybindShow::Assigned,
    ),
    (
        "Unassigned",
        TextKey::KeybindShowUnassigned,
        KeybindShow::Unassigned,
    ),
    ("Changed", TextKey::KeybindShowChanged, KeybindShow::Changed),
];

const CATEGORIES: [(ActionCategory, TextKey); 7] = [
    (ActionCategory::Transport, TextKey::KeybindHeadingTransport),
    (ActionCategory::CuesAndLoops, TextKey::KeybindHeadingCues),
    (ActionCategory::MixerAndEq, TextKey::KeybindHeadingMixer),
    (ActionCategory::FxAndSampler, TextKey::KeybindHeadingFx),
    (
        ActionCategory::LibraryAndNav,
        TextKey::KeybindHeadingLibrary,
    ),
    (ActionCategory::ViewAndSettings, TextKey::KeybindHeadingView),
    (ActionCategory::System, TextKey::SettingsSystem),
];

impl State {
    pub(crate) fn arm_keybind(&mut self, id: ActionId) {
        self.keybind_reset_armed = false;
        self.keybind_conflict = None;
        // Pressing the armed row again gives up.
        self.keybind_capture = (self.keybind_capture != Some(id)).then_some(id);
    }

    pub(crate) fn cancel_keybind_capture(&mut self) {
        self.keybind_capture = None;
        self.keybind_conflict = None;
        self.keybind_reset_armed = false;
    }

    /// Gives the armed action `chord`, or no key. A key another action holds changes nothing
    /// until the user chooses SWAP.
    pub(crate) fn capture_keybind(&mut self, chord: Option<KeyChord>) {
        let Some(target) = self.keybind_capture.take() else {
            return;
        };
        let map = &self.settings.keybinds;
        if let Some(chord) = chord
            && let Some(other) = map.conflict_for(target, chord)
        {
            self.keybind_conflict = Some((target, chord, other));
            return;
        }
        self.settings.keybinds.rebind(target, chord, false);
        self.save_keybinds();
    }

    pub(crate) fn swap_keybind_conflict(&mut self) {
        let Some((target, chord, _)) = self.keybind_conflict.take() else {
            return;
        };
        self.settings.keybinds.rebind(target, Some(chord), true);
        self.save_keybinds();
    }

    pub(crate) fn reset_keybind(&mut self, id: ActionId) {
        self.cancel_keybind_capture();
        self.settings.keybinds.reset_action(id);
        self.save_keybinds();
    }

    pub(crate) fn reset_all_keybinds(&mut self) {
        self.cancel_keybind_capture();
        self.settings.keybinds.reset_all();
        self.save_keybinds();
    }

    fn save_keybinds(&mut self) {
        let saved = preset::save_settings(&self.settings);
        self.keybinds_unsaved = saved.is_err();
        if let Err(error) = saved {
            self.status = say!(TextKey::SayCouldNotSaveShortcuts, reason(&error));
        }
    }

    /// Screenshot staging: the Keybinds tab with a key conflict on its first row. Nothing is
    /// saved.
    #[cfg(any(debug_assertions, test))]
    pub(crate) fn stage_keybind_conflict(&mut self) {
        self.open_settings(SettingsTab::Keybinds);
        let other = ActionId::DeckPlayPause(1);
        if let Some(chord) = self.settings.keybinds.chord_for(other) {
            self.keybind_capture = None;
            self.keybind_conflict = Some((ActionId::PlayPause, chord, other));
        }
    }
}

/// The deck an action belongs to.
fn deck_of(id: ActionId) -> Option<u8> {
    use ActionId as Id;
    match id {
        Id::DeckPlayPause(deck)
        | Id::DeckCueJump(deck)
        | Id::DeckCueSet(deck)
        | Id::DeckBackspin(deck)
        | Id::DeckNudgeBack(deck)
        | Id::DeckNudgeForward(deck)
        | Id::DeckSeekBack(deck)
        | Id::DeckSeekForward(deck)
        | Id::DeckBeatJumpBack(deck)
        | Id::DeckBeatJumpForward(deck)
        | Id::DeckInstantDouble(deck)
        | Id::DeckHandoff(deck)
        | Id::DeckSync(deck)
        | Id::DeckKeyLock(deck)
        | Id::DeckCueMonitor(deck)
        | Id::DeckLoopToggle(deck)
        | Id::DeckLoopAb(deck)
        | Id::DeckAutoLoop(deck)
        | Id::DeckFxHold(deck)
        | Id::DeckDvsMode { deck, .. }
        | Id::DeckHotCue { deck, .. }
        | Id::BandKillToggle { deck, .. }
        | Id::BandKillHold { deck, .. } => Some(deck),
        _ => None,
    }
}

fn translated_action(id: ActionId, locale: Locale) -> String {
    use ActionId as Id;
    use slktr_core::audio::dvs::DvsMode;
    let key = match id {
        Id::PlayPause | Id::DeckPlayPause(_) => TextKey::KeyActionPlayPause,
        Id::DeckCueJump(_) => TextKey::KeyActionCueJump,
        Id::DeckCueSet(_) => TextKey::KeyActionCueSet,
        Id::DeckBackspin(_) => TextKey::KeyActionBackspin,
        Id::DeckNudgeBack(_) => TextKey::KeyActionNudgeBack,
        Id::DeckNudgeForward(_) => TextKey::KeyActionNudgeForward,
        Id::DeckSeekBack(_) => TextKey::KeyActionSeekBack,
        Id::DeckSeekForward(_) => TextKey::KeyActionSeekForward,
        Id::DeckBeatJumpBack(_) => TextKey::KeyActionBeatBack,
        Id::DeckBeatJumpForward(_) => TextKey::KeyActionBeatForward,
        Id::DeckInstantDouble(_) => TextKey::KeyActionInstantDouble,
        Id::DeckHandoff(_) => TextKey::KeyActionHandoff,
        Id::DeckSync(_) => TextKey::KeyActionSync,
        Id::DeckKeyLock(_) => TextKey::KeyActionKeyLock,
        Id::ToggleAutoDj => TextKey::KeyActionAutoDj,
        Id::TriggerMix => TextKey::KeyActionMix,
        Id::DeckLoopToggle(_) => TextKey::KeyActionLoop,
        Id::DeckLoopAb(_) => TextKey::KeyActionLoopAb,
        Id::DeckAutoLoop(_) => TextKey::KeyActionLoopAuto,
        Id::CycleFilterMode => TextKey::KeyActionFilterMode,
        Id::MicPtt => TextKey::KeyActionMicPtt,
        Id::DeckCueMonitor(_) => TextKey::KeyActionHeadphoneCue,
        Id::ToggleSplitCue => TextKey::KeyActionSplitCue,
        Id::DeckFxHold(_) => TextKey::KeyActionDeckFx,
        Id::SirenHold => TextKey::KeyActionSirenHold,
        Id::EchoPunchHold => TextKey::KeyActionEchoPunch,
        Id::ReverbPunchHold => TextKey::KeyActionReverbPunch,
        Id::TapTempo => TextKey::KeyActionTempoTap,
        Id::SamplerStopPads => TextKey::KeyActionStopPads,
        Id::ToggleEcho => TextKey::KeyActionEcho,
        Id::ToggleReverb => TextKey::KeyActionReverb,
        Id::ToggleDubFilter => TextKey::KeyActionDubFilter,
        Id::ToggleAuxPunch => TextKey::KeyActionAuxPunch,
        Id::ToggleDubSiren => TextKey::KeyActionDubSiren,
        Id::ToggleMic => TextKey::KeyActionMic,
        Id::FxReturnKill => TextKey::KeyActionFxKill,
        Id::SirenLatch => TextKey::KeyActionSirenLatch,
        Id::MicMute => TextKey::KeyActionMicMute,
        Id::MicTalkover => TextKey::KeyActionMicTalkover,
        Id::EchoSync => TextKey::KeyActionEchoSync,
        Id::EchoPingPong => TextKey::KeyActionEchoPingPong,
        Id::EchoTimeMode => TextKey::KeyActionEchoTime,
        Id::CycleReverbType => TextKey::KeyActionReverbType,
        Id::FilterRouting => TextKey::KeyActionFilterRouting,
        Id::FilterLfoSync => TextKey::KeyActionFilterLfoSync,
        Id::CycleFilterLfoWave => TextKey::KeyActionFilterWave,
        Id::CycleSirenOscWave => TextKey::KeyActionSirenWave,
        Id::CycleSirenLfoWave => TextKey::KeyActionSirenLfo,
        Id::LibrarySearchFocus => TextKey::KeyActionSearch,
        Id::LibraryPrev => TextKey::KeyActionPrevTrack,
        Id::LibraryNext => TextKey::KeyActionNextTrack,
        Id::LibraryLoadSelected => TextKey::KeyActionLoadTrack,
        Id::LibraryAddFolder => TextKey::KeyActionAddFolder,
        Id::LibraryImportCrate => TextKey::KeyActionImport,
        Id::LibraryToggleAnalysis => TextKey::KeyActionAnalyze,
        Id::LibraryToggleQueue => TextKey::KeyActionQueue,
        Id::AutoDjNext => TextKey::KeyActionAutoNext,
        Id::ToggleSettings => TextKey::KeyActionSettings,
        Id::ToggleLibrary => TextKey::KeyActionLibrary,
        Id::ToggleFxConsole => TextKey::KeyActionFxConsole,
        Id::ToggleSampler => TextKey::KeyActionSampler,
        Id::ToggleMicPanel => TextKey::KeyActionMicPanel,
        Id::ToggleLayoutMode => TextKey::KeyActionLayout,
        Id::CycleSkin => TextKey::KeyActionSkin,
        Id::ToggleMidiLearn => TextKey::KeyActionMidiLearn,
        Id::TogglePresetMenu => TextKey::KeyActionPresetMenu,
        Id::ToggleFullscreen => TextKey::KeyActionFullscreen,
        Id::ToggleRecord => TextKey::KeyActionRecord,
        Id::AddMarker => TextKey::KeyActionMarker,
        Id::GlobalStop => TextKey::KeyActionStop,
        Id::SamplerPad(pad) => {
            return TextKey::KeyActionPad.with(locale, &[&(u16::from(pad) + 1).to_string()]);
        }
        Id::DeckHotCue { slot, .. } => {
            return TextKey::KeyActionHotCue.with(locale, &[&(u16::from(slot) + 1).to_string()]);
        }
        Id::DeckDvsMode { mode, .. } => {
            let name = match mode {
                DvsMode::Int => "INT",
                DvsMode::Abs => "ABS",
                DvsMode::Rel => "REL",
                DvsMode::Thru => "THRU",
            };
            return TextKey::KeyActionDvs.with(locale, &[name]);
        }
        Id::BandKillToggle { band, .. } | Id::BandKillHold { band, .. } => {
            let band = match band {
                0 => TextKey::KeyActionSubBand,
                1 => TextKey::KeyActionBassBand,
                2 => TextKey::KeyActionMidBand,
                _ => TextKey::KeyActionHighBand,
            };
            let key = if matches!(id, Id::BandKillHold { .. }) {
                TextKey::KeyActionBandHold
            } else {
                TextKey::KeyActionBandKill
            };
            return key.with(locale, &[band.text(locale)]);
        }
    };
    key.text(locale).to_owned()
}

pub(crate) fn action_name(id: ActionId, locale: Locale) -> String {
    if locale == Locale::En {
        return id.meta().label.to_owned();
    }
    let short = translated_action(id, locale);
    if let Some(deck) = deck_of(id) {
        TextKey::KeyActionDeck.with(locale, &[if deck == 0 { "A" } else { "B" }, &short])
    } else {
        short
    }
}

/// The row's name. The deck badge already says which deck it is.
fn row_name(id: ActionId, locale: Locale) -> String {
    if locale == Locale::Es {
        return translated_action(id, locale);
    }
    let full = id.meta().label;
    if deck_of(id).is_none() {
        return full.to_owned();
    }
    let rest = full
        .strip_prefix("Deck A ")
        .or_else(|| full.strip_prefix("Deck B "))
        .unwrap_or(full);
    if matches!(id, ActionId::DeckDvsMode { .. }) {
        return format!("DVS {rest}");
    }
    let mut characters = rest.chars();
    characters
        .next()
        .map(|first| first.to_uppercase().chain(characters).collect())
        .unwrap_or_default()
}

fn badge(p: &Palette, id: ActionId) -> El {
    use ActionCategory as Category;
    let (text, color) = match (deck_of(id), id.meta().category) {
        (Some(0), _) => ("A", p.deck_a),
        (Some(_), _) => ("B", p.deck_b),
        (None, Category::Transport) => ("A·B", p.green),
        (None, Category::CuesAndLoops) => ("CUE", p.amber),
        (None, Category::FxAndSampler) => ("FX", p.amber),
        (None, Category::MixerAndEq) => ("MIX", p.green),
        (None, Category::LibraryAndNav) => ("LIB", p.muted),
        (None, Category::ViewAndSettings) => ("UI", p.muted),
        (None, Category::System) => ("SYS", p.red),
    };
    el().w(24.0)
        .min_w(24.0)
        .h(20.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(color.alpha(0.14))
        .child(label(text, 9.0, 800.0, color))
}

/// A small flat button; `active` draws it as chosen.
fn button(p: &Palette, key: String, caption: &str, accessible: &str, active: bool) -> El {
    row()
        .key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .press_on_return()
        .h(CHIP_H)
        .min_h(CHIP_H)
        .shrink_by(0.0)
        .px(7.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active {
            p.green.alpha(0.14)
        } else {
            p.panel_hi
        })
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .child(label(
            caption,
            TYPE_META,
            if active { 700.0 } else { 500.0 },
            if active { p.ink } else { p.muted },
        ))
}

fn search_box(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let style = TextStyle::new(TYPE_BUTTON_SMALL, 500.0);
    row()
        .w_full()
        .h(28.0)
        .min_h(28.0)
        .shrink_by(0.0)
        .px(4.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            text_input(&state.keybind_search, style)
                .key("keybind-search-input")
                .label(TextKey::KeybindSearch.text(locale))
                .single_line()
                .placeholder(TextKey::KeybindSearch.text(locale), p.dim)
                .color(p.ink)
                .caret_color(p.deck_a)
                .selection_color(p.deck_a.alpha(0.30))
                .grow(1.0)
                .min_w(0.0)
                .h(22.0)
                .px(2.0)
                .py(4.0)
                .fill(Color::TRANSPARENT)
                .on_edit(|state: &mut State| &mut state.keybind_search),
        )
}

fn category_pills(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let pills = CATEGORY_PILLS.map(|(id, caption, category)| {
        let active = state.keybind_category == category;
        button(
            p,
            format!("keybind-category-{id}"),
            caption.text(locale),
            caption.text(locale),
            active,
        )
        .checked(active)
        .on_press(move |state: &mut State| state.keybind_category = category)
    });
    row()
        .w_full()
        .shrink_by(0.0)
        .gap(2.0)
        .items_center()
        .children(pills)
}

fn show_pills(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let pills = SHOW_PILLS.map(|(id, caption, show)| {
        let active = state.keybind_show == show;
        button(
            p,
            format!("keybind-show-{id}"),
            caption.text(locale),
            caption.text(locale),
            active,
        )
        .checked(active)
        .on_press(move |state: &mut State| state.keybind_show = show)
    });
    row()
        .w_full()
        .shrink_by(0.0)
        .gap(4.0)
        .items_center()
        .child(label(TextKey::KeybindShow.text(locale), TYPE_META, 500.0, p.muted).grow(1.0))
        .children(pills)
}

/// Whether the search box and both filters leave `id` in the list.
fn listed(state: &State, id: ActionId, query: &str) -> bool {
    let meta = id.meta();
    let category_matches = match state.keybind_category {
        None => true,
        Some(ActionCategory::ViewAndSettings) => matches!(
            meta.category,
            ActionCategory::ViewAndSettings | ActionCategory::System
        ),
        Some(category) => meta.category == category,
    };
    let chord = state.settings.keybinds.format_label(id);
    let shown = match state.keybind_show {
        KeybindShow::All => true,
        KeybindShow::Assigned => chord.is_some(),
        KeybindShow::Unassigned => chord.is_none(),
        KeybindShow::Changed => state
            .settings
            .keybinds
            .overrides
            .contains_key(meta.stable_id),
    };
    category_matches
        && shown
        && (query.is_empty()
            || meta.label.to_lowercase().contains(query)
            || super::search_contains(&action_name(id, state.settings.locale), query)
            || chord.is_some_and(|chord| chord.to_lowercase().contains(query)))
}

fn row_spec(state: &State, id: ActionId) -> KeybindCaptureSpec {
    let meta = id.meta();
    let map = &state.settings.keybinds;
    let conflict = state.keybind_conflict.filter(|(target, ..)| *target == id);
    KeybindCaptureSpec {
        key: format!("keybind-{}", meta.stable_id),
        action_label: action_name(id, state.settings.locale),
        description: None,
        chord: conflict.map_or_else(
            || map.format_label(id).unwrap_or_else(|| "–".to_owned()),
            |(_, chord, _)| chord.to_string(),
        ),
        armed: state.keybind_capture == Some(id),
        modified: map.overrides.contains_key(meta.stable_id),
        conflict_action: conflict.map(|(.., other)| action_name(other, state.settings.locale)),
    }
}

fn action_row(state: &State, p: &Palette, id: ActionId) -> El {
    let locale = state.settings.locale;
    let spec = row_spec(state, id);
    let conflict = spec.conflict_action.is_some();
    let mut name = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(1.0)
        .child(label(&row_name(id, locale), TYPE_BUTTON_SMALL, 500.0, p.muted).truncate());
    if let Some(other) = &spec.conflict_action {
        name = name.child(
            label(
                &TextKey::KeybindConflict.with(locale, &[other]),
                TYPE_META,
                500.0,
                p.amber,
            )
            .wrap()
            .w_full(),
        );
    } else if spec.armed {
        name = name.child(label(
            TextKey::KeybindArmedHelp.text(locale),
            TYPE_META,
            500.0,
            p.muted,
        ));
    }

    let caption = if spec.armed {
        TextKey::KeybindPressKey.text(locale)
    } else {
        spec.chord.as_str()
    };
    let border = if spec.armed {
        p.focus_ring
    } else if conflict {
        p.amber
    } else {
        p.line
    };
    let chip = row()
        .key(format!("{}-chord", spec.key))
        .role("button")
        .label(TextKey::UiShortcutOf.with(locale, &[&spec.action_label, caption]))
        .checked(spec.armed)
        .focusable(true)
        .press_on_return()
        .w(CHIP_W)
        .min_w(CHIP_W)
        .h(CHIP_H)
        .min_h(CHIP_H)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if spec.armed {
            p.focus_ring.alpha(0.16)
        } else {
            p.well
        })
        .border(1.0, border)
        .hover_border(if spec.armed {
            p.focus_ring
        } else {
            p.control_hover_line
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.arm_keybind(id))
        .child(mono(caption.to_owned(), TYPE_META, 500.0, p.muted).nowrap());

    let trailing = if conflict {
        row()
            .shrink_by(0.0)
            .gap(4.0)
            .child(
                button(
                    p,
                    format!("{}-swap", spec.key),
                    TextKey::UiSwapKeys.text(locale),
                    TextKey::UiSwapTheTwoKeys.text(locale),
                    true,
                )
                .on_press(State::swap_keybind_conflict),
            )
            .child(
                button(
                    p,
                    format!("{}-cancel", spec.key),
                    TextKey::UiCancel.text(locale),
                    TextKey::UiKeepTheOldKeys.text(locale),
                    false,
                )
                .on_press(State::cancel_keybind_capture),
            )
    } else if spec.modified {
        row().w(RESET_W).min_w(RESET_W).shrink_by(0.0).child(
            button(
                p,
                format!("{}-reset", spec.key),
                TextKey::UiReset.text(locale),
                &TextKey::UiResetShortcut.with(locale, &[&spec.action_label.to_string()]),
                false,
            )
            .on_press(move |state: &mut State| state.reset_keybind(id)),
        )
    } else {
        // Holds the column so the keys line up.
        row().w(RESET_W).min_w(RESET_W).shrink_by(0.0)
    };

    row()
        .key(spec.key)
        .w_full()
        .min_h(32.0)
        .shrink_by(0.0)
        .px(6.0)
        .py(4.0)
        .gap(8.0)
        .items_center()
        .fill(if conflict {
            p.amber.alpha(0.07)
        } else if spec.armed {
            p.focus_ring.alpha(0.06)
        } else {
            Color::TRANSPARENT
        })
        .child(badge(p, id))
        .child(name)
        .child(chip)
        .child(trailing)
}

fn action_list(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let query = state.keybind_search.text.trim().to_lowercase();
    let mut list = col()
        .key("keybind-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default());
    let mut empty = true;
    for (category, heading) in CATEGORIES {
        let mut actions: Vec<_> = all_actions()
            .filter(|&id| id.meta().category == category && listed(state, id, &query))
            .collect();
        if actions.is_empty() {
            continue;
        }
        empty = false;
        // Shared actions first, then all of Deck A, then all of Deck B.
        actions.sort_by_key(|&id| deck_of(id).map(|deck| deck + 1));
        list = list.child(
            row()
                .w_full()
                .h(24.0)
                .min_h(24.0)
                .shrink_by(0.0)
                .px(6.0)
                .items_center()
                .fill(p.panel)
                .child(label(heading.text(locale), TYPE_META, 700.0, p.muted)),
        );
        for id in actions {
            list = list.child(action_row(state, p, id)).child(hairline(p));
        }
    }
    if empty {
        list = list.child(label(
            TextKey::UiNoMatchingShortcuts.text(locale),
            TYPE_BUTTON_SMALL,
            500.0,
            p.muted,
        ));
    }
    list
}

fn footer(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let footer = row()
        .w_full()
        .h(CHIP_H)
        .min_h(CHIP_H)
        .shrink_by(0.0)
        .gap(6.0)
        .items_center();
    if !state.keybind_reset_armed {
        return footer.child(
            button(
                p,
                "keybind-reset-all".to_owned(),
                TextKey::KeybindResetAll.text(locale),
                TextKey::KeybindResetAllHint.text(locale),
                false,
            )
            .on_press(|state: &mut State| {
                state.cancel_keybind_capture();
                state.keybind_reset_armed = true;
            }),
        );
    }
    footer
        .child(label(
            TextKey::KeybindResetQuestion.text(locale),
            TYPE_META,
            700.0,
            p.ink,
        ))
        .child(
            button(
                p,
                "keybind-reset-confirm".to_owned(),
                TextKey::UiReset.text(locale),
                TextKey::KeybindRestoreAction.text(locale),
                true,
            )
            .on_press(State::reset_all_keybinds),
        )
        .child(
            button(
                p,
                "keybind-reset-cancel".to_owned(),
                TextKey::UiCancel.text(locale),
                TextKey::KeybindKeepAction.text(locale),
                false,
            )
            .on_press(State::cancel_keybind_capture),
        )
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    // The list scrolls on its own, so the filters and Reset All stay in view.
    let height = (state.settings_rect()[3] - SHELL_CHROME_H).max(240.0);
    col()
        .w_full()
        .h(height)
        .min_h(height)
        .shrink_by(0.0)
        .gap(8.0)
        .child(search_box(state, p))
        .child(category_pills(state, p))
        .child(
            row()
                .w_full()
                .shrink_by(0.0)
                .gap(6.0)
                .items_center()
                .child(
                    label(
                        TextKey::KeybindRebindHint.text(locale),
                        TYPE_META,
                        500.0,
                        p.muted,
                    )
                    .grow(1.0),
                )
                .child(
                    button(
                        p,
                        "keybind-live-key-mode".to_owned(),
                        TextKey::KeybindLiveMode.text(locale),
                        TextKey::KeybindLiveModeHint.text(locale),
                        true,
                    )
                    .on_press(State::enter_key_mode),
                ),
        )
        .child(show_pills(state, p))
        .child(action_list(state, p))
        .child(footer(state, p))
}
