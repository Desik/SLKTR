//! Split slim header wings above Deck A and Deck B (34 px tall). Leaving a 292 px gap in the
//! center allows the Master module to extend flush to the top edge of the window.

#![forbid(unsafe_code)]

use super::controls::dropdown_trigger;
use super::icons;
use super::icons::{CLOSE, WINDOW_MAXIMIZE, WINDOW_MINIMIZE, WINDOW_RESTORE};
use super::learn::{KeyModeControl, LearnControl};
use super::theme::{
    HARDWARE_RADIUS, HEADER_H, ICON_MD, Palette, TYPE_BRAND, label, mono, panel_col,
};
use super::tooltip::{TooltipExt, tr};
use crate::midi::mapping::MidiAction;
use crate::params::ParamId;
use crate::preset::{ConsoleMode, LayoutMode};
use crate::{DropdownId, HeaderPopover, MasterSideMode, State};
use rune::{Color, Cursor, El, Family, Icon, TextStyle, el, icon, row, text};
use slktr_core::actions::ActionId;
use slktr_core::i18n::TextKey;
use slktr_core::tooltips::Locale;
use slktr_core::tooltips::TooltipId;
use slktr_ui::badge::{Badge, badge};
pub(super) use slktr_ui::button::keycap;
use slktr_ui::button::{accent_keycap, popover_trigger_face, workspace_toggle};

static SLKTR_MARK: Icon = Icon::svg(
    "slktr-mark",
    include_str!("../../../../assets/icons/slktr-dub-stripes-color-black.svg"),
);

impl State {
    /// Whether the sampler is on screen. A short window shows it as a drawer that opens and closes
    /// without changing the saved choice. The header and the Layout tab both read this.
    pub(crate) fn sampler_shown(&self) -> bool {
        if self.window_size()[1] < super::INLINE_SAMPLER_HEIGHT {
            self.sampler_drawer
        } else {
            self.sampler_visible()
        }
    }
}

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
    badge(
        p,
        Badge {
            pad_x: 4.0,
            pad_y: 2.0,
            shrink: false,
            ..Badge::outline(env!("CARGO_PKG_VERSION"), p.amber)
        },
    )
}

/// Opens and closes Settings.
fn settings_button(p: &Palette, state: &State) -> El {
    let locale = state.settings.locale;
    let open = state.settings_open();
    row()
        .key("header-settings-btn")
        .role("button")
        .label(TextKey::HeaderSettings.text(locale))
        .tooltip(TooltipId::HamburgerMenu)
        .checked(open)
        .focusable(true)
        .h(HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .w(26.0)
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
        .on_press(State::toggle_settings)
        .key_mode_press(state, ActionId::ToggleSettings)
        .child(icon(&icons::MENU, ICON_MD).color(p.ink))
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
    .on_press(State::toggle_auto_dj)
    .key_mode_press(state, ActionId::ToggleAutoDj);
    let trigger = popover_trigger_face(
        p,
        "auto-settings-trigger",
        TextKey::UiAutoDJSettings.text(state.settings.locale),
        open,
        p.green,
    )
    .tooltip(TooltipId::AutoDjSettings)
    .on_press(|state: &mut State| state.toggle_header_popover(HeaderPopover::Auto));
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
    let style = config.style.label();
    let (tip, help) = if single {
        (
            TooltipId::MixNow,
            tr(
                format!("Style: {style} · Right-click: cycle style"),
                format!("Estilo: {style} · Clic derecho: cambiar estilo"),
            ),
        )
    } else {
        (
            TooltipId::MixToggle,
            tr(
                format!("Style: {style} · Left-click: toggle · Right-click: cycle style"),
                format!(
                    "Estilo: {style} · Clic: activar o desactivar · Clic derecho: cambiar estilo"
                ),
            ),
        )
    };
    let mix = keycap(p, "mix-toggle", "M I X", None, lit, p.amber, 40.)
        .label("MIX")
        .tooltip_with_note(tip, help)
        .on_press(State::mix_button_press)
        .on_secondary_press(
            |state: &mut State, _: rune::PointerPress, _: &mut rune::Tx| state.cycle_mix_style(),
        )
        .key_mode_press(state, ActionId::TriggerMix);
    let trigger = popover_trigger_face(
        p,
        "autodj-trigger",
        TextKey::UiMixSettings.text(state.settings.locale),
        open,
        p.amber,
    )
    .tooltip(TooltipId::MixSettings)
    .on_press(|state: &mut State| state.toggle_header_popover(HeaderPopover::Mix));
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

pub(super) fn curve_button(p: &Palette, caption: &str, choice: usize, active: bool) -> El {
    let accent = match choice {
        1 => p.red,
        2 => p.blue,
        _ => p.green,
    };
    let (fill, border, ink) = if active {
        (accent, accent, p.bg)
    } else {
        (p.well, p.line, p.muted)
    };
    row()
        .center()
        .px(4.0)
        .radius(HARDWARE_RADIUS)
        .cursor(Cursor::Pointer)
        .fill(fill)
        .border(1.0, border)
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(accent)
        .child(label(
            caption,
            10.0,
            if active { 700.0 } else { 500.0 },
            ink,
        ))
}

fn left_group(p: &Palette, state: &State, c: bool) -> El {
    let locale = state.settings.locale;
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
                .gap(8.0)
                .shrink_by(0.0)
                .child(brand(p, state))
                .child(settings_button(p, state)),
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
                        if c {
                            "1"
                        } else {
                            TextKey::Ui1DeckCaps.text(locale)
                        },
                        None,
                        single,
                        p.deck_b,
                        if c { 24. } else { 48. },
                    )
                    .label(TextKey::HeaderSingleDeck.text(locale))
                    .tooltip(TooltipId::LayoutSingleDeck)
                    .on_press(|s: &mut State| s.set_layout(LayoutMode::SingleDeck)),
                )
                .child(
                    accent_keycap(
                        p,
                        "layout-dual",
                        if c {
                            "2"
                        } else {
                            TextKey::Ui2DeckCaps.text(locale)
                        },
                        None,
                        !single,
                        p.deck_b,
                        if c { 24. } else { 48. },
                    )
                    .label(TextKey::HeaderDualDeck.text(locale))
                    .tooltip(TooltipId::LayoutDualDeck)
                    .on_press(|s: &mut State| s.set_layout(LayoutMode::DualDeck)),
                )
                .key_mode_press(state, ActionId::ToggleLayoutMode),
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
                        if c { 32. } else { 60. },
                    )
                    .label(TextKey::HeaderSelectorMode.text(locale))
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
                        if c { 28. } else { 54. },
                    )
                    .label(TextKey::HeaderDjMode.text(locale))
                    .tooltip(TooltipId::ConsoleMaster)
                    .on_press(|s: &mut State| s.set_console_mode(ConsoleMode::Dj)),
                ),
        )
        .children((!single).then(|| {
            let caption = state.crossfader_curve_label(c);
            let width = if c { 42. } else { 46. };
            curve_button(p, caption, curve, true)
                .key("header-crossfader-curve")
                .role("button")
                .label(TextKey::UiCrossfaderCurve.with(locale, &[caption]))
                .tooltip(TooltipId::MixerCrossfaderCurve)
                .checked(curve != 0)
                .focusable(true)
                .size(width, HEADER_CONTROL_H)
                .min_h(HEADER_CONTROL_H)
                .shrink_by(0.0)
                .on_press(State::cycle_crossfader_curve)
                .learn_press(state, ParamId::CROSSFADER_CURVE)
        }))
        .child(auto_mix)
}
fn brand(p: &Palette, state: &State) -> El {
    let badge = match state.available_update() {
        Some((version, url)) => {
            super::update_badge::update_available_pill(state.settings.locale, p, version, url)
        }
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
        .child(badge.ml(6.0))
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
        .label(TextKey::UiDeckMasterFxBank.with(
            state.settings.locale,
            &[(if deck == 0 { "A" } else { "B" })],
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
        .label(TextKey::UiDeckMasterIsoBank.with(
            state.settings.locale,
            &[(if deck == 0 { "A" } else { "B" })],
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
        .label(TextKey::UiToggleDeckMasterFxIsoBank.with(
            state.settings.locale,
            &[(if deck == 0 { "A" } else { "B" })],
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
        .text_tooltip(
            if deck == 0 {
                tr("Deck A side of Master", "Lado del deck A en el máster")
            } else {
                tr("Deck B side of Master", "Lado del deck B en el máster")
            },
            Some(tr(
                "Show this deck's effect sends or its isolator.",
                "Muestra los envíos de efectos de este deck o su aislador.",
            )),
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

pub(super) fn window_controls(
    locale: Locale,
    p: &Palette,
    maximized: bool,
    fullscreen: bool,
) -> El {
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
        button(
            &WINDOW_RESTORE,
            TextKey::AssistedRestore.text(locale),
            TooltipId::WindowMaximize,
        )
    } else {
        button(
            &WINDOW_MAXIMIZE,
            TextKey::UiMaximize.text(locale),
            TooltipId::WindowMaximize,
        )
    };
    row()
        .gap(2.0)
        .shrink_by(0.0)
        .child(
            button(
                &WINDOW_MINIMIZE,
                TextKey::UiMinimize.text(locale),
                TooltipId::WindowMinimize,
            )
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
            button(
                &CLOSE,
                TextKey::UiClose.text(locale),
                TooltipId::WindowClose,
            )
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
                TextKey::UiLibraryCaps.text(state.settings.locale),
                &icons::LIBRARY,
                state.library_visible,
                p.deck_b,
                match state.settings.locale {
                    Locale::En => 72.,
                    Locale::Es => 90.,
                },
            )
            .keyed_tooltip(
                ActionId::ToggleLibrary,
                tr("Show library", "Mostrar la biblioteca"),
                tr(
                    "Open or close the track library.",
                    "Abre o cierra la biblioteca de pistas.",
                ),
            )
            .on_press(State::toggle_dj_library)
            .learn_press(state, MidiAction::CrateToggle)
            .key_mode_press(state, ActionId::ToggleLibrary),
        )
        .child(
            workspace_key(
                "console-toggle",
                TextKey::UiConsoleCaps.text(state.settings.locale),
                &icons::CONSOLE,
                state.fx_visible,
                p.amber,
                78.,
            )
            .keyed_tooltip(
                ActionId::ToggleFxConsole,
                tr("Show console", "Mostrar la consola"),
                tr(
                    "Open or close the console and effects rack.",
                    "Abre o cierra la consola y el rack de efectos.",
                ),
            )
            .on_press(State::toggle_fx_console)
            .key_mode_press(state, ActionId::ToggleFxConsole),
        )
        .child(
            workspace_key(
                "sampler-toggle",
                "SAMPLER",
                &icons::SAMPLER,
                state.sampler_shown(),
                p.amber,
                74.,
            )
            .tooltip(TooltipId::SamplerToggle)
            .on_press(State::toggle_sampler_panel)
            .key_mode_press(state, ActionId::ToggleSampler),
        )
        .child(
            workspace_key(
                "mic-toggle",
                "MIC",
                &icons::MIC,
                state.mic_visible,
                p.violet,
                52.,
            )
            // A live mic shows as a dot, whether or not its panel is open.
            .children(state.params.get_bool(ParamId::MIC_ENABLED).then(|| {
                el().key("mic-live-dot")
                    .pin(None, Some(1.0), Some(1.0), None)
                    .size(7.0, 7.0)
                    .radius(3.5)
                    .fill(p.green)
                    .border(1.0, p.bg)
                    .inert()
            }))
            .text_tooltip(
                tr("Show microphone", "Mostrar el micrófono"),
                Some(tr(
                    "Open or close the microphone controls.",
                    "Abre o cierra los controles del micrófono.",
                )),
            )
            .on_press(State::toggle_mic_panel)
            .key_mode_press(state, ActionId::ToggleMicPanel),
        );
    let preset =
        super::presets::preset_strip(state, c).key_mode_press(state, ActionId::TogglePresetMenu);
    let skin = header_selector(state, p, DropdownId::Skin, p.violet, 56.)
        .key_mode_press(state, ActionId::CycleSkin);
    let key_mode = accent_keycap(
        p,
        "key-mode",
        "KEY",
        Some(&icons::KEY_LEARN),
        state.key_mode,
        p.amber,
        26.,
    )
    .tooltip(TooltipId::KeybindModeToggle)
    .on_press(State::toggle_key_mode);
    let midi = accent_keycap(
        p,
        "midi-learn",
        "MIDI",
        Some(&icons::MIDI),
        state.learn.active(),
        p.learn,
        26.,
    )
    .tooltip(TooltipId::MidiLearn)
    .on_press(State::toggle_midi_learn)
    .key_mode_press(state, ActionId::ToggleMidiLearn);
    let learn_pair = row()
        .key("header-learn-pair")
        .items_center()
        .shrink_by(0.0)
        .gap(2.0)
        .child(key_mode)
        .child(midi);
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
                .child(end.child(learn_pair)),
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
    let p = &state.active_palette;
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
    let p = &state.active_palette;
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
    let p = &state.active_palette;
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
