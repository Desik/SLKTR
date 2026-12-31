//! Hover tooltips: a mix-friendly delay, immediate dismissal on any input, and a passive card
//! drawn above everything that never takes pointer events.

use std::borrow::Cow;
use std::time::{Duration, Instant};

use rune::{BoolHandler, Cursor, El, PointerEvent, PointerHandler, WheelHandler, col, el, row};
use slktr_core::actions::{ActionId, KeybindMap};
use slktr_core::tooltips::{Locale, TooltipId, TooltipMode, tooltip_for};

use super::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono};
use crate::State;

/// Tooltip text that is not in the [`TooltipId`] registry: a translated pair from [`tr`], or data
/// such as a track or device name, which reads the same in every language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Text {
    en: Cow<'static, str>,
    es: Cow<'static, str>,
}

impl Text {
    fn get(&self, locale: Locale) -> &str {
        match locale {
            Locale::En => &self.en,
            Locale::Es => &self.es,
        }
    }
}

/// English and Spanish tooltip text, picked when the card is drawn.
pub(crate) fn tr(en: impl Into<Cow<'static, str>>, es: impl Into<Cow<'static, str>>) -> Text {
    Text {
        en: en.into(),
        es: es.into(),
    }
}

impl From<String> for Text {
    fn from(data: String) -> Self {
        tr(data.clone(), data)
    }
}

impl From<&str> for Text {
    fn from(data: &str) -> Self {
        data.to_owned().into()
    }
}

/// What a hovered control wants to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TooltipTarget {
    Id(TooltipId),
    IdWithNote {
        id: TooltipId,
        note: Text,
    },
    Dynamic {
        title: Text,
        detail: Option<Text>,
        /// The action whose current key shows in the badge.
        action: Option<ActionId>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedTooltip {
    pub title: String,
    pub detail: Option<String>,
    pub shortcut: Option<String>,
}

/// The text to show for `target`, or `None` when tooltips are off. Notes and details only show
/// in [`TooltipMode::Detailed`].
pub(crate) fn resolve_tooltip(
    target: &TooltipTarget,
    mode: TooltipMode,
    locale: Locale,
) -> Option<ResolvedTooltip> {
    if mode == TooltipMode::Off {
        return None;
    }
    let from_id = |id: TooltipId, note: Option<&str>| {
        let spec = tooltip_for(id, locale);
        let detail = match note {
            Some(note) => format!("{}\n{note}", spec.detail),
            None => spec.detail.to_owned(),
        };
        ResolvedTooltip {
            title: spec.title.to_owned(),
            detail: Some(detail),
            shortcut: spec.shortcut.map(str::to_owned),
        }
    };
    let mut resolved = match target {
        TooltipTarget::Id(id) => from_id(*id, None),
        TooltipTarget::IdWithNote { id, note } => from_id(*id, Some(note.get(locale))),
        TooltipTarget::Dynamic { title, detail, .. } => ResolvedTooltip {
            title: title.get(locale).to_owned(),
            detail: detail.as_ref().map(|text| text.get(locale).to_owned()),
            shortcut: None,
        },
    };
    if mode == TooltipMode::Simple {
        resolved.detail = None;
    }
    Some(resolved)
}

/// The badge for a control whose keys can be changed, from the user's keys. `None` leaves the
/// fixed text (Esc, Alt+F4 and controls without a key); `Some(None)` means no key is set.
fn bound_shortcut(id: TooltipId, map: &KeybindMap) -> Option<Option<String>> {
    use ActionId as Act;
    use TooltipId as Id;
    let key = |action| map.format_label(action);
    let both = |a: Option<String>, b: Option<String>| match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} (A), {b} (B)")),
        (Some(a), None) => Some(format!("{a} (A)")),
        (None, Some(b)) => Some(format!("{b} (B)")),
        (None, None) => None,
    };
    let decks = |action: fn(u8) -> Act| both(key(action(0)), key(action(1)));
    // The keys of several actions, or nothing when none has one.
    let list = |actions: &[Act], separator: &str| {
        let keys: Vec<_> = actions.iter().filter_map(|&action| key(action)).collect();
        (!keys.is_empty()).then(|| keys.join(separator))
    };
    let joined = |parts: [Option<String>; 2]| {
        let parts: Vec<_> = parts.into_iter().flatten().collect();
        (!parts.is_empty()).then(|| parts.join("; "))
    };
    let band = |band: u8| decks_with_band(map, band).map(|keys| format!("{keys}; hold to cut"));
    Some(match id {
        Id::LayoutSingleDeck | Id::LayoutDualDeck => key(Act::ToggleLayoutMode),
        Id::ThemeToggle => key(Act::CycleSkin),
        Id::MidiLearn => key(Act::ToggleMidiLearn),
        Id::MixToggle | Id::MixNow => key(Act::TriggerMix),
        Id::PresetMenu => key(Act::TogglePresetMenu),
        Id::SamplerToggle => key(Act::ToggleSampler),
        Id::DeckPlay => both(
            key(Act::DeckPlayPause(0)).or_else(|| key(Act::PlayPause)),
            key(Act::DeckPlayPause(1)),
        ),
        Id::DeckCue => joined([
            decks(Act::DeckCueJump),
            list(&[Act::DeckCueSet(0), Act::DeckCueSet(1)], ", ")
                .map(|keys| format!("set: {keys}")),
        ]),
        Id::DeckNudgeBack => decks(Act::DeckNudgeBack),
        Id::DeckNudgeForward => decks(Act::DeckNudgeForward),
        Id::DeckBeatJumpBack => decks(Act::DeckBeatJumpBack),
        Id::DeckBeatJumpForward => decks(Act::DeckBeatJumpForward),
        Id::DeckAutoLoop => joined([
            decks(Act::DeckAutoLoop),
            list(&[Act::DeckLoopToggle(0), Act::DeckLoopToggle(1)], ", ")
                .map(|keys| format!("whole track: {keys}")),
        ]),
        Id::DeckInstantDoubles => decks(Act::DeckInstantDouble),
        Id::DeckHandoff => decks(Act::DeckHandoff),
        Id::DeckLoadTrack | Id::LibraryEnterTarget => key(Act::LibraryLoadSelected),
        Id::MixerIsoHigh => band(3),
        Id::MixerIsoMid => band(2),
        Id::MixerIsoMidLow => band(1),
        Id::MixerIsoLow => band(0),
        Id::MixerIsoKill => both(kill_keys(map, 0), kill_keys(map, 1)),
        Id::LibrarySearch => key(Act::LibrarySearchFocus),
        Id::LibraryAddFolder => key(Act::LibraryAddFolder),
        Id::LibraryQueueToggle => key(Act::LibraryToggleQueue),
        Id::LibraryCrateItem => list(&[Act::LibraryPrev, Act::LibraryNext], ", "),
        Id::LibraryAnalyze => key(Act::LibraryToggleAnalysis),
        Id::QueueAutoDjNext => key(Act::AutoDjNext),
        Id::SamplerPad => {
            let pads: Vec<_> = (0..8).map(Act::SamplerPad).collect();
            list(&pads, " ")
        }
        Id::FxAuxPunch => {
            let parts: Vec<_> = [
                key(Act::EchoPunchHold).map(|keys| format!("{keys} (echo)")),
                key(Act::ReverbPunchHold).map(|keys| format!("{keys} (reverb)")),
            ]
            .into_iter()
            .flatten()
            .collect();
            (!parts.is_empty()).then(|| parts.join(", "))
        }
        Id::FxDubSirenTrigger => key(Act::SirenHold),
        Id::FooterRecordToggle => key(Act::ToggleRecord),
        Id::FooterRecordMark => key(Act::AddMarker),
        Id::FooterStopAll => key(Act::GlobalStop),
        _ => return None,
    })
}

/// The momentary cut keys of one band.
fn decks_with_band(map: &KeybindMap, band: u8) -> Option<String> {
    let keys: Vec<_> = [(0, "A"), (1, "B")]
        .into_iter()
        .filter_map(|(deck, name)| {
            let id = ActionId::BandKillHold { deck, band };
            map.format_label(id).map(|key| format!("{key} ({name})"))
        })
        .collect();
    (!keys.is_empty()).then(|| keys.join(", "))
}

/// One deck's four kill keys, as a range while they are still consecutive digits.
fn kill_keys(map: &KeybindMap, deck: u8) -> Option<String> {
    let keys: Vec<_> = (0..4)
        .filter_map(|band| map.format_label(ActionId::BandKillToggle { deck, band }))
        .collect();
    let digits: Vec<u32> = keys.iter().filter_map(|key| key.parse().ok()).collect();
    if digits.len() == 4 && digits.windows(2).all(|pair| pair[1] == pair[0] + 1) {
        return Some(format!("{}-{}", digits[0], digits[3]));
    }
    (!keys.is_empty()).then(|| keys.join(" "))
}

#[derive(Debug)]
struct Hover {
    target: TooltipTarget,
    /// `[x, y, w, h]` in window points; all zero until the pointer reports the element.
    anchor: [f32; 4],
    since: Instant,
    visible: bool,
}

impl Hover {
    fn matches_leave(&self, target: &TooltipTarget, anchor: [f32; 4]) -> bool {
        self.target == *target
            || (anchor[2] > 0.0 && self.anchor == anchor)
            || same_control(&self.target, target)
    }
}

/// True when two targets identify the same control even if a dynamic note changed while hovered.
fn same_control(a: &TooltipTarget, b: &TooltipTarget) -> bool {
    a == b
        || matches!(
            (a, b),
            (
                TooltipTarget::IdWithNote { id: a, .. },
                TooltipTarget::IdWithNote { id: b, .. }
            ) if a == b
        )
}

/// The one hover in progress. All of it runs on the UI thread.
#[derive(Debug, Default)]
pub(crate) struct TooltipState {
    hover: Option<Hover>,
    /// Dismissed while the pointer was on it: stays quiet until the pointer leaves.
    suppressed: Option<TooltipTarget>,
    /// The element the pointer last moved over, which may arrive before its hover.
    pointed: Option<(TooltipTarget, [f32; 4])>,
    /// A card was taken down and the screen still has to catch up.
    redraw: bool,
}

impl TooltipState {
    pub const HOVER_DELAY: Duration = Duration::from_millis(400);

    pub fn on_hover_change(
        &mut self,
        target: TooltipTarget,
        inside: bool,
        anchor: [f32; 4],
        now: Instant,
    ) {
        if inside {
            if self.suppressed.as_ref() == Some(&target) {
                return;
            }
            // Entering another control means the pointer left the suppressed one.
            self.suppressed = None;
            if let Some(hover) = &mut self.hover
                && hover.target == target
            {
                return;
            }
            self.redraw |= self.hover.as_ref().is_some_and(|hover| hover.visible);
            self.hover = Some(Hover {
                target,
                anchor,
                since: now,
                visible: false,
            });
        } else {
            if self
                .suppressed
                .as_ref()
                .is_some_and(|s| same_control(s, &target))
            {
                self.suppressed = None;
            }
            if self
                .hover
                .as_ref()
                .is_some_and(|hover| hover.matches_leave(&target, anchor))
            {
                self.redraw |= self.hover.take().is_some_and(|hover| hover.visible);
            }
        }
    }

    /// Records where the pointed element is. Returns `true` when a visible card has to move.
    pub fn update_anchor(&mut self, target: &TooltipTarget, anchor: [f32; 4]) -> bool {
        match &mut self.pointed {
            Some((pointed, rect)) if same_control(pointed, target) => {
                *pointed = target.clone();
                *rect = anchor;
            }
            _ => self.pointed = Some((target.clone(), anchor)),
        }
        match &mut self.hover {
            Some(hover)
                if hover.target == *target
                    || (anchor[2] > 0.0 && hover.anchor == anchor)
                    || same_control(&hover.target, target) =>
            {
                let changed = hover.anchor != anchor || hover.target != *target;
                hover.anchor = anchor;
                hover.target = target.clone();
                changed && hover.visible
            }
            _ => false,
        }
    }

    /// Where the pointer last found `target`, or zeroes if it has not moved over it yet.
    fn anchor_of(&self, target: &TooltipTarget) -> [f32; 4] {
        match &self.pointed {
            Some((pointed, anchor)) if same_control(pointed, target) => *anchor,
            _ => [0.0; 4],
        }
    }

    /// Takes the card down at once, for a press, drag, wheel or key.
    pub fn dismiss(&mut self) {
        if let Some(hover) = self.hover.take() {
            self.redraw |= hover.visible;
            self.suppressed = Some(hover.target);
        }
    }

    /// Shows a hover that has waited long enough. Returns `true` when the screen is out of date.
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = std::mem::take(&mut self.redraw);
        if let Some(hover) = &mut self.hover
            && !hover.visible
            && now.saturating_duration_since(hover.since) >= Self::HOVER_DELAY
        {
            hover.visible = true;
            changed = true;
        }
        changed
    }

    pub fn visible_tooltip(
        &self,
        mode: TooltipMode,
        locale: Locale,
    ) -> Option<(ResolvedTooltip, [f32; 4])> {
        let hover = self.hover.as_ref()?;
        if !hover.visible || hover.anchor[2] <= 0.0 {
            return None;
        }
        Some((resolve_tooltip(&hover.target, mode, locale)?, hover.anchor))
    }

    fn hovered(&self) -> Option<&TooltipTarget> {
        self.hover.as_ref().map(|hover| &hover.target)
    }
}

const GAP: f32 = 6.0;
const MARGIN: f32 = 6.0;

/// Top left corner for a card: below the anchor, above it if that would clip, always on screen.
pub(crate) fn clamp_tooltip_position(
    anchor: [f32; 4],
    card_w: f32,
    card_h: f32,
    viewport: [f32; 2],
) -> [f32; 2] {
    let below = anchor[1] + anchor[3] + GAP;
    let y = if below + card_h > viewport[1] - MARGIN {
        anchor[1] - card_h - GAP
    } else {
        below
    };
    [
        anchor[0].clamp(MARGIN, (viewport[0] - card_w - MARGIN).max(MARGIN)),
        y.clamp(MARGIN, (viewport[1] - card_h - MARGIN).max(MARGIN)),
    ]
}

const CARD_W: f32 = 280.0;
const CARD_PAD: f32 = 8.0;

/// A generous size for the card, so placement never has to wait for a layout pass.
fn card_size(tip: &ResolvedTooltip) -> [f32; 2] {
    let chars = |text: &str| text.chars().count() as f32;
    let badge = tip
        .shortcut
        .as_deref()
        .map_or(0.0, |s| chars(s) * 7.0 + 18.0);
    let width = if tip.detail.is_some() {
        CARD_W
    } else {
        (chars(&tip.title) * 7.5 + badge + CARD_PAD * 2.0 + 2.0).min(CARD_W)
    };
    let inner = width - CARD_PAD * 2.0 - 2.0;
    let lines = |text: &str, advance: f32, room: f32| -> f32 {
        text.split('\n')
            .map(|line| (chars(line) * advance / room).ceil().max(1.0))
            .sum()
    };
    let mut height = lines(&tip.title, 7.0, inner - badge) * 16.0 + CARD_PAD * 2.0;
    if let Some(detail) = &tip.detail {
        height += lines(detail, 6.0, inner) * 14.0 + 4.0;
    }
    [width, height]
}

/// The visible card. It has no handlers, so presses, hover and wheel pass through it.
pub(crate) fn overlay(state: &State) -> Option<El> {
    let (mut tip, anchor) = state
        .tooltip
        .visible_tooltip(state.settings.tooltip_mode, state.settings.locale)?;
    let keybinds = &state.settings.keybinds;
    match state.tooltip.hovered() {
        Some(TooltipTarget::Id(id) | TooltipTarget::IdWithNote { id, .. }) => {
            if let Some(shortcut) = bound_shortcut(*id, keybinds) {
                tip.shortcut = shortcut;
            }
        }
        Some(TooltipTarget::Dynamic {
            action: Some(action),
            ..
        }) => tip.shortcut = keybinds.format_label(*action),
        _ => {}
    }
    let p = &state.active_palette;
    let viewport = state.window_size();
    let [width, height] = card_size(&tip);
    let [x, y] = clamp_tooltip_position(anchor, width, height, viewport);

    let mut head = row().w_full().gap(8.0).items_start().child(
        label(&tip.title, TYPE_BUTTON_SMALL, 800.0, p.ink)
            .wrap()
            .grow(1.0)
            .min_w(0.0),
    );
    if let Some(shortcut) = tip.shortcut {
        head = head.child(
            el().px(5.0)
                .py(1.0)
                .radius(HARDWARE_RADIUS)
                .border(1.0, p.muted.alpha(0.6))
                .shrink_by(0.0)
                .child(mono(shortcut, TYPE_META, 700.0, p.ink)),
        );
    }
    let mut card = col()
        .key("tooltip-card")
        .w(width)
        .px(CARD_PAD)
        .py(CARD_PAD)
        .gap(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.surface_tooltip)
        .border(1.0, p.border_tooltip)
        .child(head);
    if let Some(detail) = &tip.detail {
        card = card.child(
            super::theme::reading_label(detail, TYPE_META, 500.0, p.muted)
                .wrap()
                .w_full(),
        );
    }
    // A card above its control hangs from its own bottom edge, so a generous height estimate
    // never leaves it floating.
    Some(if y + height <= anchor[1] {
        let bottom = (viewport[1] - anchor[1] + GAP).max(MARGIN);
        card.pin(Some(x), None, None, Some(bottom))
    } else {
        card.pin(Some(x), Some(y), None, None)
    })
}

/// Attaches a tooltip to a control. Handlers already on the element keep working. Apply it after
/// the element's own `on_pointer_move`, `on_hover_change`, `on_any_press` and `on_wheel`.
pub(crate) trait TooltipExt: Sized {
    fn tooltip(self, id: TooltipId) -> Self;
    fn tooltip_with_note(self, id: TooltipId, note: impl Into<Text>) -> Self;
    /// A tooltip made of data, shown as it is. Words for the reader go through
    /// [`TooltipExt::text_tooltip`].
    fn dynamic_tooltip(self, title: impl Into<String>, detail: Option<String>) -> Self;
    fn text_tooltip(self, title: impl Into<Text>, detail: Option<Text>) -> Self;
    /// Like [`TooltipExt::text_tooltip`], with the current key of `action` in the badge.
    fn keyed_tooltip(self, action: ActionId, title: Text, detail: Text) -> Self;
}

impl TooltipExt for El {
    fn tooltip(self, id: TooltipId) -> Self {
        attach(self, TooltipTarget::Id(id))
    }

    fn tooltip_with_note(self, id: TooltipId, note: impl Into<Text>) -> Self {
        let note = note.into();
        attach(self, TooltipTarget::IdWithNote { id, note })
    }

    fn dynamic_tooltip(self, title: impl Into<String>, detail: Option<String>) -> Self {
        self.text_tooltip(title.into(), detail.map(Text::from))
    }

    fn text_tooltip(self, title: impl Into<Text>, detail: Option<Text>) -> Self {
        let target = TooltipTarget::Dynamic {
            title: title.into(),
            detail,
            action: None,
        };
        attach(self, target)
    }

    fn keyed_tooltip(self, action: ActionId, title: Text, detail: Text) -> Self {
        let target = TooltipTarget::Dynamic {
            title,
            detail: Some(detail),
            action: Some(action),
        };
        attach(self, target)
    }
}

/// The anchor comes from pointer events, not `on_layout`: Rune reports a layout only when it
/// changes, and controls on the two decks share a [`TooltipId`].
fn attach(element: El, target: TooltipTarget) -> El {
    let moved = target.clone();
    element
        .chain_on_pointer_move_local_handler(PointerHandler::new(
            move |state: &mut State, event: PointerEvent, tx| {
                let anchor = [
                    event.window_x - event.x,
                    event.window_y - event.y,
                    event.w,
                    event.h,
                ];
                if !state.tooltip.update_anchor(&moved, anchor) {
                    tx.live_only();
                }
            },
        ))
        .chain_on_hover_change_handler(BoolHandler::new(move |state: &mut State, inside, tx| {
            let anchor = state.tooltip.anchor_of(&target);
            state
                .tooltip
                .on_hover_change(target.clone(), inside, anchor, Instant::now());
            // The poll tick redraws once there is something to show or take down.
            tx.live_only();
        }))
        // Window-wide and passive. A press or drag start takes the card down.
        .on_any_press(|state: &mut State, _, _, _| state.tooltip.dismiss())
        .chain_on_wheel_handler(WheelHandler::new(|state: &mut State, _, tx| {
            state.tooltip.dismiss();
            tx.live_only();
            false
        }))
}

/// `TOOLTIPS  DETAILED | SIMPLE | OFF`, for the General section of the main menu.
pub(crate) fn tooltip_mode_row(state: &State, p: &Palette) -> El {
    let current = state.settings.tooltip_mode;
    let pills = TooltipMode::ALL.map(|mode| {
        let active = mode == current;
        row()
            .key(match mode {
                TooltipMode::Detailed => "tooltip-mode-detailed",
                TooltipMode::Simple => "tooltip-mode-simple",
                TooltipMode::Off => "tooltip-mode-off",
            })
            .role("button")
            .label(mode.label())
            .checked(active)
            .focusable(true)
            .h(20.0)
            .px(7.0)
            .items_center()
            .justify_center()
            .radius(HARDWARE_RADIUS)
            .fill(if active { p.green.alpha(0.16) } else { p.well })
            .border(1.0, if active { p.green } else { p.line })
            .cursor(Cursor::Pointer)
            .on_press(move |state: &mut State| state.set_tooltip_mode(mode))
            .child(label(
                mode.label(),
                TYPE_META,
                800.0,
                if active { p.ink } else { p.muted },
            ))
            .tooltip(TooltipId::TooltipModeSelector)
    });
    row()
        .key("tooltip-mode-row")
        .w_full()
        .h(26.0)
        .min_h(26.0)
        .gap(4.0)
        .items_center()
        .child(
            label("TOOLTIPS", TYPE_BUTTON_SMALL, 700.0, p.ink)
                .grow(1.0)
                .min_w(0.0),
        )
        .children(pills)
}

#[cfg(test)]
mod tests {}
