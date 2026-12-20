//! Persistent DJ library toolbar strip: unified library search and harmonic/BPM filters
//! under Deck A, the centre crossfader under Master, and crate actions plus the visible
//! track count under Deck B.

#![forbid(unsafe_code)]

use super::actions::{choose_crate_folder, import_crate};
use super::controls::{crossfader_widget, down_chevron, tiny_button, tiny_button_tx};
use super::dj_master::PANEL_WIDTH;
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono, palette,
    panel_col,
};
use crate::State;
use crate::preset::LayoutMode;
use rune::{Color, Cursor, El, TextStyle, el, row, text, text_input};

/// Fixed strip height, matching the toolbar slot beneath the Deck A / Master / Deck B row.
const TOOLBAR_H: f32 = 44.0;
/// Horizontal gap between the three toolbar panels.
const PANEL_GAP: f32 = 6.0;

fn thousands(value: usize) -> String {
    let digits = value.to_string();
    let mut formatted = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            formatted.push(',');
        }
        formatted.push(digit);
    }
    formatted
}

fn track_count_text(matched: usize, total: usize) -> String {
    let unit = if total == 1 { "TRACK" } else { "TRACKS" };
    if matched == total {
        format!("{} {unit}", thousands(total))
    } else {
        format!("{} / {} {unit}", thousands(matched), thousands(total))
    }
}

fn filter_chip<F>(
    p: &Palette,
    key: &'static str,
    caption: &str,
    accessible: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(accessible)
        .checked(active)
        .focusable(true)
        .h(CONTROL_H_SMALL)
        .min_h(CONTROL_H_SMALL)
        .px(6.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(label(
            caption,
            TYPE_META,
            750.0,
            if active { p.bg } else { p.muted },
        ))
}

fn search_clear_button(p: &Palette) -> El {
    el().key("library-search-clear")
        .role("button")
        .label("Clear library search")
        .focusable(true)
        .size(18.0, 18.0)
        .min_w(18.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.set_library_search_text(String::new()))
        .child(label("×", TYPE_BUTTON_SMALL, 800.0, p.muted))
}

fn search_well(state: &State, p: &Palette) -> El {
    let has_text = !state.library_search_text().is_empty();
    let input_style = TextStyle::new(TYPE_BUTTON_SMALL, 600.0).mono();
    let mut well = row()
        .key("library-search-well")
        .grow(1.0)
        .min_w(120.0)
        .h(22.0)
        .min_h(22.0)
        .items_center()
        .gap(2.0)
        .px(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            text_input(&state.library_search_edit, input_style)
                .key("library-search-input")
                .label("Search library by track, artist or crate")
                .single_line()
                .placeholder("SEARCH TRACKS, ARTIST, CRATE... (Ctrl+F)", p.dim)
                .color(if has_text { p.ink } else { p.muted })
                .caret_color(p.deck_a)
                .selection_color(p.deck_a.alpha(0.30))
                .grow(1.0)
                .min_w(0.0)
                .h(22.0)
                .px(2.0)
                .py(4.0)
                .fill(Color::TRANSPARENT)
                .on_edit(|state: &mut State| &mut state.library_search_edit)
                .on_input_change(|state: &mut State, _| state.library_search_changed()),
        );
    if has_text {
        well = well.child(search_clear_button(p));
    }
    well
}

fn left_panel(state: &State, p: &Palette) -> El {
    let key_caption = match state.library_reference_key_label() {
        Some(key) => format!("KEY MATCH ({key})"),
        None => "KEY MATCH".to_owned(),
    };
    let bpm_caption = match state.library_reference_bpm_label() {
        Some(bpm) => format!("±6% BPM ({bpm})"),
        None => "±6% BPM".to_owned(),
    };
    panel_col(p)
        .key("library-toolbar-left")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .padding(0.0)
        .child(
            row()
                .w_full()
                .h_full()
                .items_center()
                .gap(6.0)
                .px(8.0)
                .child(search_well(state, p))
                .child(filter_chip(
                    p,
                    "library-key-match",
                    &key_caption,
                    "Toggle key match filter",
                    state.library_key_match_only,
                    p.green,
                    |state| state.library_toggle_key_match(),
                ))
                .child(filter_chip(
                    p,
                    "library-bpm-match",
                    &bpm_caption,
                    "Toggle BPM window filter",
                    state.library_bpm_window_active,
                    p.amber,
                    |state| state.library_toggle_bpm_window(),
                )),
        )
}

fn center_crossfader_panel(state: &State, p: &Palette) -> El {
    panel_col(p)
        .key("dj-toolbar-crossfader")
        .w(PANEL_WIDTH)
        .min_w(PANEL_WIDTH)
        .shrink_by(0.0)
        .h_full()
        .px(6.0)
        .py(2.0)
        .center()
        .child(crossfader_widget(state))
}

/// Compact AutoDJ summary trigger in the right toolbar panel: `MIX: BASS · 8B · ±8% ▾`.
/// Its window rect anchors the dark matte popover strictly beneath it. Styled after the
/// palette's matte hardware chips; amber when MIX is armed, otherwise quiet silkscreen.
fn autodj_trigger(state: &State, p: &Palette) -> El {
    let config = state.autodj.config;
    let summary = format!(
        "MIX: {} · {} · {}",
        config.style.label(),
        config.length.label(),
        config.bpm_window.label()
    );
    let open = state.autodj_popover_open;
    let accent = if config.mix_armed {
        super::theme::AMBER
    } else {
        super::theme::GREEN
    };
    el().key("autodj-trigger")
        .role("button")
        .label(format!("AutoDJ transition settings: {summary}"))
        .checked(open)
        .focusable(true)
        .h(26.0)
        .min_h(26.0)
        .px(6.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if open { p.control_hover } else { p.panel_hi })
        .border(1.0, if open { accent } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_layout(|state: &mut State, rect: [f32; 4]| state.autodj_anchor = rect)
        .on_press(|state: &mut State| {
            let opening = !state.autodj_popover_open;
            state.autodj_popover_open = opening;
            if opening {
                state.close_hamburger();
                state.close_dropdown();
            }
        })
        .child(
            row()
                .items_center()
                .gap(4.0)
                .shrink_by(0.0)
                .child(
                    text(summary)
                        .font(TextStyle::new(10.0, 700.0).mono())
                        .color(if config.mix_armed {
                            super::theme::AMBER
                        } else {
                            p.muted
                        }),
                )
                .child(down_chevron(8.0, if open { accent } else { p.dim })),
        )
}

fn right_panel(state: &State, p: &Palette, align_under_master: bool) -> El {
    let (matched, total) = state.library_counts();
    let count = mono(track_count_text(matched, total), TYPE_META, 700.0, p.muted)
        .key("library-track-count")
        .shrink_by(0.0);
    let progress = state.analysis_progress();
    let mut controls = row()
        .w_full()
        .h_full()
        .items_center()
        .gap(if progress.active { 4.0 } else { 6.0 })
        .px(8.0)
        .child(tiny_button_tx(
            p,
            "library-add-folder",
            "+ FOLDER",
            false,
            p.deck_b,
            |_, tx| choose_crate_folder(tx),
        ))
        .child(tiny_button_tx(
            p,
            "library-import",
            "IMPORT",
            false,
            p.deck_b,
            |_, tx| import_crate(tx),
        ));
    if progress.active {
        controls = controls
            .child(
                mono(
                    format!("ANALYZING {}/{}", progress.done, progress.total),
                    TYPE_META,
                    700.0,
                    p.amber,
                )
                .key("library-analysis-progress")
                .shrink_by(0.0),
            )
            .child(
                tiny_button(p, "library-analyze", "CANCEL", true, p.amber, |state| {
                    state.library_action(crate::LibraryAction::CancelAnalysis)
                })
                .px(4.0),
            );
    } else {
        controls = controls.child(tiny_button(
            p,
            "library-analyze",
            "ANALYZE",
            false,
            p.amber,
            |state| {
                state.library_action(crate::LibraryAction::AnalyzeSelection(
                    crate::AnalysisScope::View,
                ))
            },
        ));
    }
    let queue_count = state.library_prepare_count();
    let queue_caption = format!("QUEUE ({queue_count})");
    let queue_toggle = filter_chip(
        p,
        "library-queue-toggle",
        &queue_caption,
        "Toggle right-side Queue panel",
        state.queue_panel_open,
        p.deck_a,
        State::toggle_queue_panel,
    );

    controls = controls
        .child(autodj_trigger(state, p))
        .child(queue_toggle)
        .child(el().grow(1.0).min_w(0.0))
        .child(count);

    let panel = if align_under_master {
        // Single-deck mode: keep the panel at the right edge under Master but let it take its
        // intrinsic width (at least the 292 px Master width) so the AutoDJ trigger never clips.
        panel_col(p)
            .key("library-toolbar-right")
            .min_w(PANEL_WIDTH)
            .shrink_by(0.0)
            .h_full()
    } else {
        panel_col(p)
            .key("library-toolbar-right")
            .grow(1.0)
            .min_w(0.0)
            .h_full()
    };
    panel.padding(0.0).child(controls)
}

/// Persistent library toolbar shown beneath the DJ decks and Master column. In dual-deck
/// mode it aligns three panels under Deck A, Master and Deck B; in single-deck mode the
/// centre crossfader is omitted and the right panel sits directly under Master.
pub(crate) fn toolbar_strip(state: &State) -> El {
    let p = palette(state.settings.theme);
    let dual_deck = state.settings.layout == LayoutMode::DualDeck;
    let mut strip = row()
        .key("dj-toolbar-strip")
        .w_full()
        .h(TOOLBAR_H)
        .shrink_by(0.0)
        .gap(PANEL_GAP)
        .items_stretch()
        .child(left_panel(state, p));
    if dual_deck {
        strip = strip.child(center_crossfader_panel(state, p));
    }
    strip.child(right_panel(state, p, !dual_deck))
}
