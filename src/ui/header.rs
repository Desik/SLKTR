//! Split slim header wings above Deck A and Deck B (34 px tall) plus the top-left hamburger
//! audio/routing & fullscreen popover menu. Leaving a 292 px gap in the center allows the
//! Master module to extend flush to the top edge of the window.

use super::controls::{dropdown_trigger, tiny_button, tiny_button_tx};
use super::icons;
use super::icons::{
    CLOSE, MENU, RECORD, RESCAN, STOP, WINDOW_MAXIMIZE, WINDOW_MINIMIZE, WINDOW_RESTORE,
};
use super::learn::LearnControl;
use super::theme::{
    HARDWARE_RADIUS, HEADER_H, ICON_LG, ICON_MD, ICON_SM, ICON_XS, Palette, TYPE_BRAND,
    TYPE_BUTTON, TYPE_META, divider, label, mono, palette, panel_col,
};
use crate::midi::mapping::MidiAction;
use crate::params::ParamId;
use crate::preset::{ConsoleMode, LayoutMode};
use crate::{DropdownId, HeaderPopover, MasterSideMode, RecordingUi, State};
use rune::{Color, Cursor, El, Family, Icon, TextStyle, col, el, icon, row, text};

static SLKTR_MARK: Icon = Icon::svg(
    "slktr-mark",
    include_str!("../../assets/icons/slktr-dub-stripes-color-black.svg"),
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
    let open = state.hamburger_open;
    el().key("header-hamburger")
        .role("button")
        .label("Audio routing and general menu")
        .checked(open)
        .focusable(true)
        .size(26.0, HEADER_CONTROL_H)
        .min_h(HEADER_CONTROL_H)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if open { p.control_hover } else { p.panel_hi })
        .border(1.0, if open { p.amber } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { p.amber } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_layout(|state: &mut State, rect: [f32; 4]| state.set_hamburger_anchor(rect))
        .on_press(|state: &mut State| {
            state.close_header_popover();
            state.toggle_hamburger();
        })
        .child(icon(&MENU, ICON_MD).color(if open { p.amber } else { p.ink }))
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
        .help(caption)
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
    .on_press(State::toggle_auto_dj);
    let trigger = el()
        .key("auto-settings-trigger")
        .role("button")
        .label("AutoDJ settings")
        .help("AutoDJ settings")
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
        .help(tooltip)
        .on_press(State::mix_button_press)
        .on_secondary_press(
            |state: &mut State, _: rune::PointerPress, _: &mut rune::Tx| state.cycle_mix_style(),
        );
    let trigger = el()
        .key("autodj-trigger")
        .role("button")
        .label("Mix settings")
        .help("Mix settings")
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
                .child(brand(p))
                .child(hamburger_button(p, state)),
        )
        .child(
            row()
                .items_center()
                .gap(2.0)
                .shrink_by(0.0)
                .child(
                    keycap(
                        p,
                        "layout-single",
                        if c { "1D" } else { "1 DECK" },
                        None,
                        single,
                        p.deck_a,
                        if c { 29. } else { 48. },
                    )
                    .on_press(|s: &mut State| s.set_layout(LayoutMode::SingleDeck)),
                )
                .child(
                    keycap(
                        p,
                        "layout-dual",
                        if c { "2D" } else { "2 DECK" },
                        None,
                        !single,
                        p.deck_b,
                        if c { 29. } else { 48. },
                    )
                    .on_press(|s: &mut State| s.set_layout(LayoutMode::DualDeck)),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(2.0)
                .shrink_by(0.0)
                .child(
                    keycap(
                        p,
                        "mode-selector",
                        if c { "SEL" } else { "SELECTOR" },
                        None,
                        sel,
                        p.violet,
                        if c { 34. } else { 60. },
                    )
                    .on_press(|s: &mut State| s.set_console_mode(ConsoleMode::Selector)),
                )
                .child(
                    keycap(
                        p,
                        "mode-dj",
                        if c { "DJ" } else { "DJ MODE" },
                        None,
                        !sel,
                        p.amber,
                        if c { 29. } else { 54. },
                    )
                    .on_press(|s: &mut State| s.set_console_mode(ConsoleMode::Dj)),
                ),
        )
        .children((!single).then(|| {
            keycap(
                p,
                "header-crossfader-curve",
                state.crossfader_curve_label(c),
                None,
                curve != 0,
                if curve == 2 { p.blue } else { p.amber },
                if c { 42. } else { 46. },
            )
            .help("Crossfader curve: Blend / Cut / Linear")
            .on_press(State::toggle_crossfader_curve)
            .learn_press(state, ParamId::CROSSFADER_CURVE)
        }))
        .child(auto_mix)
}
fn brand(p: &Palette) -> El {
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
        .child(version_badge(p))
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

pub(super) fn window_controls(p: &Palette, maximized: bool, fullscreen: bool) -> El {
    let button = |glyph: &'static Icon, caption: &'static str| {
        header_button(
            el().key(glyph.name)
                .role("button")
                .label(caption)
                .help(caption)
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
        button(&WINDOW_RESTORE, "Restore")
    } else {
        button(&WINDOW_MAXIMIZE, "Maximize")
    };
    row()
        .gap(2.0)
        .shrink_by(0.0)
        .child(
            button(&WINDOW_MINIMIZE, "Minimize")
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
            button(&CLOSE, "Close")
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

fn recording_controls(state: &State, p: &Palette, c: bool) -> El {
    let (rec_w, save_w, discard_w, gap) = (if c { 26. } else { 53. }, 40., 18., 2.);
    let active = match state.recording {
        RecordingUi::Pending(id) => {
            let save = tiny_button_tx(p, "record", "SAVE", true, p.amber, State::toggle_recording)
                .label("Save recording");
            let discard = el()
                .key("record-discard")
                .role("button")
                .label("Discard recording")
                .focusable(true)
                .cursor(Cursor::Pointer)
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.line)
                .hover_fill(p.control_hover)
                .hover_border(p.red)
                .child(icon(&CLOSE, ICON_SM).color(p.muted))
                .on_press(move |state: &mut State| state.discard_take(id));
            return row()
                .key("pending-recording")
                .gap(gap)
                .items_center()
                .child(header_button(save, save_w))
                .child(header_button(discard, discard_w));
        }
        RecordingUi::ChoosingPath(_) | RecordingUi::Writing(_) => {
            return label("Saving…", TYPE_META, 700.0, p.amber)
                .key("saving-recording")
                .w(rec_w);
        }
        RecordingUi::Capturing(_) => true,
        RecordingUi::Idle => false,
    };
    keycap(
        p,
        "record",
        if active { "END" } else { "REC" },
        Some(&RECORD),
        active,
        p.red,
        rec_w,
    )
    .help(if active {
        "Stop recording (M)"
    } else {
        "Record audio (M)"
    })
    .on_press(State::toggle_recording)
    .learn_press(state, MidiAction::ToggleRecord)
}
fn right_group(state: &State, p: &Palette, c: bool, controls: El) -> El {
    let short = state.window_size()[1] < super::INLINE_SAMPLER_HEIGHT;
    let sampler = if short {
        state.sampler_drawer
    } else {
        state.sampler_visible()
    };
    let key = |id, name, glyph, active, color, w| {
        keycap(
            p,
            id,
            name,
            if c { Some(glyph) } else { None },
            active,
            color,
            if c { 26. } else { w },
        )
    };
    let workspace = row()
        .items_center()
        .gap(2.0)
        .shrink_by(0.0)
        .child(
            key(
                "dj-library-toggle",
                "LIBRARY",
                &icons::LIBRARY,
                state.library_visible,
                p.amber,
                52.,
            )
            .help("Library (Tab)")
            .on_press(State::toggle_dj_library),
        )
        .child(
            key(
                "console-toggle",
                "CONSOLE",
                &icons::CONSOLE,
                state.fx_visible,
                p.green,
                58.,
            )
            .help("Console / Effects rack (F1)")
            .on_press(|s: &mut State| s.fx_visible = !s.fx_visible),
        )
        .child(
            key(
                "sampler-toggle",
                "SAMPLER",
                &icons::SAMPLER,
                sampler,
                p.deck_a,
                54.,
            )
            .help("Sampler (F2)")
            .on_press(State::toggle_sampler_panel),
        );
    let preset = super::presets::preset_strip(state, c);
    let skin = header_selector(state, p, DropdownId::Skin, p.violet, 56.);
    let midi = key(
        "midi-learn",
        "MIDI",
        &icons::MIDI,
        state.learn.active(),
        p.learn,
        36.,
    )
    .help("MIDI learn (F6)")
    .on_press(State::toggle_midi_learn);
    let record_stop = row()
        .items_center()
        .gap(2.0)
        .shrink_by(0.0)
        .child(recording_controls(state, p, c))
        .child(
            keycap(
                p,
                "global-stop",
                "STOP",
                Some(&STOP),
                false,
                p.control_hover_line,
                if c { 26. } else { 56. },
            )
            .help(format!("Stop all audio ({})", crate::GLOBAL_STOP_SHORTCUT))
            .on_press(State::request_stop)
            .learn_press(state, MidiAction::GlobalStop),
        );
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let mut end = row().items_center().shrink_by(0.).gap(8.).child(skin);
    if single {
        end = end
            .w(super::single_master_width(state.window_size()[0]) - 3.)
            .justify_between()
            .gap(2.);
    }
    row()
        .items_center()
        .gap(8.)
        .shrink_by(0.)
        .child(workspace)
        .child(
            row()
                .items_center()
                .gap(if single { 6. } else { 2. })
                .child(preset)
                .child(
                    end.child(midi)
                        .child(record_stop)
                        .child(controls.ml(if single { 0. } else { 4. })),
                ),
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
            .child(el().grow(1.))
            .child(right_group(state, p, c, controls)),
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
            .child(right_group(state, p, c, controls)),
    )
}
fn menu_section_label(p: &Palette, caption: &'static str) -> El {
    el().w_full()
        .px(6.0)
        .pt(4.0)
        .pb(2.0)
        .child(label(caption, 8.5, 800.0, p.dim))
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
        .px(6.0)
        .py(3.0)
        .gap(8.0)
        .items_center()
        .justify_between()
        .child(label(caption, TYPE_META, 800.0, p.muted))
        .child(header_selector(state, p, id, accent, 152.0))
}

fn menu_action_row<F>(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    badge: Option<(&str, Color)>,
    icon_glyph: Option<&'static Icon>,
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
        .px(8.0)
        .gap(6.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .on_press(on_press);
    if let Some(glyph) = icon_glyph {
        r = r.child(icon(glyph, ICON_SM).color(p.green));
    }
    r = r.child(
        label(caption, TYPE_BUTTON, 700.0, p.ink)
            .grow(1.0)
            .min_w(0.0),
    );
    if let Some((tag, color)) = badge {
        r = r.child(
            el().px(5.0)
                .py(1.0)
                .radius(HARDWARE_RADIUS)
                .fill(color.alpha(0.16))
                .border(1.0, color.alpha(0.6))
                .child(label(tag, 8.0, 800.0, color)),
        );
    }
    r
}

/// Hamburger audio/routing & general settings popover anchored beneath `[ ☰ ]`.
pub(crate) fn hamburger_menu_overlay(state: &State, is_full_screen: bool) -> Option<El> {
    if !state.hamburger_open {
        return None;
    }
    let p = palette(state.settings.theme);
    let anchor = state.hamburger_anchor();
    let [window_w, _window_h] = state.window_size();
    let menu_w = 304.0;
    let menu_x = if anchor[2] > 0.0 {
        anchor[0].clamp(6.0, (window_w - menu_w - 6.0).max(6.0))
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

    let card = col()
        .key("hamburger-menu-popover")
        .w(menu_w)
        .min_w(menu_w)
        .padding(6.0)
        .gap(2.0)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .child(menu_section_label(p, "AUDIO OUTPUTS"))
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
            DropdownId::DeckInput(0),
            p.violet,
        ))
        .child(el().w_full().py(3.0).child(divider(p)))
        .child(menu_section_label(p, "GENERAL"))
        .child(super::autodj_popover::curve_controls(state))
        .child(menu_action_row(
            p,
            "hamburger-toggle-fullscreen",
            "TOGGLE FULLSCREEN (F11)",
            Some(fs_badge),
            None,
            |state, tx| {
                tx.toggle_full_screen();
                state.close_hamburger();
            },
        ))
        .child(menu_action_row(
            p,
            "hamburger-audio-settings",
            "AUDIO ENGINE SETTINGS",
            Some((engine_summary, p.green)),
            None,
            |state, _| {
                state.status = format!(
                    "Audio engine: {} · Phones: {}",
                    state.output_status,
                    state.phones_output_label()
                );
                state.close_hamburger();
            },
        ))
        .child(menu_action_row(
            p,
            "hamburger-rescan-devices",
            "RESCAN DEVICES",
            None,
            Some(&RESCAN),
            |state, _| {
                state.refresh_output_devices();
                state.rescan_midi();
            },
        ))
        .child(el().w_full().py(3.0).child(divider(p)))
        .child(menu_section_label(p, "LIBRARY"))
        .child(if state.reset_library_confirm {
            row()
                .key("hamburger-reset-library-confirm-row")
                .w_full()
                .h(28.0)
                .px(8.0)
                .gap(6.0)
                .items_center()
                .radius(HARDWARE_RADIUS)
                .fill(p.red.alpha(0.14))
                .border(1.0, p.red.alpha(0.55))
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
                    .px(6.0),
                )
                .child(
                    tiny_button(
                        p,
                        "hamburger-reset-library-cancel",
                        "CANCEL",
                        false,
                        p.muted,
                        |state| {
                            state.reset_library_confirm = false;
                        },
                    )
                    .px(5.0),
                )
        } else {
            menu_action_row(
                p,
                "hamburger-reset-library",
                "RESET LIBRARY",
                Some(("CLEAR ALL", p.red)),
                None,
                |state, _| {
                    state.reset_library_confirm = true;
                },
            )
        });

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
