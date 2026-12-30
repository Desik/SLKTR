#![forbid(unsafe_code)]

//! Standalone SLKTR UI hardware gallery built directly on `rune` and `slktr-ui`.
//!
//! Run interactively with `cargo run -p slktr-ui --example gallery`, or headless through Rune
//! tooling: `--size 1360x720 --scale 1 --fps 12 --at 0.50 --snap gallery.png --tree tree.json`.
//! The layout is pinned to the 1360x720 reference viewport so every control, palette and meter
//! can be reviewed without compiling audio, SQLite or MIDI crates.

use rune::{
    AppSpec, Color, Cursor, Cx, Drag, El, Live, Phase, ScrollSpec, Shape, Tx, canvas_with, col, el,
    row, spacer,
};
use slktr_ui::button::{
    TextButton, TextButtonColors, deck_state_button, dense_chip, icon_momentary_button,
    labeled_icon_button, momentary_button, text_button, tiny_button,
};
use slktr_ui::crossfader::{
    CROSSFADER_GAP, CROSSFADER_SLIDER_H, CROSSFADER_TOTAL_W, CROSSFADER_WIDGET_H,
    crossfader_position_at, crossfader_side_button_face, crossfader_thumb_rect,
    crossfader_track_children, crossfader_travel,
};
use slktr_ui::deck::{PLAY_PULSE_STATIC_OPACITY, play_pulse_opacity_for};
use slktr_ui::fader::{
    BAND_FADER_TRAVEL, BAND_FILL_FLOOR, UNITY_FADER_FRACTION, fader_thumb_rect,
    vertical_fader_track,
};
use slktr_ui::icons;
use slktr_ui::knob::{
    KNOB_SWEEP, KnobArc, KnobLayout, KnobSpec, knob_arc_angles, knob_dial, knob_layout_view,
    stacked_compact_stack,
};
use slktr_ui::meter::{
    SegmentMeter, segmented_horizontal, segmented_horizontal_flex, segmented_vertical,
    segmented_vertical_top_down,
};
use slktr_ui::popover::{
    palette_swatches, popover_divider, popover_section_header, popover_segmented_button,
    popover_shell, skin_palette_preview,
};
use slktr_ui::scrollbar::{ScrollBarState, with_scroll_bar};
use slktr_ui::skin;
use slktr_ui::theme::{
    self, CONTROL_H, HARDWARE_RADIUS, Palette, TYPE_BRAND, TYPE_BUTTON_SMALL, TYPE_PANEL_TITLE,
    ThemeId,
};
use slktr_ui::waveform::{
    GHOST_ALPHA_MAX, GHOST_MUTED_ALPHA, WaveformColorPreset, WaveformColumn, WaveformMode,
    WaveformSpec, WaveformStyle, clamp_ghost_alpha, clamp_subpixel_offset, draw_waveform,
};
use slktr_ui::wheel::{WHEEL_STEP, wheel_edit, wheel_moved};
use std::sync::OnceLock;

#[path = "gallery/mock.rs"]
mod mock;
#[path = "gallery/modules.rs"]
mod modules;
#[path = "gallery/morph.rs"]
mod morph;
#[path = "gallery/showcase.rs"]
mod showcase;

use mock::MockState;
use morph::MorphState;

const GALLERY_W: f32 = 1360.0;
const GALLERY_H: f32 = 720.0;
const HEADER_H: f32 = 36.0;
const BODY_H: f32 = 640.0;
const FADER_HEIGHT: f32 = 212.0;
const LIST_ROWS: usize = 20;
const LIST_ROW_H: f32 = 26.0;

// Waveforms tab layout: two-row toolbar (74) + gap (10) + stage (156) + gap (10) + two card
// rows (190 each, 10 apart) = 640, matching `BODY_H` exactly.
const WAVE_TOOLBAR_H: f32 = 74.0;
const WAVE_STAGE_H: f32 = 156.0;
const WAVE_CARD_H: f32 = 190.0;
const WAVE_CARD_W: f32 = 658.0;
const WAVE_STAGE_INFO_W: f32 = 206.0;
const WAVE_STAGE_VISIBLE: usize = 96;
const WAVE_CARD_STEM_VISIBLE: usize = 72;
const WAVE_MINI_VISIBLE: usize = 36;
const WAVE_SCROLL_SLIDER_W: f32 = 136.0;
const WAVE_SCROLL_SLIDER_H: f32 = 20.0;
const WAVE_SCROLL_THUMB_W: f32 = 10.0;
const WAVE_SCROLL_THUMB_H: f32 = 14.0;
const WAVE_GHOST_SLIDER_W: f32 = 96.0;
const WAVE_GHOST_SLIDER_H: f32 = 20.0;
const WAVE_GHOST_THUMB_W: f32 = 8.0;
const WAVE_GHOST_THUMB_H: f32 = 12.0;
/// Gentle automatic scroll speed in columns per second (one column pitch sweeps in ~7 s).
const WAVE_AUTO_SPEED: f64 = 0.14;
/// Sub-pixel steps per column pitch for the automatic scroll: 200 steps keep the motion smooth
/// at a ~28 Hz update cadence instead of rebuilding the view on every frame.
const WAVE_AUTO_STEPS: f64 = 200.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum GalleryTab {
    #[default]
    Controls,
    Waveforms,
    Modules,
    Morph,
    Settings,
}

struct SettingsDemoState {
    sidebar_section: usize,
    sidebar_index: usize,
    horizontal_tab: usize,
    toggle_split_mono: bool,
    toggle_auto_analyze: bool,
    isolator_mode: usize,
    rate_selected: usize,
    rate_open: bool,
    device_selected: usize,
    device_open: bool,
    device_scroll: ScrollBarState,
    armed_row: Option<usize>,
    conflict_resolved: bool,
    unit_slots: Vec<(&'static str, &'static str, bool)>,
    full_rows: Vec<(&'static str, &'static str, bool)>,
}

impl Default for SettingsDemoState {
    fn default() -> Self {
        Self {
            sidebar_section: 0,
            sidebar_index: 0,
            horizontal_tab: 3,
            toggle_split_mono: true,
            toggle_auto_analyze: false,
            isolator_mode: 0,
            rate_selected: 1,
            rate_open: false,
            device_selected: 1,
            device_open: true,
            device_scroll: ScrollBarState::new(),
            armed_row: Some(2),
            conflict_resolved: false,
            unit_slots: vec![
                ("Tape Echo", "Delay & dub feedback", true),
                ("Reverb", "Spring tank & decay", true),
                ("Dub Filter", "Resonant sweep", false),
            ],
            full_rows: vec![
                ("FX Rack", "Horizontal unit bay", true),
                ("Library", "Crate browser & search", true),
            ],
        }
    }
}

struct Gallery {
    tab: GalleryTab,
    settings_demo: SettingsDemoState,
    mock: MockState,
    controls_scroll: ScrollBarState,
    modules_scroll: ScrollBarState,
    morph: MorphState,
    morph_scroll: ScrollBarState,
    play_pulse: Live<f32>,
    initial_scroll: f32,
    scroll_applied: bool,
    wave_mode: WaveformMode,
    wave_style: WaveformStyle,
    wave_muted: [bool; 4],
    wave_soloed: [bool; 4],
    wave_color_preset: WaveformColorPreset,
    wave_colors: [Color; 4],
    wave_ghost: bool,
    wave_ghost_alpha: f32,
    wave_scroll: f32,
    wave_auto: bool,
    theme: ThemeId,
    knobs: [f32; 6],
    compact: [f32; 2],
    faders: [f32; 3],
    fader_fill: [Live<f32>; 3],
    fader_thumb: [Live<[f32; 4]>; 3],
    crossfader: f32,
    crossfader_thumb: Live<[f32; 4]>,
    scroll: ScrollBarState,
    meter_l: SegmentMeter,
    meter_r: SegmentMeter,
    meter_h: SegmentMeter,
    meter_flex: SegmentMeter,
    filter: bool,
    rec: bool,
    dense: bool,
    tiny: bool,
    deck_on: bool,
    lock: bool,
    holding: bool,
    nudge_down: bool,
    nudge_up: bool,
    mix_mode: usize,
    auto_crossfade: bool,
}

fn parse_theme(value: Option<&str>) -> ThemeId {
    match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("reggae") => ThemeId::Reggae,
        Some("preamp") => ThemeId::Preamp,
        Some("roots") => ThemeId::Roots,
        _ => ThemeId::Matte,
    }
}

fn initial_theme() -> ThemeId {
    let raw = std::env::var("SLKTR_GALLERY_THEME").ok();
    parse_theme(raw.as_deref())
}

/// Initial vertical scroll offset in points for the CONTROLS, MODULES and MORPH stages.
fn initial_scroll() -> f32 {
    std::env::var("SLKTR_GALLERY_SCROLL")
        .ok()
        .and_then(|raw| raw.trim().parse::<f32>().ok())
        .filter(|points| points.is_finite() && *points > 0.0)
        .unwrap_or(0.0)
}

fn initial_tab() -> GalleryTab {
    match std::env::var("SLKTR_GALLERY_TAB")
        .ok()
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("waveforms" | "waveform" | "waves" | "wave") => GalleryTab::Waveforms,
        Some("modules" | "module") => GalleryTab::Modules,
        Some("morph" | "morph/grid" | "morph / grid" | "morph_grid" | "grid") => GalleryTab::Morph,
        Some("settings" | "setting") => GalleryTab::Settings,
        _ => GalleryTab::Controls,
    }
}

impl Default for Gallery {
    fn default() -> Self {
        let faders = [UNITY_FADER_FRACTION, 0.60, 0.81];
        let crossfader = -0.18;
        let gallery = Self {
            tab: initial_tab(),
            settings_demo: SettingsDemoState::default(),
            mock: MockState::new(),
            controls_scroll: ScrollBarState::new(),
            modules_scroll: ScrollBarState::new(),
            morph: MorphState::from_env(),
            morph_scroll: ScrollBarState::new(),
            play_pulse: Live::new(PLAY_PULSE_STATIC_OPACITY),
            initial_scroll: initial_scroll(),
            scroll_applied: false,
            wave_mode: WaveformMode::Mono,
            wave_style: WaveformStyle::Bars,
            wave_muted: [false; 4],
            wave_soloed: [false; 4],
            wave_color_preset: WaveformColorPreset::RgbClassic,
            wave_colors: WaveformColorPreset::RgbClassic.colors(),
            wave_ghost: true,
            wave_ghost_alpha: GHOST_MUTED_ALPHA,
            wave_scroll: 0.35,
            wave_auto: true,
            theme: initial_theme(),
            knobs: [0.62, 0.68, 0.66, 0.50, 0.42, 0.58],
            compact: [0.36, 0.50],
            faders,
            fader_fill: std::array::from_fn(|index| {
                Live::new(faders[index].clamp(0.0, 1.0).max(BAND_FILL_FLOOR))
            }),
            fader_thumb: std::array::from_fn(|index| {
                Live::new(fader_thumb_rect(FADER_HEIGHT, faders[index]))
            }),
            crossfader,
            crossfader_thumb: Live::new(crossfader_thumb_rect((crossfader + 1.0) * 0.5)),
            scroll: ScrollBarState::new(),
            meter_l: SegmentMeter::new(),
            meter_r: SegmentMeter::new(),
            meter_h: SegmentMeter::new(),
            meter_flex: SegmentMeter::new(),
            filter: true,
            rec: false,
            dense: false,
            tiny: true,
            deck_on: true,
            lock: false,
            holding: false,
            nudge_down: false,
            nudge_up: false,
            mix_mode: 0,
            auto_crossfade: false,
        };
        gallery.sync_live();
        gallery.update_meters(0.5);
        gallery
    }
}

impl Gallery {
    /// Pushes the current fader and crossfader positions into their live bindings so drag and
    /// wheel edits never lag the static layout.
    fn sync_live(&self) {
        for index in 0..3 {
            let fraction = self.faders[index].clamp(0.0, 1.0);
            self.fader_fill[index].set(fraction.max(BAND_FILL_FLOOR));
            self.fader_thumb[index].set(fader_thumb_rect(FADER_HEIGHT, fraction));
        }
        self.crossfader_thumb
            .set(crossfader_thumb_rect((self.crossfader + 1.0) * 0.5));
    }

    /// Realistic stereo/GR ballistics for the LED meter showcase. Deterministic in virtual time
    /// so headless captures at `--at 0.50` are repeatable.
    fn update_meters(&self, t: f64) {
        let wave = |phase: f64| (0.5 + 0.5 * (t * 1.7 + phase).sin()) as f32;
        let left = 0.48 + 0.36 * wave(0.0);
        let right = 0.44 + 0.34 * wave(1.1);
        let gr = 0.30 + 0.22 * wave(2.3);
        let flex = 0.52 + 0.26 * wave(0.6);
        self.meter_l.update(left, (left + 0.09).min(0.98));
        self.meter_r.update(right, (right + 0.08).min(0.95));
        self.meter_h.update(gr, (gr + 0.16).min(0.65));
        self.meter_flex.update(flex, (flex + 0.22).min(0.96));
    }
}

/// Deterministic auto-scroll phase in `[0.0, 1.0)` derived straight from the frame clock, so
/// headless captures at `--at 0.50` always land on the same sub-pixel offset (`0.070`).
fn auto_scroll_phase(t: f64) -> f32 {
    let raw = (t * WAVE_AUTO_SPEED).rem_euclid(1.0);
    let stepped = (raw * WAVE_AUTO_STEPS + 1.0e-6).floor() / WAVE_AUTO_STEPS;
    clamp_subpixel_offset(stepped.rem_euclid(1.0) as f32)
}

fn poll(state: &mut Gallery, t: f64, _tx: &mut Tx) -> bool {
    state.update_meters(t);
    let pulse = play_pulse_opacity_for(t as f32, rune::is_headless());
    if (state.play_pulse.get() - pulse).abs() > 1.0e-4 {
        state.play_pulse.set(pulse);
    }
    if state.tab == GalleryTab::Waveforms && state.wave_auto {
        let next = auto_scroll_phase(t);
        if (next - state.wave_scroll).abs() > 1.0e-4 {
            state.wave_scroll = next;
            return true;
        }
    }
    false
}

fn fader_db(fraction: f32) -> f32 {
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction >= UNITY_FADER_FRACTION {
        (fraction - UNITY_FADER_FRACTION) / (1.0 - UNITY_FADER_FRACTION) * 12.0
    } else {
        -60.0 + (fraction / UNITY_FADER_FRACTION) * 60.0
    }
}

fn view(state: &Gallery, _cx: &mut Cx<Gallery>) -> El {
    state.sync_live();
    let palette = skin::load_builtin_skin(state.theme);
    let p = &palette;
    let body = match state.tab {
        GalleryTab::Controls => controls_body(state, p),
        GalleryTab::Waveforms => waveforms_body(state, p),
        GalleryTab::Modules => modules::modules_body(state, p),
        GalleryTab::Morph => morph::morph_body(state, p),
        GalleryTab::Settings => showcase::settings_body(state, p),
    };
    col()
        .key("gallery-root")
        .w_full()
        .h_full()
        .fill(p.bg)
        .padding(16.0)
        .gap(12.0)
        .child(header(state, p))
        .child(body)
}

fn controls_body(state: &Gallery, p: &Palette) -> El {
    let first_screen = row()
        .key("gallery-body")
        .w_full()
        .h(BODY_H)
        .shrink_by(0.0)
        .gap(12.0)
        .child(left_column(state, p))
        .child(middle_column(state, p))
        .child(right_column(state, p));
    let content = col()
        .key("gallery-controls-content")
        .w_full()
        .min_w(0.0)
        .pr(12.0)
        .gap(12.0)
        .child(first_screen)
        .child(showcase::controls_extra(state, p));
    let viewport = col()
        .key("gallery-controls-viewport")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .on_layout_tx(|state: &mut Gallery, _rect: [f32; 4], tx: &mut Tx| {
            modules::apply_initial_scroll(state, tx, "gallery-controls-viewport");
        })
        .child(content);
    let scroller = with_scroll_bar::<Gallery>(
        p,
        &state.controls_scroll,
        "gallery-controls-viewport",
        "Scroll controls gallery",
        viewport,
    );
    col()
        .key("gallery-controls")
        .w_full()
        .h(BODY_H)
        .shrink_by(0.0)
        .child(scroller)
}

fn header(state: &Gallery, p: &Palette) -> El {
    let themes = ThemeId::ALL.into_iter().map(|theme_id| {
        popover_segmented_button::<Gallery, _>(
            p,
            format!("gallery-theme-{}", theme_id.name()),
            theme_id.name(),
            state.theme == theme_id,
            p.green,
            move |s: &mut Gallery| s.theme = theme_id,
        )
    });
    let tabs = [
        (
            "gallery-tab-controls",
            "CONTROLS",
            GalleryTab::Controls,
            state.tab == GalleryTab::Controls,
        ),
        (
            "gallery-tab-waveforms",
            "WAVEFORMS",
            GalleryTab::Waveforms,
            state.tab == GalleryTab::Waveforms,
        ),
        (
            "gallery-tab-modules",
            "MODULES",
            GalleryTab::Modules,
            state.tab == GalleryTab::Modules,
        ),
        (
            "gallery-tab-morph",
            "MORPH / GRID",
            GalleryTab::Morph,
            state.tab == GalleryTab::Morph,
        ),
        (
            "gallery-tab-settings",
            "SETTINGS",
            GalleryTab::Settings,
            state.tab == GalleryTab::Settings,
        ),
    ]
    .into_iter()
    .map(|(key, caption, tab, active)| {
        popover_segmented_button::<Gallery, _>(p, key, caption, active, p.green, move |s| {
            s.tab = tab
        })
    });
    row()
        .key("gallery-header")
        .w_full()
        .h(HEADER_H)
        .shrink_by(0.0)
        .items_center()
        .gap(8.0)
        .child(theme::label("SLKTR UI", TYPE_BRAND, 800.0, p.ink))
        .child(theme::label("HARDWARE GALLERY", 10.0, 750.0, p.muted))
        .child(palette_swatches(
            p,
            skin_palette_preview(state.theme),
            12.0,
            3.0,
        ))
        .child(el().w(1.0).h(18.0).shrink_by(0.0).fill(p.line))
        .child(row().items_center().gap(4.0).children(tabs))
        .child(spacer())
        .child(theme::label("PALETTE", 9.5, 750.0, p.dim))
        .child(row().items_center().gap(6.0).children(themes))
}

// ── Waveforms tab ────────────────────────────────────────────────────────────

const WAVE_MODES: [(WaveformMode, &str, &str); 4] = [
    (WaveformMode::Mono, "mono", "MONO"),
    (WaveformMode::Freq3Band, "freq3band", "FREQ 3-BAND"),
    (
        WaveformMode::StemComposite,
        "stemcomposite",
        "STEM COMPOSITE",
    ),
    (WaveformMode::StemSplit, "stemsplit", "STEM SPLIT"),
];

fn waveforms_body(state: &Gallery, p: &Palette) -> El {
    col()
        .key("gallery-waveforms")
        .w_full()
        .h(BODY_H)
        .shrink_by(0.0)
        .gap(10.0)
        .child(waveform_toolbar(state, p))
        .child(wave_stage(state, p))
        .child(waveform_showcase_row1(state, p))
        .child(waveform_showcase_row2(state, p))
}

fn toolbar_divider(p: &Palette) -> El {
    el().w(1.0).h(20.0).shrink_by(0.0).fill(p.line)
}

fn toolbar_section_label(p: &Palette, caption: &str) -> El {
    theme::label(caption, 9.0, 800.0, p.dim).shrink_by(0.0)
}

const WAVE_PRESETS: [(WaveformColorPreset, &str, &str); 5] = [
    (
        WaveformColorPreset::RgbClassic,
        "rgb-classic",
        "RGB CLASSIC",
    ),
    (
        WaveformColorPreset::Rekordbox3Band,
        "rekordbox",
        "REKORDBOX",
    ),
    (
        WaveformColorPreset::DubSoundSystem,
        "dub-sound",
        "DUB SOUND",
    ),
    (WaveformColorPreset::CoolSpectrum, "cool", "COOL"),
    (WaveformColorPreset::InfraredPop, "infrared", "INFRARED"),
];

fn waveform_toolbar(state: &Gallery, p: &Palette) -> El {
    let modes = WAVE_MODES.into_iter().map(|(mode, slug, caption)| {
        popover_segmented_button::<Gallery, _>(
            p,
            format!("gallery-wave-mode-{slug}"),
            caption,
            state.wave_mode == mode,
            p.green,
            move |s: &mut Gallery| s.wave_mode = mode,
        )
    });
    let styles = [
        (WaveformStyle::Continuous, "continuous", "CONTINUOUS"),
        (WaveformStyle::Bars, "bars", "BARS"),
    ]
    .into_iter()
    .map(|(style, slug, caption)| {
        popover_segmented_button::<Gallery, _>(
            p,
            format!("gallery-wave-style-{slug}"),
            caption,
            state.wave_style == style,
            p.blue,
            move |s: &mut Gallery| s.wave_style = style,
        )
    });
    let mutes = (0..4).map(|index| wave_mute_button(state, p, index));
    let solos = (0..4).map(|index| wave_solo_button(state, p, index));
    let presets = WAVE_PRESETS.into_iter().map(|(preset, slug, caption)| {
        popover_segmented_button::<Gallery, _>(
            p,
            format!("gallery-wave-color-{slug}"),
            caption,
            state.wave_color_preset == preset,
            p.violet,
            move |s: &mut Gallery| {
                s.wave_color_preset = preset;
                s.wave_colors = preset.colors();
            },
        )
    });
    let swatches = (0..4).map(|index| wave_color_swatch(state, p, index));
    let overridden = state.wave_colors != state.wave_color_preset.colors();

    let top_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(toolbar_section_label(p, "MODE"))
        .child(row().items_center().gap(4.0).children(modes))
        .child(toolbar_divider(p))
        .child(toolbar_section_label(p, "STYLE"))
        .child(row().items_center().gap(4.0).children(styles))
        .child(toolbar_divider(p))
        .child(toolbar_section_label(p, "MUTE"))
        .child(row().items_center().gap(4.0).children(mutes))
        .child(toolbar_section_label(p, "SOLO"))
        .child(row().items_center().gap(4.0).children(solos))
        .child(toolbar_divider(p))
        .child(popover_segmented_button::<Gallery, _>(
            p,
            "gallery-wave-ghost",
            "GHOST MUTED",
            state.wave_ghost,
            p.amber,
            |s: &mut Gallery| s.wave_ghost = !s.wave_ghost,
        ))
        .child(wave_ghost_control(state, p));

    let bottom_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(toolbar_section_label(p, "COLORS"))
        .child(row().items_center().gap(4.0).children(presets))
        .child(toolbar_divider(p))
        .child(toolbar_section_label(p, "LAYERS"))
        .child(row().items_center().gap(4.0).children(swatches))
        .child(popover_segmented_button::<Gallery, _>(
            p,
            "gallery-wave-reset",
            "RESET",
            overridden,
            p.amber,
            |s: &mut Gallery| s.wave_colors = s.wave_color_preset.colors(),
        ))
        .child(spacer())
        .child(toolbar_divider(p))
        .child(wave_scroll_control(state, p));

    theme::panel_col(p)
        .key("gallery-wave-toolbar")
        .w_full()
        .h(WAVE_TOOLBAR_H)
        .shrink_by(0.0)
        .px(12.0)
        .py(7.0)
        .gap(6.0)
        .child(top_row)
        .child(bottom_row)
}

/// One `[M]` or `[S]` toggle button for lane `index` of the waveform toolbar.
#[allow(clippy::too_many_arguments)]
fn wave_flag_button(
    state: &Gallery,
    p: &Palette,
    index: usize,
    slug: &'static str,
    letter: &'static str,
    active: bool,
    accent: Color,
    on_press: impl Fn(&mut Gallery) + 'static,
) -> El {
    let layer_color = state.wave_colors[index.min(3)];
    let layer_name = match state.wave_mode {
        WaveformMode::Mono => "full band",
        WaveformMode::Freq3Band => ["low", "mid", "high", "aux"][index],
        WaveformMode::StemComposite | WaveformMode::StemSplit => {
            ["drums", "bass", "vocals", "aux"][index]
        }
    };
    let verb = if letter == "M" { "Mute" } else { "Solo" };
    el().key(format!("gallery-wave-{slug}-{}", index + 1))
        .role("button")
        .label(format!("{verb} lane {} ({layer_name})", index + 1))
        .checked(active)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(24.0)
        .min_h(24.0)
        .px(5.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.well })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .on_press(move |s: &mut Gallery| on_press(s))
        .child(
            row()
                .items_center()
                .gap(3.0)
                .child(
                    el().size(6.0, 6.0)
                        .shrink_by(0.0)
                        .radius(1.0)
                        .fill(if active { p.well } else { layer_color }),
                )
                .child(theme::label(
                    &format!("{letter}{}", index + 1),
                    9.5,
                    800.0,
                    if active { p.well } else { p.ink },
                )),
        )
}

fn wave_mute_button(state: &Gallery, p: &Palette, index: usize) -> El {
    let muted = state.wave_muted[index];
    wave_flag_button(
        state,
        p,
        index,
        "mute",
        "M",
        muted,
        theme::RED,
        move |s: &mut Gallery| s.wave_muted[index] = !s.wave_muted[index],
    )
}

fn wave_solo_button(state: &Gallery, p: &Palette, index: usize) -> El {
    let soloed = state.wave_soloed[index];
    wave_flag_button(
        state,
        p,
        index,
        "solo",
        "S",
        soloed,
        theme::AMBER,
        move |s: &mut Gallery| s.wave_soloed[index] = !s.wave_soloed[index],
    )
}

/// Next preset colour for `layer`, cycling through all five presets for that layer.
fn next_preset_layer_color(layer: usize, current: Color) -> Color {
    let index = layer.min(3);
    let mut colors = [Color::TRANSPARENT; 5];
    for (slot, preset) in WaveformColorPreset::ALL.iter().enumerate() {
        colors[slot] = preset.colors()[index];
    }
    let position = colors
        .iter()
        .position(|&color| color == current)
        .unwrap_or(4);
    colors[(position + 1) % colors.len()]
}

/// Clickable per-layer colour swatch: shows the resolved layer colour and cycles through the
/// matching layer colour of each preset.
fn wave_color_swatch(state: &Gallery, p: &Palette, index: usize) -> El {
    let color = state.wave_colors[index];
    let layer_name = match state.wave_mode {
        WaveformMode::Mono => "full band",
        WaveformMode::Freq3Band => ["low", "mid", "high", "aux"][index],
        WaveformMode::StemComposite | WaveformMode::StemSplit => {
            ["drums", "bass", "vocals", "aux"][index]
        }
    };
    el().key(format!("gallery-wave-swatch-{}", index + 1))
        .role("button")
        .label(format!("Cycle layer {} color ({layer_name})", index + 1))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(24.0, 24.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(color)
        .border(1.0, p.line)
        .hover_border(p.ink)
        .center()
        .on_press(move |s: &mut Gallery| {
            s.wave_colors[index] = next_preset_layer_color(index, s.wave_colors[index]);
        })
        .child(theme::label(&format!("{}", index + 1), 9.0, 800.0, p.well))
}

/// Compact slider for the ghost muted opacity, `0..=60%` with a `25%` default. Drag or wheel
/// changes the value; double-click resets it to [`GHOST_MUTED_ALPHA`].
fn wave_ghost_control(state: &Gallery, p: &Palette) -> El {
    let alpha = clamp_ghost_alpha(state.wave_ghost_alpha);
    let fraction = (alpha / GHOST_ALPHA_MAX).clamp(0.0, 1.0);
    let track_y = (WAVE_GHOST_SLIDER_H - 4.0) * 0.5;
    let fill_w = ((WAVE_GHOST_SLIDER_W - 2.0) * fraction).max(0.0);
    let thumb_x = fraction * (WAVE_GHOST_SLIDER_W - WAVE_GHOST_THUMB_W);
    let thumb_y = (WAVE_GHOST_SLIDER_H - WAVE_GHOST_THUMB_H) * 0.5;
    let slider = el()
        .key("gallery-wave-ghost-alpha")
        .role("slider")
        .label("Ghost muted opacity")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(WAVE_GHOST_SLIDER_W, WAVE_GHOST_SLIDER_H)
        .shrink_by(0.0)
        .on_drag(|state: &mut Gallery, drag: &mut Drag, _| {
            if drag.w > 0.0 && drag.x.is_finite() {
                let fraction = (drag.x / drag.w).clamp(0.0, 1.0);
                state.wave_ghost_alpha = clamp_ghost_alpha(fraction * GHOST_ALPHA_MAX);
            }
        })
        .on_double_press(|state: &mut Gallery| {
            state.wave_ghost_alpha = GHOST_MUTED_ALPHA;
        })
        .child(
            el().absolute(0.0, track_y)
                .size(WAVE_GHOST_SLIDER_W, 4.0)
                .radius(1.0)
                .fill(p.well)
                .border(1.0, p.line),
        )
        .child(
            el().absolute(1.0, track_y + 1.0)
                .size(fill_w, 2.0)
                .radius(1.0)
                .fill(p.amber.alpha(0.75)),
        )
        .child(
            el().absolute(thumb_x, thumb_y)
                .size(WAVE_GHOST_THUMB_W, WAVE_GHOST_THUMB_H)
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.muted)
                .hover_fill(p.control_hover)
                .hover_border(p.ink)
                .center()
                .child(el().size(2.0, 6.0).fill(p.ink)),
        );
    let slider = wheel_edit::<Gallery>(
        slider,
        |_| false,
        |_| {},
        |state: &mut Gallery, notches: f32| {
            let fraction =
                (clamp_ghost_alpha(state.wave_ghost_alpha) / GHOST_ALPHA_MAX).clamp(0.0, 1.0);
            let moved = wheel_moved(fraction, notches * WHEEL_STEP, 0.0, 1.0);
            state.wave_ghost_alpha = clamp_ghost_alpha(moved * GHOST_ALPHA_MAX);
        },
    );
    row()
        .items_center()
        .gap(6.0)
        .child(toolbar_section_label(p, "OPACITY"))
        .child(slider)
        .child(theme::mono(
            format!("{:.0}%", alpha * 100.0),
            9.0,
            600.0,
            p.amber,
        ))
}

fn wave_scroll_control(state: &Gallery, p: &Palette) -> El {
    let fraction = clamp_subpixel_offset(state.wave_scroll);
    let track_y = (WAVE_SCROLL_SLIDER_H - 4.0) * 0.5;
    let fill_w = ((WAVE_SCROLL_SLIDER_W - 2.0) * fraction).max(0.0);
    let thumb_x = fraction * (WAVE_SCROLL_SLIDER_W - WAVE_SCROLL_THUMB_W);
    let thumb_y = (WAVE_SCROLL_SLIDER_H - WAVE_SCROLL_THUMB_H) * 0.5;
    let slider = el()
        .key("gallery-wave-scroll")
        .role("slider")
        .label("Waveform scroll phase")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(WAVE_SCROLL_SLIDER_W, WAVE_SCROLL_SLIDER_H)
        .shrink_by(0.0)
        .on_drag(|state: &mut Gallery, drag: &mut Drag, _| {
            if drag.w > 0.0 && drag.x.is_finite() {
                state.wave_scroll = clamp_subpixel_offset((drag.x / drag.w).clamp(0.0, 1.0));
                state.wave_auto = false;
            }
        })
        .on_double_press(|state: &mut Gallery| {
            state.wave_scroll = 0.0;
            state.wave_auto = false;
        })
        .child(
            el().absolute(0.0, track_y)
                .size(WAVE_SCROLL_SLIDER_W, 4.0)
                .radius(1.0)
                .fill(p.well)
                .border(1.0, p.line),
        )
        .child(
            el().absolute(1.0, track_y + 1.0)
                .size(fill_w, 2.0)
                .radius(1.0)
                .fill(p.green.alpha(0.7)),
        )
        .child(
            el().absolute(thumb_x, thumb_y)
                .size(WAVE_SCROLL_THUMB_W, WAVE_SCROLL_THUMB_H)
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.muted)
                .hover_fill(p.control_hover)
                .hover_border(p.ink)
                .center()
                .child(el().size(2.0, 8.0).fill(p.ink)),
        );
    let slider = wheel_edit::<Gallery>(
        slider,
        |_| false,
        |_| {},
        |state: &mut Gallery, notches: f32| {
            let moved = wheel_moved(state.wave_scroll, notches * WHEEL_STEP, 0.0, 0.9999);
            state.wave_scroll = clamp_subpixel_offset(moved);
            state.wave_auto = false;
        },
    );
    row()
        .items_center()
        .gap(6.0)
        .child(toolbar_section_label(p, "SCROLL"))
        .child(slider)
        .child(theme::mono(format!("{fraction:.3}"), 9.0, 600.0, p.dim))
        .child(popover_segmented_button::<Gallery, _>(
            p,
            "gallery-wave-auto",
            "AUTO",
            state.wave_auto,
            p.green,
            |s: &mut Gallery| s.wave_auto = !s.wave_auto,
        ))
}

fn wave_mode_title(mode: WaveformMode) -> &'static str {
    match mode {
        WaveformMode::Mono => "MONO",
        WaveformMode::Freq3Band => "FREQ 3-BAND",
        WaveformMode::StemComposite => "STEM COMPOSITE",
        WaveformMode::StemSplit => "STEM SPLIT",
    }
}

fn wave_style_title(style: WaveformStyle) -> &'static str {
    match style {
        WaveformStyle::Continuous => "CONTINUOUS",
        WaveformStyle::Bars => "BARS",
    }
}

fn wave_layer_names(mode: WaveformMode) -> &'static [&'static str] {
    match mode {
        WaveformMode::Mono => &["FULL BAND"],
        WaveformMode::Freq3Band => &["LOW", "MID", "HIGH"],
        WaveformMode::StemComposite | WaveformMode::StemSplit => {
            &["DRUMS", "BASS", "VOCALS", "AUX"]
        }
    }
}

fn mode_layer_count(mode: WaveformMode) -> usize {
    match mode {
        WaveformMode::Mono => 1,
        WaveformMode::Freq3Band => 3,
        WaveformMode::StemComposite | WaveformMode::StemSplit => 4,
    }
}

fn wave_layer_color(p: &Palette, mode: WaveformMode, index: usize, layers: [Color; 4]) -> Color {
    match mode {
        WaveformMode::Mono => p.green,
        _ => layers[index.min(3)],
    }
}

fn wave_legend(
    p: &Palette,
    mode: WaveformMode,
    muted: [bool; 4],
    layers: [Color; 4],
    soloed: [bool; 4],
) -> El {
    let names = wave_layer_names(mode);
    let entries: Vec<(Color, String, bool)> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let flag = if muted[index] {
                " MUTE"
            } else if mode == WaveformMode::StemSplit && soloed[index] {
                " SOLO"
            } else {
                ""
            };
            (
                wave_layer_color(p, mode, index, layers),
                format!("{} {name}{flag}", index + 1),
                muted[index],
            )
        })
        .collect();
    let per_row = if entries.len() > 3 {
        2
    } else {
        entries.len().max(1)
    };
    col()
        .key("gallery-wave-legend")
        .w_full()
        .gap(4.0)
        .children(entries.chunks(per_row).map(|chunk| {
            row().items_center().gap(10.0).children(chunk.iter().map(
                |(color, caption, is_muted)| {
                    row()
                        .items_center()
                        .gap(4.0)
                        .child(
                            el().size(8.0, 8.0)
                                .radius(1.0)
                                .shrink_by(0.0)
                                .fill(if *is_muted { p.line } else { *color }),
                        )
                        .child(theme::label(
                            caption,
                            8.5,
                            700.0,
                            if *is_muted { p.dim } else { p.muted },
                        ))
                },
            ))
        }))
}

fn wave_stage(state: &Gallery, p: &Palette) -> El {
    let columns = match state.wave_mode {
        WaveformMode::Mono | WaveformMode::Freq3Band => stage_freq_columns(),
        WaveformMode::StemComposite | WaveformMode::StemSplit => stage_stem_columns(),
    };
    let canvas = wave_canvas(
        state.theme,
        WaveParams {
            columns,
            visible_columns: WAVE_STAGE_VISIBLE,
            subpixel_offset: state.wave_scroll,
            playhead_fraction: Some(0.5),
            mode: state.wave_mode,
            style: state.wave_style,
            muted: state.wave_muted,
            soloed: state.wave_soloed,
            ghost_muted: state.wave_ghost,
            ghost_alpha: state.wave_ghost_alpha,
            layers: state.wave_colors,
        },
    );
    let mode_title = wave_mode_title(state.wave_mode);
    let style_title = wave_style_title(state.wave_style);
    let label = format!("Waveform live stage: {mode_title}, {style_title}");
    let well = wave_well(p, "gallery-wave-stage-well", label, canvas)
        .grow(1.0)
        .h_full()
        .min_w(0.0);

    let active_layers = mode_layer_count(state.wave_mode);
    let any_muted = state.wave_muted[..active_layers].iter().any(|muted| *muted);
    let any_solo =
        state.wave_mode == WaveformMode::StemSplit && state.wave_soloed.iter().any(|solo| *solo);
    let ghost_percent = clamp_ghost_alpha(state.wave_ghost_alpha) * 100.0;
    let state_hint = if any_solo {
        "Solo dims non-soloed lanes.".to_owned()
    } else if any_muted && state.wave_ghost {
        format!("Muted layers ghost at {ghost_percent:.0}% opacity.")
    } else if any_muted {
        "Muted layers are hidden.".to_owned()
    } else {
        "Playhead dims the played side.".to_owned()
    };
    let info = col()
        .key("gallery-wave-stage-info")
        .w(WAVE_STAGE_INFO_W)
        .min_w(WAVE_STAGE_INFO_W)
        .h_full()
        .shrink_by(0.0)
        .gap(5.0)
        .child(
            row()
                .items_center()
                .gap(5.0)
                .child(el().size(6.0, 6.0).radius(1.0).fill(if state.wave_auto {
                    p.green
                } else {
                    p.dim
                }))
                .child(theme::label(
                    if state.wave_auto {
                        "LIVE STAGE · AUTO"
                    } else {
                        "LIVE STAGE · HOLD"
                    },
                    9.0,
                    800.0,
                    p.muted,
                )),
        )
        .child(theme::label(mode_title, TYPE_PANEL_TITLE, 800.0, p.ink))
        .child(theme::mono(
            format!(
                "{style_title} · {:.3} col",
                clamp_subpixel_offset(state.wave_scroll)
            ),
            9.0,
            600.0,
            p.dim,
        ))
        .child(wave_legend(
            p,
            state.wave_mode,
            state.wave_muted,
            state.wave_colors,
            state.wave_soloed,
        ))
        .child(spacer())
        .child(theme::label(&state_hint, 8.5, 600.0, p.dim));

    theme::panel_col(p)
        .key("gallery-wave-stage")
        .w_full()
        .h(WAVE_STAGE_H)
        .shrink_by(0.0)
        .px(14.0)
        .py(12.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(12.0)
                .child(info)
                .child(well),
        )
}

fn wave_card(p: &Palette, key: &'static str, title: &str, hint: &str) -> El {
    theme::panel_col(p)
        .key(key)
        .w(WAVE_CARD_W)
        .min_w(WAVE_CARD_W)
        .h(WAVE_CARD_H)
        .shrink_by(0.0)
        .px(14.0)
        .py(12.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(theme::label(title, 10.0, 800.0, p.muted))
                .child(spacer())
                .child(theme::label(hint, 9.0, 600.0, p.dim)),
        )
}

fn wave_pair_row(left: El, right: El) -> El {
    row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(left)
        .child(right)
}

fn wave_mini_col(p: &Palette, caption: &str, well: El) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(5.0)
        .child(theme::label(caption, 8.5, 750.0, p.dim).shrink_by(0.0))
        .child(well.w_full().grow(1.0).min_h(0.0))
}

fn waveform_showcase_row1(state: &Gallery, p: &Palette) -> El {
    let mini = mini_freq_columns();
    let mono_cont = wave_canvas(
        state.theme,
        WaveParams {
            columns: mini,
            visible_columns: WAVE_MINI_VISIBLE,
            subpixel_offset: state.wave_scroll,
            playhead_fraction: Some(0.5),
            mode: WaveformMode::Mono,
            style: WaveformStyle::Continuous,
            muted: [false; 4],
            soloed: [false; 4],
            ghost_muted: true,
            ghost_alpha: state.wave_ghost_alpha,
            layers: state.wave_colors,
        },
    );
    let mono_bars = wave_canvas(
        state.theme,
        WaveParams {
            columns: mini,
            visible_columns: WAVE_MINI_VISIBLE,
            subpixel_offset: state.wave_scroll,
            playhead_fraction: Some(0.5),
            mode: WaveformMode::Mono,
            style: WaveformStyle::Bars,
            muted: [false; 4],
            soloed: [false; 4],
            ghost_muted: true,
            ghost_alpha: state.wave_ghost_alpha,
            layers: state.wave_colors,
        },
    );
    let freq_full = wave_canvas(
        state.theme,
        WaveParams {
            columns: mini,
            visible_columns: WAVE_MINI_VISIBLE,
            subpixel_offset: state.wave_scroll,
            playhead_fraction: Some(0.5),
            mode: WaveformMode::Freq3Band,
            style: WaveformStyle::Continuous,
            muted: [false; 4],
            soloed: [false; 4],
            ghost_muted: true,
            ghost_alpha: state.wave_ghost_alpha,
            layers: state.wave_colors,
        },
    );
    let mut killed_mutes = [false; 4];
    killed_mutes[1] = true;
    let freq_killed = wave_canvas(
        state.theme,
        WaveParams {
            columns: mini,
            visible_columns: WAVE_MINI_VISIBLE,
            subpixel_offset: state.wave_scroll,
            playhead_fraction: Some(0.5),
            mode: WaveformMode::Freq3Band,
            style: WaveformStyle::Continuous,
            muted: killed_mutes,
            soloed: [false; 4],
            ghost_muted: true,
            ghost_alpha: state.wave_ghost_alpha,
            layers: state.wave_colors,
        },
    );
    let ghost_percent = clamp_ghost_alpha(state.wave_ghost_alpha) * 100.0;
    let killed_hint = format!("MID MUTED · GHOST {ghost_percent:.0}%");
    let killed_label =
        format!("3-band waveform with the mid band muted as a {ghost_percent:.0} percent ghost");

    let mono_card = wave_card(
        p,
        "gallery-wave-card-mono",
        "MONO",
        "continuous vs bars · played left dimmed",
    )
    .child(wave_pair_row(
        wave_mini_col(
            p,
            "CONTINUOUS",
            wave_well(
                p,
                "gallery-wave-mono-continuous",
                "Mono waveform, continuous columns",
                mono_cont,
            ),
        ),
        wave_mini_col(
            p,
            "BARS",
            wave_well(
                p,
                "gallery-wave-mono-bars",
                "Mono waveform, spaced bars",
                mono_bars,
            ),
        ),
    ));

    let freq_card = wave_card(
        p,
        "gallery-wave-card-freq",
        "FREQ 3-BAND",
        "dominant peak · RMS cores · mid muted",
    )
    .child(wave_pair_row(
        wave_mini_col(
            p,
            "FULL 3-BAND · CONTINUOUS",
            wave_well(
                p,
                "gallery-wave-freq-full",
                "3-band waveform, low mid and high overlaid",
                freq_full,
            ),
        ),
        wave_mini_col(
            p,
            &killed_hint,
            wave_well(p, "gallery-wave-freq-killed", killed_label, freq_killed),
        ),
    ));

    row()
        .key("gallery-wave-row-mono-freq")
        .w_full()
        .h(WAVE_CARD_H)
        .shrink_by(0.0)
        .gap(12.0)
        .child(mono_card)
        .child(freq_card)
}

fn waveform_showcase_row2(state: &Gallery, p: &Palette) -> El {
    let stems = card_stem_columns();
    let composite = wave_canvas(
        state.theme,
        WaveParams {
            columns: stems,
            visible_columns: WAVE_CARD_STEM_VISIBLE,
            subpixel_offset: state.wave_scroll,
            playhead_fraction: Some(0.5),
            mode: WaveformMode::StemComposite,
            style: state.wave_style,
            muted: state.wave_muted,
            soloed: [false; 4],
            ghost_muted: state.wave_ghost,
            ghost_alpha: state.wave_ghost_alpha,
            layers: state.wave_colors,
        },
    );
    let split = wave_canvas(
        state.theme,
        WaveParams {
            columns: stems,
            visible_columns: WAVE_CARD_STEM_VISIBLE,
            subpixel_offset: state.wave_scroll,
            playhead_fraction: Some(0.5),
            mode: WaveformMode::StemSplit,
            style: state.wave_style,
            muted: state.wave_muted,
            soloed: state.wave_soloed,
            ghost_muted: state.wave_ghost,
            ghost_alpha: state.wave_ghost_alpha,
            layers: state.wave_colors,
        },
    );
    let style_word = match state.wave_style {
        WaveformStyle::Continuous => "continuous",
        WaveformStyle::Bars => "bars",
    };
    let composite_hint = format!("4-stem single-lane overlay · {style_word}");
    let composite_card = wave_card(
        p,
        "gallery-wave-card-stems",
        "STEM COMPOSITE",
        &composite_hint,
    )
    .child(
        wave_well(
            p,
            "gallery-wave-stem-composite",
            "Stem composite waveform, drums bass vocals and aux overlaid",
            composite,
        )
        .w_full()
        .grow(1.0)
        .min_h(0.0),
    );
    let split_card = wave_card(
        p,
        "gallery-wave-card-split",
        "STEM SPLIT",
        "[M] mute · [S] solo · 4 micro-lanes",
    )
    .child(
        wave_well(
            p,
            "gallery-wave-stem-split",
            "Stem split waveform, four micro-lanes with mute and solo badges",
            split,
        )
        .w_full()
        .grow(1.0)
        .min_h(0.0),
    );

    row()
        .key("gallery-wave-row-stems")
        .w_full()
        .h(WAVE_CARD_H)
        .shrink_by(0.0)
        .gap(12.0)
        .child(composite_card)
        .child(split_card)
}

#[derive(Clone, Copy)]
struct WaveParams {
    columns: &'static [WaveformColumn],
    visible_columns: usize,
    subpixel_offset: f32,
    playhead_fraction: Option<f32>,
    mode: WaveformMode,
    style: WaveformStyle,
    muted: [bool; 4],
    soloed: [bool; 4],
    ghost_muted: bool,
    ghost_alpha: f32,
    layers: [Color; 4],
}

fn wave_canvas(theme: ThemeId, params: WaveParams) -> El {
    canvas_with(move |[width, height], _scale| {
        let p = theme::palette(theme);
        let spec = WaveformSpec {
            columns: params.columns,
            subpixel_offset: params.subpixel_offset,
            visible_columns: params.visible_columns,
            playhead_fraction: params.playhead_fraction,
            mode: params.mode,
            style: params.style,
            gains: [1.0; 4],
            muted: params.muted,
            soloed: params.soloed,
            ghost_muted: params.ghost_muted,
            ghost_alpha: params.ghost_alpha,
            accent: p.green,
            layers: params.layers,
            ink: p.ink,
            well: p.well,
            line: p.line,
        };
        draw_waveform(Shape::new(), width, height, &spec)
    })
    .inert()
}

fn wave_well(p: &Palette, key: &'static str, label: impl Into<String>, canvas: El) -> El {
    el().key(key)
        .role("img")
        .label(label)
        .fill(p.well)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .clip_rounded(HARDWARE_RADIUS)
        .child(canvas.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)))
}

// ── Deterministic synthetic music for the waveform showcase ───────────────────

#[derive(Clone, Copy)]
struct MusicalPhrase {
    kick: f32,
    snare: f32,
    hats: f32,
    bass: f32,
    vocal: f32,
    pad: f32,
    rim: f32,
    air: f32,
}

fn smoothstep(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

fn phrase_gate(position: f32, start: f32, end: f32, fade: f32) -> f32 {
    smoothstep((position - start) / fade) * smoothstep((end - position) / fade)
}

/// One column of a two-bar, 4/4 demo loop: four-on-the-floor kick with a ghost pickup, backbeat
/// snare, sixteenth-note hats, pulsing bass, gated vocal sustain, pad bed and syncopated rims.
fn phrase_at(index: usize, visible: usize) -> MusicalPhrase {
    let position = index as f32 / visible.max(1) as f32;
    let beats = position * 8.0;
    let beat_index = beats.floor() as usize;
    let beat_frac = beats.fract();
    let in_bar = beat_index % 4;

    let kick_body = (-beat_frac * 4.2).exp()
        * if in_bar == 0 || in_bar == 2 {
            1.0
        } else {
            0.84
        };
    let ghost_kick = if in_bar == 3 {
        (-(beat_frac - 0.72).abs() * 20.0).exp() * 0.42
    } else {
        0.0
    };
    let kick = (kick_body + ghost_kick).clamp(0.0, 1.0);
    let snare = if in_bar == 1 || in_bar == 3 {
        (-beat_frac * 6.0).exp() * 0.94
    } else {
        0.0
    };

    let sixteenth = position * 32.0;
    let sixteenth_step = sixteenth.floor() as usize;
    let hat_env = (-sixteenth.fract() * 8.5).exp();
    let hat_accent = if sixteenth_step % 2 == 1 { 0.95 } else { 0.58 };
    let hat_open = if sixteenth_step % 8 == 7 { 0.72 } else { 1.0 };
    let hats = (hat_env * hat_accent * hat_open).clamp(0.0, 1.0);

    let bass_accent = if in_bar == 0 || in_bar == 2 {
        0.96
    } else {
        0.74
    };
    let bass = (((-beat_frac * 1.8).exp() * 0.86 + 0.14) * bass_accent).clamp(0.0, 1.0);

    let vocal_gate = phrase_gate(position, 0.16, 0.86, 0.10);
    let syllable = 0.74 + 0.24 * (position * 20.0).sin().abs();
    let vibrato = 0.88 + 0.12 * (position * 46.0).sin();
    let vocal = (vocal_gate * syllable * vibrato).clamp(0.0, 1.0);

    let pad_gate = phrase_gate(position, 0.02, 0.98, 0.14);
    let pad =
        (pad_gate * (0.62 + 0.30 * (position * std::f32::consts::TAU).sin().abs())).clamp(0.0, 1.0);

    let rim = if sixteenth_step % 8 == 2 || sixteenth_step % 8 == 5 {
        (-sixteenth.fract() * 11.0).exp() * 0.82
    } else {
        0.0
    };
    let air = (hats * 0.45 + pad * 0.35 * (position * 32.0).sin().abs()).clamp(0.0, 1.0);

    MusicalPhrase {
        kick,
        snare,
        hats,
        bass,
        vocal,
        pad,
        rim,
        air,
    }
}

fn to_u8(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Builds `visible` columns plus one trailing duplicate of column 0 so the fixed grid loops
/// seamlessly when the fractional sub-pixel offset wraps back to zero.
///
/// Slots: `0` full-band mix, `1` Low (kick/sub), `2` Mid (snare/bass body/vocal), `3` High
/// (hats/vocal air).
fn synthetic_freq(visible: usize) -> Vec<WaveformColumn> {
    let visible = visible.max(1);
    let mut columns: Vec<WaveformColumn> = (0..visible)
        .map(|index| {
            let phrase = phrase_at(index, visible);
            let full_peak = (phrase.kick * 0.98)
                .max(phrase.snare * 0.90)
                .max(phrase.vocal * 0.74)
                .max(phrase.bass * 0.80)
                .max(phrase.hats * 0.52)
                .max(phrase.pad * 0.46);
            // The body sits clearly inside the peak envelope: raw RMS is capped near 62% of the
            // peak so the square-root curve leaves a readable peak-only rim around a bright core.
            let full_rms = ((phrase.kick * 0.44
                + phrase.snare * 0.38
                + phrase.bass * 0.32
                + phrase.vocal * 0.34
                + phrase.pad * 0.20
                + phrase.hats * 0.14)
                * 0.62)
                .min(full_peak * 0.62);
            let low_peak = (phrase.kick * 0.98).max(phrase.bass * 0.76);
            let low_rms = (phrase.kick * 0.42 + phrase.bass * 0.28).min(low_peak * 0.62);
            let mid_peak = (phrase.snare * 0.94)
                .max(phrase.bass * 0.72)
                .max(phrase.vocal * 0.56);
            let mid_rms = (phrase.snare * 0.38 + phrase.bass * 0.26 + phrase.vocal * 0.24)
                .min(mid_peak * 0.60);
            let high_peak = (phrase.hats * 0.94)
                .max(phrase.vocal * 0.46)
                .max(phrase.air * 0.82);
            let high_rms = (phrase.hats * 0.30 + phrase.vocal * 0.24 + phrase.air * 0.30)
                .min(high_peak * 0.58);
            WaveformColumn {
                peaks: [
                    to_u8(full_peak),
                    to_u8(low_peak),
                    to_u8(mid_peak),
                    to_u8(high_peak),
                ],
                rms: [
                    to_u8(full_rms),
                    to_u8(low_rms),
                    to_u8(mid_rms),
                    to_u8(high_rms),
                ],
            }
        })
        .collect();
    let first = columns[0];
    columns.push(first);
    columns
}

/// Builds `visible` stem columns plus one trailing duplicate of column 0.
///
/// Slots: `0` Drums (kick/snare spikes), `1` Bass (fat per-beat lobes), `2` Vocals (smooth swell),
/// `3` Aux (pad bed plus syncopated rims and air).
fn synthetic_stem(visible: usize) -> Vec<WaveformColumn> {
    let visible = visible.max(1);
    let mut columns: Vec<WaveformColumn> = (0..visible)
        .map(|index| {
            let phrase = phrase_at(index, visible);
            let drums_peak = (phrase.kick * 0.98)
                .max(phrase.snare * 0.94)
                .max(phrase.hats * 0.30)
                .max(phrase.rim * 0.24);
            let drums_rms =
                (phrase.kick * 0.46 + phrase.snare * 0.40 + phrase.hats * 0.10 + phrase.rim * 0.08)
                    .min(drums_peak * 0.62);
            let bass_peak = (phrase.bass * 0.84).min(1.0);
            let bass_rms = bass_peak * (0.54 + 0.06 * (index as f32 * 0.9).sin());
            let vocals_peak = (phrase.vocal * 0.90).min(1.0);
            let vocals_rms = vocals_peak * 0.56;
            let aux_peak = (phrase.pad * 0.48 + phrase.rim * 0.52 + phrase.air * 0.26).min(1.0);
            let aux_rms =
                (phrase.pad * 0.30 + phrase.rim * 0.20 + phrase.air * 0.16).min(aux_peak * 0.58);
            WaveformColumn {
                peaks: [
                    to_u8(drums_peak),
                    to_u8(bass_peak),
                    to_u8(vocals_peak),
                    to_u8(aux_peak),
                ],
                rms: [
                    to_u8(drums_rms),
                    to_u8(bass_rms),
                    to_u8(vocals_rms),
                    to_u8(aux_rms),
                ],
            }
        })
        .collect();
    let first = columns[0];
    columns.push(first);
    columns
}

fn stage_freq_columns() -> &'static [WaveformColumn] {
    static COLUMNS: OnceLock<Vec<WaveformColumn>> = OnceLock::new();
    COLUMNS.get_or_init(|| synthetic_freq(WAVE_STAGE_VISIBLE))
}

fn stage_stem_columns() -> &'static [WaveformColumn] {
    static COLUMNS: OnceLock<Vec<WaveformColumn>> = OnceLock::new();
    COLUMNS.get_or_init(|| synthetic_stem(WAVE_STAGE_VISIBLE))
}

fn mini_freq_columns() -> &'static [WaveformColumn] {
    static COLUMNS: OnceLock<Vec<WaveformColumn>> = OnceLock::new();
    COLUMNS.get_or_init(|| synthetic_freq(WAVE_MINI_VISIBLE))
}

fn card_stem_columns() -> &'static [WaveformColumn] {
    static COLUMNS: OnceLock<Vec<WaveformColumn>> = OnceLock::new();
    COLUMNS.get_or_init(|| synthetic_stem(WAVE_CARD_STEM_VISIBLE))
}

fn left_column(state: &Gallery, p: &Palette) -> El {
    col()
        .key("gallery-left")
        .w(600.0)
        .min_w(600.0)
        .h_full()
        .gap(12.0)
        .child(knobs_panel(state, p))
        .child(faders_panel(state, p))
}

fn middle_column(state: &Gallery, p: &Palette) -> El {
    col()
        .key("gallery-middle")
        .w(360.0)
        .min_w(360.0)
        .h_full()
        .gap(12.0)
        .child(meters_panel(state, p))
        .child(popover_card(state, p))
}

fn right_column(state: &Gallery, p: &Palette) -> El {
    col()
        .key("gallery-right")
        .w(332.0)
        .min_w(332.0)
        .h_full()
        .gap(12.0)
        .child(buttons_panel(state, p))
        .child(scroll_panel(state, p))
}

fn panel(p: &Palette, key: &'static str, height: f32) -> El {
    theme::panel_col(p)
        .key(key)
        .w_full()
        .h(height)
        .shrink_by(0.0)
        .gap(10.0)
}

fn panel_header(p: &Palette, title: &str, hint: &str) -> El {
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(theme::label(title, 10.0, 800.0, p.muted))
        .child(spacer())
        .child(theme::label(hint, 9.0, 600.0, p.dim))
}

fn interactive_main_knob(el: El, index: usize, caption: &'static str, reset: f32) -> El {
    wheel_edit::<Gallery>(
        el.key(format!("gallery-knob-{index}"))
            .role("slider")
            .label(caption)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .on_drag(move |state: &mut Gallery, drag: &mut Drag, _| {
                if drag.phase == Phase::Down {
                    drag.data = state.knobs[index];
                }
                state.knobs[index] = (drag.data - drag.dy / 150.0).clamp(0.0, 1.0);
            })
            .on_double_press(move |state: &mut Gallery| state.knobs[index] = reset),
        |_| false,
        |_| {},
        move |state: &mut Gallery, notches: f32| {
            state.knobs[index] = wheel_moved(state.knobs[index], notches * WHEEL_STEP, 0.0, 1.0);
        },
    )
}

fn interactive_compact_knob(el: El, index: usize, caption: &'static str, reset: f32) -> El {
    wheel_edit::<Gallery>(
        el.key(format!("gallery-compact-{index}"))
            .role("slider")
            .label(caption)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .on_drag(move |state: &mut Gallery, drag: &mut Drag, _| {
                if drag.phase == Phase::Down {
                    drag.data = state.compact[index];
                }
                state.compact[index] = (drag.data - drag.dy / 150.0).clamp(0.0, 1.0);
            })
            .on_double_press(move |state: &mut Gallery| state.compact[index] = reset),
        |_| false,
        |_| {},
        move |state: &mut Gallery, notches: f32| {
            state.compact[index] =
                wheel_moved(state.compact[index], notches * WHEEL_STEP, 0.0, 1.0);
        },
    )
}

fn knobs_panel(state: &Gallery, p: &Palette) -> El {
    let specs = [
        (
            KnobSpec::new(state.knobs[0], p.green, 56.0),
            "DEFAULT",
            format!("{:.2}", state.knobs[0]),
            0.62,
            false,
        ),
        (
            KnobSpec {
                arc: KnobArc::Unipolar,
                ..KnobSpec::new(state.knobs[1], p.amber, 56.0)
            },
            "UNIPOLAR",
            format!("{:.2}", state.knobs[1]),
            0.68,
            false,
        ),
        (
            KnobSpec {
                arc: KnobArc::Bipolar,
                center_detent: true,
                ..KnobSpec::new(state.knobs[2], p.blue, 56.0)
            },
            "BIPOLAR",
            format!("{:.2}", state.knobs[2]),
            0.66,
            false,
        ),
        (
            KnobSpec {
                arc: KnobArc::Range {
                    start: 0.25,
                    end: 0.75,
                },
                ..KnobSpec::new(state.knobs[3], p.violet, 56.0)
            },
            "RANGE",
            format!("{:.2}", state.knobs[3]),
            0.50,
            false,
        ),
        (
            KnobSpec::new(state.knobs[4], p.learn, 56.0),
            "MIDI LEARN",
            "LEARN".to_owned(),
            0.42,
            true,
        ),
    ];
    let main_knobs =
        row()
            .w_full()
            .items_start()
            .gap(8.0)
            .children(specs.into_iter().enumerate().map(
                |(index, (spec, caption, value, reset, learn))| {
                    let study = knob_layout_view::<Gallery>(
                        p,
                        spec,
                        caption,
                        value,
                        KnobLayout::Stacked(88.0),
                    );
                    let study = if learn {
                        slktr_ui::learn::learn_overlay(study, p.learn)
                    } else {
                        study
                    };
                    interactive_main_knob(study, index, caption, reset)
                },
            ));

    let compact_captions = ["CMP BI", "CMP RANGE"];
    let compact = row().items_center().gap(10.0).children((0..2).map(|index| {
        let spec = if index == 0 {
            KnobSpec {
                arc: KnobArc::Bipolar,
                center_detent: true,
                ..KnobSpec::new(state.compact[index], p.amber, 44.0)
            }
        } else {
            KnobSpec {
                arc: KnobArc::Range {
                    start: 0.25,
                    end: 0.75,
                },
                ..KnobSpec::new(state.compact[index], p.violet, 44.0)
            }
        };
        let dial = knob_dial::<Gallery>(p, spec);
        let stack = stacked_compact_stack::<Gallery>(
            p,
            dial,
            compact_captions[index],
            format!("{:.2}", state.compact[index]),
            88.0,
        );
        let reset = if index == 0 { 0.36 } else { 0.50 };
        interactive_compact_knob(stack, index, compact_captions[index], reset)
    }));

    let (range_lo, range_hi) = knob_arc_angles(
        state.knobs[3],
        KnobArc::Range {
            start: 0.25,
            end: 0.75,
        },
    )
    .unwrap_or((0.0, 0.0));
    let info = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(theme::label("KNOB SPEC", 9.5, 800.0, p.muted))
        .child(theme::label(
            "Arcs, detents and learn are opt-in over the v0.2.0 dial.",
            9.0,
            600.0,
            p.dim,
        ))
        .child(theme::mono(
            format!("RANGE {range_lo:.2} .. {range_hi:.2} rad  ·  SWEEP {KNOB_SWEEP:.2} rad"),
            8.5,
            600.0,
            p.dim,
        ));

    panel(p, "gallery-knobs", 244.0)
        .child(panel_header(
            p,
            "ROTARY KNOBS",
            "drag · wheel · double-click resets",
        ))
        .child(main_knobs)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(12.0)
                .child(compact)
                .child(info),
        )
}

fn faders_panel(state: &Gallery, p: &Palette) -> El {
    let accents = [p.band_colors[0], p.band_colors[1], p.band_colors[2]];
    let captions = ["LOW", "MID", "HIGH"];
    let faders = row().items_center().gap(14.0).children((0..3).map(|index| {
        let track = vertical_fader_track::<Gallery>(
            p,
            accents[index],
            &state.fader_fill[index],
            &state.fader_thumb[index],
            UNITY_FADER_FRACTION,
        );
        let root = el()
            .key(format!("gallery-fader-{index}"))
            .role("slider")
            .label(format!("Band {} gain", captions[index]))
            .focusable(true)
            .cursor(Cursor::Pointer)
            .size(64.0, FADER_HEIGHT)
            .shrink_by(0.0)
            .on_drag(move |state: &mut Gallery, drag: &mut Drag, _| {
                if drag.phase == Phase::Down {
                    drag.data = state.faders[index];
                }
                let travel = if drag.h > 1.0 {
                    drag.h
                } else {
                    BAND_FADER_TRAVEL
                };
                state.faders[index] = (drag.data - drag.dy / travel).clamp(0.0, 1.0);
            })
            .on_double_press(move |state: &mut Gallery| {
                state.faders[index] = UNITY_FADER_FRACTION;
            })
            .child(track);
        let root = wheel_edit::<Gallery>(
            root,
            |_| false,
            |_| {},
            move |state: &mut Gallery, notches: f32| {
                state.faders[index] =
                    wheel_moved(state.faders[index], notches * WHEEL_STEP, 0.0, 1.0);
            },
        );
        let db = fader_db(state.faders[index]);
        col()
            .items_center()
            .gap(5.0)
            .child(root)
            .child(theme::label(captions[index], 10.5, 700.0, p.muted))
            .child(theme::mono(format!("{db:.1} dB"), 10.0, 600.0, p.dim))
    }));

    let fraction = (state.crossfader + 1.0) * 0.5;
    let slider = el()
        .key("gallery-crossfader")
        .role("slider")
        .label("Crossfader, minus one Deck A to plus one Deck B")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(crossfader_travel(), CROSSFADER_SLIDER_H)
        .shrink_by(0.0)
        .on_drag(|state: &mut Gallery, drag: &mut Drag, _| {
            if drag.w > 0.0 {
                state.crossfader = crossfader_position_at(drag.x, drag.w);
            }
        })
        .on_double_press(|state: &mut Gallery| state.crossfader = 0.0)
        .children(crossfader_track_children::<Gallery>(
            p,
            fraction,
            state.auto_crossfade,
            state.auto_crossfade,
            &state.crossfader_thumb,
        ));
    let slider = wheel_edit::<Gallery>(
        slider,
        |_| false,
        |_| {},
        |state: &mut Gallery, notches: f32| {
            let position = (state.crossfader + 1.0) * 0.5;
            let next = wheel_moved(position, notches * WHEEL_STEP, 0.0, 1.0);
            state.crossfader = next * 2.0 - 1.0;
        },
    );
    let a_active = state.crossfader <= -0.999;
    let b_active = state.crossfader >= 0.999;
    let center = col()
        .w(crossfader_travel())
        .min_w(crossfader_travel())
        .h(CROSSFADER_WIDGET_H)
        .justify_center()
        .items_center()
        .shrink_by(0.0)
        .child(slider);
    let widget = row()
        .w(CROSSFADER_TOTAL_W)
        .min_w(CROSSFADER_TOTAL_W)
        .h(CROSSFADER_WIDGET_H)
        .min_h(CROSSFADER_WIDGET_H)
        .shrink_by(0.0)
        .items_center()
        .gap(CROSSFADER_GAP)
        .child(
            crossfader_side_button_face(
                p,
                "gallery-xf-a",
                "A",
                "Auto-crossfade to Deck A",
                a_active,
                p.deck_a,
                false,
            )
            .on_press(|state: &mut Gallery| state.crossfader = -1.0),
        )
        .child(center)
        .child(
            crossfader_side_button_face(
                p,
                "gallery-xf-b",
                "B",
                "Auto-crossfade to Deck B",
                b_active,
                p.deck_b,
                false,
            )
            .on_press(|state: &mut Gallery| state.crossfader = 1.0),
        );
    let cross_col = col()
        .w(CROSSFADER_TOTAL_W)
        .min_w(CROSSFADER_TOTAL_W)
        .items_center()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .items_center()
                .child(theme::label("CROSSFADER", 9.5, 800.0, p.muted))
                .child(spacer())
                .child(theme::mono(
                    format!("{:+.2}", state.crossfader),
                    9.5,
                    600.0,
                    p.dim,
                )),
        )
        .child(widget)
        .child(theme::mono(
            format!(
                "A {:.0}%   B {:.0}%",
                (1.0 - fraction) * 100.0,
                fraction * 100.0
            ),
            10.0,
            600.0,
            p.dim,
        ))
        .child(theme::label(
            "Drag the cap · wheel to step · double-click centres",
            8.5,
            600.0,
            p.dim,
        ));

    let content = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .justify_center()
        .gap(20.0)
        .child(faders)
        .child(cross_col);
    panel(p, "gallery-faders", 384.0)
        .child(panel_header(
            p,
            "FADERS & CROSSFADER",
            "drag · wheel · double-click",
        ))
        .child(content)
}

fn meters_panel(state: &Gallery, p: &Palette) -> El {
    let ladders = row().items_end().gap(8.0).children(
        [
            ("L", &state.meter_l, false),
            ("R", &state.meter_r, false),
            ("GR", &state.meter_h, true),
        ]
        .into_iter()
        .map(|(caption, meter, top_down)| {
            let ladder = if top_down {
                segmented_vertical_top_down(p, meter, 18.0, 196.0)
            } else {
                segmented_vertical(p, meter, 18.0, 196.0)
            };
            col()
                .w(30.0)
                .min_w(30.0)
                .items_center()
                .gap(4.0)
                .child(ladder)
                .child(theme::mono(caption.to_owned(), 9.0, 700.0, p.muted))
        }),
    );
    let legend = |color: Color, label: &'static str| {
        row()
            .items_center()
            .gap(4.0)
            .child(el().size(6.0, 6.0).radius(1.0).fill(color))
            .child(theme::label(label, 8.0, 650.0, p.dim))
    };
    let horizontal = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(7.0)
        .child(
            row()
                .w_full()
                .items_center()
                .child(theme::label("HORIZONTAL", 9.0, 800.0, p.muted))
                .child(spacer())
                .child(theme::mono("206 pt".to_owned(), 8.5, 600.0, p.dim)),
        )
        .child(segmented_horizontal(p, &state.meter_h, 206.0, 20.0))
        .child(
            row()
                .w_full()
                .items_center()
                .child(theme::label("FLEX DOCK", 9.0, 800.0, p.muted))
                .child(spacer())
                .child(theme::mono("LIVE".to_owned(), 8.5, 750.0, p.green)),
        )
        .child(
            row()
                .w_full()
                .h(20.0)
                .child(segmented_horizontal_flex(p, &state.meter_flex, 20.0)),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .gap(10.0)
                .child(legend(p.green, "NORMAL"))
                .child(legend(p.amber, "WARN"))
                .child(legend(p.red, "HOT"))
                .child(spacer())
                .child(theme::mono("30 Hz".to_owned(), 8.5, 600.0, p.dim)),
        );
    let content = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .gap(14.0)
        .child(ladders)
        .child(horizontal);
    panel(p, "gallery-meters", 292.0)
        .child(panel_header(p, "SEGMENTED LED METERS", "live ballistics"))
        .child(content)
}

fn popover_card(state: &Gallery, p: &Palette) -> El {
    let modes = [("INT", 0usize), ("ABS", 1), ("REL", 2)];
    let mode_row = row()
        .w_full()
        .items_center()
        .gap(6.0)
        .children(modes.into_iter().map(|(caption, index)| {
            popover_segmented_button::<Gallery, _>(
                p,
                format!("gallery-mode-{index}"),
                caption,
                state.mix_mode == index,
                p.green,
                move |s: &mut Gallery| s.mix_mode = index,
            )
        }));
    let palette_rows = col()
        .w_full()
        .gap(6.0)
        .children(ThemeId::ALL.into_iter().map(|theme_id| {
            let active = state.theme == theme_id;
            let line = row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    theme::label(
                        theme_id.name(),
                        9.5,
                        700.0,
                        if active { p.ink } else { p.muted },
                    )
                    .w(96.0)
                    .shrink_by(0.0),
                )
                .child(palette_swatches(
                    p,
                    skin_palette_preview(theme_id),
                    13.0,
                    4.0,
                ))
                .child(spacer());
            if active {
                line.child(theme::label("ACTIVE", 8.5, 750.0, p.green))
            } else {
                line
            }
        }));
    let auto_row = row()
        .w_full()
        .items_center()
        .gap(6.0)
        .child(popover_segmented_button::<Gallery, _>(
            p,
            "gallery-auto-off",
            "OFF",
            !state.auto_crossfade,
            p.amber,
            |s: &mut Gallery| s.auto_crossfade = false,
        ))
        .child(popover_segmented_button::<Gallery, _>(
            p,
            "gallery-auto-on",
            "ON",
            state.auto_crossfade,
            p.amber,
            |s: &mut Gallery| s.auto_crossfade = true,
        ));
    popover_shell::<Gallery>("gallery-popover", p, 360.0)
        .h(336.0)
        .shrink_by(0.0)
        .child(
            row()
                .w_full()
                .items_center()
                .child(popover_section_header(p, "MIX PAD"))
                .child(spacer())
                .child(theme::mono("SEGMENTED".to_owned(), 8.5, 600.0, p.dim)),
        )
        .child(mode_row)
        .child(popover_divider(p))
        .child(popover_section_header(p, "PALETTE PREVIEW"))
        .child(palette_rows)
        .child(popover_divider(p))
        .child(popover_section_header(p, "AUTO CROSSFADE"))
        .child(auto_row)
        .child(spacer())
        .child(theme::label(
            "popover_shell · 12 pt padding · 1 px hairline · flat",
            8.5,
            600.0,
            p.dim,
        ))
}

fn buttons_panel(state: &Gallery, p: &Palette) -> El {
    let face_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            text_button(
                TextButton {
                    label: "Filter".to_owned(),
                    height: Some(CONTROL_H),
                    min_height: Some(CONTROL_H),
                    pad_x: 9.0,
                    ..TextButton::new("gallery-face-filter", "FILTER")
                },
                TextButtonColors::solid(p, state.filter, p.green),
            )
            .on_press(|s: &mut Gallery| s.filter = !s.filter),
        )
        .child(
            text_button(
                TextButton {
                    label: "Record".to_owned(),
                    height: Some(CONTROL_H),
                    min_height: Some(CONTROL_H),
                    pad_x: 9.0,
                    ..TextButton::new("gallery-face-rec", "REC")
                },
                TextButtonColors::solid(p, state.rec, p.red),
            )
            .on_press(|s: &mut Gallery| s.rec = !s.rec),
        );
    let chip_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(dense_chip::<Gallery, _>(
            p,
            "gallery-dense",
            "DENSE",
            state.dense,
            p.blue,
            |s: &mut Gallery| s.dense = !s.dense,
        ))
        .child(tiny_button::<Gallery, _>(
            p,
            "gallery-tiny",
            "TINY",
            state.tiny,
            p.violet,
            |s: &mut Gallery| s.tiny = !s.tiny,
        ))
        .child(deck_state_button::<Gallery, _>(
            p,
            "gallery-deck-tap",
            "TAP",
            state.deck_on,
            false,
            p.deck_a,
            |s: &mut Gallery| s.deck_on = !s.deck_on,
        ));
    let hold_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(momentary_button::<Gallery, _>(
            p,
            "gallery-momentary",
            "HOLD",
            state.holding,
            p.green,
            TYPE_BUTTON_SMALL,
            |s: &mut Gallery, down: bool| s.holding = down,
        ))
        .child(deck_state_button::<Gallery, _>(
            p,
            "gallery-deck-lock",
            "LOCK",
            state.lock,
            false,
            p.amber,
            |s: &mut Gallery| s.lock = !s.lock,
        ))
        .child(deck_state_button::<Gallery, _>(
            p,
            "gallery-deck-off",
            "OFF",
            false,
            true,
            p.deck_b,
            |_: &mut Gallery| {},
        ));
    let nudge_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(icon_momentary_button::<Gallery, _>(
            p,
            "gallery-nudge-down",
            "Nudge down",
            &icons::MINUS,
            state.nudge_down,
            p.amber,
            |s: &mut Gallery, down: bool| s.nudge_down = down,
        ))
        .child(icon_momentary_button::<Gallery, _>(
            p,
            "gallery-nudge-up",
            "Nudge up",
            &icons::PLUS,
            state.nudge_up,
            p.amber,
            |s: &mut Gallery, down: bool| s.nudge_up = down,
        ))
        .child(
            labeled_icon_button(
                p,
                "gallery-icon-play",
                "PLAY",
                &icons::PLAY,
                state.filter,
                p.green,
            )
            .on_press(|s: &mut Gallery| s.filter = !s.filter),
        )
        .child(theme::label("NUDGE", 9.0, 650.0, p.dim));
    panel(p, "gallery-buttons", 208.0)
        .child(panel_header(p, "BUTTONS & STATES", "press · hold"))
        .child(face_row)
        .child(chip_row)
        .child(hold_row)
        .child(nudge_row)
}

fn list_row(p: &Palette, index: usize) -> El {
    let bands = ["SUB", "BASS", "MIDS", "TOPS"];
    row()
        .key(format!("gallery-list-row-{index}"))
        .w_full()
        .h(LIST_ROW_H)
        .px(8.0)
        .pr(16.0)
        .items_center()
        .gap(8.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(if index.is_multiple_of(2) {
            p.panel_hi
        } else {
            p.panel
        })
        .border(1.0, p.line)
        .child(theme::mono(format!("{:02}", index + 1), 9.0, 700.0, p.dim))
        .child(
            el().size(6.0, 6.0)
                .radius(1.0)
                .fill(p.band_colors[index % 4]),
        )
        .child(theme::label(
            &format!("Channel {} · {}", index + 1, bands[index % 4]),
            10.0,
            650.0,
            p.muted,
        ))
        .child(spacer())
        .child(theme::mono(
            format!("{:.0}%", 100.0 - (index as f32 * 3.5).min(70.0)),
            9.0,
            600.0,
            p.dim,
        ))
}

fn scroll_panel(state: &Gallery, p: &Palette) -> El {
    let rows = col()
        .key("gallery-list-rows")
        .w_full()
        .gap(2.0)
        .children((0..LIST_ROWS).map(|index| list_row(p, index)));
    let viewport = col()
        .key("gallery-list-scroll")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(rows);
    let scroller = with_scroll_bar::<Gallery>(
        p,
        &state.scroll,
        "gallery-list-scroll",
        "Scroll gallery list",
        viewport,
    );
    panel(p, "gallery-scroll", 420.0)
        .child(panel_header(p, "SCROLLABLE LIST", "drag · wheel"))
        .child(scroller)
}

fn main() {
    let spec = AppSpec::<Gallery> {
        min_size: Some((GALLERY_W, GALLERY_H)),
        poll: Some(poll),
        ..AppSpec::new(
            "SLKTR UI Gallery",
            (GALLERY_W, GALLERY_H),
            Gallery::default,
            view,
        )
    };
    rune::App::new(spec).run();
}
