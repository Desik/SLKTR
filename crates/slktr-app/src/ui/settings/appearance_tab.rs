//! Appearance: live waveform preview, skins, waveform drawing and interface choices.

#![forbid(unsafe_code)]

use slktr_core::i18n::reason;
use slktr_core::say;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use super::{SettingsTab, hairline, pane, section_title};
use crate::State;
use crate::config_io::{scan_user_skins, skins_dir};
use crate::preset::{self, Theme, WaveformColorPresetId as Preset};
use crate::track_meta::KeyNotation;
use crate::ui::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono, palette,
};
use crate::ui::tooltip::{TooltipExt, tr};
use rune::{Color, Cursor, El, Shape, canvas_with, col, el, row};
use slktr_core::i18n::TextKey;
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_ui::popover::settings_segmented_button as popover_segmented_button;
use slktr_ui::skin::SkinFile;
use slktr_ui::waveform::{
    WaveformColorPreset, WaveformColumn, WaveformMode, WaveformSpec, WaveformStyle, draw_waveform,
};

const ZOOM_H: f32 = 76.0;
const OVERVIEW_H: f32 = 36.0;
/// Width of a cue number flag; the cue line is drawn under its left edge.
const FLAG_W: f32 = 11.0;
/// The built-in skins and one slot for a user skin, always in one row.
const SKINS_PER_ROW: usize = 5;
/// How long the list of user skin files is kept before the folder is read again.
const SKIN_SCAN_EVERY: Duration = Duration::from_secs(2);

thread_local! {
    /// Deck whose accent colours the preview. Nothing is saved.
    static PREVIEW_DECK: Cell<usize> = const { Cell::new(0) };
    static USER_SKINS: RefCell<Option<(Instant, PathBuf, UserSkins)>> =
        const { RefCell::new(None) };
}

// ── Shared pieces ────────────────────────────────────────────────────────────────────────────

type UserSkins = Vec<(SkinFile, Palette)>;

const PREVIEW_WORDS: &str = "waveform mode style colors skin preview";
const SKIN_WORDS: &str = "skin matte reggae preamp roots custom json folder";
const DISPLAY_WORDS: &str = "waveform mode style display 3-band mono smooth bars";
const COLOR_WORDS: &str = "waveform colors rgb 3-band dub cool infrared";
const TOOLTIP_WORDS: &str = "tooltips detailed simple off language english spanish en es";
const KEY_WORDS: &str = "key notation camelot open key standard";
const RESET_WORDS: &str = "reset appearance";
pub(super) const KEYWORDS: &[&str] = &[
    PREVIEW_WORDS,
    SKIN_WORDS,
    DISPLAY_WORDS,
    COLOR_WORDS,
    TOOLTIP_WORDS,
    KEY_WORDS,
    RESET_WORDS,
];

/// A recessed strip that holds [`segment`]s.
fn segment_group() -> El {
    row().shrink_by(0.0).items_center().gap(1.0).padding(2.0)
}

fn segment<F>(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    active: bool,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    el().key(key)
        .role("button")
        .label(caption)
        .checked(active)
        .focusable(true)
        .press_on_return()
        .h(22.0)
        .min_h(22.0)
        .px(7.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { p.control_hover } else { p.well })
        .hover_fill(if active { p.control_hover } else { p.panel_hi })
        .hover_group()
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(
            label(
                caption,
                TYPE_META,
                if active { 700.0 } else { 500.0 },
                if active { p.ink } else { p.muted },
            )
            .group_color(p.ink),
        )
}

fn setting_name(p: &Palette, name: &str) -> El {
    label(name, TYPE_BUTTON_SMALL, 500.0, p.muted)
        .grow(1.0)
        .min_w(0.0)
        .truncate()
}

fn section_row() -> El {
    row().w_full().min_h(26.0).shrink_by(0.0).items_center()
}

fn action_button(p: &Palette, key: &'static str, caption: &'static str) -> El {
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .h(24.0)
        .min_h(24.0)
        .px(8.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .child(label(caption, TYPE_META, 700.0, p.ink))
}

// ── Preview ──────────────────────────────────────────────────────────────────────────────────

/// A made-up but stable track: kicks, off-beat mids and hats. Indices are Full, Low, Mid, High.
fn preview_columns(count: usize, beat: f32) -> Vec<WaveformColumn> {
    (0..count)
        .map(|i| {
            let x = i as f32;
            let kick = (1.0 - (x % beat) / beat).powi(3);
            let off = (1.0 - ((x + beat * 0.5) % beat) / beat).powi(2);
            let grain = ((x * 12.9898).sin() * 43_758.547).fract().abs();
            let swell = 0.82 + 0.18 * (x * 0.035).sin();
            let level = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
            let peaks = [
                level((0.30 + 0.55 * kick + 0.18 * grain) * swell),
                level((0.20 + 0.70 * kick) * swell),
                level((0.18 + 0.42 * off + 0.12 * grain) * swell),
                level((0.08 + 0.26 * grain + 0.10 * off) * swell),
            ];
            WaveformColumn {
                peaks,
                rms: peaks.map(|v| (f32::from(v) * 0.6) as u8),
            }
        })
        .collect()
}

#[derive(Clone, Copy)]
struct Look {
    mode: WaveformMode,
    style: WaveformStyle,
    accent: Color,
    layers: [Color; 4],
    ink: Color,
    well: Color,
    line: Color,
}

fn cue_colors(p: &Palette) -> [Color; 4] {
    [p.green, p.red, p.blue, p.amber]
}

fn wave_strip(
    look: Look,
    key: &'static str,
    height: f32,
    playhead: Option<f32>,
    cues: Vec<(f32, Color)>,
) -> El {
    let flags = cues.clone();
    let canvas = canvas_with(move |[width, height], _scale| {
        let pitch = match look.style {
            WaveformStyle::Continuous => 2.0,
            WaveformStyle::Bars => 3.0,
        };
        let count = ((width / pitch) as usize).clamp(32, 320);
        let beat = if playhead.is_some() { 22.0 } else { 7.0 };
        let columns = preview_columns(count, beat);
        let spec = WaveformSpec {
            columns: &columns,
            subpixel_offset: 0.0,
            visible_columns: count,
            playhead_fraction: playhead,
            mode: look.mode,
            style: look.style,
            gains: [1.0; 4],
            muted: [false; 4],
            soloed: [false; 4],
            ghost_muted: true,
            ghost_alpha: 0.25,
            accent: look.accent,
            layers: look.layers,
            ink: look.ink,
            well: look.well,
            line: look.line,
        };
        let shape = Shape::new().rect([0.0, 0.0, width, height], look.well);
        let mut shape = draw_waveform(shape, width, height, &spec);
        for &(at, color) in &cues {
            shape = shape.rect([at * (width - FLAG_W), 0.0, 1.0, height], color);
        }
        shape
    })
    .key(key)
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
    .inert();
    let mut strip = el()
        .w_full()
        .h(height)
        .min_h(height)
        .shrink_by(0.0)
        .child(canvas);
    for (number, (at, color)) in flags.into_iter().enumerate() {
        strip = strip.child(
            row()
                .pin(Some(0.0), Some(0.0), Some(0.0), None)
                .inert()
                .child(el().w(0.0).grow(at.max(0.001)))
                .child(
                    el().w(FLAG_W)
                        .h(12.0)
                        .shrink_by(0.0)
                        .center()
                        .fill(color)
                        .child(label(&(number + 1).to_string(), 9.0, 900.0, look.well)),
                )
                .child(el().w(0.0).grow((1.0 - at).max(0.001))),
        );
    }
    strip
}

fn mode_name(locale: Locale, mode: WaveformMode) -> &'static str {
    match mode {
        WaveformMode::Mono => "Mono",
        WaveformMode::Freq3Band => TextKey::AppearanceThreeBands.text(locale),
        WaveformMode::StemComposite | WaveformMode::StemSplit => TextKey::UiStemSplit.text(locale),
    }
}

fn preview(state: &State, p: &Palette) -> El {
    let deck = PREVIEW_DECK.get();
    let look = Look {
        mode: state.waveform_mode,
        style: state.waveform_style,
        accent: if deck == 0 { p.deck_a } else { p.deck_b },
        layers: state.active_waveform_layer_colors(),
        ink: p.ink,
        well: p.well,
        line: p.line,
    };
    let decks = [
        (0, "settings-preview-deck-a", "Deck A"),
        (1, "settings-preview-deck-b", "Deck B"),
    ]
    .map(|(index, key, caption)| {
        let name = [TextKey::DeckNamedA, TextKey::DeckNamedB][index];
        segment(
            p,
            key,
            name.text(state.settings.locale),
            deck == index,
            move |_| {
                PREVIEW_DECK.set(index);
            },
        )
        .text_tooltip(
            tr(
                format!("Preview the {caption} colour"),
                if index == 0 {
                    "Ver el color del plato A"
                } else {
                    "Ver el color del plato B"
                },
            ),
            None,
        )
    });
    let title = format!(
        "{} / {}",
        state.active_skin_name.to_uppercase(),
        mode_name(state.settings.locale, state.waveform_mode)
    );
    let cues = cue_colors(p);
    col()
        .key("settings-appearance-preview")
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(
            section_row()
                .child(
                    mono(title, TYPE_META, 700.0, p.muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(segment_group().children(decks)),
        )
        .child(wave_strip(
            look,
            "settings-preview-zoom",
            ZOOM_H,
            Some(0.5),
            vec![(0.10, cues[0]), (0.52, cues[1]), (0.96, cues[2])],
        ))
        .child(wave_strip(
            look,
            "settings-preview-overview",
            OVERVIEW_H,
            None,
            vec![
                (0.29, cues[0]),
                (0.37, cues[1]),
                (0.45, cues[2]),
                (0.89, cues[3]),
            ],
        ))
}

// ── Skins ────────────────────────────────────────────────────────────────────────────────────

fn user_skins() -> UserSkins {
    let dir = skins_dir();
    USER_SKINS.with_borrow_mut(|cache| {
        if let Some((read, from, skins)) = cache
            && *from == dir
            && read.elapsed() < SKIN_SCAN_EVERY
        {
            return skins.clone();
        }
        let skins = scan_user_skins(&dir);
        *cache = Some((Instant::now(), dir, skins.clone()));
        skins
    })
}

fn open_skins_folder(state: &mut State) {
    let dir = skins_dir();
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let opened = std::fs::create_dir_all(&dir)
        .and_then(|()| Command::new(program).arg(&dir).spawn().map(drop));
    if let Err(error) = opened {
        state.status = say!(TextKey::SayCouldNotOpenTheSkinsFolder, reason(&error));
    }
}

/// Four colour bars over a name, on the skin's own background.
fn swatch_card(p: &Palette, bg: Color, swatches: [Color; 4], active: bool) -> El {
    col()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .padding(5.0)
        .gap(5.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(bg)
        .border(1.0, if active { p.control_hover_line } else { p.line })
        .child(
            row().w_full().h(9.0).min_h(9.0).shrink_by(0.0).children(
                swatches
                    .into_iter()
                    .map(|color| el().grow(1.0).w(0.0).h_full().fill(color)),
            ),
        )
}

fn card_caption(skin: &Palette, name: &str, active: bool) -> El {
    let caption = if active {
        format!("✓ {name}")
    } else {
        name.to_owned()
    };
    label(
        &caption,
        TYPE_META,
        if active { 700.0 } else { 500.0 },
        if active { skin.ink } else { skin.muted },
    )
    .truncate()
}

/// A selectable card drawn in its own skin's colours.
fn skin_card(
    locale: Locale,
    p: &Palette,
    skin: &Palette,
    key: String,
    name: &str,
    active: bool,
) -> El {
    swatch_card(p, skin.bg, skin.band_colors, active)
        .key(key)
        .role("button")
        .label(TextKey::UiSkinName.with(locale, &[name]))
        .checked(active)
        .focusable(true)
        .press_on_return()
        .hover_border(skin.ink.alpha(0.6))
        .cursor(Cursor::Pointer)
        .child(card_caption(skin, name, active))
}

/// The card shown while the skins folder holds no usable file.
fn empty_custom_card(locale: Locale, p: &Palette) -> El {
    swatch_card(p, p.well, [p.line; 4], false)
        .key("settings-skin-custom")
        .role("button")
        .label(TextKey::AppearanceCustomOpen.text(locale))
        .focusable(true)
        .press_on_return()
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(open_skins_folder)
        .child(
            label(
                TextKey::AppearanceCustom.text(locale),
                TYPE_META,
                500.0,
                p.muted,
            )
            .truncate(),
        )
        .text_tooltip(
            tr(
                "Add a skin file to the skins folder",
                "Añade un archivo de tema a la carpeta de temas",
            ),
            None,
        )
}

fn skin_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let selected = state.settings.effective_skin_id();
    let mut cards: Vec<El> = Theme::ALL
        .into_iter()
        .map(|theme| {
            let name = theme.label();
            let mut shown = name.to_lowercase();
            if let Some(first) = shown.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            let key = format!("settings-skin-{}", theme.key());
            skin_card(
                locale,
                p,
                palette(theme),
                key,
                &shown,
                selected == theme.key(),
            )
            .on_press(move |state: &mut State| state.set_theme(theme))
            .text_tooltip(
                tr(
                    format!("Use the {name} skin"),
                    format!("Usar el tema {name}"),
                ),
                None,
            )
        })
        .collect();

    // The slot holds the selected user skin, or else the first one.
    let custom = user_skins();
    let slot = custom
        .iter()
        .position(|(file, _)| file.id.eq_ignore_ascii_case(&selected));
    let shown = slot.unwrap_or(0);
    cards.push(match custom.get(shown) {
        Some((file, skin)) => {
            let id = file.id.clone();
            skin_card(
                locale,
                p,
                skin,
                "settings-skin-custom".to_owned(),
                &file.name,
                slot.is_some(),
            )
            .on_press(move |state: &mut State| state.set_skin_id(&id))
            .text_tooltip(
                tr(
                    format!("Use the {} skin", file.name),
                    format!("Usar el tema {}", file.name),
                ),
                None,
            )
        }
        None => empty_custom_card(locale, p),
    });

    let mut header = section_row()
        .gap(5.0)
        .child(section_title(p, TextKey::AppearanceSkin.text(locale)).grow(1.0));
    if custom.len() > 1 {
        let next = custom[(shown + 1) % custom.len()].0.id.clone();
        header = header.child(
            action_button(
                p,
                "settings-skin-next",
                TextKey::AppearanceNextSkin.text(locale),
            )
            .on_press(move |state: &mut State| state.set_skin_id(&next))
            .text_tooltip(
                tr(
                    "Use the next skin file in the Custom card",
                    "Usar el siguiente archivo de tema en la tarjeta Propio",
                ),
                None,
            ),
        );
    }
    header = header.child(
        action_button(
            p,
            "settings-skins-folder",
            TextKey::AppearanceOpenSkinFolder.text(locale),
        )
        .on_press(open_skins_folder)
        .text_tooltip(
            tr(
                "Open the folder for skin files",
                "Abrir la carpeta de archivos de tema",
            ),
            None,
        ),
    );
    debug_assert_eq!(cards.len(), SKINS_PER_ROW);
    col().w_full().shrink_by(0.0).gap(6.0).child(header).child(
        row()
            .w_full()
            .shrink_by(0.0)
            .items_stretch()
            .gap(4.0)
            .children(cards),
    )
}

// ── Waveforms ────────────────────────────────────────────────────────────────────────────────

fn display_row(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let modes = [
        (
            WaveformMode::Freq3Band,
            TextKey::AppearanceThreeBands.text(locale),
            "settings-wave-mode-3band",
        ),
        (WaveformMode::Mono, "Mono", "settings-wave-mode-mono"),
    ]
    .map(|(mode, caption, key)| {
        segment(p, key, caption, state.waveform_mode == mode, move |state| {
            state.set_waveform_mode(mode)
        })
        .tooltip(TooltipId::WaveformMode)
    });
    let styles = [
        (
            WaveformStyle::Continuous,
            TextKey::AppearanceSmooth.text(locale),
            "settings-wave-style-cont",
        ),
        (
            WaveformStyle::Bars,
            TextKey::AppearanceBars.text(locale),
            "settings-wave-style-bars",
        ),
    ]
    .map(|(style, caption, key)| {
        segment(
            p,
            key,
            caption,
            state.waveform_style == style,
            move |state| state.set_waveform_style(style),
        )
        .tooltip(TooltipId::WaveformStyle)
    });
    section_row()
        .gap(5.0)
        .child(setting_name(p, TextKey::AppearanceDisplay.text(locale)))
        .child(segment_group().children(modes))
        .child(segment_group().children(styles))
}

fn color_cards(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let cards = [
        (
            Preset::RgbClassic,
            WaveformColorPreset::RgbClassic,
            "RGB",
            "settings-wave-color-rgb",
        ),
        (
            Preset::Rekordbox3Band,
            WaveformColorPreset::Rekordbox3Band,
            TextKey::AppearanceThreeBands.text(locale),
            "settings-wave-color-rbx",
        ),
        (
            Preset::DubSoundSystem,
            WaveformColorPreset::DubSoundSystem,
            "Dub",
            "settings-wave-color-dub",
        ),
        (
            Preset::CoolSpectrum,
            WaveformColorPreset::CoolSpectrum,
            TextKey::UiCool.text(locale),
            "settings-wave-color-cool",
        ),
        (
            Preset::InfraredPop,
            WaveformColorPreset::InfraredPop,
            TextKey::UiInfrared.text(locale),
            "settings-wave-color-ir",
        ),
    ]
    .map(|(id, colors, caption, key)| {
        let chosen = state.settings.waveform_color_preset == id;
        // Mono paints in the deck colour, so no palette is in use.
        let active = chosen && state.waveform_mode != WaveformMode::Mono;
        let swatches = if chosen {
            state.active_waveform_layer_colors()
        } else {
            colors.colors()
        };
        swatch_card(p, p.well, swatches, active)
            .key(key)
            .role("button")
            .label(TextKey::UiWaveformColours.with(locale, &[colors.name()]))
            .checked(active)
            .focusable(true)
            .press_on_return()
            .hover_border(p.control_hover_line)
            .cursor(Cursor::Pointer)
            .on_press(move |state: &mut State| {
                if state.waveform_mode == WaveformMode::Mono {
                    state.set_waveform_mode(WaveformMode::Freq3Band);
                }
                state.set_waveform_color_preset(id);
            })
            .child(
                label(
                    caption,
                    TYPE_META,
                    if active { 700.0 } else { 500.0 },
                    if active { p.ink } else { p.muted },
                )
                .truncate(),
            )
            .tooltip(TooltipId::WaveformColorPreset)
    });
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(
            section_row()
                .gap(6.0)
                .child(
                    label(
                        TextKey::AppearanceWaveColors.text(locale),
                        TYPE_META,
                        500.0,
                        p.muted,
                    )
                    .grow(1.0),
                )
                .child(label(
                    TextKey::UiPickAPaletteToSwitchTo.text(locale),
                    TYPE_META,
                    500.0,
                    p.muted,
                )),
        )
        .child(row().w_full().items_stretch().gap(4.0).children(cards))
}

// ── Interface ────────────────────────────────────────────────────────────────────────────────

/// The tooltip level choices with the language choices on their right.
fn tooltips_row(state: &State, p: &Palette) -> El {
    let languages = [
        (Locale::En, "settings-language-en", "English", "EN"),
        (Locale::Es, "settings-language-es", "Español", "ES"),
    ]
    .map(|(locale, key, name, caption)| {
        popover_segmented_button(
            p,
            key,
            caption,
            state.settings.locale == locale,
            p.green,
            move |state: &mut State| state.set_locale(locale),
        )
        .label(name)
        .tooltip(TooltipId::LanguageSelector)
    });
    crate::ui::tooltip::tooltip_mode_row(state, p)
        .child(el().w(1.0).h(16.0).shrink_by(0.0).fill(p.line))
        .children(languages)
}

fn keys_row(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    // A minor in each notation.
    let example = match state.settings.key_notation {
        KeyNotation::Camelot => "8A",
        KeyNotation::OpenKey => "1m",
        KeyNotation::Standard => "Am",
    };
    let choices = [
        (KeyNotation::Camelot, "settings-keys-camelot", "Camelot"),
        (KeyNotation::OpenKey, "settings-keys-open", "Open Key"),
        (
            KeyNotation::Standard,
            "settings-keys-standard",
            TextKey::AppearanceStandard.text(locale),
        ),
    ]
    .map(|(notation, key, caption)| {
        segment(
            p,
            key,
            caption,
            state.settings.key_notation == notation,
            move |state| state.set_key_notation(notation),
        )
        .label(TextKey::UiKeyNotation.with(locale, &[caption]))
        .tooltip(TooltipId::KeyNotation)
    });
    section_row()
        .gap(8.0)
        .child(setting_name(p, TextKey::AppearanceNotation.text(locale)))
        .child(
            mono(example.to_owned(), TYPE_BUTTON_SMALL, 800.0, p.deck_a)
                .key("settings-keys-example"),
        )
        .child(segment_group().children(choices))
}

fn reset_appearance(state: &mut State) {
    let defaults = preset::AppSettings::default();
    PREVIEW_DECK.set(0);
    state.set_theme(defaults.theme);
    state.set_waveform_mode(match defaults.waveform_view {
        preset::WaveformView::Mono => WaveformMode::Mono,
        preset::WaveformView::ThreeBand => WaveformMode::Freq3Band,
    });
    state.set_waveform_style(match defaults.waveform_shape {
        preset::WaveformShape::Bars => WaveformStyle::Bars,
        preset::WaveformShape::Continuous => WaveformStyle::Continuous,
    });
    state.set_waveform_color_preset(defaults.waveform_color_preset);
    state.set_tooltip_mode(defaults.tooltip_mode);
    state.set_locale(defaults.locale);
    state.set_key_notation(defaults.key_notation);
    state.status = TextKey::SayAppearanceReset.into();
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let shows = |words| state.settings_shows(SettingsTab::Appearance, words);
    let mut body = pane().gap(8.0);
    if shows(PREVIEW_WORDS) {
        body = body.child(preview(state, p));
    }
    if shows(SKIN_WORDS) {
        body = body.child(skin_section(state, p));
    }
    let display = shows(DISPLAY_WORDS);
    let colors = shows(COLOR_WORDS);
    if display || colors {
        body = body
            .child(section_title(p, TextKey::AppearanceWaveforms.text(locale)))
            .child(hairline(p));
    }
    if display {
        body = body.child(display_row(state, p));
    }
    if colors {
        body = body.child(color_cards(state, p));
    }
    let tooltips = shows(TOOLTIP_WORDS);
    let keys = shows(KEY_WORDS);
    if tooltips || keys {
        body = body
            .child(section_title(p, TextKey::AppearanceInterface.text(locale)))
            .child(hairline(p));
    }
    if tooltips {
        body = body.child(tooltips_row(state, p));
    }
    if keys {
        if tooltips {
            body = body.child(hairline(p));
        }
        body = body.child(keys_row(state, p));
    }
    body.child(
        row().w_full().shrink_by(0.0).pt(4.0).child(
            action_button(
                p,
                "settings-reset-appearance",
                TextKey::AppearanceReset.text(locale),
            )
            .on_press(reset_appearance)
            .text_tooltip(
                tr(
                    "Restore the default skin, waveforms, tooltips, language and key notation",
                    "Restaura el tema, las ondas, las ayudas, el idioma y la notación de tonalidad",
                ),
                None,
            ),
        ),
    )
}
