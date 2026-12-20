//! Collapsible right-side `QUEUE` rail displaying the live `PREPARE` FIFO queue alongside the
//! Unified Library table.

#![forbid(unsafe_code)]

use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, divider, label, mono, palette,
    panel_col,
};
use crate::State;
use rune::{Color, Cursor, El, ScrollSpec, col, el, row};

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
        .child(el().w(2.).h(36.).fill(p.line).inert())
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
    enabled: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let mut btn = el()
        .key(key)
        .role("button")
        .label(accessible)
        .focusable(enabled)
        .size(18.0, 18.0)
        .min_w(18.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .child(label(
            caption,
            TYPE_META,
            800.0,
            if enabled { accent } else { p.dim },
        ));
    if enabled {
        btn = btn
            .hover_fill(p.control_hover)
            .hover_border(accent)
            .cursor(Cursor::Pointer)
            .on_press(move |state: &mut State| on_press(state));
    }
    btn
}

fn queue_row(p: &Palette, index: usize, total: usize, item: &crate::QueuePanelItem) -> El {
    let is_top = index == 0;
    let badge = if item.preloading {
        Some(("PRELOADING", p.amber))
    } else if is_top {
        Some(("NEXT", p.green))
    } else {
        None
    };
    let highlight = if item.preloading {
        p.amber
    } else if is_top {
        p.green
    } else {
        Color::TRANSPARENT
    };

    let mut top_line = row().w_full().items_center().gap(4.0).child(
        label(
            &item.title,
            TYPE_BUTTON_SMALL,
            if is_top { 750.0 } else { 600.0 },
            if is_top { p.ink } else { p.muted },
        )
        .truncate()
        .grow(1.0)
        .min_w(0.0),
    );
    if let Some((text, colour)) = badge {
        top_line = top_line.child(
            el().px(4.0)
                .h(15.0)
                .shrink_by(0.0)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(colour.alpha(0.16))
                .border(1.0, colour.alpha(0.55))
                .child(mono(text.to_owned(), 8.0, 800.0, colour)),
        );
    }

    let meta_text = match (item.bpm.is_empty(), item.key.is_empty()) {
        (true, true) => "—".to_owned(),
        (false, true) => item.bpm.clone(),
        (true, false) => item.key.clone(),
        (false, false) => format!("{} · {}", item.bpm, item.key),
    };

    let controls = row()
        .w_full()
        .items_center()
        .gap(3.0)
        .child(
            mono(meta_text, TYPE_META, 600.0, p.dim)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(row_action_button(
            p,
            format!("queue-row-{index}-load-a"),
            "A",
            format!("Load {} to Deck A", item.title),
            p.deck_a,
            true,
            move |state| state.queue_load_to_deck(index, 0),
        ))
        .child(row_action_button(
            p,
            format!("queue-row-{index}-load-b"),
            "B",
            format!("Load {} to Deck B", item.title),
            p.deck_b,
            true,
            move |state| state.queue_load_to_deck(index, 1),
        ))
        .child(row_action_button(
            p,
            format!("queue-row-{index}-up"),
            "↑",
            format!("Move {} up in queue", item.title),
            p.muted,
            index > 0,
            move |state| state.queue_move(index, -1),
        ))
        .child(row_action_button(
            p,
            format!("queue-row-{index}-down"),
            "↓",
            format!("Move {} down in queue", item.title),
            p.muted,
            index + 1 < total,
            move |state| state.queue_move(index, 1),
        ))
        .child(row_action_button(
            p,
            format!("queue-row-{index}-remove"),
            "×",
            format!("Remove {} from queue", item.title),
            p.red,
            true,
            move |state| state.queue_remove(index),
        ));

    col()
        .key(format!("queue-row-{index}"))
        .w_full()
        .gap(3.0)
        .px(6.0)
        .py(5.0)
        .radius(HARDWARE_RADIUS)
        .fill(if is_top {
            highlight.alpha(0.08)
        } else {
            p.well
        })
        .border(
            1.0,
            if is_top {
                highlight.alpha(0.35)
            } else {
                p.line
            },
        )
        .border_sides([0.0, 0.0, 0.0, if is_top { 2.0 } else { 0.0 }], highlight)
        .child(top_line)
        .child(controls)
}

pub(crate) fn queue_panel(state: &State) -> El {
    let p = palette(state.settings.theme);
    let items = state.queue_items();
    let count = items.len();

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
        .child(header_button(
            p,
            "queue-next",
            "NEXT",
            "Transition immediately to the next track",
            p.deck_a,
            true,
            State::trigger_autodj_next,
        ))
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

    if items.is_empty() {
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
        for (index, item) in items.iter().enumerate() {
            list = list.child(queue_row(p, index, count, item));
        }
    }

    panel_col(p)
        .key("queue-panel")
        .w(state.effective_queue_width())
        .min_w(state.effective_queue_width())
        .shrink_by(0.0)
        .h_full()
        .min_h(0.0)
        .gap(6.0)
        .child(header)
        .child(divider(p))
        .child(list)
}
