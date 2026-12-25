//! Hover tooltips: a mix-friendly delay, immediate dismissal on any input, and a passive card
//! drawn above everything that never takes pointer events.

use std::time::{Duration, Instant};

use rune::{
    BoolHandler, Color, Cursor, El, PointerEvent, PointerHandler, WheelHandler, col, el, row,
};
use slktr_core::tooltips::{Locale, TooltipId, TooltipMode, tooltip_for};

use super::theme::{
    HARDWARE_RADIUS, INK, MUTED, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono,
};
use crate::State;

/// What a hovered control wants to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TooltipTarget {
    Id(TooltipId),
    IdWithNote {
        id: TooltipId,
        note: String,
    },
    Dynamic {
        title: String,
        detail: Option<String>,
        shortcut: Option<String>,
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
        TooltipTarget::IdWithNote { id, note } => from_id(*id, Some(note)),
        TooltipTarget::Dynamic {
            title,
            detail,
            shortcut,
        } => ResolvedTooltip {
            title: title.clone(),
            detail: detail.clone(),
            shortcut: shortcut.clone(),
        },
    };
    if mode == TooltipMode::Simple {
        resolved.detail = None;
    }
    Some(resolved)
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

    #[cfg(test)]
    pub fn is_pending(&self) -> bool {
        self.hover.as_ref().is_some_and(|hover| !hover.visible)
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
    let (tip, anchor) = state
        .tooltip
        .visible_tooltip(state.settings.tooltip_mode, state.settings.locale)?;
    let viewport = state.window_size();
    let [width, height] = card_size(&tip);
    let [x, y] = clamp_tooltip_position(anchor, width, height, viewport);

    let mut head = row().w_full().gap(8.0).items_start().child(
        label(&tip.title, TYPE_BUTTON_SMALL, 800.0, INK)
            .wrap()
            .grow(1.0)
            .min_w(0.0),
    );
    if let Some(shortcut) = tip.shortcut {
        head = head.child(
            el().px(5.0)
                .py(1.0)
                .radius(HARDWARE_RADIUS)
                .border(1.0, MUTED.alpha(0.6))
                .shrink_by(0.0)
                .child(mono(shortcut, TYPE_META, 700.0, INK)),
        );
    }
    let mut card = col()
        .key("tooltip-card")
        .w(width)
        .px(CARD_PAD)
        .py(CARD_PAD)
        .gap(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(hex(0x11_13_13))
        .border(1.0, hex(0x2D_33_33))
        .child(head);
    if let Some(detail) = &tip.detail {
        card = card.child(label(detail, TYPE_META, 500.0, MUTED).wrap().w_full());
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

fn hex(value: u32) -> Color {
    rune::color::hex(&format!("#{value:06x}")).unwrap_or(Color::BLACK)
}

/// Attaches a tooltip to a control. Handlers already on the element keep working. Apply it after
/// the element's own `on_pointer_move`, `on_hover_change`, `on_any_press` and `on_wheel`.
pub(crate) trait TooltipExt: Sized {
    fn tooltip(self, id: TooltipId) -> Self;
    fn tooltip_with_note(self, id: TooltipId, note: impl Into<String>) -> Self;
    fn dynamic_tooltip(self, title: impl Into<String>, detail: Option<String>) -> Self;
}

impl TooltipExt for El {
    fn tooltip(self, id: TooltipId) -> Self {
        attach(self, TooltipTarget::Id(id))
    }

    fn tooltip_with_note(self, id: TooltipId, note: impl Into<String>) -> Self {
        let note = note.into();
        attach(self, TooltipTarget::IdWithNote { id, note })
    }

    fn dynamic_tooltip(self, title: impl Into<String>, detail: Option<String>) -> Self {
        let title = title.into();
        attach(
            self,
            TooltipTarget::Dynamic {
                title,
                detail,
                shortcut: None,
            },
        )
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
mod tests {
    use super::*;

    const VIEWPORT: [f32; 2] = [1360.0, 720.0];
    const ANCHOR: [f32; 4] = [100.0, 100.0, 40.0, 24.0];

    #[test]
    fn modes_control_how_much_text_resolves() {
        let target = |shortcut: Option<&str>| TooltipTarget::Dynamic {
            title: "Play".into(),
            detail: Some("Start the deck.".into()),
            shortcut: shortcut.map(str::to_owned),
        };
        for shortcut in [Some("Space"), None] {
            let resolve = |mode| resolve_tooltip(&target(shortcut), mode, Locale::En);
            assert_eq!(resolve(TooltipMode::Off), None);
            let simple = resolve(TooltipMode::Simple).unwrap();
            assert_eq!((simple.title.as_str(), simple.detail), ("Play", None));
            assert_eq!(simple.shortcut.as_deref(), shortcut);
            let detailed = resolve(TooltipMode::Detailed).unwrap();
            assert_eq!(detailed.detail.as_deref(), Some("Start the deck."));
            assert_eq!(detailed.shortcut.as_deref(), shortcut);
        }
        let noted = TooltipTarget::IdWithNote {
            id: TooltipId::DeckPlay,
            note: "Deck is empty.".into(),
        };
        let detail = |mode| resolve_tooltip(&noted, mode, Locale::En).unwrap().detail;
        assert!(
            detail(TooltipMode::Detailed)
                .unwrap()
                .ends_with("\nDeck is empty.")
        );
        assert_eq!(detail(TooltipMode::Simple), None);
    }

    #[test]
    fn hover_waits_for_the_delay() {
        let start = Instant::now();
        let mut state = TooltipState::default();
        state.on_hover_change(TooltipTarget::Id(TooltipId::DeckPlay), true, ANCHOR, start);
        let shown = |state: &TooltipState| {
            state
                .visible_tooltip(TooltipMode::Detailed, Locale::En)
                .is_some()
        };
        assert!(!state.tick(start + Duration::from_millis(399)));
        assert!(state.is_pending() && !shown(&state));
        assert!(state.tick(start + TooltipState::HOVER_DELAY));
        assert!(!state.is_pending() && shown(&state));
    }

    #[test]
    fn dismissal_is_immediate_and_lasts_until_the_pointer_returns() {
        let target = TooltipTarget::Id(TooltipId::DeckCue);
        let start = Instant::now();
        let later = start + TooltipState::HOVER_DELAY;
        let mut state = TooltipState::default();
        state.on_hover_change(target.clone(), true, ANCHOR, start);
        state.tick(later);

        // Press, drag, wheel and key all come through here.
        state.dismiss();
        state.dismiss();
        assert!(
            state
                .visible_tooltip(TooltipMode::Simple, Locale::En)
                .is_none()
        );
        assert!(state.tick(later), "the screen must drop the card");

        state.on_hover_change(target.clone(), true, ANCHOR, later);
        assert!(!state.is_pending(), "still suppressed");
        state.on_hover_change(target.clone(), false, ANCHOR, later);
        state.on_hover_change(target, true, ANCHOR, later);
        assert!(state.is_pending());
    }

    #[test]
    fn cards_stay_inside_the_smallest_window() {
        let [w, h] = [CARD_W, 90.0];
        for [x, y] in [[0.0, 0.0], [1330.0, 0.0], [0.0, 696.0], [1330.0, 696.0]] {
            let anchor = [x, y, 30.0, 24.0];
            let [left, top] = clamp_tooltip_position(anchor, w, h, VIEWPORT);
            assert!(left >= MARGIN && left + w <= VIEWPORT[0] - MARGIN, "{left}");
            assert!(top >= MARGIN && top + h <= VIEWPORT[1] - MARGIN, "{top}");
            if y > 360.0 {
                assert!(top + h <= y, "flips above a control at the bottom");
            } else {
                assert!(top >= y + anchor[3], "sits below a control at the top");
            }
        }
    }

    /// Rune must deliver the hover, pointer and press events the engine relies on, with the
    /// control's own rect, for both pressable and passive elements.
    #[test]
    fn rune_events_anchor_and_dismiss_the_card() {
        fn view(_: &State, _: &mut rune::Cx<State>) -> El {
            let at = |x: f32| el().absolute(x, 100.0).size(40.0, 24.0);
            col()
                .w_full()
                .h_full()
                .child(
                    at(100.0)
                        .on_press(|_: &mut State| {})
                        .tooltip(TooltipId::DeckPlay),
                )
                .child(at(300.0).tooltip(TooltipId::DeckCue))
        }
        let size = (1360.0, 720.0);
        let mut rt = rune::Runtime::new(State::new(), view, size, rune::Env::default());
        rt.frame(0.1);
        for x in [100.0, 300.0] {
            rt.pointer_move(x + 10.0, 110.0);
            rt.frame(0.1);
            rt.state
                .tooltip
                .tick(Instant::now() + TooltipState::HOVER_DELAY);
            let shown = rt
                .state
                .tooltip
                .visible_tooltip(TooltipMode::Simple, Locale::En);
            assert_eq!(
                shown.map(|(_, anchor)| anchor),
                Some([x, 100.0, 40.0, 24.0])
            );
            rt.pointer_down(x + 10.0, 110.0);
            rt.pointer_up(x + 10.0, 110.0);
            rt.frame(0.1);
            assert!(rt.state.tooltip.hover.is_none(), "a press dismisses at {x}");
        }
    }
}
