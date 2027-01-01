//! The Settings popup: a 600 x 600 window over the dimmed console. Audio keeps playing behind it,
//! and console keys and wheel edits are blocked while it is open.
//!
//! This module owns the shell (sidebar, search, drag, close) and the shared row helpers. Each tab
//! draws only its body.

#![forbid(unsafe_code)]

mod about_tab;
mod appearance_tab;
pub(crate) mod audio_tab;
mod backup_tab;
mod deck_mixer_tab;
mod diagnostics_tab;
mod dvs_tab;
mod keybinds_tab;
mod layout_tab;
mod library_tab;
mod midi_tab;
mod performance_tab;
mod recording_tab;

pub(super) use keybinds_tab::action_name as localized_action_name;

use super::controls::dropdown_menu;
use super::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label};
use super::tooltip::TooltipExt;
use crate::{DropdownId, State};
use rune::{
    Anim, Color, Cursor, Cx, Drag, El, Icon, Phase, ScrollSpec, TextEdit, TextStyle, col, el, icon,
    row, text_input,
};
use slktr_core::i18n::TextKey;
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_ui::scrollbar::{ScrollBarState, with_scroll_bar_keyed};

/// Width and height of the popup. A shorter window shrinks the height.
const SIZE: f32 = 600.0;
const SIDEBAR_W: f32 = 160.0;
/// Space kept between the popup and the window edge when the window is too short.
const MARGIN: f32 = 6.0;

macro_rules! tab_icon {
    ($name:literal, $path:literal) => {
        Icon {
            name: $name,
            view: 20.0,
            body: concat!(
                r#"<path fill="none" stroke="currentColor" stroke-width="1.6" d=""#,
                $path,
                r#""/>"#
            ),
        }
    };
}

static ICON_AUDIO: Icon = tab_icon!("settings-audio", "M1 10h4l2-6 4 12 3-9 1 3h4");
static ICON_RECORDING: Icon = tab_icon!(
    "settings-recording",
    "M18 10a8 8 0 1 1-16 0 8 8 0 1 1 16 0M13 10a3 3 0 1 1-6 0 3 3 0 1 1 6 0"
);
static ICON_MIXER: Icon = tab_icon!(
    "settings-mixer",
    "M5 2v16M10 2v16M15 2v16M3 6h4M8 13h4M13 8h4"
);
static ICON_DVS: Icon = Icon {
    name: "settings-dvs-platter",
    view: 20.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M19 10a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 10a2 2 0 1 1-4 0 2 2 0 1 1 4 0"/>"#,
};
static ICON_MIDI: Icon = tab_icon!("settings-midi", "M2 4h16v12H2zM6 4v7M10 4v7M14 4v7");
static ICON_APPEARANCE: Icon = tab_icon!(
    "settings-appearance",
    "M18 10a8 8 0 1 1-16 0 8 8 0 1 1 16 0M10 2v16"
);
static ICON_LAYOUT: Icon = tab_icon!("settings-layout", "M2 3h16v14H2zM2 8h16M8 8v9");
static ICON_LIBRARY: Icon = tab_icon!("settings-library", "M4 3v14M8 3v14M12 4l5 13");
static ICON_BACKUP: Icon = tab_icon!("settings-backup", "M2 4h16v4H2zM3 8v9h14V8M8 12h4");
static ICON_PERFORMANCE: Icon = tab_icon!(
    "settings-performance",
    "M2 15a8 8 0 1 1 16 0M10 15l4-5M6 18h8"
);
static ICON_DIAGNOSTICS: Icon =
    tab_icon!("settings-diagnostics", "M3 17V9M8 17V4M13 17v-6M18 17V7");
static ICON_ABOUT: Icon = tab_icon!(
    "settings-about",
    "M18 10a8 8 0 1 1-16 0 8 8 0 1 1 16 0M10 9v5M10 6v1"
);
static MARK: Icon = Icon::svg(
    "slktr-mark",
    include_str!("../../../../../assets/icons/slktr-dub-stripes-color-black.svg"),
);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    Audio,
    Recording,
    Mixer,
    Dvs,
    Midi,
    Keybinds,
    Appearance,
    Layout,
    Library,
    Backup,
    Performance,
    Diagnostics,
    About,
}

/// The sidebar's groups, in order.
const GROUPS: [(TextKey, &[SettingsTab]); 4] = {
    use SettingsTab::*;
    [
        (TextKey::SettingsEngine, &[Audio, Recording, Mixer, Dvs]),
        (TextKey::SettingsControl, &[Midi, Keybinds]),
        (
            TextKey::SettingsWorkspace,
            &[Appearance, Layout, Library, Backup],
        ),
        (TextKey::SettingsSystem, &[Performance, Diagnostics, About]),
    ]
};

impl SettingsTab {
    /// The name in element keys (`settings-tab-<slug>`) and in `SLKTR_STAGE_SETTINGS`.
    pub(crate) const fn slug(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Recording => "recording",
            Self::Mixer => "mixer",
            Self::Dvs => "dvs",
            Self::Midi => "midi",
            Self::Keybinds => "keybinds",
            Self::Appearance => "appearance",
            Self::Layout => "layout",
            Self::Library => "library",
            Self::Backup => "backup",
            Self::Performance => "performance",
            Self::Diagnostics => "diagnostics",
            Self::About => "about",
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn from_slug(slug: &str) -> Option<Self> {
        GROUPS
            .iter()
            .flat_map(|(_, tabs)| tabs.iter().copied())
            .find(|tab| tab.slug().eq_ignore_ascii_case(slug.trim()))
    }

    const fn nav(self, locale: Locale) -> &'static str {
        match self {
            Self::Audio => TextKey::SettingsAudioNav,
            Self::Recording => TextKey::SettingsRecordingNav,
            Self::Mixer => TextKey::SettingsMixerNav,
            Self::Dvs => TextKey::SettingsDvsNav,
            Self::Midi => TextKey::SettingsMidiNav,
            Self::Keybinds => TextKey::SettingsKeybindsNav,
            Self::Appearance => TextKey::SettingsAppearanceNav,
            Self::Layout => TextKey::SettingsLayoutNav,
            Self::Library => TextKey::SettingsLibraryNav,
            Self::Backup => TextKey::SettingsBackupNav,
            Self::Performance => TextKey::SettingsPerformanceNav,
            Self::Diagnostics => TextKey::SettingsDiagnosticsNav,
            Self::About => TextKey::SettingsAboutNav,
        }
        .text(locale)
    }

    const fn title(self, locale: Locale) -> &'static str {
        match self {
            Self::Audio => TextKey::SettingsAudioTitle,
            Self::Recording => TextKey::SettingsRecordingTitle,
            Self::Mixer => TextKey::SettingsMixerTitle,
            Self::Dvs => TextKey::SettingsDvsTitle,
            Self::Midi => TextKey::SettingsMidiTitle,
            Self::Keybinds => TextKey::SettingsKeybindsTitle,
            Self::Appearance => TextKey::SettingsAppearanceTitle,
            Self::Layout => TextKey::SettingsLayoutTitle,
            Self::Library => TextKey::SettingsLibraryTitle,
            Self::Backup => TextKey::SettingsBackupTitle,
            Self::Performance => TextKey::SettingsPerformanceTitle,
            Self::Diagnostics => TextKey::SettingsDiagnosticsTitle,
            Self::About => TextKey::SettingsAboutTitle,
        }
        .text(locale)
    }

    const fn search_terms(self, locale: Locale) -> &'static str {
        match self {
            Self::Audio => TextKey::SettingsAudioSearch,
            Self::Recording => TextKey::SettingsRecordingSearch,
            Self::Mixer => TextKey::SettingsMixerSearch,
            Self::Dvs => TextKey::SettingsDvsSearch,
            Self::Midi => TextKey::SettingsMidiSearch,
            Self::Keybinds => TextKey::SettingsKeybindsSearch,
            Self::Appearance => TextKey::SettingsAppearanceSearch,
            Self::Layout => TextKey::SettingsLayoutSearch,
            Self::Library => TextKey::SettingsLibrarySearch,
            Self::Backup => TextKey::SettingsBackupSearch,
            Self::Performance => TextKey::SettingsPerformanceSearch,
            Self::Diagnostics => TextKey::SettingsDiagnosticsSearch,
            Self::About => TextKey::SettingsAboutSearch,
        }
        .text(locale)
    }

    const fn glyph(self) -> &'static Icon {
        match self {
            Self::Audio => &ICON_AUDIO,
            Self::Recording => &ICON_RECORDING,
            Self::Mixer => &ICON_MIXER,
            Self::Dvs => &ICON_DVS,
            Self::Midi => &ICON_MIDI,
            Self::Keybinds => &slktr_ui::icons::KEYBINDS_SIDEBAR,
            Self::Appearance => &ICON_APPEARANCE,
            Self::Layout => &ICON_LAYOUT,
            Self::Library => &ICON_LIBRARY,
            Self::Backup => &ICON_BACKUP,
            Self::Performance => &ICON_PERFORMANCE,
            Self::Diagnostics => &ICON_DIAGNOSTICS,
            Self::About => &ICON_ABOUT,
        }
    }

    /// Control names the search box matches, lower case. A tab that hides sections while
    /// searching lists the same words it filters them by.
    const fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Audio => &[
                "audio backend device wasapi asio rescan",
                "sample rate buffer latency",
                "booth gain",
                "split-mono cueing headphones",
                "output pairs master cue phones booth channel",
                "live mic inputs deck a deck b channel",
            ],
            Self::Recording => &[
                "recording record wav flac mp3 take folder multitrack separate music mic full mix quick save export tracklist songs marker",
            ],
            Self::Mixer => deck_mixer_tab::KEYWORDS,
            Self::Dvs => dvs_tab::KEYWORDS,
            Self::Midi => {
                &["midi controller preset learn device input output led 14-bit pickup encoder"]
            }
            Self::Keybinds => {
                &["keybinds keyboard shortcuts keys rebind swap reset transport cues fx"]
            }
            Self::Appearance => appearance_tab::KEYWORDS,
            Self::Layout => layout_tab::KEYWORDS,
            Self::Library => library_tab::KEYWORDS,
            Self::Backup => backup_tab::KEYWORDS,
            Self::Performance => &[
                performance_tab::GRAPHICS_WORDS,
                performance_tab::BUDGET_WORDS,
            ],
            Self::Diagnostics => &[
                "diagnostics overview assisted test",
                "rescan copy export log portable config import settings assisted test",
            ],
            Self::About => &["about version updates help manual"],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DiagnosticsPage {
    #[default]
    Overview,
    AssistedTest,
}

/// Everything the popup remembers. `offset` outlives closing, so the popup reopens where it was.
#[derive(Default)]
pub(crate) struct SettingsState {
    pub(crate) open: bool,
    pub(crate) tab: SettingsTab,
    pub(crate) search: TextEdit,
    /// How far the popup was dragged from the middle of the window.
    pub(crate) offset: [f32; 2],
    /// Where the popup was when the current drag started.
    drag_origin: [f32; 2],
    pub(crate) diagnostics_page: DiagnosticsPage,
    /// Result of each deck's last Sticker Lock action.
    pub(crate) sticker_note: [Option<String>; 2],
    /// Wheel travel still short of a 0.1 dB step on the DVS gain and threshold rows.
    pub(crate) wheel_rest: f32,
    pub(crate) scroll: ScrollBarState,
    pub(crate) midi: midi_tab::MidiTabState,
    /// The deck the DVS tab is showing.
    pub(crate) dvs_deck: usize,
    pub(crate) assisted: diagnostics_tab::AssistedTestUiState,
}

impl SettingsState {
    /// Forgets what must not survive leaving a tab.
    fn leave_tab(&mut self) {
        self.sticker_note = [None, None];
        self.wheel_rest = 0.0;
        self.midi.leave();
    }

    fn query(&self) -> String {
        self.search.text.trim().to_lowercase()
    }
}

fn search_contains(text: &str, query: &str) -> bool {
    fn fold(text: &str) -> String {
        text.to_lowercase()
            .chars()
            .map(|c| match c {
                'á' => 'a',
                'é' => 'e',
                'ñ' => 'n',
                'í' => 'i',
                'ó' => 'o',
                'ú' | 'ü' => 'u',
                _ => c,
            })
            .collect()
    }
    fold(text).contains(&fold(query))
}

fn matches_tab(tab: SettingsTab, query: &str, locale: Locale) -> bool {
    query.is_empty()
        || search_contains(tab.nav(locale), query)
        || search_contains(tab.title(locale), query)
        || search_contains(tab.search_terms(locale), query)
        || tab.keywords().iter().any(|words| words.contains(query))
}

/// The tab on screen: the chosen one, or the first match while the search hides it.
fn visible_tab(ui: &SettingsState, locale: Locale) -> Option<SettingsTab> {
    let query = ui.query();
    if matches_tab(ui.tab, &query, locale) {
        return Some(ui.tab);
    }
    GROUPS
        .iter()
        .flat_map(|(_, tabs)| tabs.iter().copied())
        .find(|tab| matches_tab(*tab, &query, locale))
}

impl State {
    pub(crate) fn settings_open(&self) -> bool {
        self.settings_ui.open
    }

    /// Whether the open popup is showing `tab`.
    pub(crate) fn settings_showing(&self, tab: SettingsTab) -> bool {
        self.settings_ui.open && visible_tab(&self.settings_ui, self.settings.locale) == Some(tab)
    }

    /// Whether the search box leaves a control with these lower-case words in view. A query that
    /// names the whole tab keeps all its controls.
    fn settings_shows(&self, tab: SettingsTab, words: &str) -> bool {
        let query = self.settings_ui.query();
        let locale = self.settings.locale;
        query.is_empty()
            || search_contains(tab.nav(locale), &query)
            || search_contains(tab.title(locale), &query)
            || words.contains(&query)
            || (locale == Locale::Es && search_contains(tab.search_terms(locale), &query))
    }

    /// Opens the popup on `tab`, or switches to it.
    pub(crate) fn open_settings(&mut self, tab: SettingsTab) {
        self.release_mic_ptt_holds();
        self.popover = None;
        // MIDI Learn works on the console, which the popup covers.
        if self.learn.active() {
            self.toggle_midi_learn();
        }
        if !self.settings_ui.open {
            self.settings_ui.open = true;
            self.settings_ui.search = TextEdit::default();
            self.reload_audio_routing_ui();
        }
        self.select_settings_tab(tab);
    }

    pub(crate) fn select_settings_tab(&mut self, tab: SettingsTab) {
        self.close_dropdown();
        self.settings_ui.leave_tab();
        self.settings_ui.tab = tab;
        if !matches_tab(tab, &self.settings_ui.query(), self.settings.locale) {
            self.settings_ui.search = TextEdit::default();
        }
        if tab == SettingsTab::Audio && self.asio_probe().is_none() && !self.asio_probing() {
            self.trigger_asio_rescan();
        }
    }

    /// The one way out of the popup. While audio routing edits are not applied it stays open on
    /// Audio Routing and says so, so a caller that goes on to something else must check
    /// `settings_open` first.
    pub(crate) fn close_settings(&mut self) {
        if self.settings_ui.open {
            self.sync_audio_routing_ui();
            if self.audio_routing_ui.has_unapplied_edits() {
                self.select_settings_tab(SettingsTab::Audio);
                self.audio_routing_ui.notice =
                    Some("Your changes are not applied yet. Press APPLY or REVERT.".to_owned());
                return;
            }
        }
        self.close_dropdown();
        self.settings_ui.leave_tab();
        self.settings_ui.open = false;
    }

    /// Escape: closes an open MIDI list first, then the popup.
    pub(crate) fn escape_settings(&mut self) {
        if !self.settings_ui.midi.close_open_dropdown() {
            self.close_settings();
        }
    }

    pub(crate) fn toggle_settings(&mut self) {
        if self.settings_ui.open {
            self.close_settings();
        } else {
            self.open_settings(self.settings_ui.tab);
        }
    }

    /// The popup's size and top left corner, kept inside the window.
    fn settings_rect(&self) -> [f32; 4] {
        let [window_w, window_h] = self.window_size();
        let height = if window_h > 0.0 {
            SIZE.min(window_h - 2.0 * MARGIN)
        } else {
            SIZE
        };
        let [dx, dy] = self.settings_ui.offset;
        let x = ((window_w - SIZE) * 0.5 + dx).clamp(0.0, (window_w - SIZE).max(0.0));
        let y = ((window_h - height) * 0.5 + dy).clamp(0.0, (window_h - height).max(0.0));
        [x.round(), y.round(), SIZE, height]
    }

    fn move_settings_to(&mut self, x: f32, y: f32) {
        let [window_w, window_h] = self.window_size();
        let [_, _, width, height] = self.settings_rect();
        let x = x.clamp(0.0, (window_w - width).max(0.0));
        let y = y.clamp(0.0, (window_h - height).max(0.0));
        self.settings_ui.offset = [x - (window_w - width) * 0.5, y - (window_h - height) * 0.5];
    }
}

// ── Shared pieces for the tabs ───────────────────────────────────────────────────────────────

/// An upper-case group heading inside a pane.
pub(super) fn section_title(p: &Palette, title: &str) -> El {
    label(title, TYPE_META, 700.0, p.muted).shrink_by(0.0)
}

pub(super) fn hairline(p: &Palette) -> El {
    el().w_full().h(1.0).shrink_by(0.0).fill(p.line)
}

/// A setting with its name on the left and `control` on the right.
pub(super) fn setting_line(p: &Palette, name: &str, control: El) -> El {
    row()
        .w_full()
        .min_h(32.0)
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(
            label(name, TYPE_BUTTON_SMALL, 500.0, p.muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(control)
}

/// Body of a tab whose controls arrive later.
pub(super) fn placeholder(p: &Palette, copy: &str) -> El {
    label(copy, TYPE_BUTTON_SMALL, 500.0, p.muted)
        .wrap()
        .w_full()
        .shrink_by(0.0)
}

/// A pane body: a column of rows.
pub(super) fn pane() -> El {
    col().w_full().shrink_by(0.0).gap(10.0)
}

// ── Shell ────────────────────────────────────────────────────────────────────────────────────

fn drag_handle(element: El) -> El {
    element.on_drag(|state: &mut State, drag: &mut Drag, _| match drag.phase {
        Phase::Down => {
            let [x, y, ..] = state.settings_rect();
            state.settings_ui.drag_origin = [x, y];
        }
        Phase::Move | Phase::Up => {
            if !drag.cancelled() {
                let [x, y] = state.settings_ui.drag_origin;
                state.move_settings_to(x + drag.dx, y + drag.dy);
            }
        }
    })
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
            text_input(&state.settings_ui.search, style)
                .key("settings-search-input")
                .label(TextKey::SettingsFind.text(locale))
                .single_line()
                .placeholder(TextKey::SettingsFind.text(locale), p.dim)
                .color(p.ink)
                .caret_color(p.deck_a)
                .selection_color(p.deck_a.alpha(0.30))
                .grow(1.0)
                .min_w(0.0)
                .h(22.0)
                .px(2.0)
                .py(4.0)
                .fill(Color::TRANSPARENT)
                .on_edit(|state: &mut State| &mut state.settings_ui.search)
                .on_input_change(|state: &mut State, _| {
                    state.close_dropdown();
                }),
        )
}

fn sidebar_item(p: &Palette, tab: SettingsTab, active: bool, locale: Locale) -> El {
    let button = row()
        .key(format!("settings-tab-{}", tab.slug()))
        .role("tab")
        .label(tab.nav(locale))
        .checked(active)
        .focusable(true)
        .press_on_return()
        .w_full()
        .h(26.0)
        .min_h(26.0)
        .shrink_by(0.0)
        .px(6.0)
        .gap(7.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(if active {
            p.deck_a.alpha(0.14)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if active {
            p.deck_a.alpha(0.18)
        } else {
            p.control_hover
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.select_settings_tab(tab))
        .child(
            icon(tab.glyph(), 15.0)
                .color(if active { p.deck_a } else { p.muted })
                .shrink_by(0.0),
        )
        .child(
            label(
                tab.nav(locale),
                12.0,
                if active { 700.0 } else { 500.0 },
                if active { p.ink } else { p.muted },
            )
            .truncate()
            .min_w(0.0),
        );
    match tab {
        SettingsTab::Audio => button.tooltip(TooltipId::AudioMatrix),
        SettingsTab::Dvs => button.tooltip(TooltipId::DvsScopeOpen),
        _ => button,
    }
}

fn sidebar(state: &State, p: &Palette, shown: Option<SettingsTab>) -> El {
    let locale = state.settings.locale;
    let query = state.settings_ui.query();
    let brand = drag_handle(
        row()
            .key("settings-sidebar-header")
            .w_full()
            .h(26.0)
            .min_h(26.0)
            .shrink_by(0.0)
            .items_center()
            .gap(7.0)
            .child(icon(&MARK, 18.0))
            .child(label(
                TextKey::SettingsTitle.text(locale),
                13.0,
                900.0,
                p.ink,
            )),
    );
    let mut list = col()
        .key("settings-sidebar-list")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(1.0)
        .scroll(ScrollSpec::default());
    for (group, tabs) in GROUPS {
        let tabs: Vec<_> = tabs
            .iter()
            .copied()
            .filter(|tab| matches_tab(*tab, &query, locale))
            .collect();
        if tabs.is_empty() {
            continue;
        }
        list = list.child(
            label(group.text(locale), 10.0, 800.0, p.dim)
                .px(6.0)
                .pt(7.0)
                .pb(2.0)
                .shrink_by(0.0),
        );
        for tab in tabs {
            list = list.child(sidebar_item(p, tab, shown == Some(tab), locale));
        }
    }
    col()
        .key("settings-sidebar")
        .w(SIDEBAR_W)
        .min_w(SIDEBAR_W)
        .h_full()
        .shrink_by(0.0)
        .px(6.0)
        .py(7.0)
        .gap(6.0)
        .fill(p.panel)
        .child(brand)
        .child(search_box(state, p))
        .child(list)
}

fn close_button(p: &Palette, locale: Locale) -> El {
    el().key("settings-close-btn")
        .role("button")
        .label(TextKey::SettingsClose.text(locale))
        .focusable(true)
        // Otherwise the search field takes the keyboard, and the first Escape only leaves it.
        .autofocus()
        .press_on_return()
        .size(24.0, 24.0)
        .min_w(24.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(State::close_settings)
        .child(label("×", 15.0, 800.0, p.ink))
        .tooltip(TooltipId::SettingsClose)
}

fn pane_body(state: &State, p: &Palette, tab: SettingsTab) -> El {
    match tab {
        SettingsTab::Audio => audio_tab::view(state, p),
        SettingsTab::Recording => recording_tab::view(state, p),
        SettingsTab::Mixer => deck_mixer_tab::view(state, p),
        SettingsTab::Dvs => dvs_tab::view(state, p),
        SettingsTab::Midi => midi_tab::view(state, p),
        SettingsTab::Keybinds => keybinds_tab::view(state, p),
        SettingsTab::Appearance => appearance_tab::view(state, p),
        SettingsTab::Layout => layout_tab::view(state, p),
        SettingsTab::Library => library_tab::view(state, p),
        SettingsTab::Backup => backup_tab::view(state, p),
        SettingsTab::Performance => performance_tab::view(state, p),
        SettingsTab::Diagnostics => diagnostics_tab::view(state, p),
        SettingsTab::About => about_tab::view(state, p),
    }
}

fn content(state: &State, p: &Palette, shown: Option<SettingsTab>) -> El {
    let locale = state.settings.locale;
    let title = shown.map_or_else(
        || TextKey::SettingsNoMatch.text(locale),
        |tab| tab.title(locale),
    );
    let header = drag_handle(
        row()
            .key("settings-pane-header")
            .w_full()
            .h(40.0)
            .min_h(40.0)
            .shrink_by(0.0)
            .pl(12.0)
            .pr(14.0)
            .gap(8.0)
            .items_center()
            .child(
                label(title, 13.0, 700.0, p.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .children(
                shown
                    .filter(|tab| *tab == SettingsTab::Midi)
                    .and_then(|_| midi_tab::header_action(state, p)),
            )
            .child(close_button(p, locale)),
    );
    let slug = shown.map_or("none", SettingsTab::slug);
    let scroll_key = format!("settings-pane-body-{slug}");
    let body = col()
        .key(scroll_key.clone())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .pl(12.0)
        .pr(14.0)
        .pb(12.0)
        .scroll(ScrollSpec::default())
        .child(match shown {
            Some(tab) => pane_body(state, p, tab),
            None => placeholder(p, TextKey::SettingsNoResults.text(locale)),
        });
    col()
        .key("settings-content")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(p.bg)
        .child(header)
        .child(with_scroll_bar_keyed::<State>(
            "settings-pane",
            p,
            &state.settings_ui.scroll,
            scroll_key,
            TextKey::SettingsScrollbar.text(locale),
            body,
        ))
}

/// The open list of a dropdown inside the popup, drawn in the popup's layer so it takes input.
fn dropdown_layer(state: &State, cx: &Cx<State>) -> Option<El> {
    let id = state.dropdown_open()?;
    if !id.is_settings() {
        return None;
    }
    let menu = dropdown_menu(state)?;
    let trigger = match id {
        DropdownId::AudioMatrix(slot) => format!("audio-settings-{}-device", slot.id()),
        _ => format!("dropdown-trigger-{}", id.index()),
    };
    let anchor = cx
        .window_layout(&trigger)
        .unwrap_or_else(|| state.dropdown_anchor(id));
    let [x, y] = super::dropdown_position(anchor, [menu.width, menu.height], state.window_size());
    let scrim = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::TRANSPARENT)
        .on_background_press(|state: &mut State| state.close_dropdown());
    Some(
        el().key("settings-dropdown-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(scrim)
            .child(menu.el.absolute(x, y)),
    )
}

pub(super) fn settings_overlay(state: &State, cx: &Cx<State>, window_controls: El) -> Option<El> {
    if !state.settings_open() {
        return None;
    }
    performance_tab::record_ui_frame();
    let p = &state.active_palette;
    let shown = visible_tab(&state.settings_ui, state.settings.locale);
    let [x, y, width, height] = state.settings_rect();
    let popup = row()
        .key("settings-popup")
        .absolute(x, y)
        .size(width, height)
        .padding(1.0)
        .items_stretch()
        .radius(HARDWARE_RADIUS)
        .fill(p.bg)
        .border(1.0, p.control_hover_line)
        // Blank parts of the popup must not count as the backdrop.
        .on_background_press(|_: &mut State| {})
        .child(sidebar(state, p, shown))
        .child(el().w(1.0).h_full().shrink_by(0.0).fill(p.line))
        .child(content(state, p, shown));
    let mut overlay = el()
        .key("settings-overlay")
        .role("dialog")
        .label(TextKey::SettingsAccessibleTitle.text(state.settings.locale))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .w_full()
        .h_full()
        .fill(Color::BLACK.alpha(0.6))
        .transition_motion(Anim::INSTANT, Anim::INSTANT)
        .instant_entrances()
        .modal(false, State::escape_settings)
        .on_background_press(State::close_settings)
        .child(popup)
        // Drawn inside the modal so they stay usable; they cover the header's own.
        .child(window_controls.pin(
            None,
            Some(super::WINDOW_CONTROLS_TOP),
            Some(super::WINDOW_CONTROLS_RIGHT),
            None,
        ));
    if let Some(menu) = dropdown_layer(state, cx) {
        overlay = overlay.child(menu);
    }
    if shown == Some(SettingsTab::Midi)
        && let Some(menu) = midi_tab::menu_layer(state, p, cx)
    {
        overlay = overlay.child(menu);
    }
    Some(overlay)
}
