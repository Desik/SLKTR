//! SLKTR's Rune UI. `view` chooses the single-deck preamp or dual-deck DJ console and composes
//! the global header, deck bay, FX rack, master strip, sampler and footer.

pub(crate) mod actions;
pub(crate) mod audio_settings;
mod autodj_popover;
mod care_review;
mod controls;
mod deck;
pub(crate) mod dj_deck;
mod dj_master;
pub(crate) mod dvs_scope;
pub(crate) mod dvs_transport;
mod exit_modal;
mod export_modal;
mod footer;
mod header;
mod icons;
pub(crate) mod learn;
mod library_sidebar;
pub(crate) mod library_table;
mod mic;
mod panels;
mod presets;
mod queue_panel;
mod sampler;
pub(crate) mod settings;
pub(crate) mod smart_crate_modal;
pub(crate) mod theme;
mod toolbar_strip;
pub(crate) mod tooltip;
mod transfer_modal;
mod update_badge;

use crate::preset::{FullRowId, LayoutMode};
use crate::{DropdownId, MIN_WINDOW_SIZE, State};
use rune::{Color, Cx, El, col, el, row};
use slktr_core::i18n::TextKey;
use slktr_ui::layout::SlotClass;

fn dropdown_position(
    [x, y, _w, h]: [f32; 4],
    [menu_w, menu_h]: [f32; 2],
    [window_w, window_h]: [f32; 2],
) -> [f32; 2] {
    let gap = 2.0;
    let margin = 6.0;
    let below = y + h + gap;
    let above = y - menu_h - gap;
    let flip = y + h * 0.5 >= window_h * 0.5 || below + menu_h > window_h - margin;
    let menu_y =
        if flip { above } else { below }.clamp(margin, (window_h - menu_h - margin).max(margin));
    let menu_x = x.clamp(margin, (window_w - menu_w - margin).max(margin));
    [menu_x, menu_y]
}

fn dropdown_overlay(state: &State, cx: &Cx<State>) -> Option<El> {
    let id = state.dropdown_open()?;
    if id.is_settings() {
        return None;
    }
    let menu = controls::dropdown_menu(state)?;
    let mut anchor = state.dropdown_anchor(id);
    // An `on_layout` callback only fires when a trigger's rect moves. When the MIC strip owns the
    // menu, read its trigger's laid-out rect directly so an undelivered layout pass cannot leave
    // the menu floating in the wrong place.
    if id == DropdownId::ModulePreset(crate::ModuleKind::Mic)
        && state.mic_visible
        && let Some(rect) = cx.window_layout("dropdown-trigger-31")
    {
        anchor = rect;
    }
    let [menu_x, menu_y] =
        dropdown_position(anchor, [menu.width, menu.height], state.window_size());
    let scrim = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::TRANSPARENT)
        .on_background_press(|state: &mut State| state.close_dropdown());
    Some(
        el().key("dropdown-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(scrim)
            .child(menu.el.absolute(menu_x, menu_y)),
    )
}

pub(crate) const INLINE_SAMPLER_HEIGHT: f32 = 860.0;

/// Width of the sampler's centre edit bay: the wide Dub Filter card in the dual rack, and a
/// balanced centre column in single-deck mode, growing smoothly on wide displays.
pub(crate) fn edit_bay_width(layout: LayoutMode, window_width: f32) -> f32 {
    match layout {
        LayoutMode::DualDeck => {
            if window_width > 1_920.0 {
                (430.0 + (window_width - 1_920.0) * 0.14).min(600.0)
            } else {
                let column = (window_width - 20.0 - 12.0 - 8.0 * 4.0 - 4.0) / 5.0;
                (column + 124.0).clamp(408.0, 430.0)
            }
        }
        LayoutMode::SingleDeck => {
            (420.0 + (window_width - MIN_WINDOW_SIZE.0).max(0.0) * 0.10).clamp(420.0, 600.0)
        }
    }
}

/// Opt-in layout telemetry for headless verification: prints each probed element's window rect
/// when `SLKTR_LAYOUT_PROBE` is set. Debug builds only.
#[cfg(debug_assertions)]
pub(crate) fn probe(el: El, name: &'static str) -> El {
    if std::env::var_os("SLKTR_LAYOUT_PROBE").is_none() {
        return el;
    }
    el.on_layout(move |_: &mut State, r: [f32; 4]| {
        eprintln!(
            "layout {name}: w={:.1} h={:.1} x={:.1} y={:.1}",
            r[2], r[3], r[0], r[1]
        );
    })
}

/// Layout probing is compiled out of release builds.
#[cfg(not(debug_assertions))]
pub(crate) fn probe(el: El, _name: &'static str) -> El {
    el
}

// The last of five equal FX columns starts at the Dub Siren divider.
// Account for the outer margins, rack padding and four 1 px separators with 4 px gaps.
pub(crate) fn single_master_width(width: f32) -> f32 {
    ((width - 20. - 12. - 36.) / 5. + 11.).round().max(272.0)
}

const FULL_HEADER_WIDTH: f32 = 1580.;

/// Margin under the utility bar; still clear of the 5 px resize edge.
const BOTTOM_PAD: f32 = 6.0;

/// Where the header puts the window buttons, from the window's top right corner.
const WINDOW_CONTROLS_TOP: f32 = 10.0 + (header::HEADER_WING_H - 22.0) / 2.0;
const WINDOW_CONTROLS_RIGHT: f32 = 10.0 + 3.0;

/// The console row fixed directly beneath the Deck A / Master / Deck B row in dual-deck mode,
/// whatever the full-row order: the toolbar strip while the library is open, or the Isolator Bay
/// while it is hidden. Both keep the crossfader under Master.
fn deck_anchor_row(state: &State, body_extra_height: f32) -> El {
    if state.library_visible {
        return toolbar_strip::toolbar_strip(state);
    }
    // The 292 px COLOR/GLUE + bottom Crossfader column sits between the Deck A and Deck B
    // Isolators.
    row()
        .key("isolator-bay")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(6.0)
        .items_stretch()
        .child(panels::deck_isolator(state, 0))
        .child(panels::center_insert_crossfader_bay(
            state,
            body_extra_height,
        ))
        .child(panels::deck_isolator(state, 1))
}

/// The Library row: the two-pane library, or the single-deck Isolator Bay while it is hidden. In
/// dual-deck mode [`deck_anchor_row`] already holds the toolbar strip and Isolator Bay.
fn library_row(state: &State, main: El, body_extra_height: f32) -> El {
    if state.library_visible {
        // The two-pane virtualized Unified Library (left sidebar + right track table).
        let mut unified_library = row()
            .key("dj-unified-library")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(0.0)
            .items_stretch()
            .child(library_sidebar::library_sidebar(state))
            .child(library_sidebar::sidebar_splitter(state))
            .child(library_table::library_table(state));
        if state.queue_panel_open {
            unified_library = unified_library
                .child(queue_panel::splitter(state))
                .child(queue_panel::queue_panel(state));
        }
        main.child(unified_library)
    } else if state.settings.layout == LayoutMode::SingleDeck {
        let lower = row()
            .key("single-isolator-bay")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(6.0)
            .items_stretch()
            .child(
                panels::deck_isolator(state, state.visible_single_deck)
                    .grow(1.0)
                    .min_w(0.0)
                    .min_h(0.0),
            )
            .child(panels::center_insert_crossfader_bay(
                state,
                body_extra_height,
            ));
        main.child(lower)
    } else {
        main
    }
}

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    let p = &state.active_palette;
    let (width, height) = cx.window_size();
    // Use this frame's dimensions for compact controls and the shared master column.
    // The on_layout callback runs after the view has already been composed.
    state.dropdowns.set_window([0., 0., width, height]);
    let is_full_screen = cx.is_full_screen();
    let maximized = cx.is_maximized();
    let window_controls =
        || header::window_controls(state.settings.locale, p, maximized, is_full_screen);
    let controls = window_controls();
    let compact_header = width < FULL_HEADER_WIDTH;
    let layout = state.settings.layout;
    let edit_width = edit_bay_width(layout, width);
    let short = height < INLINE_SAMPLER_HEIGHT;
    let show_sampler = !short && state.sampler_visible();
    let drawer = short && state.sampler_drawer;
    let extra_width = (width - MIN_WINDOW_SIZE.0).max(0.0);
    let gap = if short { 4. } else { 6. };
    let footer_h = theme::FOOTER_H;
    let sampler_extra = sampler::FIXED_HEIGHT - sampler::SAMPLER_HEIGHT;
    let sampler_shown = show_sampler || drawer;
    let sampler_h = if sampler_shown {
        (sampler::SAMPLER_HEIGHT + sampler_extra).max(sampler::FIXED_HEIGHT)
    } else {
        0.0
    };
    // MIDI Learn renders inline in the single-row footer, so it never takes console height.
    let layout_config = state.settings.layout_config.sanitized();
    // Last in the row order, the sampler is pinned under the console. Anywhere else it takes its
    // place inside the console, which then owns its height.
    let sampler_inline =
        sampler_shown && layout_config.full_rows.last() != Some(&FullRowId::Sampler);
    let inline_h = if sampler_inline { sampler_h + gap } else { 0.0 };
    let body_h = (height
        - 10.0
        - BOTTOM_PAD
        - footer_h
        - gap
        - if sampler_shown { sampler_h + gap } else { 0.0 })
    .max(0.0)
        + inline_h;
    let body_baseline = if show_sampler {
        INLINE_SAMPLER_HEIGHT
    } else {
        INLINE_SAMPLER_HEIGHT - sampler::SAMPLER_HEIGHT - 8.0
    };
    // The utility bar and its margin are 6 px taller than the baselines allow for.
    let body_extra_height = ((height - body_baseline).max(0.0) - sampler_extra - 6.0).max(0.0);
    // Reclaim ~52 px from the library bay and FX rack for the deck section at 1360x720, while
    // keeping the taller sampler layout at 860-939 px unchanged so the inline sampler scrolls.
    let top_h = if short {
        356.0
    } else if show_sampler {
        314.0
    } else {
        366.0
    };
    let rack_extra = 0.;
    let library_active = state.library_visible;
    let top_row = match layout {
        LayoutMode::DualDeck => row()
            .key("dj-top-row")
            .w_full()
            .h(top_h)
            .shrink_by(0.0)
            .gap(6.0)
            .items_stretch()
            .child(
                col()
                    .key("dj-left-wing-stack")
                    .grow(1.0)
                    .min_w(0.0)
                    .h_full()
                    .gap(4.0)
                    .child(probe(
                        header::left_header_wing(state, compact_header),
                        "header-left-wing",
                    ))
                    .child(dj_deck::dj_deck_panel(state, 0).grow(1.0).min_h(0.0)),
            )
            .child(dj_master::dj_master_panel(state))
            .child(
                col()
                    .key("dj-right-wing-stack")
                    .grow(1.0)
                    .min_w(0.0)
                    .h_full()
                    .gap(4.0)
                    .child(probe(
                        header::right_header_wing(state, compact_header, controls),
                        "header-right-wing",
                    ))
                    .child(dj_deck::dj_deck_panel(state, 1).grow(1.0).min_h(0.0)),
            ),
        LayoutMode::SingleDeck => {
            let deck_height = top_h - header::HEADER_WING_H - 4.;
            // Keep the top row at the exact same height whether LIBRARY is open or hidden so
            // MASTER never compresses or clips CUE MIX / SPLIT at the bottom of the strip.
            let height = deck_height + gap + toolbar_strip::TOOLBAR_H;
            let mut left = col()
                .key("dj-single-wing-stack")
                .grow(1.)
                .min_w(0.)
                .h_full()
                .gap(gap);
            if library_active {
                let deck = dj_deck::dj_deck_panel(state, state.visible_single_deck)
                    .h(deck_height)
                    .shrink_by(0.);
                left = left.child(deck).child(toolbar_strip::toolbar_strip(state));
            } else {
                left = left.child(
                    dj_deck::dj_deck_panel(state, state.visible_single_deck)
                        .grow(1.0)
                        .min_h(deck_height),
                );
            }
            col()
                .w_full()
                .h(height + header::HEADER_WING_H + 4.)
                .gap(4.)
                .shrink_by(0.)
                .child(probe(
                    header::single_deck_header_wing(state, compact_header, controls),
                    "header-single-wing",
                ))
                .child(
                    row()
                        .key("dj-top-row")
                        .w_full()
                        .h(height)
                        .gap(6.)
                        .items_stretch()
                        .child(left)
                        .child(dj_master::dj_master_panel(state)),
                )
        }
    };
    let mut main = col().w_full().grow(1.0).min_h(0.0).gap(gap).child(top_row);
    if layout == LayoutMode::DualDeck {
        main = main.child(deck_anchor_row(state, body_extra_height));
    }
    let mic_slot = panels::mic_slot_class(state, width);
    let sampler_panel = || {
        probe(
            sampler::sampler_panel(state, sampler_extra, edit_width),
            "sampler-panel",
        )
        .key("sampler-panel")
    };
    for full_row in &layout_config.full_rows {
        match full_row {
            FullRowId::Library => main = library_row(state, main, body_extra_height),
            FullRowId::FxRack => {
                // A Mic that has no rack column sits as a strip just above the rack.
                if mic_slot == Some(SlotClass::FullRow) {
                    main = main.child(mic::mic_strip(state));
                }
                if state.fx_visible {
                    main = main.child(panels::effects_rack_horizontal(
                        state,
                        extra_width,
                        rack_extra,
                        mic_slot == Some(SlotClass::Unit),
                    ));
                }
            }
            FullRowId::Sampler => {
                if sampler_inline {
                    main = main.child(sampler_panel().shrink_by(0.0));
                }
            }
        }
    }
    let body = main;

    // Short windows scroll the console above the fixed sampler so FX stays reachable.
    let body = probe(body, "body");
    let body = if (drawer || show_sampler) && height < 940. {
        col()
            .key("console-scroll")
            .w_full()
            .h(body_h)
            .max_h(body_h)
            .min_h(0.0)
            .grow(1.)
            .scroll(rune::ScrollSpec::default())
            .child(body.min_h(660. + inline_h).shrink_by(0.))
    } else {
        body.h(body_h).max_h(body_h).min_h(0.0).clip_y()
    };
    let mut content = col()
        .w_full()
        .h_full()
        .px(10.0)
        .pt(10.0)
        .pb(BOTTOM_PAD)
        .gap(gap)
        .child(body);
    if sampler_shown && !sampler_inline {
        content = content.child(sampler_panel());
    }
    let content = content.child(probe(footer::footer(state), "footer"));

    let mut root = col()
        .w_full()
        .h_full()
        .fill(p.bg)
        .on_layout(|state: &mut State, rect: [f32; 4]| state.set_window_rect(rect))
        .child(content);
    if state.learn.selected().is_some() {
        root = root.on_background_press(|state: &mut State| {
            state.learn.clear_armed();
            state.status = TextKey::MessageMidiLearnClickAControl.into();
        });
    }
    if let Some(overlay) = autodj_popover::overlay(state) {
        root = root.child(overlay);
    }
    if let Some(overlay) = dropdown_overlay(state, cx) {
        root = root.child(overlay);
    }
    if state.library_menu().is_some() {
        root = root.child(library_table::library_menu(state));
    }
    if !maximized && !is_full_screen {
        use rune::ResizeEdge::*;
        const EDGE: f32 = 5.0;
        let right = width - EDGE;
        let bottom = height - EDGE;
        // Rune forwards primary presses to native drag_resize_window and sets the cursor.
        root = root.children(
            [
                (NorthWest, 0.0, 0.0, EDGE, EDGE),
                (North, EDGE, 0.0, right - EDGE, EDGE),
                (NorthEast, right, 0.0, EDGE, EDGE),
                (West, 0.0, EDGE, EDGE, bottom - EDGE),
                (East, right, EDGE, EDGE, bottom - EDGE),
                (SouthWest, 0.0, bottom, EDGE, EDGE),
                (South, EDGE, bottom, right - EDGE, EDGE),
                (SouthEast, right, bottom, EDGE, EDGE),
            ]
            .map(|(edge, x, y, w, h)| el().absolute(x, y).size(w, h).window_resize(edge)),
        );
    }
    let paused = state.library_writes_paused();
    let guard = || {
        el().key("library-write-guard")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(Color::BLACK.alpha(0.18))
            .modal(false, |_: &mut State| {})
    };
    // The window of an import has nothing but HIDE while it writes, so it stays in front.
    let hides = state.transfer_open() && state.transfer.running();
    // Settings and editors draw above every popover, and Rune ignores input outside the front
    // modal. A dropdown used inside one must be its child. Confirmations are drawn above both.
    if let Some(popup) = settings::settings_overlay(state, cx, window_controls()) {
        root = root.child(popup);
    }
    if let Some(modal) = smart_crate_modal::smart_crate_modal(state, window_controls()) {
        root = root.child(modal);
    }
    if let Some(modal) = smart_crate_modal::track_tag_modal(state, window_controls()) {
        root = root.child(modal);
    }
    if let Some(modal) = export_modal::export_modal(state, window_controls()) {
        root = root.child(modal);
    }
    if paused && hides {
        root = root.child(guard());
    }
    if let Some(modal) = transfer_modal::transfer_modal(state, window_controls()) {
        root = root.child(modal);
    }
    if let Some(review) = care_review::overlay(state) {
        root = root.child(review);
    }
    if paused && !hides {
        root = root.child(guard());
    }
    if state.pending_source_switch().is_some()
        && let Some(modal) = dj_deck::pending_source_switch_modal(state)
    {
        root = root.child(modal);
    }
    if state.pending_deck_drop().is_some()
        && let Some(modal) = dj_deck::pending_deck_drop_modal(state)
    {
        root = root.child(modal);
    }
    if let Some(modal) = exit_modal::exit_confirm_modal(state) {
        root = root.child(modal);
    }
    // Last, so the card draws above every popover and modal.
    if let Some(tip) = tooltip::overlay(state) {
        root = root.child(tip);
    }
    root
}

#[cfg(test)]
mod tests {}
