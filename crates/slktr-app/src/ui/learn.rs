//! MIDI learn toggle, arm status and mapping-profile actions, and the live `KEY` mode overlay and
//! footer bar.

use super::controls::{down_chevron, tiny_button, tiny_button_tx};
use super::theme::{HARDWARE_RADIUS, ICON_SM, Palette, TYPE_BUTTON_SMALL, label, mono};
use super::tooltip::{Text, TooltipExt};
use crate::State;
use crate::midi::mapping::{
    BindingKind, BindingResolution, BindingSource, LearnTarget, MappingTable, MidiAction,
};
use rune::{Color, Cursor, El, el, row};
use slktr_core::actions::ActionId;
use slktr_core::i18n::control_name;
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::Locale;
use slktr_core::tooltips::TooltipId;
use slktr_ipc::protocol::MidiSetParams;
use slktr_ui::button::{TextButton, TextButtonColors, text_button};
use std::cell::RefCell;
use std::time::{Duration, Instant};

/// Height shared by the learn bar's own pills, matching its small buttons.
const PILL_H: f32 = 20.0;
const PRESET_W: f32 = 128.0;
/// Alpha of a highlight colour for a control that can be picked but is not. A picked control's
/// colour is opaque.
const IDLE_ALPHA: f32 = 0.7;

pub(super) fn learn_target_name(target: LearnTarget) -> Text {
    match target {
        LearnTarget::Param(id) => control_name(id),
        LearnTarget::Action(MidiAction::TriggerPad(slot)) => say::MidiLearnSamplePadNumber {
            slot: format!("{:02}", slot + 1),
        }
        .say(),
        LearnTarget::Action(action) => crate::action_label(action).into(),
    }
}

/// The highlight of a mappable control while MIDI Learn is on.
pub(super) fn selection(state: &State, target: impl Into<LearnTarget>) -> Option<Color> {
    if !state.learn.active() {
        return None;
    }
    let p = &state.active_palette;
    Some(if !state.learn.is_selected(target) {
        p.learn.alpha(IDLE_ALPHA)
    } else if state.learn.confirmation().is_some() {
        p.green
    } else {
        p.learn
    })
}

// Absolute, inert L-shaped corner brackets keep the control's hit box and layout identical.
fn corners(mut face: El, color: Color) -> El {
    for (left, right) in [(Some(0.), None), (None, Some(0.))] {
        for (top, bottom) in [(Some(0.), None), (None, Some(0.))] {
            for (w, h) in [(6., 2.), (2., 6.)] {
                face = face.child(
                    el().pin(left, top, right, bottom)
                        .size(w, h)
                        .fill(color)
                        .inert(),
                );
            }
        }
    }
    face
}

/// Ableton-style highlight shared by MIDI Learn and `KEY` mode:
/// - Unselected bindable controls (`color.a < 1.0`): flat translucent tint wash ONLY (zero border).
/// - Selected / armed control (`color.a >= 1.0`): translucent tint + 4 crisp corner brackets ONLY.
fn highlight(color: Color) -> El {
    let picked = color.a >= 1.;
    let face = el()
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .radius(HARDWARE_RADIUS)
        .fill(color.alpha(if picked { 0.24 } else { 0.18 }));
    if picked { corners(face, color) } else { face }
}

fn arm(state: &mut State, target: LearnTarget) {
    match target {
        LearnTarget::Param(id) => {
            state.learn.arm(id);
        }
        LearnTarget::Action(action) => {
            state.learn.arm_action(action);
        }
    }
}

pub(super) trait LearnControl {
    fn learn_area(self, color: Option<Color>) -> El;
    fn learn_region(self, state: &State, target: impl Into<LearnTarget>) -> El;
    fn learn_arm(self, state: &State, target: impl Into<LearnTarget>) -> El;
    fn learn_press(self, state: &State, target: impl Into<LearnTarget>) -> El;
    fn learn_face(self, color: Option<Color>) -> El;
}

impl LearnControl for El {
    fn learn_area(self, color: Option<Color>) -> El {
        self.learn_face(color)
    }

    fn learn_region(self, state: &State, target: impl Into<LearnTarget>) -> El {
        if !state.learn.active() {
            return self;
        }
        let target = target.into();
        let color = selection(state, target);
        self.learn_area(color)
            .on_background_press(move |state: &mut State| arm(state, target))
    }

    fn learn_face(self, color: Option<Color>) -> El {
        let Some(color) = color else { return self };
        self.child(highlight(color).inert())
    }

    fn learn_press(self, state: &State, target: impl Into<LearnTarget>) -> El {
        if !state.learn.active() {
            return self;
        }
        let target = target.into();
        self.learn_arm(state, target)
            .learn_face(selection(state, target))
    }

    fn learn_arm(self, state: &State, target: impl Into<LearnTarget>) -> El {
        if !state.learn.active() {
            return self;
        }
        let target = target.into();
        self.on_press(move |state: &mut State| arm(state, target))
    }
}

/// The key shown for `id`, or `Unbound`.
fn chord_caption(state: &State, id: ActionId) -> String {
    state.settings.keybinds.chord_for(id).map_or_else(
        || {
            TextKey::MidiLearnUnbound
                .text(state.settings.locale)
                .to_owned()
        },
        |chord| chord.to_string(),
    )
}

pub(super) trait KeyModeControl {
    /// While `KEY` mode is on, covers the control with a highlight; its key is in the tooltip.
    /// A click on the cover arms `id` and never reaches the control underneath.
    fn key_mode_press(self, state: &State, id: ActionId) -> El;
}

impl KeyModeControl for El {
    fn key_mode_press(self, state: &State, id: ActionId) -> El {
        if !state.key_mode {
            return self;
        }
        let p = &state.active_palette;
        let color = if state
            .keybind_conflict
            .is_some_and(|(target, ..)| target == id)
        {
            p.red
        } else if state.keybind_capture == Some(id) {
            p.amber
        } else {
            p.amber.alpha(IDLE_ALPHA)
        };
        let chord = chord_caption(state, id);
        let name = super::settings::localized_action_name(id, state.settings.locale);
        // A control with nothing to act on right now can still be given a key.
        self.disabled(false).child(
            highlight(color)
                .key("key-mode-cover")
                .role("button")
                .label(
                    say::MidiLearnActionShortcut {
                        action: &name,
                        key: &chord,
                    }
                    .with(state.settings.locale),
                )
                .cursor(Cursor::Pointer)
                .text_tooltip(
                    say::MidiLearnKey { name, chord }.say(),
                    Some(TextKey::MidiLearnClickToArmThenPressA.say()),
                )
                .on_press(move |state: &mut State| state.arm_keybind(id))
                .on_secondary_press(|_: &mut State, _: rune::PointerPress, _: &mut rune::Tx| {}),
        )
    }
}

/// The row both footers build on: the same height, spacing and mode badge.
fn mode_bar(key: &'static str, badge: &'static str, color: Color, ink: Color) -> El {
    row()
        .key(key)
        .grow(1.)
        .min_w(0.)
        .h(PILL_H)
        .px(4.)
        .items_center()
        .gap(6.)
        .radius(4.)
        .fill(color.alpha(0.02))
        .clip_x()
        .child(
            el().w(84.)
                .h(18.)
                .shrink_by(0.)
                .radius(2.)
                .center()
                .fill(color)
                .child(label(badge, 12., 800., ink)),
        )
}

/// The footer while `KEY` mode is on: the armed action and its key, or a key conflict to settle,
/// then `EXIT`. It has the height and place of the MIDI Learn bar.
pub(super) fn key_mode_bar(state: &State) -> El {
    let locale = state.settings.locale;
    let p = &state.active_palette;
    let conflict = state.keybind_conflict;
    let color = if conflict.is_some() { p.red } else { p.amber };
    let (target, detail, help) = if let Some((target, chord, other)) = conflict {
        let detail = say::MidiLearnKeyInUse {
            key: chord.to_string(),
            other: super::settings::localized_action_name(other, locale),
        }
        .with(locale);
        let help = say::MidiLearnKeyAlreadyUsed {
            key: chord.to_string(),
            other: Text::each(|locale| super::settings::localized_action_name(other, locale)),
        }
        .say();
        (Some(target), detail, help)
    } else if let Some(target) = state.keybind_capture {
        let detail = TextKey::MidiLearnPressAKeyBackspaceRemovesIt.text(locale);
        let help = TextKey::MidiLearnPressAKeyTip.say();
        (Some(target), detail.to_owned(), help)
    } else if state.keybinds_unsaved {
        (
            None,
            state.status.get(locale).to_owned(),
            state.status.clone(),
        )
    } else {
        let detail = TextKey::MidiLearnClickAHighlightedControlThenPress.text(locale);
        let help = TextKey::MidiLearnClickThenPressTip.say();
        (None, detail.to_owned(), help)
    };
    let pair_button = |key: &'static str, caption: &'static str, accessible: TextKey| {
        compact_button(tiny_button(p, key, caption, false, p.amber, |_| {}))
            .label(accessible.text(locale))
            .text_tooltip(accessible.say(), None)
    };
    let mut bar = mode_bar(
        "key-mode-bar",
        TextKey::MidiLearnKeyMode.text(locale),
        color,
        p.bg,
    );
    if let Some(target) = target {
        bar = bar
            .child(
                label(
                    &super::settings::localized_action_name(target, locale),
                    13.,
                    750.,
                    p.ink,
                )
                .truncate()
                .max_w(220.)
                .key("key-mode-target"),
            )
            .child(
                mono(
                    say::MidiLearnCurrentKey {
                        key: chord_caption(state, target),
                    }
                    .with(locale),
                    12.,
                    650.,
                    p.muted,
                )
                .key("key-mode-current")
                .shrink_by(0.),
            );
    }
    bar = bar.child(
        mono(detail, 12., 700., color)
            .truncate()
            .min_w(0.)
            .grow(1.)
            .text_tooltip(help, None),
    );
    if conflict.is_some() {
        bar = bar
            .child(
                pair_button(
                    "key-mode-swap",
                    TextKey::CommonSwapKeys.text(locale),
                    TextKey::MidiLearnSwapTheTwoKeys,
                )
                .on_press(State::swap_keybind_conflict),
            )
            .child(
                pair_button(
                    "key-mode-cancel",
                    TextKey::CommonCancel.text(locale),
                    TextKey::MidiLearnKeepTheOldKeys,
                )
                .on_press(State::cancel_keybind_capture),
            );
    }
    bar.child(
        pair_button(
            "key-mode-exit",
            TextKey::ConfirmExit.text(locale),
            TextKey::MidiLearnExitKeyModeTip,
        )
        .on_press(State::exit_key_mode),
    )
}

/// `CH 1 CC 14 (14-bit)`. A binding without a channel listens on all of them.
fn source_summary(locale: Locale, source: BindingSource) -> String {
    let channel = source.channel.map_or_else(
        || TextKey::MidiLearnAnyChCaps.text(locale).to_owned(),
        |channel| format!("CH {channel}"),
    );
    let control = match source.kind {
        BindingKind::Cc => format!("CC {}", source.number),
        BindingKind::Note => say::MidiLearnNoteCaps {
            number: source.number,
        }
        .with(locale),
        BindingKind::PitchBend => "PITCH BEND".to_owned(),
    };
    // Pitch bend is always 14-bit, so saying it adds nothing.
    let detail = if source.encoding.is_some() {
        TextKey::MidiLearnRelative.text(locale)
    } else if source.kind == BindingKind::Cc && source.resolution == BindingResolution::FourteenBit
    {
        TextKey::MidiLearn14Bit.text(locale)
    } else {
        ""
    };
    format!("{channel} {control}{detail}")
}

/// The control bound to `target`, and how many more there are.
fn binding_summary(locale: Locale, mapping: &MappingTable, target: LearnTarget) -> Option<String> {
    let mut bindings = mapping
        .bindings()
        .iter()
        .filter(|binding| binding.target() == target);
    let first = bindings.next()?;
    let summary = source_summary(
        locale,
        BindingSource {
            channel: first.channel,
            kind: first.kind,
            number: first.number,
            resolution: first.resolution,
            encoding: first.encoding,
        },
    );
    Some(match bindings.count() {
        0 => summary,
        more => format!("{summary} +{more}"),
    })
}

/// The footer while MIDI Learn is on: the picked control and its mapping, or what to do next.
pub(super) fn feedback(state: &State) -> Option<El> {
    if !state.learn.active() {
        return None;
    }
    let p = &state.active_palette;
    let Some(target) = state.learn.selected() else {
        let (detail, help) = if state.status.is_empty() {
            let detail =
                TextKey::MidiLearnClickAHighlightedControlThenMove.text(state.settings.locale);
            let help = TextKey::MidiLearnClickThenMoveTip.say();
            (detail.to_owned(), help)
        } else {
            (
                state.status.get(state.settings.locale).to_owned(),
                state.status.clone(),
            )
        };
        return Some(
            mode_bar("learn-feedback", "MIDI LEARN", p.learn, p.bg).child(
                mono(detail, 12., 700., p.learn)
                    .key("status")
                    .truncate()
                    .min_w(0.)
                    .grow(1.)
                    .text_tooltip(help, None),
            ),
        );
    };
    let binding = binding_summary(state.settings.locale, &state.mapping, target);
    let (badge, color, detail, help, current) = match state.learn.confirmation() {
        None => {
            let detail = TextKey::MidiLearnMoveAKnobOrFaderOr.text(state.settings.locale);
            (
                TextKey::CommonWaitingCaps.text(state.settings.locale),
                p.learn,
                detail.to_owned(),
                TextKey::MidiLearnMoveAKnobTip.say(),
                Some(
                    say::MidiLearnCurrentKey {
                        key: binding
                            .as_deref()
                            .unwrap_or(TextKey::CommonUnmapped.text(state.settings.locale)),
                    }
                    .with(state.settings.locale),
                ),
            )
        }
        Some((event, saved)) => {
            // The table knows what the event cannot: a 14-bit upgrade or a relative encoder.
            let source =
                binding.unwrap_or_else(|| source_summary(state.settings.locale, event.into()));
            let result = if saved {
                TextKey::MidiLearnSaved
            } else {
                TextKey::MidiLearnNotSavedRetry
            };
            let help = say::MidiLearnSourceAndResult {
                source: &source,
                result,
            }
            .say();
            let detail = help.get(state.settings.locale).to_owned();
            (
                TextKey::MidiLearnMappedCaps.text(state.settings.locale),
                p.green,
                detail,
                help,
                None,
            )
        }
    };
    let target_name = learn_target_name(target);
    let countdown = state
        .learn
        .timeout_remaining_ms()
        .map(|ms| format!("{}s", ms.div_ceil(1000)));
    let mut bar = mode_bar("learn-feedback", badge, color, p.bg)
        .children(countdown.map(|left| {
            mono(left, 12., 750., p.amber)
                .key("learn-timeout")
                .shrink_by(0.)
        }))
        .child(
            label(target_name.get(state.settings.locale), 13., 750., p.ink)
                // Keyed: the countdown before it comes and goes.
                .key("learn-target")
                .truncate()
                .max_w(220.)
                .text_tooltip(target_name.clone(), None),
        )
        .children(current.map(|current| {
            mono(current, 12., 650., p.muted)
                .key("learn-current-binding")
                .truncate()
                .max_w(150.)
                .shrink_by(0.)
        }))
        .child(
            mono(detail, 12., 700., color)
                .key("learn-detail")
                .truncate()
                .min_w(0.)
                .grow(1.)
                .text_tooltip(help, None),
        );
    if state.learn.confirmation().is_some() && state.window_size()[0] >= 1600. {
        bar = bar.child(
            label(
                TextKey::MidiLearnClickAgainToRemapEscTo.text(state.settings.locale),
                12.,
                650.,
                p.muted,
            )
            .key("learn-remap-hint"),
        );
    }
    Some(bar)
}

const PRESET_CACHE_AGE: Duration = Duration::from_secs(5);

/// The preset names read last: every name for the pickers, then the saved ones alone.
type PresetCache = Option<(Instant, Vec<String>, Vec<String>)>;

thread_local! {
    static PRESET_CACHE: RefCell<PresetCache> = const { RefCell::new(None) };
}

/// The folder is read at most every few seconds, never on each frame.
fn cached_presets<T>(read_names: impl FnOnce(&[String], &[String]) -> T) -> T {
    PRESET_CACHE.with_borrow_mut(|cache| {
        if cache
            .as_ref()
            .is_none_or(|(read, ..)| read.elapsed() >= PRESET_CACHE_AGE)
        {
            let saved = crate::preset::list_user_midi_presets().unwrap_or_default();
            let mut names: Vec<String> = slktr_core::midi::presets::builtin_presets()
                .into_iter()
                .map(|preset| preset.name)
                .collect();
            names.extend(saved.iter().cloned());
            dedup_names(&mut names);
            *cache = Some((Instant::now(), names, saved));
        }
        let (_, names, saved) = cache.as_ref().expect("filled above");
        read_names(names, saved)
    })
}

/// Built-in and saved MIDI preset names, cached for the preset pickers and their menus.
pub(crate) fn midi_preset_names() -> Vec<String> {
    cached_presets(|names, _| names.to_vec())
}

/// Whether `name` is a preset saved in the MIDI folder, which can be overwritten or deleted.
pub(super) fn is_saved_midi_preset(name: &str) -> bool {
    cached_presets(|_, saved| saved.iter().any(|saved| saved.eq_ignore_ascii_case(name)))
}

/// Makes the next read see a preset file that was just added or removed.
pub(super) fn forget_midi_preset_names() {
    PRESET_CACHE.set(None);
}

/// A saved preset replaces the built-in one of the same name, so each name is offered once.
fn dedup_names(names: &mut Vec<String>) {
    let mut kept: Vec<String> = Vec::with_capacity(names.len());
    names.retain(|name| {
        let new = !kept.iter().any(|seen| seen.eq_ignore_ascii_case(name));
        if new {
            kept.push(name.clone());
        }
        new
    });
}

fn set_midi(state: &mut State, params: MidiSetParams) {
    if let Err(error) = state.ipc_midi_set(params, &mut false) {
        state.status = say::MessageCouldNotChangeTheMidiSetting {
            error: error.message,
        }
        .say();
    }
}

fn preset_picker(state: &State, p: &Palette) -> El {
    let active = &state.midi_host.active_preset;
    let open = state.dropdown_is_open(crate::DropdownId::MidiPreset);
    let names = midi_preset_names()
        .iter()
        .map(|name| {
            if name.eq_ignore_ascii_case(active) {
                say::MidiLearnCurrent { name }.with(state.settings.locale)
            } else {
                name.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    row()
        .key("learn-preset")
        .role("button")
        .label(
            say::MidiLearnMidiPresetChooseAControllerMapping { name: active }
                .with(state.settings.locale),
        )
        .focusable(true)
        .size(PRESET_W, PILL_H)
        .shrink_by(0.)
        .px(6.)
        .gap(4.)
        .items_center()
        .justify_between()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1., if open { p.learn } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { p.learn } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .tooltip_with_note(
            TooltipId::MidiLearnPresetPicker,
            say::MidiLearnChooseControllerMappingPresets { names }.say(),
        )
        .on_press(|state: &mut State| state.toggle_dropdown(crate::DropdownId::MidiPreset))
        .on_layout(|state: &mut State, rect: [f32; 4]| {
            state.set_dropdown_anchor(crate::DropdownId::MidiPreset, rect);
        })
        .child(
            label(active, TYPE_BUTTON_SMALL, 700., p.ink)
                .truncate()
                .grow(1.0)
                .min_w(0.),
        )
        .child(down_chevron(ICON_SM, p.muted).shrink_by(0.0))
}

/// An on/off pill: solid when lit, outlined in `color` when on but not working, dim when off.
#[allow(clippy::too_many_arguments)]
fn toggle_pill(
    locale: Locale,
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    on: bool,
    lit: bool,
    color: Color,
    tip: TooltipId,
    help: Text,
) -> El {
    let (fill, border, ink) = match (on, lit) {
        (true, true) => (color, color, p.bg),
        (true, false) => (color.alpha(0.14), color, color),
        (false, _) => (p.panel_hi, p.line, p.dim),
    };
    text_button(
        TextButton {
            label: help.get(locale).to_owned(),
            role: "switch",
            checked: Some(on),
            height: Some(PILL_H),
            pad_x: 6.0,
            font: TYPE_BUTTON_SMALL,
            weight: 750.0,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill,
            border: Some(border),
            ink,
            hover_fill: Some(if on { fill } else { p.control_hover }),
            hover_border: Some(if on { border } else { p.control_hover_line }),
            press_fill: None,
        },
    )
    .tooltip_with_note(tip, help)
}

fn takeover_pill(state: &State, p: &Palette) -> El {
    let on = state.settings.midi.soft_takeover;
    let help = if on {
        TextKey::MidiLearnPickupOn
    } else {
        TextKey::MidiLearnPickupOff
    };
    toggle_pill(
        state.settings.locale,
        p,
        "learn-pickup",
        "PICKUP",
        on,
        on,
        p.green,
        TooltipId::MidiLearnPickupToggle,
        help.say(),
    )
    .on_press(|state: &mut State| {
        let next = !state.settings.midi.soft_takeover;
        set_midi(
            state,
            MidiSetParams {
                soft_takeover: Some(next),
                ..Default::default()
            },
        );
    })
}

fn led_pill(state: &State, p: &Palette) -> El {
    let on = state.midi_host.out.enabled();
    let port = state.midi_host.out.port();
    let help = match (on, port) {
        (true, Some(port)) => say::MidiLearnLightsOnPort { port }.say(),
        (true, None) => TextKey::MidiLearnLightsOnNoOutput.say(),
        (false, _) => TextKey::MidiLearnLightsOff.say(),
    };
    let color = if port.is_some() { p.green } else { p.amber };
    toggle_pill(
        state.settings.locale,
        p,
        "learn-led",
        "LED",
        on,
        port.is_some(),
        color,
        TooltipId::MidiLearnLedToggle,
        help,
    )
    .on_press(|state: &mut State| {
        let next = !state.midi_host.out.enabled();
        set_midi(
            state,
            MidiSetParams {
                feedback_enabled: Some(next),
                ..Default::default()
            },
        );
    })
}

fn compact_button(button: El) -> El {
    button
        .h(PILL_H)
        .min_h(PILL_H)
        .px(5.0)
        .py(0.0)
        .shrink_by(0.0)
}

pub(crate) fn learn_bar(state: &State) -> El {
    let p = &state.active_palette;
    let bar = row().gap(4.0).h(PILL_H).items_center().shrink_by(0.);
    // Short captions, so each button spells out what it does.
    let named = |button: El, text: TextKey| {
        compact_button(button)
            .label(text.text(state.settings.locale))
            .text_tooltip(text.say(), None)
    };
    let identified = |button: El, text: &str, note: Text, tip| {
        compact_button(button)
            .label(text)
            .tooltip_with_note(tip, note)
    };
    let leave = TextKey::MidiLearnExitMidiLearn.say();
    // The key that leaves MIDI Learn is the one that opened it.
    let exit = match state
        .settings
        .keybinds
        .format_label(ActionId::ToggleMidiLearn)
    {
        Some(key) => say::MidiLearnExitWithKey { key }.say(),
        None => TextKey::MidiLearnExitMidiLearn.say(),
    };
    bar.child(preset_picker(state, p))
        .child(takeover_pill(state, p))
        .child(led_pill(state, p))
        .child(identified(
            tiny_button(
                p,
                "learn-clear",
                TextKey::ConfirmClear.text(state.settings.locale),
                state.learn.armed().is_some(),
                p.learn,
                |state| state.clear_armed_mapping(),
            ),
            TextKey::MidiLearnClearTheSelectedControlsMapping.text(state.settings.locale),
            TextKey::MidiLearnClearSelectedMappingTip.say(),
            TooltipId::MidiLearnClearBinding,
        ))
        .child(named(
            tiny_button(
                p,
                "map-default",
                TextKey::SettingsMidiDefaultButton.text(state.settings.locale),
                false,
                p.blue,
                |state| state.reset_mapping_to_builtin(),
            ),
            TextKey::MidiLearnRestoreMappingTip,
        ))
        .child(named(
            tiny_button(
                p,
                "map-save",
                TextKey::SettingsMidiSaveButton.text(state.settings.locale),
                false,
                p.blue,
                |state| state.save_mapping_and_preset(),
            ),
            TextKey::MidiLearnSaveMappingTip,
        ))
        .child(named(
            tiny_button(
                p,
                "map-load",
                TextKey::SettingsMidiLoadButton.text(state.settings.locale),
                false,
                p.blue,
                |state| state.load_mapping_from_config(),
            ),
            TextKey::MidiLearnLoadMappingTip,
        ))
        .child(named(
            tiny_button_tx(
                p,
                "map-export",
                TextKey::SettingsMidiExportButton.text(state.settings.locale),
                false,
                p.blue,
                |state, tx| super::actions::export_mapping(state.settings.locale, tx),
            ),
            TextKey::MidiLearnExportMappingTip,
        ))
        .child(named(
            tiny_button_tx(
                p,
                "map-import",
                TextKey::SettingsMidiImportButton.text(state.settings.locale),
                false,
                p.blue,
                |state, tx| super::actions::import_mapping(state.settings.locale, tx),
            ),
            TextKey::MidiLearnImportMappingTip,
        ))
        .child(identified(
            tiny_button(
                p,
                "learn-exit",
                TextKey::ConfirmExit.text(state.settings.locale),
                false,
                p.learn,
                |state| state.toggle_midi_learn(),
            ),
            leave.get(state.settings.locale),
            exit,
            TooltipId::MidiLearnExit,
        ))
}

#[cfg(test)]
mod tests {}
