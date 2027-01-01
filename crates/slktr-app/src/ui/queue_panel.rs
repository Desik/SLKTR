//! Collapsible right-side `QUEUE` rail displaying the live FIFO queue alongside the
//! Unified Library table.

#![forbid(unsafe_code)]

use super::learn::KeyModeControl;
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, divider, label, mono, panel_col,
};
use super::tooltip::TooltipExt;
use crate::State;
use crate::autodj::QueuePreloadBadge;
use crate::drop_files::{DropTarget, TrackDragPayload, TrackDropTarget, accepts_folder_or_audio};
use rune::{Color, Cursor, El, Live, ScrollSpec, col, el, row};
use slktr_core::actions::ActionId;
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::Locale;
use slktr_core::tooltips::TooltipId;
use slktr_ui::badge::{Badge, badge};
use slktr_ui::button::{TextButton, TextButtonColors, text_button};

pub(super) fn splitter(state: &State) -> El {
    use rune::{Drag, Phase};
    let p = &state.active_palette;
    queue_drop_target(el())
        .key("queue-splitter")
        .role("separator")
        .label(TextKey::QueueResizeQueueDoubleClickToReset.text(state.settings.locale))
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
    text_button(
        TextButton {
            label: accessible.to_owned(),
            height: Some(20.0),
            min_height: Some(20.0),
            pad_x: 6.0,
            font: TYPE_META,
            weight: 800.0,
            ..TextButton::new(key, caption)
        },
        TextButtonColors::tinted(p, emphasized, accent),
    )
    .on_press(move |state: &mut State| on_press(state))
}

fn row_action_button(
    p: &Palette,
    key: String,
    caption: &'static str,
    accessible: String,
    accent: Color,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    text_button(
        TextButton {
            label: accessible,
            width: Some(16.0),
            height: Some(18.0),
            min_width: Some(16.0),
            font: TYPE_META,
            weight: 800.0,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: p.panel_hi,
            border: Some(p.line),
            ink: accent,
            hover_fill: Some(p.control_hover),
            hover_border: Some(accent),
            press_fill: None,
        },
    )
    .on_press(move |state: &mut State| on_press(state))
}

/// Inline top-row AutoDJ preload status pill (`NEXT` → `LOADING` → `READY [A/B]`). Full-perimeter
/// 1 px border and subtle fill; `Loading` pulses via the live opacity binding without a rebuild.
fn queue_badge_pill(
    locale: Locale,
    p: &Palette,
    preload: QueuePreloadBadge,
    pulse: &Live<f32>,
) -> El {
    let (spec, pulsing) = match preload {
        QueuePreloadBadge::Next => (
            Badge {
                height: Some(16.0),
                pad_x: 4.0,
                pad_y: 0.0,
                font: 8.0,
                weight: 800.0,
                centered: true,
                ..Badge::outline(TextKey::CommonNextCaps.text(locale), p.muted)
            },
            false,
        ),
        QueuePreloadBadge::Loading => (
            Badge {
                height: Some(16.0),
                pad_x: 4.0,
                pad_y: 0.0,
                font: 8.0,
                weight: 800.0,
                centered: true,
                ..Badge::tinted(TextKey::CommonLoadingCaps2.text(locale), p.amber, 0.16, 1.0)
            },
            true,
        ),
        QueuePreloadBadge::Ready(0) => (
            Badge {
                height: Some(16.0),
                pad_x: 4.0,
                pad_y: 0.0,
                font: 8.0,
                weight: 750.0,
                centered: true,
                ..Badge::tinted(TextKey::QueueReadyACaps.text(locale), p.deck_a, 0.18, 0.75)
            },
            false,
        ),
        QueuePreloadBadge::Ready(_) => (
            Badge {
                height: Some(16.0),
                pad_x: 4.0,
                pad_y: 0.0,
                font: 8.0,
                weight: 750.0,
                centered: true,
                ..Badge::tinted(TextKey::QueueReadyBCaps.text(locale), p.deck_b, 0.18, 0.75)
            },
            false,
        ),
    };
    let pill = badge(p, spec).key("queue-row-0-badge");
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

/// Drops `payload` into the queue at `insert_index`. AutoDJ can take tracks off the queue while a
/// row is being dragged, which shifts every index, so a queue row is found again by its path. If
/// the dragged row itself has left the queue, the drop does nothing.
fn drop_on_queue(state: &mut State, payload: &TrackDragPayload, insert_index: usize) {
    let mut payload = payload.clone();
    if let TrackDragPayload::QueueItem {
        source_index, path, ..
    } = &mut payload
    {
        let prepare = &state.library.prepare;
        if prepare.get(*source_index) != Some(&*path) {
            let Some(current) = prepare.iter().position(|queued| queued == &*path) else {
                state.set_track_drag_hover(None);
                return;
            };
            *source_index = current;
        }
    }
    state.handle_track_drop(payload, TrackDropTarget::Queue { insert_index });
}

/// Makes `target` append to the queue: desktop files, and in-app tracks that no row under it took.
/// The panel and its splitter share it, so the strip between the table and the queue is no dead
/// zone.
fn queue_drop_target(target: El) -> El {
    target
        .accepts_drag(|_: &State, paths: &[std::path::PathBuf]| {
            paths.iter().any(|path| accepts_folder_or_audio(path))
        })
        .on_drop_files(
            |state: &mut State, paths: &[std::path::PathBuf], _: &mut rune::Tx| {
                state.handle_file_drop(DropTarget::Queue, paths);
            },
        )
        .on_drop_rejected(
            |state: &mut State, paths: &[std::path::PathBuf], _: &mut rune::Tx| {
                state.handle_rejected_drop(DropTarget::Queue, paths);
            },
        )
        .on_drop_hover(|state: &mut State, over: bool, _: &mut rune::Tx| {
            state.set_drag_hover(DropTarget::Queue, over);
        })
        .accepts_payload(|_: &State, payload: &rune::DragPayload| payload.is::<TrackDragPayload>())
        .on_payload_hover(
            |state: &mut State, hover: &rune::PayloadHover, _: &mut rune::Tx| {
                if hover.over() {
                    let insert_index = state.library_prepare_count();
                    state.set_track_drag_hover(Some(TrackDropTarget::Queue { insert_index }));
                } else {
                    clear_queue_hover(state);
                }
            },
        )
        .on_payload_drop_as(
            |state: &mut State,
             payload: &TrackDragPayload,
             _: rune::PointerEvent,
             _: &mut rune::Tx| {
                let end = state.library_prepare_count();
                drop_on_queue(state, payload, end);
            },
        )
}

/// A track drag left a queue target. Rune reports a leave before the next target's enter, so this
/// never clears a newer highlight. It ignores the index, because the queue can grow or shrink
/// during the drag.
fn clear_queue_hover(state: &mut State) {
    if state.queue_drop_insert_index().is_some() {
        state.set_track_drag_hover(None);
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
    locale: Locale,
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
                } else if hover.left() {
                    clear_queue_hover(state);
                }
            },
        )
        .on_payload_drop_as(
            move |state: &mut State,
                  payload: &TrackDragPayload,
                  point: rune::PointerEvent,
                  _: &mut rune::Tx| {
                drop_on_queue(state, payload, queue_insert_index(index, point));
            },
        )
        .child(queue_row(
            locale,
            single,
            single_target,
            p,
            pulse,
            index,
            item,
        ));
    if insert_index == Some(index) {
        slot = slot.child(queue_insert_line(p, true));
    } else if insert_index == Some(count) && index + 1 == count {
        slot = slot.child(queue_insert_line(p, false));
    }
    slot
}

fn queue_row(
    locale: Locale,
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

    let title = super::theme::reading_label(
        &item.title,
        TYPE_BUTTON_SMALL,
        if is_top { 750.0 } else { 600.0 },
        if is_top { p.ink } else { p.muted },
    )
    .truncate()
    .grow(1.0)
    .min_w(0.0)
    .dynamic_tooltip(item.title.clone(), None);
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
        row = row.child(queue_badge_pill(locale, p, badge, pulse));
    }
    let built = row
        .child(
            mono(meta_text, 8., 600., p.muted)
                .max_w(54.)
                .truncate()
                .shrink_by(0.),
        )
        .child(
            row_action_button(
                p,
                format!("queue-row-{index}-load-a"),
                if single_b { "B" } else { "A" },
                say::QueueLoadToDeck {
                    title: &item.title,
                    deck: (if single_b { "B" } else { "A" }),
                }
                .with(locale),
                if single_b { p.deck_b } else { p.deck_a },
                move |state| {
                    let target = if state.settings.layout == crate::LayoutMode::SingleDeck {
                        state.visible_single_deck.min(1)
                    } else {
                        0
                    };
                    state.queue_load_to_deck(index, target);
                },
            )
            .tooltip_with_note(
                TooltipId::DeckLoadTrack,
                if single_b {
                    TextKey::DeckNamedB
                } else {
                    TextKey::DeckNamedA
                },
            ),
        )
        .children((!single).then(|| {
            row_action_button(
                p,
                format!("queue-row-{index}-load-b"),
                "B",
                say::QueueLoadToDeckB2 { title: &item.title }.with(locale),
                p.deck_b,
                move |state| state.queue_load_to_deck(index, 1),
            )
            .tooltip_with_note(TooltipId::DeckLoadTrack, TextKey::DeckNamedB)
        }))
        .child(
            el().key(format!("queue-row-{index}-remove"))
                .role("button")
                .label(say::QueueRemoveFromQueue { title: &item.title }.with(locale))
                .tooltip(TooltipId::QueueRemoveItem)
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
    let locale = state.settings.locale;
    let p = &state.active_palette;
    let count = state.library_prepare_count();
    let drop_insert = state.queue_drop_insert_index();
    let single_target = state.visible_single_deck.min(1);

    let header = row()
        .key("queue-panel-header")
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            mono(
                say::QueueCount { count }.with(locale),
                TYPE_META,
                800.0,
                p.ink,
            )
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        )
        .child(
            header_button(
                p,
                "queue-next",
                TextKey::QueueNext.text(locale),
                TextKey::QueueNextTrack.text(locale),
                p.deck_a,
                true,
                State::trigger_autodj_next,
            )
            .tooltip(TooltipId::QueueAutoDjNext)
            .key_mode_press(state, ActionId::AutoDjNext),
        )
        .child(
            header_button(
                p,
                "queue-clear",
                TextKey::ConfirmClear.text(locale),
                TextKey::QueueClear.text(locale),
                p.muted,
                false,
                State::queue_clear,
            )
            .tooltip(TooltipId::QueueClear),
        );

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
                .child(label(
                    TextKey::QueueEmpty.text(locale),
                    TYPE_META,
                    750.0,
                    p.muted,
                ))
                .child(super::theme::reading_label(
                    TextKey::QueueEmptyHint.text(locale),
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
                            locale,
                            s.settings.layout == crate::LayoutMode::SingleDeck,
                            single_target,
                            &s.active_palette,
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

    let drop_active = state.is_queue_any_drag_hovered();
    queue_drop_target(panel_col(p))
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
        .children(drop_active.then(|| {
            super::library_table::drop_highlight(
                p,
                "queue-drop-highlight",
                p.amber,
                // A track drag shows its insertion line instead of a caption that would hide it.
                drop_insert
                    .is_none()
                    .then_some(TextKey::QueueDropToQueueCaps.text(locale)),
            )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crate_list::CrateEntry;
    use std::path::PathBuf;

    const FRAME: f64 = 1.0 / 60.0;

    fn rect(rt: &rune::Runtime<State>, key: &str) -> [f32; 4] {
        rt.elements()
            .iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is on screen"))
            .rect
    }

    fn middle([x, y, w, h]: [f32; 4]) -> (f32, f32) {
        (x + w * 0.5, y + h * 0.5)
    }

    fn move_to(rt: &mut rune::Runtime<State>, (x, y): (f32, f32)) {
        rt.pointer_move(x, y);
        rt.frame(FRAME);
        rt.frame(FRAME);
    }

    fn pick_up(rt: &mut rune::Runtime<State>, key: &str) {
        let [x, y, w, h] = rect(rt, key);
        let at = (x + w * 0.3, y + h * 0.5);
        move_to(rt, at);
        rt.pointer_down(at.0, at.1);
        rt.frame(FRAME);
        move_to(rt, (at.0 + 12.0, at.1));
        assert!(rt.is_app_dragging(), "{key} can be dragged");
    }

    /// Releases the drag at `at`. No highlight may outlive it.
    fn let_go(rt: &mut rune::Runtime<State>, at: (f32, f32)) {
        rt.pointer_up(at.0, at.1);
        rt.frame(FRAME);
        rt.frame(FRAME);
        assert!(!rt.is_app_dragging());
        assert_eq!(rt.state.track_drag_hover, None);
    }

    /// Drives the real view: the decks and the seams between the library panels take a drag, and no
    /// highlight outlives it.
    #[test]
    fn library_drags_have_no_dead_zones_or_stuck_highlights() {
        let dir = std::env::temp_dir().join(format!("slktr-drag-zones-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tracks: Vec<PathBuf> = (0..3).map(|i| dir.join(format!("{i}.wav"))).collect();
        for track in &tracks {
            std::fs::write(track, b"audio").unwrap();
        }
        let mut rt = crate::app().headless_runtime((1360.0, 1400.0), rune::Env::default());
        rt.update(|state, _| {
            state
                .params
                .set_bool(crate::ParamId::SINGLE_DECK_MODE, false);
            state.library_visible = true;
            state.queue_panel_open = true;
            state.library = crate::library::LibraryState::new();
            state.library.entries = tracks
                .iter()
                .map(|track| CrateEntry::from_path(track.clone()).unwrap())
                .collect();
            for name in ["Dub", "Roots"] {
                assert!(state.library.create_custom_crate(name));
            }
            state.library.add_to_prepare(tracks[1..2].to_vec());
            state.rebuild_library_cache();
        });
        rt.frame(FRAME);
        rt.frame(FRAME);

        // Desktop files.
        let files = vec![tracks[0].clone()];
        let splitters = ["library-sidebar-splitter", "queue-splitter"].map(|key| rect(&rt, key));
        let seams = splitters.into_iter().flat_map(|[x, y, w, h]| {
            (-4..=4).map(move |step| (x + w * 0.5 + step as f32 * 2.0, y + h * 0.5))
        });
        let decks = ["dj-deck-0-panel", "dj-deck-1-panel"].map(|key| rect(&rt, key));
        let decks = decks.into_iter().flat_map(|[x, y, w, h]| {
            (1..5).flat_map(move |i| {
                (1..5).map(move |j| (x + w * i as f32 / 5.0, y + h * j as f32 / 5.0))
            })
        });
        for at in seams.chain(decks) {
            rt.drag_files(files.clone(), Some(at));
            rt.frame(FRAME);
            if !rt.state.drag_hover.any() {
                // Rune holds a step for one frame when the tree has just changed.
                rt.frame(FRAME);
            }
            assert!(rt.state.drag_hover.any(), "{at:?} is a dead zone");
        }
        rt.drag_files_leave();
        rt.frame(FRAME);
        assert!(!rt.state.drag_hover.any());

        // A library track. The queue grows while it is over the splitter, which used to leave the
        // queue lit after the drag moved on.
        let splitter = middle(rect(&rt, "queue-splitter"));
        let [x, y, w, h] = rect(&rt, "library-sidebar-crate-drop-Dub");
        // The strip under the row still belongs to it.
        let crate_gap = (x + w * 0.5, y + h - 0.5);
        let neutral = middle(rect(&rt, "library-sidebar-header"));
        pick_up(&mut rt, "lib-local-0");
        move_to(&mut rt, splitter);
        assert_eq!(rt.state.queue_drop_insert_index(), Some(1));
        rt.update(|state, _| {
            state.library.add_to_prepare(tracks[2..3].to_vec());
            state.rebuild_library_cache();
        });
        rt.frame(FRAME);
        move_to(&mut rt, neutral);
        assert_eq!(rt.state.track_drag_hover, None);
        move_to(&mut rt, crate_gap);
        assert!(rt.state.is_user_crate_drag_hovered("Dub"));
        move_to(&mut rt, splitter);
        assert!(!rt.state.is_user_crate_drag_hovered("Dub"));
        let_go(&mut rt, splitter);
        let queued = [1, 2, 0].map(|i: usize| tracks[i].clone());
        assert_eq!(rt.state.library.prepare, queued);

        pick_up(&mut rt, "lib-local-0");
        move_to(&mut rt, crate_gap);
        let_go(&mut rt, crate_gap);
        assert_eq!(rt.state.library.custom_crates[0].tracks, tracks[..1]);

        // A queue row dropped on the lower half of the last row goes to the end.
        let [x, y, w, h] = rect(&rt, "queue-item-2");
        let end = (x + w * 0.3, y + h * 0.8);
        pick_up(&mut rt, "queue-item-0");
        move_to(&mut rt, end);
        assert_eq!(rt.state.queue_drop_insert_index(), Some(3));
        let_go(&mut rt, end);
        let reordered = [2, 0, 1].map(|i: usize| tracks[i].clone());
        assert_eq!(rt.state.library.prepare, reordered);

        // Losing the pointer mid-drag cancels it.
        let deck = middle(rect(&rt, "dj-deck-1-panel"));
        pick_up(&mut rt, "queue-item-0");
        move_to(&mut rt, deck);
        assert!(rt.state.is_deck_any_drag_hovered(1));
        rt.cancel_pointer();
        rt.frame(FRAME);
        assert_eq!(rt.state.track_drag_hover, None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
