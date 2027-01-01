//! Persistent DJ library toolbar strip: unified library search and harmonic/BPM filters
//! under Deck A, the centre crossfader under Master, and crate actions plus the visible
//! track count under Deck B.

#![forbid(unsafe_code)]

use super::actions::choose_crate_folder;
use super::controls::crossfader_widget;
use super::dj_master::PANEL_WIDTH;
use super::learn::KeyModeControl;
use super::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono, panel_col,
};
use super::tooltip::{TooltipExt, tr};
use crate::State;
use crate::preset::LayoutMode;
use crate::transfer::Tab;
use crate::transfer::words::number;
use rune::{Color, Cursor, El, el, row, text_input};
use slktr_core::actions::ActionId;
use slktr_core::i18n::TextKey;
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_ui::button::{TextButton, TextButtonColors, text_button};

/// Fixed strip height, matching the toolbar slot beneath the Deck A / Master / Deck B row.
pub(super) const TOOLBAR_H: f32 = 44.0;
/// Horizontal gap between the three toolbar panels.
const PANEL_GAP: f32 = 6.0;

fn track_count_text(locale: Locale, matched: usize, total: usize) -> String {
    let unit = if total == 1 {
        TextKey::LibraryTrackCountOne
    } else {
        TextKey::LibraryTrackCountMany
    }
    .text(locale);
    if matched == total {
        format!("{} {unit}", number(locale, total))
    } else {
        format!(
            "{} / {} {unit}",
            number(locale, matched),
            number(locale, total)
        )
    }
}

fn filter_chip<F>(
    state: &State,
    key: &'static str,
    caption: &str,
    (accessible, spanish): (&'static str, &'static str),
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    let p = &state.active_palette;
    let locale = state.settings.locale;
    text_button(
        TextButton {
            label: tr(accessible, spanish).get(locale).to_owned(),
            height: Some(CONTROL_H_SMALL),
            min_height: Some(CONTROL_H_SMALL),
            pad_x: 6.0,
            font: TYPE_META,
            weight: 750.0,
            checked: Some(active),
            ..TextButton::new(key, caption)
        },
        TextButtonColors::solid(p, active, accent),
    )
    .text_tooltip(tr(accessible, spanish), None)
    .on_press(move |state: &mut State| on_press(state))
}

fn search_clear_button(locale: Locale, p: &Palette) -> El {
    el().key("library-search-clear")
        .role("button")
        .label(TextKey::LibraryClearSearch.text(locale))
        .tooltip(TooltipId::LibrarySearchClear)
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
        .child(rune::icon(&super::icons::CLOSE, super::theme::ICON_SM).color(p.muted))
}

fn search_well(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let has_text = !state.library_search_text().is_empty();
    let input_style = super::theme::reading_style(TYPE_BUTTON_SMALL, 600.0);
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
                .label(TextKey::LibrarySearchHint.text(locale))
                .single_line()
                .placeholder(
                    match state
                        .settings
                        .keybinds
                        .format_label(ActionId::LibrarySearchFocus)
                    {
                        Some(key) => format!("{} ({key})", TextKey::LibrarySearch.text(locale)),
                        None => TextKey::LibrarySearch.text(locale).to_owned(),
                    },
                    p.dim,
                )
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
                .on_input_change(|state: &mut State, _| state.library_search_changed())
                .tooltip(TooltipId::LibrarySearch),
        );
    if has_text {
        well = well.child(search_clear_button(locale, p));
    }
    well.key_mode_press(state, ActionId::LibrarySearchFocus)
}

fn left_panel(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let key_caption = match state.library_reference_key_label() {
        Some(key) => format!("{} ({key})", TextKey::LibraryKeyMatch.text(locale)),
        None => TextKey::LibraryKeyMatch.text(locale).to_owned(),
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
                    state,
                    "library-key-match",
                    &key_caption,
                    (
                        "Toggle key match filter",
                        "Activar o quitar el filtro de tonalidad",
                    ),
                    state.library_key_match_only,
                    p.green,
                    |state| state.library_toggle_key_match(),
                ))
                .child(filter_chip(
                    state,
                    "library-bpm-match",
                    &bpm_caption,
                    (
                        "Toggle BPM window filter",
                        "Activar o quitar el filtro de BPM",
                    ),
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

fn right_panel(state: &State, p: &Palette, align_under_master: bool) -> El {
    let locale = state.settings.locale;
    let (matched, total) = state.library_counts();
    let count = mono(
        track_count_text(locale, matched, total),
        TYPE_META,
        700.0,
        p.muted,
    )
    .key("library-track-count")
    .shrink_by(0.0);
    let c = state.compact() || locale == Locale::Es && state.window_size()[0] < 1_500.0;
    let action = |id, name, glyph, w| {
        super::header::keycap(
            p,
            id,
            name,
            if c { Some(glyph) } else { None },
            false,
            p.deck_b,
            if c { 26. } else { w },
        )
    };
    let n = state.library_prepare_count();
    let queue_open = state.queue_panel_open;
    // An empty, closed queue stays a recessed neutral key; any queued track or the open
    // drawer lights the key in the Deck A accent.
    let queue_lit = queue_open || n > 0;
    let queue_ink = if queue_lit { p.bg } else { p.muted };
    let mut queue = row()
        .key("library-queue-toggle")
        .role("button")
        .label(TextKey::LibraryQueue.text(locale))
        .checked(queue_open)
        .focusable(true)
        // Always wide enough for the icon, `QUEUE` caption and count badge together, at every
        // viewport width, so the icon never collapses away.
        .size(92.0, 22.0)
        .shrink_by(0.0)
        .center()
        .px(4.0)
        .gap(3.0)
        .radius(HARDWARE_RADIUS)
        .fill(if queue_lit { p.deck_a } else { p.well })
        .border(1.0, if queue_lit { p.deck_a } else { p.line })
        .hover_fill(if queue_lit { p.deck_a } else { p.panel_hi })
        .hover_border(if queue_lit {
            p.deck_a
        } else {
            p.control_hover_line
        })
        .cursor(Cursor::Pointer)
        .tooltip(TooltipId::LibraryQueueToggle)
        .on_press(State::toggle_queue_panel)
        .child(rune::icon(&super::icons::QUEUE, super::theme::ICON_LG).color(queue_ink));
    let badge = el()
        .min_w(14.0)
        .h(14.0)
        .center()
        .px(2.0)
        .radius(3.0)
        .shrink_by(0.0)
        .fill(if queue_lit { p.well } else { p.panel_hi })
        .child(mono(
            n.to_string(),
            9.0,
            800.0,
            if queue_lit { p.deck_a } else { p.muted },
        ));
    queue = queue
        .child(label(
            TextKey::LibraryQueue.text(locale),
            10.0,
            750.0,
            queue_ink,
        ))
        .child(badge)
        .key_mode_press(state, ActionId::LibraryToggleQueue);
    let active = state.analysis_progress().active;
    let controls = row()
        .w_full()
        .h_full()
        .items_center()
        .gap(5.)
        .px(6.)
        .child(
            action(
                "library-add-folder",
                TextKey::LibraryFolderShortcut.text(locale),
                &super::icons::FOLDER_PLUS,
                if locale == Locale::Es { 75. } else { 62. },
            )
            .tooltip(TooltipId::LibraryAddFolder)
            .on_press(|state: &mut State, tx: &mut rune::Tx| {
                choose_crate_folder(state.settings.locale, tx)
            })
            .key_mode_press(state, ActionId::LibraryAddFolder),
        )
        .child(
            action(
                "library-import",
                TextKey::LibraryImport.text(locale),
                &super::icons::IMPORT,
                if locale == Locale::Es { 71. } else { 54. },
            )
            .keyed_tooltip(
                ActionId::LibraryImportCrate,
                tr("Import and export", "Importar y exportar"),
                tr(
                    "Bring in or hand over a library of another DJ program.",
                    "Trae o entrega una biblioteca de otro programa de DJ.",
                ),
            )
            .on_press(|state: &mut State| state.open_transfer(Tab::Import))
            .key_mode_press(state, ActionId::LibraryImportCrate),
        )
        .child(
            action(
                "library-analyze",
                if active {
                    TextKey::CancelButton.text(locale)
                } else {
                    TextKey::LibraryAnalyze.text(locale)
                },
                if active {
                    &super::icons::STOP
                } else {
                    &super::icons::ANALYZE
                },
                if locale == Locale::Es { 77. } else { 60. },
            )
            .tooltip_with_note(
                TooltipId::LibraryAnalyze,
                if active {
                    tr("Click to cancel.", "Haz clic para cancelar.")
                } else {
                    tr("Click to start.", "Haz clic para empezar.")
                },
            )
            .on_press(State::toggle_analysis)
            .key_mode_press(state, ActionId::LibraryToggleAnalysis),
        )
        .child(queue)
        .child(el().grow(1.).min_w(0.))
        .child(count);
    let panel = if align_under_master {
        // Single-deck mode: keep the panel at the right edge under Master but let it take its
        // intrinsic width (at least the 292 px Master width) to fit the import and queue controls.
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
    let p = &state.active_palette;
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
