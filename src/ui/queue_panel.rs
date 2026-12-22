//! Collapsible right-side `QUEUE` rail displaying the live `PREPARE` FIFO queue alongside the
//! Unified Library table.

#![forbid(unsafe_code)]

use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, divider, label, mono, palette,
    panel_col,
};
use crate::State;
use crate::autodj::QueuePreloadBadge;
use crate::drop_files::{TrackDragPayload, TrackDropTarget};
use rune::{Color, Cursor, El, Live, ScrollSpec, col, el, row};

pub(super) fn splitter(state: &State) -> El {
    use rune::{Drag, Phase};
    let p = palette(state.settings.theme);
    el().key("queue-splitter")
        .role("separator")
        .label("Resize queue, double-click to reset")
        .w(6.)
        .h_full()
        .shrink_by(0.)
        .center()
        .cursor(Cursor::ResizeColumn)
        .hover_fill(p.deck_a.alpha(0.22))
        .on_drag(|s: &mut State, d: &mut Drag, _| match d.phase {
            Phase::Down => d.data = s.effective_queue_width(),
            Phase::Move | Phase::Up => {
                s.queue_width = preset_width(s, d.data - d.dx);
                if matches!(d.phase, Phase::Up) {
                    s.commit_queue_width();
                }
            }
        })
        .on_double_press(|s: &mut State| {
            s.queue_width = crate::preset::default_queue_width() as f32;
            s.commit_queue_width();
        })
        .child(el().w(2.).h(36.).radius(1.).fill(p.line).inert())
}
fn preset_width(s: &State, w: f32) -> f32 {
    crate::preset::clamp_queue_width(w, s.window_size()[0], s.effective_sidebar_width())
}
fn header_button(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    accessible: &'static str,
    accent: Color,
    emphasized: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .h(20.0)
        .min_h(20.0)
        .px(6.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if emphasized {
            accent.alpha(0.18)
        } else {
            p.panel_hi
        })
        .border(1.0, if emphasized { accent } else { p.line })
        .hover_fill(if emphasized {
            accent.alpha(0.28)
        } else {
            p.control_hover
        })
        .hover_border(if emphasized {
            accent
        } else {
            p.control_hover_line
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(label(
            caption,
            TYPE_META,
            800.0,
            if emphasized { accent } else { p.muted },
        ))
}

fn row_action_button(
    p: &Palette,
    key: String,
    caption: &'static str,
    accessible: String,
    accent: Color,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .size(16.0, 18.0)
        .min_w(16.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .child(label(caption, TYPE_META, 800.0, accent))
        .hover_fill(p.control_hover)
        .hover_border(accent)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
}

/// Inline top-row AutoDJ preload status pill (`NEXT` → `LOADING` → `READY [A/B]`). Full-perimeter
/// 1 px border and subtle fill; `Loading` pulses via the live opacity binding without a rebuild.
fn queue_badge_pill(p: &Palette, badge: QueuePreloadBadge, pulse: &Live<f32>) -> El {
    let (text, fg, fill, border, weight, pulsing) = match badge {
        QueuePreloadBadge::Next => ("NEXT", p.muted, p.panel_hi, p.line, 800.0, false),
        QueuePreloadBadge::Loading => (
            "LOADING",
            p.amber,
            p.amber.alpha(0.16),
            p.amber,
            800.0,
            true,
        ),
        QueuePreloadBadge::Ready(0) => (
            "READY [A]",
            p.deck_a,
            p.deck_a.alpha(0.18),
            p.deck_a.alpha(0.75),
            750.0,
            false,
        ),
        QueuePreloadBadge::Ready(_) => (
            "READY [B]",
            p.deck_b,
            p.deck_b.alpha(0.18),
            p.deck_b.alpha(0.75),
            750.0,
            false,
        ),
    };
    let pill = el()
        .key("queue-row-0-badge")
        .h(16.0)
        .min_h(16.0)
        .px(4.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(fill)
        .border(1.0, border)
        .child(label(text, 8.0, weight, fg));
    if pulsing {
        pill.live_opacity(pulse)
    } else {
        pill
    }
}

/// Insertion slot for a pointer at `point` inside queue row `index`: the upper half inserts before
/// the row, the lower half after it.
fn queue_insert_index(index: usize, point: rune::PointerEvent) -> usize {
    if point.y < point.h * 0.5 {
        index
    } else {
        index + 1
    }
}

/// Horizontal 2 px insertion line shown while dragging a track over the queue: top edge of a row
/// (insert before it) or bottom edge of the last row (append after it).
fn queue_insert_line(p: &Palette, at_top: bool) -> El {
    let line = el()
        .key("queue-insert-line")
        .h(2.0)
        .fill(p.amber)
        .radius(1.0)
        .inert();
    if at_top {
        line.pin(Some(0.0), Some(0.0), Some(0.0), None)
    } else {
        line.pin(Some(0.0), None, Some(0.0), Some(0.0))
    }
}

/// Virtual row slot (28 px) around one queue row. Accepts in-app track drags as a reorder / insert
/// target and draws the horizontal insertion line at the slot boundary the drop would use.
#[allow(clippy::too_many_arguments)]
fn queue_row_slot(
    single: bool,
    single_target: usize,
    p: &Palette,
    pulse: &Live<f32>,
    index: usize,
    count: usize,
    insert_index: Option<usize>,
    item: &crate::QueuePanelItem,
) -> El {
    let mut slot = col()
        .w_full()
        .h(28.0)
        .accepts_payload(|_: &State, payload: &rune::DragPayload| payload.is::<TrackDragPayload>())
        .on_payload_hover(
            move |state: &mut State, hover: &rune::PayloadHover, _: &mut rune::Tx| {
                if hover.over()
                    && let Some(point) = hover.point()
                {
                    state.set_track_drag_hover(Some(TrackDropTarget::Queue {
                        insert_index: queue_insert_index(index, point),
                    }));
                } else if hover.left()
                    && matches!(
                        state.queue_drop_insert_index(),
                        Some(current) if current == index || current == index + 1
                    )
                {
                    state.set_track_drag_hover(None);
                }
            },
        )
        .on_payload_drop_as(
            move |state: &mut State,
                  payload: &TrackDragPayload,
                  point: rune::PointerEvent,
                  _: &mut rune::Tx| {
                let insert_index = queue_insert_index(index, point);
                state.handle_track_drop(payload.clone(), TrackDropTarget::Queue { insert_index });
            },
        )
        .child(queue_row(single, single_target, p, pulse, index, item));
    if insert_index == Some(index) {
        slot = slot.child(queue_insert_line(p, true));
    } else if insert_index == Some(count) && index + 1 == count {
        slot = slot.child(queue_insert_line(p, false));
    }
    slot
}

fn queue_row(
    single: bool,
    single_target: usize,
    p: &Palette,
    pulse: &Live<f32>,
    index: usize,
    item: &crate::QueuePanelItem,
) -> El {
    let target = single_target.min(1);
    let single_b = single && target == 1;
    let is_top = index == 0;
    let highlight = if item.preloading {
        p.amber
    } else if is_top {
        p.green
    } else {
        Color::TRANSPARENT
    };

    let title = label(
        &item.title,
        TYPE_BUTTON_SMALL,
        if is_top { 750.0 } else { 600.0 },
        if is_top { p.ink } else { p.muted },
    )
    .truncate()
    .grow(1.0)
    .min_w(0.0)
    .help(item.title.clone());
    let meta_text = match (item.bpm.is_empty(), item.key.is_empty()) {
        (true, true) => "—".to_owned(),
        (false, true) => item.bpm.clone(),
        (true, false) => item.key.clone(),
        (false, false) => format!("{} · {}", item.bpm, item.key),
    };

    let mut row = row()
        .key(format!("queue-item-{index}"))
        .w_full()
        .items_center()
        .gap(2.)
        .px(3.)
        .h(26.)
        .shrink_by(0.)
        .radius(HARDWARE_RADIUS)
        .fill(if is_top || item.preloading {
            highlight.alpha(0.12)
        } else {
            p.well
        })
        .child(title);
    if let Some(badge) = item.badge {
        row = row.child(queue_badge_pill(p, badge, pulse));
    }
    let built = row
        .child(
            mono(meta_text, 8., 600., p.muted)
                .max_w(54.)
                .truncate()
                .shrink_by(0.),
        )
        .child(row_action_button(
            p,
            format!("queue-row-{index}-load-a"),
            if single_b { "B" } else { "A" },
            format!(
                "Load {} to Deck {}",
                item.title,
                if single_b { "B" } else { "A" }
            ),
            if single_b { p.deck_b } else { p.deck_a },
            move |state| {
                let target = if state.settings.layout == crate::LayoutMode::SingleDeck {
                    state.visible_single_deck.min(1)
                } else {
                    0
                };
                state.queue_load_to_deck(index, target);
            },
        ))
        .children((!single).then(|| {
            row_action_button(
                p,
                format!("queue-row-{index}-load-b"),
                "B",
                format!("Load {} to Deck B", item.title),
                p.deck_b,
                move |state| state.queue_load_to_deck(index, 1),
            )
        }))
        .child(
            el().key(format!("queue-row-{index}-remove"))
                .role("button")
                .label(format!("Remove {} from queue", item.title))
                .focusable(true)
                .size(16., 18.)
                .shrink_by(0.)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1., p.line)
                .hover_fill(p.red.alpha(0.18))
                .hover_border(p.red)
                .cursor(Cursor::Pointer)
                .on_press(move |state: &mut State| state.queue_remove(index))
                .child(rune::icon(&super::icons::CLOSE, super::theme::ICON_SM).color(p.red)),
        );
    let drag_title = item.title.clone();
    built
        .drag_payload(TrackDragPayload::QueueItem {
            source_index: index,
            path: item.path.clone(),
            title: drag_title.clone(),
        })
        .drag_preview_label(drag_title)
        .on_payload_drag_end(
            |state: &mut State, _: rune::PayloadDragOutcome, _: &mut rune::Tx| {
                state.set_track_drag_hover(None)
            },
        )
}

pub(crate) fn queue_panel(state: &State) -> El {
    let p = palette(state.settings.theme);
    let count = state.library_prepare_count();
    let drop_insert = state.queue_drop_insert_index();
    let single_target = state.visible_single_deck.min(1);

    let header = row()
        .key("queue-panel-header")
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            mono(format!("QUEUE ({count})"), TYPE_META, 800.0, p.ink)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            header_button(
                p,
                "queue-next",
                "NEXT",
                "Transition to the next track",
                p.deck_a,
                true,
                State::trigger_autodj_next,
            )
            .help("AutoDJ NEXT · transition immediately (F5)"),
        )
        .child(header_button(
            p,
            "queue-clear",
            "CLEAR",
            "Clear all tracks from queue",
            p.muted,
            false,
            State::queue_clear,
        ));

    let mut list = col()
        .key("queue-panel-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(4.0)
        .scroll(ScrollSpec::default());

    if count == 0 {
        list = list.child(
            col()
                .w_full()
                .py(12.0)
                .px(6.0)
                .gap(4.0)
                .child(label("QUEUE EMPTY", TYPE_META, 750.0, p.muted))
                .child(label(
                    "Click + on tracks to add to PREPARE.",
                    TYPE_META,
                    500.0,
                    p.dim,
                )),
        );
    } else {
        list = list.child(
            col()
                .key("queue-rows")
                .growth(rune::GrowthSpec::default())
                .w_full()
                .min_w(0.)
                .virtual_rows::<State>(
                    count,
                    28.,
                    |_, i| std::borrow::Cow::Owned(format!("queue-row-{i}")),
                    move |s, i| {
                        let Some(item) = s.queue_item(i) else {
                            return el().h(28.);
                        };
                        queue_row_slot(
                            s.settings.layout == crate::LayoutMode::SingleDeck,
                            single_target,
                            palette(s.settings.theme),
                            &s.live_autodj_pulse,
                            i,
                            count,
                            s.queue_drop_insert_index(),
                            &item,
                        )
                    },
                )
                .virtual_rows_version({
                    let mut version = state.queue_rows_version()
                        ^ (u64::from(state.settings.layout == crate::LayoutMode::SingleDeck) << 63)
                        ^ (u64::from(state.visible_single_deck.min(1) == 1) << 62);
                    if let Some(slot) = drop_insert {
                        version ^= (slot as u64)
                            .wrapping_add(1)
                            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
                    }
                    version
                }),
        );
    }

    let drop_active = drop_insert.is_some();
    let mut panel = panel_col(p)
        .key("queue-panel")
        .w(state.effective_queue_width())
        .min_w(state.effective_queue_width())
        .shrink_by(0.0)
        .h_full()
        .min_h(0.0)
        .gap(6.0)
        .border(1.0, if drop_active { p.amber } else { p.line })
        .accepts_payload(|_: &State, payload: &rune::DragPayload| payload.is::<TrackDragPayload>())
        .on_payload_hover(
            move |state: &mut State, hover: &rune::PayloadHover, _: &mut rune::Tx| {
                if hover.over() {
                    state.set_track_drag_hover(Some(TrackDropTarget::Queue {
                        insert_index: count,
                    }));
                } else if hover.left() && state.queue_drop_insert_index() == Some(count) {
                    state.set_track_drag_hover(None);
                }
            },
        )
        .on_payload_drop_as(
            move |state: &mut State,
                  payload: &TrackDragPayload,
                  _: rune::PointerEvent,
                  _: &mut rune::Tx| {
                state.handle_track_drop(
                    payload.clone(),
                    TrackDropTarget::Queue {
                        insert_index: count,
                    },
                );
            },
        );
    if drop_active {
        panel = panel.child(
            el().key("queue-drop-highlight")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.amber.alpha(0.07))
                .border(2.0, p.amber)
                .radius(HARDWARE_RADIUS)
                .inert(),
        );
    }
    panel.child(header).child(divider(p)).child(list)
}
