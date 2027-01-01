//! Pure-presentation settings primitives: tab rail, dropdown, switch, setting rows and cards,
//! segmented control, keybind capture and slot reorder rows.
//!
//! Everything is flat: fills, text contrast and full-perimeter borders carry state. The app owns
//! all state and adds tooltips and MIDI Learn.

use crate::button::{TextButton, TextButtonColors, text_button};
use crate::icons::{CHEVRON_DOWN, MENU_DOWN, MENU_UP};
use crate::scrollbar::{SCROLL_BAR_W, ScrollBarState, with_scroll_bar_keyed};
use crate::theme::{
    CONTROL_H_SMALL, DROPDOWN_MAX_ROWS, DROPDOWN_PAD, DROPDOWN_ROW_H, HARDWARE_RADIUS, ICON_SM,
    ICON_XS, Palette, divider, label, mono,
};
use rune::{Color, Cursor, El, Icon, ScrollSpec, col, el, icon, row};

const TAB_H: f32 = 28.0;
const SWITCH_H: f32 = 22.0;
const SELECT_H: f32 = 24.0;

// ── Tab strip ───────────────────────────────────────────────────────────────

/// Which warning color a tab badge wears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabBadgeTone {
    #[default]
    Warning,
    Conflict,
}

/// One tab, with an optional right-aligned monospace badge such as a conflict count.
#[derive(Clone, Debug, Default)]
pub struct TabItem {
    pub label: String,
    pub badge: Option<String>,
    pub badge_tone: TabBadgeTone,
}

impl TabItem {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    pub fn badge(mut self, badge: impl Into<String>, tone: TabBadgeTone) -> Self {
        self.badge = Some(badge.into());
        self.badge_tone = tone;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabOrientation {
    #[default]
    Horizontal,
    /// Sidebar rail: full-width rows stacked top to bottom.
    Vertical,
}

#[derive(Clone, Debug)]
pub struct TabStripSpec {
    pub key: String,
    pub items: Vec<TabItem>,
    /// `None` when the selection lives in another strip of the same rail.
    pub active: Option<usize>,
    pub orientation: TabOrientation,
}

/// Uppercase dimmed group header for a sidebar rail.
pub fn nav_section_header(p: &Palette, caption: &str) -> El {
    label(&caption.to_uppercase(), 9.0, 700.0, p.dim)
        .px(7.0)
        .py(3.0)
        .shrink_by(0.0)
}

/// A row or rail of tabs. `on_select` receives the index inside this strip.
pub fn tab_strip<S: 'static, F>(p: &Palette, spec: TabStripSpec, on_select: F) -> El
where
    F: Fn(&mut S, usize) + Clone + 'static,
{
    let vertical = spec.orientation == TabOrientation::Vertical;
    let mut strip = if vertical {
        col().w_full().gap(3.0)
    } else {
        row().items_center().gap(3.0)
    }
    .key(spec.key.clone())
    .role("tablist")
    .shrink_by(0.0);

    for (index, item) in spec.items.into_iter().enumerate() {
        let active = spec.active == Some(index);
        let accessible = match &item.badge {
            Some(badge) => format!("{}, {badge}", item.label),
            None => item.label.clone(),
        };
        let mut caption = label(
            &item.label,
            11.0,
            if active { 600.0 } else { 500.0 },
            if active { p.ink } else { p.muted },
        )
        .group_color(p.ink)
        .truncate()
        .min_w(0.0);
        if vertical {
            caption = caption.grow(1.0);
        }
        let select = on_select.clone();
        let mut tab = row()
            .key(format!("{}-tab-{index}", spec.key))
            .role("tab")
            .label(accessible)
            .checked(active)
            .focusable(true)
            .press_on_return()
            .h(TAB_H)
            .min_h(TAB_H)
            .shrink_by(0.0)
            .items_center()
            .gap(6.0)
            .px(9.0)
            .radius(HARDWARE_RADIUS)
            .fill(if active {
                p.control_hover
            } else {
                p.control_hover.alpha(0.0)
            })
            .border(
                1.0,
                if active {
                    p.control_hover_line
                } else {
                    p.line.alpha(0.0)
                },
            )
            .hover_fill(if active { p.control_hover } else { p.panel_hi })
            .hover_group()
            .cursor(Cursor::Pointer)
            .on_press(move |state: &mut S| select(state, index))
            .child(caption);
        if let Some(badge) = item.badge {
            let color = match item.badge_tone {
                TabBadgeTone::Warning => p.status_warn,
                TabBadgeTone::Conflict => p.status_conflict,
            };
            tab = tab.child(status_badge(badge, color));
        }
        strip = strip.child(tab);
    }
    strip
}

/// Tinted monospace badge pill with a full-perimeter border.
fn status_badge(caption: String, color: Color) -> El {
    row()
        .h(16.0)
        .min_h(16.0)
        .shrink_by(0.0)
        .center()
        .px(5.0)
        .radius(HARDWARE_RADIUS)
        .fill(color.alpha(0.16))
        .border(1.0, color.alpha(0.55))
        .child(mono(caption, 9.0, 700.0, color).nowrap())
}

// ── Dropdown ────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct SelectOption {
    pub label: String,
    /// Short right-aligned hint, such as a sample rate.
    pub detail: Option<String>,
}

impl SelectOption {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            detail: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SelectSpec {
    pub key: String,
    /// Accessible name of the setting this dropdown changes.
    pub label: String,
    pub options: Vec<SelectOption>,
    pub selected_index: usize,
    pub open: bool,
    pub width: f32,
    pub accent: Color,
    /// Rows shown before the menu scrolls; `0` uses [`DROPDOWN_MAX_ROWS`].
    pub max_visible_rows: usize,
}

/// Recessed field showing the selected value. The app flips `open` in `on_toggle`.
pub fn select_trigger<S: 'static, F>(p: &Palette, spec: &SelectSpec, on_toggle: F) -> El
where
    F: Fn(&mut S) + 'static,
{
    let value = spec
        .options
        .get(spec.selected_index)
        .map_or("—", |option| option.label.as_str());
    row()
        .key(spec.key.clone())
        .role("combobox")
        .label(format!("{}: {value}", spec.label))
        .checked(spec.open)
        .focusable(true)
        .press_on_return()
        .w(spec.width)
        .h(SELECT_H)
        .min_h(SELECT_H)
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .px(7.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, if spec.open { p.focus_ring } else { p.line })
        .hover_border(if spec.open {
            p.focus_ring
        } else {
            p.control_hover_line
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut S| on_toggle(state))
        .child(
            label(value, 10.5, 600.0, p.ink)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            icon(&CHEVRON_DOWN, ICON_XS)
                .color(if spec.open { p.ink } else { p.dim })
                .shrink_by(0.0),
        )
}

/// The open list for a [`select_trigger`]. The app closes it from `on_select`.
pub fn select_menu<S: 'static, F>(
    p: &Palette,
    spec: &SelectSpec,
    scroll_state: &ScrollBarState,
    on_select: F,
) -> El
where
    F: Fn(&mut S, usize) + Clone + 'static,
{
    let max_rows = match spec.max_visible_rows {
        0 => DROPDOWN_MAX_ROWS,
        rows => rows,
    };
    let count = spec.options.len();
    let overflows = count > max_rows;
    let list_key = format!("{}-menu-list", spec.key);
    let mut list = col().key(list_key.clone()).w_full();
    if overflows {
        list = list
            .h(max_rows as f32 * DROPDOWN_ROW_H)
            .pr(SCROLL_BAR_W + 2.0)
            .scroll(ScrollSpec::default());
    }
    for (index, option) in spec.options.iter().enumerate() {
        let active = index == spec.selected_index;
        let select = on_select.clone();
        let mut item = row()
            .key(format!("{}-option-{index}", spec.key))
            .role("option")
            .label(option.label.clone())
            .checked(active)
            .focusable(true)
            .press_on_return()
            .w_full()
            .h(DROPDOWN_ROW_H)
            .min_h(DROPDOWN_ROW_H)
            .shrink_by(0.0)
            .items_center()
            .gap(7.0)
            .px(7.0)
            .radius(HARDWARE_RADIUS)
            .fill(if active {
                p.control_hover
            } else {
                p.control_hover.alpha(0.0)
            })
            .hover_fill(p.control_hover)
            .hover_group()
            .cursor(Cursor::Pointer)
            .on_press(move |state: &mut S| select(state, index))
            .child(led_dot(if active {
                spec.accent
            } else {
                spec.accent.alpha(0.0)
            }))
            .child(
                label(
                    &option.label,
                    10.5,
                    if active { 700.0 } else { 500.0 },
                    if active { p.ink } else { p.muted },
                )
                .group_color(p.ink)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
            );
        if let Some(detail) = &option.detail {
            item = item.child(
                mono(detail.clone(), 9.0, 500.0, p.dim)
                    .nowrap()
                    .shrink_by(0.0),
            );
        }
        list = list.child(item);
    }
    let body = if overflows {
        with_scroll_bar_keyed::<S>(
            &format!("{}-menu", spec.key),
            p,
            scroll_state,
            list_key,
            format!("{} options scroll bar", spec.label),
            list,
        )
        .key(format!("{}-menu-scroll", spec.key))
        .h(max_rows as f32 * DROPDOWN_ROW_H)
    } else {
        list
    };
    col()
        .key(format!("{}-menu", spec.key))
        .role("listbox")
        .label(spec.label.clone())
        .w(spec.width)
        .shrink_by(0.0)
        .padding(DROPDOWN_PAD)
        .radius(HARDWARE_RADIUS)
        .fill(p.surface_menu)
        .border(1.0, p.control_hover_line)
        .child(body)
}

/// Trigger with its menu stacked underneath while open, for inline settings and the gallery.
pub fn select_control<S: 'static, FT, FS>(
    p: &Palette,
    spec: &SelectSpec,
    scroll_state: &ScrollBarState,
    on_toggle: FT,
    on_select: FS,
) -> El
where
    FT: Fn(&mut S) + 'static,
    FS: Fn(&mut S, usize) + Clone + 'static,
{
    let control = col()
        .w(spec.width)
        .shrink_by(0.0)
        .gap(2.0)
        .child(select_trigger(p, spec, on_toggle));
    if spec.open {
        control.child(select_menu(p, spec, scroll_state, on_select))
    } else {
        control
    }
}

// ── Toggle switch ───────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct ToggleSwitchSpec {
    pub key: String,
    /// Accessible name of the setting.
    pub label: String,
    pub on: bool,
    pub on_label: String,
    pub off_label: String,
    pub disabled: bool,
    /// `None` uses `p.status_ok`.
    pub accent: Option<Color>,
}

/// [`toggle_switch`] under the name used by settings pages.
pub use self::toggle_switch as setting_toggle;

fn led_dot(color: Color) -> El {
    el().size(4.0, 4.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(color)
}

/// Flat hardware ON/OFF switch with an LED dot while on.
pub fn toggle_switch<S: 'static, F>(p: &Palette, spec: ToggleSwitchSpec, on_toggle: F) -> El
where
    F: Fn(&mut S) + 'static,
{
    let accent = spec.accent.unwrap_or(p.status_ok);
    let ink = if spec.on { accent } else { p.dim };
    let caption = if spec.on {
        spec.on_label
    } else {
        spec.off_label
    };
    let mut face = row()
        .key(spec.key)
        .role("switch")
        .label(spec.label)
        .checked(spec.on)
        .h(SWITCH_H)
        .min_h(SWITCH_H)
        .min_w(46.0)
        .shrink_by(0.0)
        .center()
        .gap(4.0)
        .px(8.0)
        .radius(HARDWARE_RADIUS)
        .fill(if spec.on { accent.alpha(0.16) } else { p.well })
        .border(1.0, if spec.on { accent } else { p.line });
    if spec.on {
        face = face.child(led_dot(accent));
    }
    face = face.child(mono(caption, 9.5, 700.0, ink).nowrap().shrink_by(0.0));
    if spec.disabled {
        return face.focusable(false).disabled(true).opacity(0.4);
    }
    face.focusable(true)
        .press_on_return()
        .hover_fill(if spec.on {
            accent.alpha(0.24)
        } else {
            p.control_hover
        })
        .hover_border(if spec.on {
            accent
        } else {
            p.control_hover_line
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut S| on_toggle(state))
}

// ── Rows, cards and segmented control ───────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct SettingRowSpec {
    pub key: String,
    pub label: String,
    pub description: Option<String>,
    /// Draws a hairline above the row; leave off for the first row in a card.
    pub divider: bool,
}

/// Label and optional description on the left, `control` on the right.
pub fn setting_row(p: &Palette, spec: SettingRowSpec, control: El) -> El {
    // Top-aligned, so the label stays put when a dropdown opens in the control slot. The shared
    // minimum height keeps a one-line label centred on the closed control.
    let mut info = col()
        .grow(1.0)
        .min_w(0.0)
        .min_h(SELECT_H)
        .justify_center()
        .gap(1.0)
        .child(label(&spec.label, 11.0, 700.0, p.ink));
    if let Some(description) = &spec.description {
        info = info.child(label(description, 10.0, 400.0, p.dim));
    }
    let body = row()
        .w_full()
        .items_start()
        .gap(10.0)
        .py(5.0)
        .child(info)
        .child(
            row()
                .shrink_by(0.0)
                .min_h(SELECT_H)
                .items_center()
                .gap(5.0)
                .child(control),
        );
    let mut setting = col().key(spec.key).w_full().shrink_by(0.0);
    if spec.divider {
        setting = setting.child(divider(p));
    }
    setting.child(body)
}

/// Flat titled card. Append rows with `.child(...)`.
pub fn settings_card(p: &Palette, key: impl Into<String>, title: &str, trailing: Option<El>) -> El {
    let mut header = row().w_full().items_center().gap(8.0).child(
        label(&title.to_uppercase(), 10.0, 700.0, p.muted)
            .truncate()
            .grow(1.0)
            .min_w(0.0),
    );
    if let Some(trailing) = trailing {
        header = header.child(row().shrink_by(0.0).items_center().child(trailing));
    }
    col()
        .key(key)
        .w_full()
        .shrink_by(0.0)
        .padding(10.0)
        .gap(7.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel)
        .border(1.0, p.line)
        .child(header)
}

/// Recessed group of mutually exclusive choices with a raised active segment.
pub fn segmented_control<S: 'static, F>(
    p: &Palette,
    key: impl Into<String>,
    options: &[&str],
    active: usize,
    on_select: F,
) -> El
where
    F: Fn(&mut S, usize) + Clone + 'static,
{
    let key = key.into();
    let mut group = row()
        .key(key.clone())
        .role("radiogroup")
        .shrink_by(0.0)
        .items_center()
        .gap(2.0)
        .padding(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line);
    for (index, caption) in options.iter().copied().enumerate() {
        let lit = index == active;
        let select = on_select.clone();
        group = group.child(
            el().key(format!("{key}-segment-{index}"))
                .role("radio")
                .label(caption)
                .checked(lit)
                .focusable(true)
                .press_on_return()
                .h(20.0)
                .min_h(20.0)
                .shrink_by(0.0)
                .center()
                .px(8.0)
                .radius(HARDWARE_RADIUS)
                .fill(if lit {
                    p.control_hover
                } else {
                    p.control_hover.alpha(0.0)
                })
                .hover_fill(if lit { p.control_hover } else { p.panel_hi })
                .hover_group()
                .cursor(Cursor::Pointer)
                .on_press(move |state: &mut S| select(state, index))
                .child(
                    label(caption, 10.0, 600.0, if lit { p.ink } else { p.dim })
                        .group_color(if lit { p.ink } else { p.muted })
                        .nowrap(),
                ),
        );
    }
    group
}

// ── Keybind capture ─────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct KeybindCaptureSpec {
    pub key: String,
    pub action_label: String,
    pub description: Option<String>,
    pub chord: String,
    /// Waiting for the next key press. The app reads the key.
    pub armed: bool,
    /// Differs from the default, so `RESET` is available.
    pub modified: bool,
    /// The other action bound to the same chord.
    pub conflict_action: Option<String>,
}

/// Compact text button with its own accessible label.
fn small_button<S: 'static, F>(
    key: String,
    caption: &'static str,
    accessible: String,
    colors: TextButtonColors,
    disabled: bool,
    on_press: F,
) -> El
where
    F: Fn(&mut S) + 'static,
{
    let face = text_button(
        TextButton {
            label: accessible,
            height: Some(SWITCH_H),
            pad_x: 7.0,
            font: 9.5,
            press_on_return: true,
            disabled,
            ..TextButton::new(key, caption)
        },
        colors,
    );
    if disabled {
        face
    } else {
        face.on_press(move |state: &mut S| on_press(state))
    }
}

/// One action and its key chord, with arm, swap-on-conflict and reset controls.
pub fn keybind_capture_row<S: 'static, FA, FS, FR>(
    p: &Palette,
    spec: KeybindCaptureSpec,
    on_arm: FA,
    on_swap: FS,
    on_reset: FR,
) -> El
where
    FA: Fn(&mut S) + 'static,
    FS: Fn(&mut S) + 'static,
    FR: Fn(&mut S) + 'static,
{
    let mut controls = row().shrink_by(0.0).items_center().gap(5.0);

    if let Some(other) = &spec.conflict_action {
        controls = controls
            .child(
                status_badge(format!("CONFLICT: {other}"), p.status_conflict)
                    .key(format!("{}-conflict", spec.key))
                    .role("status")
                    .label(format!("Conflict with {other}")),
            )
            .child(small_button(
                format!("{}-swap", spec.key),
                "SWAP",
                format!("Swap {} with {other}", spec.action_label),
                TextButtonColors::outline(p, p.status_conflict),
                false,
                on_swap,
            ));
    }

    let (chord, fill, border, ink) = if spec.armed {
        (
            "PRESS KEY…".to_owned(),
            p.focus_ring.alpha(0.16),
            p.focus_ring,
            p.ink,
        )
    } else {
        let border = if spec.conflict_action.is_some() {
            p.status_conflict
        } else {
            p.line
        };
        (spec.chord.clone(), p.well, border, p.ink)
    };
    controls = controls.child(
        row()
            .key(format!("{}-chord", spec.key))
            .role("button")
            .label(format!("{} shortcut: {chord}", spec.action_label))
            .checked(spec.armed)
            .focusable(true)
            .press_on_return()
            .h(SWITCH_H)
            .min_h(SWITCH_H)
            .min_w(92.0)
            .shrink_by(0.0)
            .center()
            .px(8.0)
            .radius(HARDWARE_RADIUS)
            .fill(fill)
            .border(1.0, border)
            .hover_border(if spec.armed {
                p.focus_ring
            } else {
                p.control_hover_line
            })
            .cursor(Cursor::Pointer)
            .on_press(move |state: &mut S| on_arm(state))
            .child(mono(chord, 10.0, 700.0, ink).nowrap().shrink_by(0.0)),
    );

    // Kept in place while disabled so the chord column stays aligned.
    controls = controls.child(small_button(
        format!("{}-reset", spec.key),
        "RESET",
        format!("Reset {} shortcut", spec.action_label),
        TextButtonColors::solid(p, false, p.ink),
        !spec.modified,
        on_reset,
    ));

    setting_row(
        p,
        SettingRowSpec {
            key: spec.key,
            label: spec.action_label,
            description: spec.description,
            divider: false,
        },
        controls,
    )
}

// ── Slot reorder ────────────────────────────────────────────────────────────

/// The words of one reorderable slot, in the language of the app.
#[derive(Clone, Debug)]
pub struct SlotWords {
    /// How much room the slot takes, such as `UNIT` or `FULL ROW`.
    pub tag: String,
    /// Follows the title in the accessible name of a hidden slot.
    pub hidden: String,
    /// The caption of the visibility button, and its accessible name.
    pub toggle: &'static str,
    pub toggle_label: String,
    pub move_up: String,
    pub move_down: String,
}

#[derive(Clone, Debug)]
pub struct SlotReorderSpec {
    pub key: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub words: SlotWords,
    pub visible: bool,
    pub accent: Color,
    pub can_move_up: bool,
    pub can_move_down: bool,
}

/// Compact chip with a color dot, title and kind tag. Dims when the slot is hidden.
pub fn slot_chip(
    p: &Palette,
    key: impl Into<String>,
    title: &str,
    tag: &str,
    hidden: Option<&str>,
    accent: Color,
) -> El {
    let visible = hidden.is_none();
    let state = hidden.map_or_else(String::new, |hidden| format!(", {hidden}"));
    row()
        .key(key)
        .role("img")
        .label(format!("{title}, {tag}{state}"))
        .h(CONTROL_H_SMALL)
        .min_h(CONTROL_H_SMALL)
        .min_w(0.0)
        .items_center()
        .gap(6.0)
        .px(7.0)
        .radius(HARDWARE_RADIUS)
        .fill(if visible { p.panel_hi } else { p.well })
        .border(1.0, p.line)
        .opacity(if visible { 1.0 } else { 0.45 })
        .child(led_dot(if visible { accent } else { p.dim }))
        .child(
            label(title, 11.0, 500.0, if visible { p.muted } else { p.dim })
                .truncate()
                .min_w(0.0),
        )
        .child(
            mono(tag.to_owned(), 8.5, 700.0, p.dim)
                .nowrap()
                .shrink_by(0.0),
        )
}

/// Square up or down button, disabled at the list bounds.
fn move_button<S: 'static, F>(
    p: &Palette,
    key: String,
    accessible: String,
    glyph: &'static Icon,
    enabled: bool,
    on_press: F,
) -> El
where
    F: Fn(&mut S) + 'static,
{
    let face = el()
        .key(key)
        .role("button")
        .label(accessible)
        .size(SWITCH_H, SWITCH_H)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .child(
            icon(glyph, ICON_SM)
                .color(if enabled { p.muted } else { p.dim })
                .group_color(if enabled { p.ink } else { p.dim }),
        );
    if !enabled {
        return face.focusable(false).disabled(true).opacity(0.4);
    }
    face.focusable(true)
        .press_on_return()
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .hover_group()
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut S| on_press(state))
}

/// One reorderable layout slot with visibility and up/down controls.
pub fn slot_reorder_row<S: 'static, FV, FU, FD>(
    p: &Palette,
    spec: SlotReorderSpec,
    on_toggle_visible: FV,
    on_move_up: FU,
    on_move_down: FD,
) -> El
where
    FV: Fn(&mut S) + 'static,
    FU: Fn(&mut S) + 'static,
    FD: Fn(&mut S) + 'static,
{
    let mut info = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(row().w_full().items_center().child(slot_chip(
            p,
            format!("{}-chip", spec.key),
            &spec.title,
            &spec.words.tag,
            (!spec.visible).then_some(spec.words.hidden.as_str()),
            spec.accent,
        )));
    if let Some(subtitle) = &spec.subtitle {
        info = info.child(label(subtitle, 10.0, 500.0, p.dim));
    }
    row()
        .key(spec.key.clone())
        .w_full()
        .shrink_by(0.0)
        .items_center()
        .gap(5.0)
        .py(3.0)
        .child(info)
        .child(small_button(
            format!("{}-visible", spec.key),
            spec.words.toggle,
            spec.words.toggle_label,
            TextButtonColors::solid(p, false, spec.accent),
            false,
            on_toggle_visible,
        ))
        .child(move_button(
            p,
            format!("{}-up", spec.key),
            spec.words.move_up,
            &MENU_UP,
            spec.can_move_up,
            on_move_up,
        ))
        .child(move_button(
            p,
            format!("{}-down", spec.key),
            spec.words.move_down,
            &MENU_DOWN,
            spec.can_move_down,
            on_move_down,
        ))
}
