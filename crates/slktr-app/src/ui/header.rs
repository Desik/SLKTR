//! Split slim header wings above Deck A and Deck B (34 px tall) plus the top-left hamburger
//! audio/routing & fullscreen popover menu. Leaving a 292 px gap in the center allows the
//! Master module to extend flush to the top edge of the window.

#![forbid(unsafe_code)]

use super::controls::{dropdown_trigger, tiny_button};
use super::icons;
use super::icons::{CLOSE, MENU, RECORD, STOP, WINDOW_MAXIMIZE, WINDOW_MINIMIZE, WINDOW_RESTORE};
use super::learn::LearnControl;
use super::theme::{
    HARDWARE_RADIUS, HEADER_H, ICON_LG, ICON_MD, ICON_SM, ICON_XS, Palette, TYPE_BRAND,
    TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META, label, mono, palette, panel_col,
};
use super::tooltip::TooltipExt;
use crate::overlays::HamburgerPane;
use crate::params::{IsolatorMode, ParamId};
use crate::preset::{ConsoleMode, LayoutMode};
use crate::track_meta::KeyNotation;
use crate::{DropdownId, HeaderPopover, MasterSideMode, State};
use rune::{Color, Cursor, El, Family, Icon, TextStyle, col, el, icon, row, text};
use slktr_core::tooltips::{Locale, TooltipId};

static SLKTR_MARK: Icon = Icon::svg(
    "slktr-mark",
    include_str!("../../../../assets/icons/slktr-dub-stripes-color-black.svg"),
);

/// Fixed height of both split slim header wings (strictly above Deck A and Deck B).
pub(super) const HEADER_WING_H: f32 = HEADER_H;
const HEADER_CONTROL_H: f32 = 22.0;

pub(super) fn header_button(button: El, width: f32) -> El {
    button
        .size(width, HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .padding(0.0)
        .center()
}

pub(super) fn header_selector(
    state: &State,
    p: &Palette,
    id: DropdownId,
    accent: Color,
    width: f32,
) -> El {
    dropdown_trigger(state, p, id, accent, width)
        .h(HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .px(if width < 72.0 { 3.0 } else { 5.0 })
        .gap(3.0)
}

fn version_badge(p: &Palette) -> El {
    el().px(4.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .child(label(env!("CARGO_PKG_VERSION"), TYPE_META, 800.0, p.amber))
}

/// Flat dark hamburger menu button `[ ☰ ]` placed before the layout/mode toggles.
fn hamburger_button(p: &Palette, state: &State) -> El {
    let open = state.hamburger_pane().is_some();
    el().key("header-hamburger")
        .role("button")
        .label("Audio routing and general menu")
        .tooltip(TooltipId::HamburgerMenu)
        .checked(open)
        .focusable(true)
        .size(26.0, HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if open { p.control_hover } else { p.panel_hi })
        .border(1.0, if open { p.muted } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open {
            p.ink.alpha(0.75)
        } else {
            p.control_hover_line
        })
        .cursor(Cursor::Pointer)
        .on_layout(|state: &mut State, rect: [f32; 4]| state.set_hamburger_anchor(rect))
        .on_press(|state: &mut State| {
            state.toggle_hamburger();
        })
        .child(icon(&MENU, ICON_MD).color(p.ink))
}

pub(super) fn keycap(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: Option<&'static Icon>,
    active: bool,
    accent: Color,
    width: f32,
) -> El {
    let color = if active { p.bg } else { p.ink };
    let mut button = row()
        .key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .size(width, 22.)
        .shrink_by(0.)
        .center()
        .px(4.)
        .gap(3.)
        .radius(HARDWARE_RADIUS)
        .cursor(Cursor::Pointer)
        .fill(if active { accent } else { p.panel_hi })
        .border(1., if active { accent } else { p.line })
        .hover_border(accent);
    if let Some(g) = glyph {
        let size = if std::ptr::eq(g, &RECORD) || std::ptr::eq(g, &STOP) {
            ICON_SM
        } else {
            ICON_LG
        };
        button = button.child(icon(g, size).color(color));
    }
    if glyph.is_none() || width > 30. {
        button = button.child(label(caption, 9., 750., color));
    }
    button
}

/// Consistent hardware toggle keycap for layout, mode, and workspace controls.
/// Active keys render a bright solid `accent` fill with dark `p.bg` text/icon;
/// inactive keys stay recessed on `p.panel` with `p.muted` text and the glyph
/// tinted in `accent` so each control's identity remains legible when OFF.
fn accent_keycap(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: Option<&'static Icon>,
    active: bool,
    accent: Color,
    width: f32,
) -> El {
    let text_color = if active { p.bg } else { p.muted };
    let icon_color = if active { p.bg } else { accent };
    let mut button = row()
        .key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .size(width, HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .shrink_by(0.0)
        .center()
        .px(4.0)
        .gap(3.0)
        .radius(HARDWARE_RADIUS)
        .cursor(Cursor::Pointer)
        .fill(if active { accent } else { p.panel })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.panel_hi })
        .hover_border(if active { accent } else { accent.alpha(0.75) });
    if let Some(g) = glyph {
        button = button.child(icon(g, ICON_LG).color(icon_color));
    }
    if glyph.is_none() || width > 30.0 {
        button = button.child(label(caption, 9.0, 750.0, text_color));
    }
    button
}

/// Shared hardware toggle for the top-right workspace row (`LIBRARY`, `CONSOLE`, `MIC`, `SAMPLER`).
/// Every toggle uses the same `22 px` box, radius, padding and layout: inactive sits in a dark
/// `p.well` recess with a full-perimeter `1 px` accent border plus accent icon and label; active
/// fills solid `accent` with dark `p.bg` icon and label for high contrast.
fn workspace_toggle(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    glyph: &'static Icon,
    active: bool,
    accent: Color,
    width: f32,
) -> El {
    let ink = if active { p.bg } else { accent };
    let mut button = row()
        .key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .size(width, HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .shrink_by(0.0)
        .center()
        .px(4.0)
        .gap(3.0)
        .radius(HARDWARE_RADIUS)
        .cursor(Cursor::Pointer)
        .fill(if active { accent } else { p.well })
        .border(1.0, if active { accent } else { accent.alpha(0.62) })
        .hover_fill(if active { accent } else { p.panel_hi })
        .hover_border(accent);
    button = button.child(icon(glyph, ICON_LG).color(ink));
    if width > 30.0 {
        button = button.child(label(caption, 9.0, 750.0, ink));
    }
    button
}

fn auto_split_control(state: &State, p: &Palette) -> El {
    let open = state.is_header_popover_open(HeaderPopover::Auto);
    let auto = keycap(
        p,
        "header-auto",
        "AUTO",
        None,
        state.autodj.config.auto_enabled,
        p.green,
        40.,
    )
    .tooltip(TooltipId::AutoDjToggle)
    .on_press(State::toggle_auto_dj);
    let trigger = el()
        .key("auto-settings-trigger")
        .role("button")
        .label("AutoDJ settings")
        .tooltip(TooltipId::AutoDjSettings)
        .checked(open)
        .focusable(true)
        .size(18.0, HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if open { p.control_hover } else { p.panel_hi })
        .border(1.0, if open { p.green } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { p.green } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.toggle_header_popover(HeaderPopover::Auto))
        .child(super::controls::down_chevron(
            ICON_XS,
            if open { p.green } else { p.dim },
        ));
    row()
        .key("auto-control")
        .items_center()
        .gap(0.0)
        .h(HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .shrink_by(0.0)
        .on_layout(|state: &mut State, rect: [f32; 4]| state.auto_popover_anchor = rect)
        .child(auto)
        .child(trigger)
}

fn mix_split_control(state: &State, p: &Palette) -> El {
    let config = state.autodj.config;
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let armed = config.mix_armed;
    let lit = if single {
        armed || state.autodj.is_transitioning()
    } else {
        armed
    };
    let open = state.is_header_popover_open(HeaderPopover::Mix);
    let tooltip = if single {
        format!(
            "Mix to next track ({}) · Right-click: cycle style",
            config.style.label()
        )
    } else {
        format!(
            "Mix ({}) · Left-click: toggle · Right-click: cycle style",
            config.style.label()
        )
    };
    let mix = keycap(p, "mix-toggle", "M I X", None, lit, p.amber, 40.)
        .label("MIX")
        .tooltip_with_note(TooltipId::MixToggle, tooltip)
        .on_press(State::mix_button_press)
        .on_secondary_press(
            |state: &mut State, _: rune::PointerPress, _: &mut rune::Tx| state.cycle_mix_style(),
        );
    let trigger = el()
        .key("autodj-trigger")
        .role("button")
        .label("Mix settings")
        .tooltip(TooltipId::MixSettings)
        .checked(open)
        .focusable(true)
        .size(18.0, HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if open { p.control_hover } else { p.panel_hi })
        .border(1.0, if open { p.amber } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { p.amber } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.toggle_header_popover(HeaderPopover::Mix))
        .child(super::controls::down_chevron(
            ICON_XS,
            if open { p.amber } else { p.dim },
        ));
    row()
        .key("mix-control")
        .items_center()
        .gap(0.0)
        .h(HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .shrink_by(0.0)
        .on_layout(|state: &mut State, rect: [f32; 4]| state.mix_popover_anchor = rect)
        .child(mix)
        .child(trigger)
}

fn left_group(p: &Palette, state: &State, c: bool) -> El {
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let sel = state.console_mode() == ConsoleMode::Selector;
    let curve = state.params.get_choice(ParamId::CROSSFADER_CURVE);
    let mut auto_mix = row()
        .items_center()
        .gap(1.5)
        .shrink_by(0.0)
        .child(auto_split_control(state, p))
        .child(mix_split_control(state, p));
    if !c {
        auto_mix = auto_mix.child(
            mono(
                state.autodj.config.style.label().to_owned(),
                8.5,
                700.0,
                if state.autodj.config.mix_armed {
                    p.amber
                } else {
                    p.dim
                },
            )
            .key("mix-style-readout")
            .shrink_by(0.0),
        );
    }
    row()
        .items_center()
        .gap(2.0)
        .shrink_by(0.0)
        .child(
            row()
                .items_center()
                .gap(2.0)
                .shrink_by(0.0)
                .child(brand(p, state))
                .child(hamburger_button(p, state)),
        )
        .child(
            row()
                .items_center()
                .gap(2.0)
                .shrink_by(0.0)
                .child(
                    accent_keycap(
                        p,
                        "layout-single",
                        if c { "1D" } else { "1 DECK" },
                        None,
                        single,
                        p.deck_b,
                        if c { 29. } else { 48. },
                    )
                    .label("Single-deck layout")
                    .tooltip(TooltipId::LayoutSingleDeck)
                    .on_press(|s: &mut State| s.set_layout(LayoutMode::SingleDeck)),
                )
                .child(
                    accent_keycap(
                        p,
                        "layout-dual",
                        if c { "2D" } else { "2 DECK" },
                        None,
                        !single,
                        p.deck_b,
                        if c { 29. } else { 48. },
                    )
                    .label("Dual-deck layout")
                    .tooltip(TooltipId::LayoutDualDeck)
                    .on_press(|s: &mut State| s.set_layout(LayoutMode::DualDeck)),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(2.0)
                .shrink_by(0.0)
                .child(
                    accent_keycap(
                        p,
                        "mode-selector",
                        if c { "SEL" } else { "SELECTOR" },
                        None,
                        sel,
                        p.amber,
                        if c { 34. } else { 60. },
                    )
                    .label("Selector mode")
                    .tooltip(TooltipId::ConsoleSelector)
                    .on_press(|s: &mut State| s.set_console_mode(ConsoleMode::Selector)),
                )
                .child(
                    accent_keycap(
                        p,
                        "mode-dj",
                        if c { "DJ" } else { "DJ MODE" },
                        None,
                        !sel,
                        p.amber,
                        if c { 29. } else { 54. },
                    )
                    .label("DJ mode")
                    .tooltip(TooltipId::ConsoleMaster)
                    .on_press(|s: &mut State| s.set_console_mode(ConsoleMode::Dj)),
                ),
        )
        .children((!single).then(|| {
            let caption = state.crossfader_curve_label(c);
            let width = if c { 42. } else { 46. };
            let (fill, border, hover_fill, hover_border, text_color) = match curve {
                1 => (p.red, p.red, p.red, p.red, p.bg),
                2 => (p.blue, p.blue, p.blue, p.blue, p.bg),
                _ => (p.panel, p.line, p.panel_hi, p.control_hover_line, p.ink),
            };
            row()
                .key("header-crossfader-curve")
                .role("button")
                .label(format!("Crossfader curve: {caption}"))
                .tooltip(TooltipId::MixerCrossfaderCurve)
                .checked(curve != 0)
                .focusable(true)
                .size(width, HEADER_CONTROL_H)
                .min_h(HEADER_CONTROL_H)
                .shrink_by(0.0)
                .center()
                .px(4.0)
                .radius(HARDWARE_RADIUS)
                .cursor(Cursor::Pointer)
                .fill(fill)
                .border(1.0, border)
                .hover_fill(hover_fill)
                .hover_border(hover_border)
                .on_press(State::toggle_crossfader_curve)
                .learn_press(state, ParamId::CROSSFADER_CURVE)
                .child(label(caption, 9.0, 750.0, text_color))
        }))
        .child(auto_mix)
}
fn brand(p: &Palette, state: &State) -> El {
    let badge = match state.available_update() {
        Some((version, url)) => super::update_badge::update_available_pill(p, version, url),
        None => version_badge(p),
    };
    row()
        .gap(2.0)
        .items_center()
        .shrink_by(0.0)
        .child(icon(&SLKTR_MARK, 20.0))
        .child(
            text("SLKTR")
                .font(TextStyle::new(TYPE_BRAND - 2.0, 900.0).family(Family::Named("OpenMono")))
                .color(p.ink),
        )
        .child(badge)
}

/// Subtle hardware pill toggle switch `FX (●   ) ISO` abutting the Master module edge:
/// muted gray `FX` and `ISO` labels flanking a dark recessed capsule track with a round
/// accent-colored sliding thumb dot (left = FX, right = ISO).
fn recessed_side_toggle(p: &Palette, state: &State, deck: usize) -> El {
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let mode = state.master_side_mode(deck);
    let fx_active = mode == MasterSideMode::Fx;
    let next_mode = if fx_active {
        MasterSideMode::Iso
    } else {
        MasterSideMode::Fx
    };

    let fx_lbl = el()
        .key(format!("header-master-deck-{deck}-fx"))
        .role("button")
        .label(format!(
            "Deck {} Master FX bank",
            if deck == 0 { "A" } else { "B" }
        ))
        .checked(fx_active)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.set_master_side_mode(deck, MasterSideMode::Fx))
        .child(label(
            "FX",
            8.5,
            if fx_active { 750.0 } else { 650.0 },
            if fx_active { p.muted } else { p.dim },
        ));

    let iso_lbl = el()
        .key(format!("header-master-deck-{deck}-iso"))
        .role("button")
        .label(format!(
            "Deck {} Master ISO bank",
            if deck == 0 { "A" } else { "B" }
        ))
        .checked(!fx_active)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.set_master_side_mode(deck, MasterSideMode::Iso))
        .child(label(
            "ISO",
            8.5,
            if !fx_active { 750.0 } else { 650.0 },
            if !fx_active { p.muted } else { p.dim },
        ));

    let thumb = el().size(9.0, 9.0).radius(4.5).fill(accent).shrink_by(0.0);

    let mut track = row()
        .key(format!("header-master-deck-{deck}-switch"))
        .role("button")
        .label(format!(
            "Toggle Deck {} Master FX / ISO bank",
            if deck == 0 { "A" } else { "B" }
        ))
        .focusable(true)
        .size(28.0, 14.0)
        .px(2.0)
        .items_center()
        .shrink_by(0.0)
        .radius(7.0)
        .fill(p.well)
        .border(1.0, p.line)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.set_master_side_mode(deck, next_mode));
    track = if fx_active {
        track.justify_start().child(thumb)
    } else {
        track.justify_end().child(thumb)
    };

    let control = row()
        .key(format!("header-master-deck-{deck}-toggle"))
        .dynamic_tooltip(
            format!("Deck {} side of Master", if deck == 0 { "A" } else { "B" }),
            Some("Show this deck's effect sends or its isolator.".to_owned()),
        )
        .h(22.0)
        .gap(4.0)
        .items_center()
        .shrink_by(0.0)
        .child(fx_lbl)
        .child(track)
        .child(iso_lbl);

    if state.settings.layout == LayoutMode::SingleDeck && deck != state.visible_single_deck {
        control.opacity(0.45)
    } else {
        control
    }
}

/// Three 22 px buttons with 2 px between them.
const WINDOW_CONTROLS_W: f32 = 70.0;

pub(super) fn window_controls(p: &Palette, maximized: bool, fullscreen: bool) -> El {
    let button = |glyph: &'static Icon, caption: &'static str, tip: TooltipId| {
        header_button(
            el().key(glyph.name)
                .role("button")
                .label(caption)
                .tooltip(tip)
                .focusable(true)
                .cursor(Cursor::Pointer)
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.line)
                .hover_fill(p.control_hover)
                .hover_border(p.control_hover_line)
                .child(icon(glyph, ICON_MD).color(p.ink)),
            22.0,
        )
    };
    let zoom = if maximized || fullscreen {
        button(&WINDOW_RESTORE, "Restore", TooltipId::WindowMaximize)
    } else {
        button(&WINDOW_MAXIMIZE, "Maximize", TooltipId::WindowMaximize)
    };
    row()
        .gap(2.0)
        .shrink_by(0.0)
        .child(
            button(&WINDOW_MINIMIZE, "Minimize", TooltipId::WindowMinimize)
                .on_press(|_: &mut State, tx: &mut rune::Tx| tx.minimize()),
        )
        .child(zoom.on_press(move |_: &mut State, tx: &mut rune::Tx| {
            if fullscreen {
                tx.set_full_screen(false);
            } else {
                tx.toggle_maximized();
            }
        }))
        .child(
            button(&CLOSE, "Close", TooltipId::WindowClose)
                .hover_fill(p.red.alpha(0.4))
                .hover_border(p.red)
                .on_press(|state: &mut State, tx: &mut rune::Tx| {
                    // Rune's programmatic close bypasses the user close hook.
                    if matches!(
                        crate::on_close_request(state, tx),
                        rune::CloseResponse::Close
                    ) {
                        tx.close_window();
                    }
                }),
        )
}

/// Workspace toggles, presets, skin and MIDI. The window buttons are not part of it, so it is
/// what gives way if the wing is ever too narrow.
fn right_group(state: &State, p: &Palette, c: bool) -> El {
    let short = state.window_size()[1] < super::INLINE_SAMPLER_HEIGHT;
    let sampler = if short {
        state.sampler_drawer
    } else {
        state.sampler_visible()
    };
    let workspace_key = |id, name, glyph, active, accent, w| {
        workspace_toggle(p, id, name, glyph, active, accent, if c { 26.0 } else { w })
    };
    let workspace = row()
        .items_center()
        .gap(2.0)
        .shrink_by(0.0)
        .child(
            workspace_key(
                "dj-library-toggle",
                "LIBRARY",
                &icons::LIBRARY,
                state.library_visible,
                p.deck_b,
                72.,
            )
            .dynamic_tooltip(
                "Show library (Tab)",
                Some("Open or close the track library.".to_owned()),
            )
            .on_press(State::toggle_dj_library),
        )
        .child(
            workspace_key(
                "console-toggle",
                "CONSOLE",
                &icons::CONSOLE,
                state.fx_visible,
                p.amber,
                78.,
            )
            .dynamic_tooltip(
                "Show console (F1)",
                Some("Open or close the console and effects rack.".to_owned()),
            )
            .on_press(State::toggle_fx_console),
        )
        .child(
            workspace_key(
                "mic-toggle",
                "MIC",
                &icons::MIC,
                state.mic_visible || state.params.get_bool(ParamId::MIC_ENABLED),
                p.violet,
                52.,
            )
            .dynamic_tooltip(
                "Show microphone",
                Some("Open or close the microphone controls.".to_owned()),
            )
            .on_press(State::toggle_mic_panel),
        )
        .child(
            workspace_key(
                "sampler-toggle",
                "SAMPLER",
                &icons::SAMPLER,
                sampler,
                p.amber,
                74.,
            )
            .tooltip(TooltipId::SamplerToggle)
            .on_press(State::toggle_sampler_panel),
        );
    let preset = super::presets::preset_strip(state, c);
    let skin = header_selector(state, p, DropdownId::Skin, p.violet, 56.);
    let midi = keycap(
        p,
        "midi-learn",
        "MIDI",
        c.then_some(&icons::MIDI),
        state.learn.active(),
        p.learn,
        if c { 26. } else { 36. },
    )
    .tooltip(TooltipId::MidiLearn)
    .on_press(State::toggle_midi_learn);
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let mut end = row().items_center().shrink_by(0.).gap(8.).child(skin);
    if single {
        // Together with the window buttons, as wide as the master column below.
        end = end
            .w(super::single_master_width(state.window_size()[0]) - 3. - WINDOW_CONTROLS_W - 2.)
            .justify_between()
            .gap(2.);
    }
    row()
        .items_center()
        .justify_end()
        .min_w(0.)
        .h_full()
        .clip_x()
        .gap(8.)
        .child(workspace)
        .child(
            row()
                .items_center()
                .shrink_by(0.)
                .gap(if single { 6. } else { 2. })
                .child(preset)
                .child(end.child(midi)),
        )
}
fn wing(p: &Palette, key: &'static str, content: El) -> El {
    panel_col(p)
        .key(key)
        .w_full()
        .window_drag()
        .h(HEADER_WING_H)
        .min_h(HEADER_WING_H)
        .shrink_by(0.)
        .px(3.)
        .py(0.)
        .justify_center()
        .child(content)
}
fn line(gap: f32) -> El {
    row().w_full().h_full().items_center().gap(gap)
}
pub(crate) fn left_header_wing(state: &State, c: bool) -> El {
    let p = palette(state.settings.theme);
    wing(
        p,
        "header-left-wing",
        line(2.0)
            .child(left_group(p, state, c))
            .child(el().grow(1.))
            .child(recessed_side_toggle(p, state, 0)),
    )
}
pub(crate) fn right_header_wing(state: &State, c: bool, controls: El) -> El {
    let p = palette(state.settings.theme);
    wing(
        p,
        "header-right-wing",
        line(8.0)
            .child(recessed_side_toggle(p, state, 1))
            .child(right_group(state, p, c).grow(1.))
            .child(controls.ml(-2.)),
    )
}
pub(crate) fn single_deck_header_wing(state: &State, c: bool, controls: El) -> El {
    let p = palette(state.settings.theme);
    wing(
        p,
        "header-single-wing",
        line(8.0)
            .child(left_group(p, state, c))
            .child(el().grow(1.))
            .child(recessed_side_toggle(p, state, state.visible_single_deck))
            // Never `.grow(0.)`: growing sets a zero width to start from, which hides the group.
            .child(right_group(state, p, c))
            .child(controls.ml(-6.)),
    )
}
/// Popover card width matching the `AUTO` / `MIX` popovers (`336 px`) so device names have
/// breathing room and every hamburger section shares the same flush-left / flush-right grid.
const MENU_W: f32 = 336.0;
/// Fixed routing label column and dropdown width: `124 + 12 gap + 176 = 312` content width.
const MENU_ROUTING_LABEL_W: f32 = 124.0;
const MENU_ROUTING_DROPDOWN_W: f32 = 176.0;

fn menu_badge(tag: &str, color: Color) -> El {
    el().px(5.0)
        .py(1.0)
        .radius(HARDWARE_RADIUS)
        .fill(color.alpha(0.16))
        .border(1.0, color.alpha(0.6))
        .shrink_by(0.0)
        .child(label(tag, 8.0, 800.0, color))
}

fn menu_routing_row(
    state: &State,
    p: &Palette,
    caption: &'static str,
    id: DropdownId,
    accent: Color,
) -> El {
    row()
        .w_full()
        .px(0.0)
        .items_center()
        .justify_between()
        .child(
            label(caption, TYPE_META, 800.0, p.muted)
                .w(MENU_ROUTING_LABEL_W)
                .shrink_by(0.0),
        )
        .child(super::controls::popover_dropdown_trigger(
            state,
            p,
            id,
            accent,
            MENU_ROUTING_DROPDOWN_W,
        ))
}

fn menu_action_row<F>(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    badge: Option<(&str, Color)>,
    on_press: F,
) -> El
where
    F: Fn(&mut State, &mut rune::Tx) + 'static,
{
    let mut r = row()
        .key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .w_full()
        .h(26.0)
        .min_h(26.0)
        .px(0.0)
        .gap(6.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .on_press(on_press)
        .child(
            label(caption, TYPE_BUTTON, 700.0, p.ink)
                .grow(1.0)
                .min_w(0.0),
        );
    if let Some((tag, color)) = badge {
        r = r.child(menu_badge(tag, color));
    }
    r
}

fn reset_library_confirm_row(p: &Palette) -> El {
    row()
        .key("hamburger-reset-library-confirm-row")
        .w_full()
        .h(26.0)
        .min_h(26.0)
        .px(0.0)
        .gap(6.0)
        .items_center()
        .child(
            label("RESET ALL LIBRARY DATA?", TYPE_META, 800.0, p.red)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            tiny_button(
                p,
                "hamburger-reset-library-confirm",
                "CONFIRM",
                true,
                p.red,
                |state| {
                    state.reset_library();
                    state.close_hamburger();
                },
            )
            .px(6.0)
            .tooltip(TooltipId::ResetLibrary),
        )
        .child(
            tiny_button(
                p,
                "hamburger-reset-library-cancel",
                "CANCEL",
                false,
                p.muted,
                |state| {
                    state.arm_library_reset(false);
                },
            )
            .px(5.0)
            .dynamic_tooltip("Keep the library", None),
        )
}

/// `LANGUAGE  EN | ES`, for the General section of the main menu.
fn language_row(state: &State, p: &Palette) -> El {
    let current = state.settings.locale;
    let pills = [Locale::En, Locale::Es].map(|locale| {
        let active = locale == current;
        let (key, name, caption) = match locale {
            Locale::En => ("hamburger-language-en", "English", "EN"),
            Locale::Es => ("hamburger-language-es", "Spanish", "ES"),
        };
        row()
            .key(key)
            .role("button")
            .label(name)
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
            .on_press(move |state: &mut State| state.set_locale(locale))
            .child(label(
                caption,
                TYPE_META,
                800.0,
                if active { p.ink } else { p.muted },
            ))
            .tooltip(TooltipId::LanguageSelector)
    });
    row()
        .key("hamburger-language-row")
        .w_full()
        .h(26.0)
        .min_h(26.0)
        .gap(4.0)
        .items_center()
        .child(
            label("LANGUAGE", TYPE_BUTTON_SMALL, 700.0, p.ink)
                .grow(1.0)
                .min_w(0.0),
        )
        .children(pills)
}

/// `ISOLATOR  SYSTEM | CLUB | STANDARD`, for the General section of the main menu.
fn isolator_row(state: &State, p: &Palette) -> El {
    let pills = [
        (
            IsolatorMode::SoundSystem,
            "SYSTEM",
            "hamburger-isolator-system",
        ),
        (IsolatorMode::Club, "CLUB", "hamburger-isolator-club"),
        (
            IsolatorMode::Standard,
            "STANDARD",
            "hamburger-isolator-standard",
        ),
    ]
    .map(|(mode, caption, key)| {
        super::controls::popover_segmented_button(
            p,
            key,
            caption,
            state.settings.isolator_mode == mode,
            p.green,
            move |state: &mut State| state.set_isolator_mode(mode),
        )
        .label(mode.label())
        .tooltip(TooltipId::IsolatorMode)
    });
    row()
        .key("hamburger-isolator-row")
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            label("ISOLATOR", TYPE_BUTTON_SMALL, 700.0, p.ink)
                .grow(1.0)
                .min_w(0.0),
        )
        .children(pills)
}

/// `KEYS  STANDARD | CAMELOT | OPEN KEY`, for the General section of the main menu.
fn keys_row(state: &State, p: &Palette) -> El {
    let pills = [
        (KeyNotation::Standard, "hamburger-keys-standard"),
        (KeyNotation::Camelot, "hamburger-keys-camelot"),
        (KeyNotation::OpenKey, "hamburger-keys-open"),
    ]
    .map(|(notation, key)| {
        super::controls::popover_segmented_button(
            p,
            key,
            notation.label(),
            state.settings.key_notation == notation,
            p.violet,
            move |state: &mut State| state.set_key_notation(notation),
        )
        .label(format!("Key notation: {}", notation.label()))
        .tooltip(TooltipId::KeyNotation)
    });
    row()
        .key("hamburger-keys-row")
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            label("KEYS", TYPE_BUTTON_SMALL, 700.0, p.ink)
                .grow(1.0)
                .min_w(0.0),
        )
        .children(pills)
}

/// Compact one-row waveform color mode (`MONO` / `3-BAND`) and drawing style (`CONT` / `BARS`)
/// selector inside the hamburger menu's GENERAL section.
fn waveform_row(state: &State, p: &Palette) -> El {
    use slktr_ui::waveform::{WaveformMode, WaveformStyle};
    let mode_pills = [
        (WaveformMode::Mono, "MONO", "hamburger-wave-mode-mono"),
        (
            WaveformMode::Freq3Band,
            "3-BAND",
            "hamburger-wave-mode-3band",
        ),
    ]
    .into_iter()
    .map(|(mode, caption, key)| {
        super::controls::popover_segmented_button(
            p,
            key,
            caption,
            state.waveform_mode == mode,
            p.green,
            move |state: &mut State| state.set_waveform_mode(mode),
        )
        .tooltip(TooltipId::WaveformMode)
    });
    let style_pills = [
        (
            WaveformStyle::Continuous,
            "CONT",
            "hamburger-wave-style-cont",
        ),
        (WaveformStyle::Bars, "BARS", "hamburger-wave-style-bars"),
    ]
    .into_iter()
    .map(|(style, caption, key)| {
        super::controls::popover_segmented_button(
            p,
            key,
            caption,
            state.waveform_style == style,
            p.amber,
            move |state: &mut State| state.set_waveform_style(style),
        )
        .tooltip(TooltipId::WaveformStyle)
    });
    row()
        .key("hamburger-waveform-row")
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            label("WAVEFORM", TYPE_BUTTON_SMALL, 700.0, p.ink)
                .grow(1.0)
                .min_w(0.0),
        )
        .children(mode_pills)
        .child(el().w(1.0).h(14.0).shrink_by(0.0).fill(p.line))
        .children(style_pills)
}

/// Compact one-row waveform color preset selector (`RGB` / `RBX` / `DUB` / `COOL` / `IR`)
/// inside the hamburger menu's GENERAL section.
fn waveform_colors_row(state: &State, p: &Palette) -> El {
    use crate::preset::WaveformColorPresetId as Preset;
    let pills = [
        (Preset::RgbClassic, "RGB", "hamburger-wave-color-rgb"),
        (Preset::Rekordbox3Band, "RBX", "hamburger-wave-color-rbx"),
        (Preset::DubSoundSystem, "DUB", "hamburger-wave-color-dub"),
        (Preset::CoolSpectrum, "COOL", "hamburger-wave-color-cool"),
        (Preset::InfraredPop, "IR", "hamburger-wave-color-ir"),
    ]
    .into_iter()
    .map(|(preset, caption, key)| {
        super::controls::popover_segmented_button(
            p,
            key,
            caption,
            state.settings.waveform_color_preset == preset,
            p.violet,
            move |state: &mut State| state.set_waveform_color_preset(preset),
        )
        .tooltip(TooltipId::WaveformColorPreset)
    });
    row()
        .key("hamburger-wave-colors-row")
        .w_full()
        .items_center()
        .gap(4.0)
        .child(
            label("WAVE COLORS", TYPE_BUTTON_SMALL, 700.0, p.ink)
                .grow(1.0)
                .min_w(0.0),
        )
        .children(pills)
}

/// Hamburger audio/routing & general settings popover anchored beneath `[ ☰ ]`.
pub(crate) fn hamburger_menu_overlay(state: &State, is_full_screen: bool) -> Option<El> {
    let pane = state.hamburger_pane()?;
    let p = palette(state.settings.theme);
    let anchor = state.hamburger_anchor();
    let [window_w, window_h] = state.window_size();
    let menu_x = if anchor[2] > 0.0 {
        anchor[0].clamp(6.0, (window_w - MENU_W - 6.0).max(6.0))
    } else {
        118.0
    };
    let menu_y = if anchor[3] > 0.0 {
        anchor[1] + anchor[3] + 4.0
    } else {
        HEADER_WING_H + 4.0
    };

    let fs_badge = if is_full_screen {
        ("ON", p.amber)
    } else {
        ("OFF", p.dim)
    };
    let engine_summary = if state.output_status.is_empty() {
        "RUNNING"
    } else {
        "LIVE"
    };

    let dvs = state.settings.dvs_enabled;

    let audio_section = col()
        .w_full()
        .gap(6.0)
        .child(super::controls::popover_section_header(p, "AUDIO OUTPUTS"))
        .child(menu_routing_row(
            state,
            p,
            "MAIN / MASTER OUT",
            DropdownId::Output,
            p.green,
        ))
        .child(menu_routing_row(
            state,
            p,
            "PHONES OUT",
            DropdownId::PhonesOutput,
            p.amber,
        ))
        .child(menu_routing_row(
            state,
            p,
            "MIC INPUT",
            DropdownId::MicInput,
            p.violet,
        ));

    // Tighter rows on a short window, so the whole menu shows without scrolling.
    let row_gap = if window_h < 760.0 { 4.0 } else { 6.0 };
    let general_section = col()
        .w_full()
        .gap(row_gap)
        .child(super::controls::popover_section_header(p, "GENERAL"))
        .child(super::autodj_popover::curve_controls(state))
        .child(isolator_row(state, p))
        .child(keys_row(state, p))
        .child(super::tooltip::tooltip_mode_row(state, p))
        .child(language_row(state, p))
        .child(waveform_row(state, p))
        .child(waveform_colors_row(state, p))
        .child(
            menu_action_row(
                p,
                "hamburger-toggle-fullscreen",
                "TOGGLE FULLSCREEN (F11)",
                Some(fs_badge),
                |state, tx| {
                    tx.toggle_full_screen();
                    state.close_hamburger();
                },
            )
            .tooltip(TooltipId::FullscreenToggle),
        )
        .child(
            menu_action_row(
                p,
                "hamburger-audio-settings",
                "AUDIO I/O & CHANNEL MATRIX",
                Some((engine_summary, p.green)),
                |state, tx| {
                    // Otherwise the closing menu fades out on top of the window it opened.
                    tx.instant();
                    state.open_audio_settings_modal();
                },
            )
            .tooltip(TooltipId::AudioMatrix),
        )
        .child(
            menu_action_row(
                p,
                "hamburger-dvs-enabled",
                "ENABLE DVS",
                Some(if dvs { ("ON", p.amber) } else { ("OFF", p.dim) }),
                |state, _| state.set_dvs_enabled(!state.settings.dvs_enabled),
            )
            .checked(dvs)
            .tooltip(TooltipId::DvsEnableToggle),
        )
        .child(if dvs {
            menu_action_row(
                p,
                "hamburger-dvs-calibration",
                "DVS SCOPE & CALIBRATION",
                Some(("DVS", p.amber)),
                |state, tx| {
                    tx.instant();
                    state.open_dvs_calibration_modal(0);
                },
            )
            .tooltip(TooltipId::DvsScopeOpen)
        } else {
            menu_action_row(
                p,
                "hamburger-dvs-calibration",
                "DVS SCOPE & CALIBRATION",
                Some(("DVS", p.dim)),
                |_, _| {},
            )
            .disabled(true)
            .opacity(0.42)
            .tooltip_with_note(TooltipId::DvsScopeOpen, "Turn on ENABLE DVS first.")
        })
        .child(
            menu_action_row(
                p,
                "hamburger-rescan-devices",
                "RESCAN DEVICES",
                Some(("SCAN", p.muted)),
                |state, _| {
                    state.refresh_output_devices();
                    state.rescan_midi();
                },
            )
            .tooltip(TooltipId::AudioSettingsRefresh),
        )
        .child(super::update_badge::general_menu_update_section(
            p,
            state.settings.check_for_updates,
            state.update.checking,
            state.update.latest_version.as_deref(),
            state.update.update_available,
        ))
        .child(
            menu_action_row(
                p,
                "hamburger-help-manual",
                "HELP / MANUAL",
                None,
                |state, _| {
                    state.open_manual();
                    state.close_hamburger();
                },
            )
            .tooltip(TooltipId::HelpManual)
            .child(
                el().px(5.0)
                    .py(1.0)
                    .shrink_by(0.0)
                    .radius(HARDWARE_RADIUS)
                    .fill(p.panel_hi)
                    .border(1.0, p.line)
                    .child(label("OPEN", 8.0, 800.0, p.muted)),
            ),
        );

    let library_section = col()
        .w_full()
        .gap(6.0)
        .child(super::controls::popover_section_header(p, "LIBRARY"))
        .child(if pane == HamburgerPane::ResetArmed {
            reset_library_confirm_row(p)
        } else {
            menu_action_row(
                p,
                "hamburger-reset-library",
                "RESET LIBRARY",
                Some(("CLEAR ALL", p.red)),
                |state, _| {
                    state.arm_library_reset(true);
                },
            )
            .tooltip(TooltipId::ResetLibrary)
        });

    // If the window is still too short, the card scrolls instead of running past the bottom.
    let max_h = (window_h - menu_y - 6.0).max(0.0);
    let card = super::controls::popover_shell("hamburger-menu-popover", p, MENU_W)
        .max_h(max_h)
        .shrink_by(0.0)
        .scroll(rune::ScrollSpec::default())
        .child(audio_section)
        .child(super::controls::popover_divider(p))
        .child(general_section)
        .child(super::controls::popover_divider(p))
        .child(library_section);

    let scrim = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::TRANSPARENT)
        .on_background_press(|state: &mut State| state.close_hamburger());

    Some(
        el().key("hamburger-menu-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .child(scrim)
            .child(card.absolute(menu_x, menu_y)),
    )
}
