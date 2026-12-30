//! Mock hardware modules for the MODULES and MORPH / GRID tabs.
//!
//! Every face is a shared `slktr_ui` part. Each module has two clearly different forms:
//! a low horizontal rack strip (one main row under a slim header, wrapping only when the
//! width cannot hold it) and a taller vertical unit card (stacked rows, at most three
//! knob columns, content capped at 420 pt and centred in the panel).
//!
//! Only the mock-state knob and fader wrappers stay here, around `knob_layout_view` and
//! `vertical_fader_track`.

use super::mock::{
    DeckProps, ECHO_DIVISIONS, ECHO_FAVORITES, ECHO_PRESETS, EchoProps, FILTER_FAVORITES,
    FILTER_MODES, FILTER_PRESETS, FilterProps, KnobMode, LOOP_BEATS, PlatterMode, SIREN_FAVORITES,
    SIREN_LFOS, SIREN_PRESETS, SIREN_WAVES, SirenProps, band_gain_text, crossfader_text,
    cutoff_text, deck_gain_text, deck_loop_beats, deck_vol_text, fraction_text, gr_text,
    percent_text, resonance_text, siren_pitch_text, siren_rate_text, time_text,
};
use super::{BODY_H, Gallery};
use rune::{
    Color, Cursor, Drag, El, Live, LiveRev, Phase, PointerPress, ScrollSpec, Tx, col, el, row,
    spacer,
};
use slktr_ui::badge::{Badge, badge};
use slktr_ui::button::{
    TextButton, TextButtonColors, labeled_icon_button, labeled_icon_button_trailing,
    momentary_button, power_button_face, text_button, tiny_button,
};
use slktr_ui::crossfader::{
    CROSSFADER_GAP, CROSSFADER_SLIDER_H, CROSSFADER_TOTAL_W, CROSSFADER_WIDGET_H,
    crossfader_position_at, crossfader_side_button_face, crossfader_thumb_rect,
    crossfader_track_children, crossfader_travel,
};
use slktr_ui::deck::{
    BeatPulseSpec, LoopFaceSpec, PlatterRingLook, PlayFaceSpec, PlayLook, beat_pulse_indicator,
    classic_platter_face, compact_rewind_face, dvs_platter_face, loop_face, platter_ring_face,
    play_face, resolve_platter_ring_visual, resolve_play_visual, signal_meter, sonar_face,
};
use slktr_ui::fader::{
    BAND_FADER_TRAVEL, BAND_FILL_FLOOR, UNITY_FADER_FRACTION, fader_thumb_rect,
    vertical_fader_track,
};
use slktr_ui::icons;
use slktr_ui::knob::{KnobArc, KnobLayout, KnobSpec, knob_layout_view};
use slktr_ui::layout::{ResolvedOrientation, module_body};
use slktr_ui::meter::{SegmentMeter, segmented_horizontal, segmented_vertical};
use slktr_ui::pill::{PresetPill, favorite_number_button, preset_pill};
use slktr_ui::scrollbar::with_scroll_bar;
use slktr_ui::theme::{
    self, HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, TYPE_SECTION_TITLE, TYPE_TRACK,
};
use slktr_ui::toggle::{
    SegmentSpec, SegmentTone, ToggleSpec, WarningPillSpec, segment_face, toggle_face, warning_pill,
};
use slktr_ui::wheel::{WHEEL_STEP, wheel_edit, wheel_moved};

const MODULE_PAD: f32 = 10.0;
const MODULE_GAP: f32 = 8.0;
const BYPASSED_OPACITY: f32 = 0.50;
const KNOB_TRAVEL: f32 = 150.0;
const BAND_FADER_W: f32 = 64.0;
const BAND_BUTTON_W: f32 = 38.0;
const BAND_BUTTON_H: f32 = 20.0;
const MIXER_METER_W: f32 = 14.0;
/// Wide preset pill (with a down triangle) starts at this inner width.
const WIDE_PILL_MIN_W: f32 = 360.0;
/// Vertical unit-card content is capped at this width and centred inside the panel.
const VERTICAL_CONTENT_MAX_W: f32 = 420.0;
/// Isolator band fader heights: the horizontal strip is short, the vertical card tall.
const ISOLATOR_FADER_H_HORIZONTAL: f32 = 108.0;
const ISOLATOR_FADER_H_VERTICAL: f32 = 172.0;
/// Mixer horizontal strip thresholds.
const MIXER_ONE_ROW_MIN_W: f32 = 800.0;
const MIXER_TWO_ROW_MIN_W: f32 = 420.0;
/// Deck horizontal strip thresholds.
const DECK_ONE_ROW_MIN_W: f32 = 800.0;
const DECK_TWO_ROW_MIN_W: f32 = 420.0;
const DECK_GAIN_ROW_MIN_W: f32 = 335.0;

fn safe_width(width: f32) -> f32 {
    if width.is_finite() && width > 0.0 {
        width
    } else {
        0.0
    }
}

fn inner_width(width: f32) -> f32 {
    (safe_width(width) - 2.0 * MODULE_PAD - 2.0).max(0.0)
}

/// Width of the module's content: the full card inside for a rack strip, capped at 420 pt
/// for a vertical unit card.
fn content_width(width: f32, orientation: ResolvedOrientation) -> f32 {
    let inner = inner_width(width);
    match orientation {
        ResolvedOrientation::Horizontal => inner,
        ResolvedOrientation::Vertical => inner.min(VERTICAL_CONTENT_MAX_W),
    }
}

fn module_card(key: &'static str, p: &Palette, width: f32) -> El {
    col()
        .key(key)
        .w(safe_width(width))
        .min_w(0.0)
        .items_center()
        .fill(p.panel)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .padding(MODULE_PAD)
}

fn content_col(width: f32, orientation: ResolvedOrientation) -> El {
    col()
        .w(content_width(width, orientation))
        .min_w(0.0)
        .items_center()
        .gap(MODULE_GAP)
}

fn static_meter(level: f32, peak: f32) -> SegmentMeter {
    let meter = SegmentMeter::new();
    meter.update(level, peak);
    meter
}

/// Effective columns and cell width for a wrapped control grid.
fn grid_columns(
    inner_w: f32,
    cell_count: usize,
    min_cell: f32,
    max_cols: usize,
    gap: f32,
) -> (usize, f32) {
    let count = cell_count.max(1);
    let max_cols = max_cols.clamp(1, count);
    let inner_w = if inner_w.is_finite() && inner_w > 0.0 {
        inner_w
    } else {
        0.0
    };
    let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
    let min_cell = if min_cell.is_finite() {
        min_cell.max(1.0)
    } else {
        1.0
    };
    let fit = ((inner_w + gap) / (min_cell + gap)).floor() as usize;
    let cols = fit.clamp(1, max_cols);
    let cell_w = ((inner_w - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(0.0);
    (cols, cell_w)
}

/// Equal-width cells wrapped into rows of `cols`.
fn cell_rows(cells: Vec<El>, cols: usize, cell_w: f32, gap: f32, row_gap: f32) -> El {
    let cols = cols.max(1);
    let mut grid = col().w_full().min_w(0.0).gap(row_gap);
    let mut iter = cells.into_iter().enumerate();
    let mut row_index = 0usize;
    loop {
        let mut cells_row = row()
            .key(format!("cells-row-{row_index}"))
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(gap);
        let mut any = false;
        for _ in 0..cols {
            let Some((index, cell)) = iter.next() else {
                break;
            };
            any = true;
            cells_row = cells_row.child(
                col()
                    .key(format!("cells-cell-{index}"))
                    .w(cell_w)
                    .min_w(0.0)
                    .shrink_by(0.0)
                    .items_center()
                    .child(cell),
            );
        }
        if !any {
            break;
        }
        grid = grid.child(cells_row);
        row_index += 1;
    }
    grid
}

/// Shared flat button with real side padding for short labels.
#[allow(clippy::too_many_arguments)]
fn solid_button(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    active: bool,
    accent: Color,
    width: f32,
    height: f32,
    pad_x: f32,
    font: f32,
    on_press: impl Fn(&mut Gallery) + 'static,
) -> El {
    text_button(
        TextButton {
            width: Some(width),
            min_width: Some(width),
            height: Some(height),
            min_height: Some(height),
            pad_x,
            font,
            weight: 750.0,
            ..TextButton::new(key, caption)
        },
        TextButtonColors::solid(p, active, accent),
    )
    .on_press(move |state: &mut Gallery| on_press(state))
}

/// Thin interactive wrapper around `knob_layout_view`: drag, wheel and double-click reset.
#[allow(clippy::too_many_arguments)]
fn mock_knob(
    p: &Palette,
    key: String,
    caption: &'static str,
    value_text: String,
    fraction: f32,
    accent: Color,
    arc: KnobArc,
    center_detent: bool,
    dial: f32,
    cell_w: f32,
    reset: f32,
    get: impl Fn(&Gallery) -> f32 + Copy + 'static,
    set: impl Fn(&mut Gallery, f32) + Copy + 'static,
) -> El {
    let view = knob_layout_view::<Gallery>(
        p,
        KnobSpec {
            arc,
            center_detent,
            ..KnobSpec::new(fraction, accent, dial)
        },
        caption,
        value_text,
        KnobLayout::Stacked(cell_w),
    );
    wheel_edit::<Gallery>(
        view.key(key)
            .role("slider")
            .label(caption)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .on_drag(move |state: &mut Gallery, drag: &mut Drag, _| {
                if drag.phase == Phase::Down {
                    drag.data = get(state);
                }
                let next = (drag.data - drag.dy / KNOB_TRAVEL).clamp(0.0, 1.0);
                set(state, next);
            })
            .on_double_press(move |state: &mut Gallery| set(state, reset)),
        |_: &Gallery| false,
        |_: &mut Gallery| {},
        move |state: &mut Gallery, notches: f32| {
            set(
                state,
                wheel_moved(get(state), notches * WHEEL_STEP, 0.0, 1.0),
            );
        },
    )
}

fn fx_heading(
    p: &Palette,
    key: &'static str,
    title: &'static str,
    enabled: bool,
    accent: Color,
    on_toggle: impl Fn(&mut Gallery) + 'static,
) -> El {
    row()
        .h(22.0)
        .min_h(22.0)
        .items_center()
        .gap(4.0)
        .shrink_by(0.0)
        .child(
            power_button_face(p, key, title, enabled, accent)
                .on_press(move |state: &mut Gallery| on_toggle(state)),
        )
        .child(
            theme::label(title, TYPE_SECTION_TITLE - 1.0, 800.0, p.ink)
                .nowrap()
                .shrink_by(0.0),
        )
}

fn meter_strip_row(
    p: &Palette,
    caption: &'static str,
    accent: Color,
    level: f32,
    width: f32,
) -> El {
    let meter = static_meter(level, (level + 0.10).min(1.0));
    let bar_w = (width - 38.0).max(24.0);
    row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(6.0)
        .child(theme::label(caption, 8.5, 800.0, accent).shrink_by(0.0))
        .child(segmented_horizontal(p, &meter, bar_w, 8.0).shrink_by(0.0))
}

/// Compact return meter placed inside a horizontal rack-strip header.
fn inline_meter(p: &Palette, caption: &'static str, accent: Color, level: f32) -> El {
    let meter = static_meter(level, (level + 0.10).min(1.0));
    row()
        .items_center()
        .gap(4.0)
        .shrink_by(0.0)
        .child(theme::label(caption, 8.5, 800.0, accent).shrink_by(0.0))
        .child(segmented_horizontal(p, &meter, 56.0, 8.0).shrink_by(0.0))
}

fn show_inline_meter(orientation: ResolvedOrientation, cw: f32) -> bool {
    orientation.is_horizontal() && cw >= 330.0
}

fn favorites_row(
    p: &Palette,
    prefix: &'static str,
    presets: &'static [&'static str],
    favorites: &[usize],
    active_preset: usize,
    accent: Color,
    on_pick: impl Fn(&mut Gallery, usize) + Copy + 'static,
) -> El {
    let buttons = favorites.iter().enumerate().map(|(slot, &preset_index)| {
        let active = active_preset == preset_index;
        let preset_name = presets.get(preset_index).copied().unwrap_or("");
        let caption = if slot == 0 { "1" } else { "2" };
        let label = format!("Favourite {}: {preset_name}", slot + 1);
        favorite_number_button(
            p,
            format!("{prefix}-fav-{}", slot + 1),
            label,
            caption,
            active,
            accent,
        )
        .on_press(move |state: &mut Gallery| on_pick(state, preset_index))
    });
    row()
        .items_center()
        .gap(2.0)
        .shrink_by(0.0)
        .children(buttons)
}

fn pill_wide(cw: f32) -> bool {
    cw >= WIDE_PILL_MIN_W
}

// ── Tape Echo ────────────────────────────────────────────────────────────────

impl Gallery {
    /// Tape Echo: slim header with power, favourites, clock lock and preset pill. Horizontal
    /// is one rack row at 540 and wider; vertical is a three-column unit card capped at 420 pt.
    pub(crate) fn module_tape_echo(
        &self,
        props: &EchoProps,
        orientation: ResolvedOrientation,
        width: f32,
    ) -> El {
        let p = theme::palette(self.theme);
        let cw = content_width(width, orientation);
        let accent = p.green;
        let violet = p.violet;

        let heading = fx_heading(
            p,
            "module-echo-power",
            "TAPE ECHO",
            props.enabled,
            accent,
            |s: &mut Gallery| s.mock.echo.enabled = !s.mock.echo.enabled,
        );
        let favs = favorites_row(
            p,
            "module-echo",
            &ECHO_PRESETS,
            &ECHO_FAVORITES,
            props.preset,
            accent,
            |s: &mut Gallery, preset| {
                s.mock.echo.preset = preset;
                s.mock.echo.edited = false;
                s.mock.echo.open = false;
            },
        );
        let clk = solid_button(
            p,
            "module-echo-clk",
            "CLK",
            props.clock_sync,
            accent,
            28.0,
            20.0,
            3.0,
            8.5,
            |s: &mut Gallery| s.mock.echo.clock_sync = !s.mock.echo.clock_sync,
        );
        let preset_value = ECHO_PRESETS[props.preset.min(ECHO_PRESETS.len() - 1)];
        let pill = preset_pill(
            p,
            PresetPill {
                edited: props.edited,
                open: props.open,
                wide: pill_wide(cw),
                ..PresetPill::new(
                    "module-echo-preset",
                    format!("Tape Echo preset: {preset_value}"),
                    preset_value,
                    accent,
                )
            },
        )
        .on_press(|s: &mut Gallery| {
            s.mock.echo.preset = (s.mock.echo.preset + 1) % ECHO_PRESETS.len();
            s.mock.echo.edited = false;
            s.mock.echo.open = false;
        })
        .on_double_press(|s: &mut Gallery| s.mock.echo.edited = !s.mock.echo.edited)
        .on_secondary_press(|s: &mut Gallery, _: PointerPress, _: &mut Tx| {
            s.mock.echo.open = !s.mock.echo.open;
        })
        .shrink_by(1.0)
        .min_w(36.0);
        let inline = show_inline_meter(orientation, cw);
        let mut header = row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(if inline { 4.0 } else { 2.0 })
            .child(heading);
        if inline {
            header = header.child(inline_meter(p, "RET", accent, props.return_meter));
        }
        header = header
            .child(spacer())
            .child(favs)
            .child(el().w(1.0).h(14.0).shrink_by(0.0).fill(p.line))
            .child(clk)
            .child(pill);

        let max_cols = if orientation.is_horizontal() {
            8
        } else if cw < 300.0 {
            2
        } else {
            3
        };
        let (cols, cell_w) = grid_columns(cw, 8, 54.0, max_cols, 6.0);
        let dial = if orientation.is_horizontal() {
            (cell_w * 0.5).clamp(28.0, 38.0)
        } else {
            (cell_w * 0.42).clamp(28.0, 46.0)
        };
        let knob = |key: &'static str,
                    caption: &'static str,
                    value_text: String,
                    fraction: f32,
                    knob_accent: Color,
                    arc: KnobArc,
                    center_detent: bool,
                    reset: f32| {
            let get = match key {
                "module-echo-time" => (|g: &Gallery| g.mock.echo.time) as fn(&Gallery) -> f32,
                "module-echo-fb" => |g: &Gallery| g.mock.echo.feedback,
                "module-echo-tone" => |g: &Gallery| g.mock.echo.tone,
                "module-echo-sat" => |g: &Gallery| g.mock.echo.saturation,
                "module-echo-mod" => |g: &Gallery| g.mock.echo.modulation,
                "module-echo-verb" => |g: &Gallery| g.mock.echo.to_reverb,
                _ => |g: &Gallery| g.mock.echo.return_level,
            };
            let set = match key {
                "module-echo-time" => {
                    (|g: &mut Gallery, v: f32| g.mock.echo.time = v) as fn(&mut Gallery, f32)
                }
                "module-echo-fb" => |g: &mut Gallery, v: f32| g.mock.echo.feedback = v,
                "module-echo-tone" => |g: &mut Gallery, v: f32| g.mock.echo.tone = v,
                "module-echo-sat" => |g: &mut Gallery, v: f32| g.mock.echo.saturation = v,
                "module-echo-mod" => |g: &mut Gallery, v: f32| g.mock.echo.modulation = v,
                "module-echo-verb" => |g: &mut Gallery, v: f32| g.mock.echo.to_reverb = v,
                _ => |g: &mut Gallery, v: f32| g.mock.echo.return_level = v,
            };
            mock_knob(
                p,
                key.to_owned(),
                caption,
                value_text,
                fraction,
                knob_accent,
                arc,
                center_detent,
                dial,
                cell_w,
                reset,
                get,
                set,
            )
        };

        let mut cells = vec![
            knob(
                "module-echo-time",
                "TIME",
                time_text(props.time),
                props.time,
                accent,
                KnobArc::Unipolar,
                false,
                0.34,
            ),
            knob(
                "module-echo-fb",
                "FB",
                fraction_text(props.feedback),
                props.feedback,
                accent,
                KnobArc::Unipolar,
                false,
                0.46,
            ),
            knob(
                "module-echo-tone",
                "TONE",
                percent_text(props.tone),
                props.tone,
                accent,
                KnobArc::Bipolar,
                true,
                0.58,
            ),
            knob(
                "module-echo-sat",
                "SAT",
                percent_text(props.saturation),
                props.saturation,
                accent,
                KnobArc::Unipolar,
                false,
                0.32,
            ),
            knob(
                "module-echo-mod",
                "MOD",
                percent_text(props.modulation),
                props.modulation,
                accent,
                KnobArc::Unipolar,
                false,
                0.22,
            ),
            knob(
                "module-echo-verb",
                "→VERB",
                percent_text(props.to_reverb),
                props.to_reverb,
                violet,
                KnobArc::Unipolar,
                false,
                0.18,
            ),
            knob(
                "module-echo-ret",
                "RET",
                percent_text(props.return_level),
                props.return_level,
                accent,
                KnobArc::Unipolar,
                false,
                0.72,
            ),
        ];

        let stack = col()
            .w(66.0)
            .min_w(66.0)
            .items_center()
            .gap(4.0)
            .child(
                row()
                    .items_center()
                    .gap(2.0)
                    .child(solid_button(
                        p,
                        "module-echo-sync",
                        "SYNC",
                        props.sync,
                        accent,
                        32.0,
                        20.0,
                        4.0,
                        8.0,
                        |s: &mut Gallery| s.mock.echo.sync = !s.mock.echo.sync,
                    ))
                    .child(solid_button(
                        p,
                        "module-echo-division",
                        ECHO_DIVISIONS[props.division.min(2)],
                        props.sync,
                        accent,
                        32.0,
                        20.0,
                        4.0,
                        8.0,
                        |s: &mut Gallery| {
                            s.mock.echo.division = (s.mock.echo.division + 1) % 3;
                        },
                    )),
            )
            .child(
                row()
                    .items_center()
                    .gap(2.0)
                    .child(
                        momentary_button::<Gallery, _>(
                            p,
                            "module-echo-tap",
                            "TAP",
                            props.tapping,
                            accent,
                            8.0,
                            |s: &mut Gallery, down: bool| s.mock.echo.tapping = down,
                        )
                        .w(32.0)
                        .min_w(32.0)
                        .h(20.0)
                        .min_h(20.0)
                        .px(4.0)
                        .py(0.0)
                        .center()
                        .shrink_by(0.0),
                    )
                    .child(solid_button(
                        p,
                        "module-echo-pp",
                        "PP",
                        props.ping_pong,
                        accent,
                        32.0,
                        20.0,
                        4.0,
                        8.0,
                        |s: &mut Gallery| s.mock.echo.ping_pong = !s.mock.echo.ping_pong,
                    )),
            );
        cells.push(stack);

        let controls = cell_rows(cells, cols, cell_w, 6.0, 6.0);
        let body = if orientation.is_horizontal() {
            module_body(orientation)
                .w_full()
                .min_w(0.0)
                .items_center()
                .child(controls.grow(1.0))
        } else {
            module_body(orientation).w_full().min_w(0.0).child(controls)
        };
        let body = body.opacity(if props.enabled { 1.0 } else { BYPASSED_OPACITY });

        let mut content = content_col(width, orientation).child(header);
        if !inline {
            content = content.child(meter_strip_row(p, "RET", accent, props.return_meter, cw));
        }
        content = content.child(body);
        module_card("module-echo", p, width).child(content)
    }
}

// ── Dub Filter ───────────────────────────────────────────────────────────────

impl Gallery {
    /// Dub Filter: slim header with power, return meter, favourites and preset pill. Horizontal
    /// is a rack strip; vertical stacks the CUT/RES pair over the mode buttons in a 420 pt card.
    pub(crate) fn module_dub_filter(
        &self,
        props: &FilterProps,
        orientation: ResolvedOrientation,
        width: f32,
    ) -> El {
        let p = theme::palette(self.theme);
        let cw = content_width(width, orientation);
        let accent = p.amber;

        let heading = fx_heading(
            p,
            "module-filter-power",
            "DUB FILTER",
            props.enabled,
            accent,
            |s: &mut Gallery| s.mock.filter.enabled = !s.mock.filter.enabled,
        );
        let favs = favorites_row(
            p,
            "module-filter",
            &FILTER_PRESETS,
            &FILTER_FAVORITES,
            props.preset,
            accent,
            |s: &mut Gallery, preset| {
                s.mock.filter.preset = preset;
                s.mock.filter.edited = false;
                s.mock.filter.open = false;
            },
        );
        let preset_value = FILTER_PRESETS[props.preset.min(FILTER_PRESETS.len() - 1)];
        let pill = preset_pill(
            p,
            PresetPill {
                edited: props.edited,
                open: props.open,
                wide: pill_wide(cw),
                ..PresetPill::new(
                    "module-filter-preset",
                    format!("Dub Filter preset: {preset_value}"),
                    preset_value,
                    accent,
                )
            },
        )
        .on_press(|s: &mut Gallery| {
            s.mock.filter.preset = (s.mock.filter.preset + 1) % FILTER_PRESETS.len();
            s.mock.filter.edited = false;
            s.mock.filter.open = false;
        })
        .on_double_press(|s: &mut Gallery| s.mock.filter.edited = !s.mock.filter.edited)
        .on_secondary_press(|s: &mut Gallery, _: PointerPress, _: &mut Tx| {
            s.mock.filter.open = !s.mock.filter.open;
        })
        .shrink_by(1.0)
        .min_w(36.0);
        let inline = show_inline_meter(orientation, cw);
        let mut header = row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(if inline { 4.0 } else { 2.0 })
            .child(heading);
        if inline {
            header = header.child(inline_meter(p, "OUT", accent, props.output));
        }
        header = header.child(spacer()).child(favs).child(pill);

        let stacked = orientation.is_vertical() || cw < 360.0;
        let single_column = orientation.is_vertical() && cw < 300.0;
        let knob_gap = if orientation.is_vertical() {
            20.0
        } else {
            16.0
        };
        let knob_w = if stacked {
            if single_column {
                (cw * 0.55).clamp(64.0, 112.0)
            } else {
                ((cw - knob_gap) * 0.5).clamp(64.0, 112.0)
            }
        } else {
            88.0
        };
        let dial = (knob_w * 0.5).clamp(36.0, 48.0);
        let cut = mock_knob(
            p,
            "module-filter-cutoff".to_owned(),
            "CUT",
            cutoff_text(props.cutoff),
            props.cutoff,
            accent,
            KnobArc::Unipolar,
            false,
            dial,
            knob_w,
            0.46,
            |g: &Gallery| g.mock.filter.cutoff,
            |g: &mut Gallery, v: f32| g.mock.filter.cutoff = v,
        );
        let res = mock_knob(
            p,
            "module-filter-res".to_owned(),
            "RES",
            resonance_text(props.resonance),
            props.resonance,
            accent,
            KnobArc::Unipolar,
            false,
            dial,
            knob_w,
            0.38,
            |g: &Gallery| g.mock.filter.resonance,
            |g: &mut Gallery, v: f32| g.mock.filter.resonance = v,
        );
        let knobs = if single_column {
            col().items_center().gap(8.0).child(cut).child(res)
        } else {
            row()
                .items_center()
                .justify_center()
                .gap(knob_gap)
                .child(cut)
                .child(res)
        };

        let mode_row = row().items_center().gap(3.0).children((0..3).map(|index| {
            solid_button(
                p,
                format!("module-filter-mode-{index}"),
                FILTER_MODES[index],
                props.mode.min(2) == index,
                accent,
                42.0,
                24.0,
                6.0,
                9.5,
                move |s: &mut Gallery| s.mock.filter.mode = index,
            )
        }));
        let route = solid_button(
            p,
            "module-filter-route",
            if props.master { "MASTER" } else { "MUSIC" },
            props.master,
            accent,
            68.0,
            24.0,
            6.0,
            9.0,
            |s: &mut Gallery| s.mock.filter.master = !s.mock.filter.master,
        );
        let buttons = row()
            .items_center()
            .justify_center()
            .gap(8.0)
            .child(mode_row)
            .child(route);

        let body = if stacked {
            module_body(ResolvedOrientation::Vertical)
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .child(knobs)
                .child(buttons)
        } else {
            module_body(ResolvedOrientation::Horizontal)
                .w_full()
                .min_w(0.0)
                .items_center()
                .justify_center()
                .gap(20.0)
                .child(knobs)
                .child(buttons)
        };
        let body = body.opacity(if props.enabled { 1.0 } else { BYPASSED_OPACITY });

        let mut content = content_col(width, orientation).child(header);
        if !inline {
            content = content.child(meter_strip_row(p, "OUT", accent, props.output, cw));
        }
        content = content.child(body);
        module_card("module-filter", p, width).child(content)
    }
}

// ── Dub Siren ────────────────────────────────────────────────────────────────

impl Gallery {
    /// Dub Siren: horizontal rack strip has all six knobs, FIRE/LATCH, OSC/LFO and the meter in
    /// one row at 540 and wider; vertical unit card stacks 3 + 3 knobs, then the two stacks,
    /// with the meter at the side.
    pub(crate) fn module_dub_siren(
        &self,
        props: &SirenProps,
        orientation: ResolvedOrientation,
        width: f32,
    ) -> El {
        let p = theme::palette(self.theme);
        let cw = content_width(width, orientation);
        let accent = p.red;

        let heading = fx_heading(
            p,
            "module-siren-power",
            "DUB SIREN",
            props.enabled,
            accent,
            |s: &mut Gallery| s.mock.siren.enabled = !s.mock.siren.enabled,
        );
        let favs = favorites_row(
            p,
            "module-siren",
            &SIREN_PRESETS,
            &SIREN_FAVORITES,
            props.preset,
            accent,
            |s: &mut Gallery, preset| {
                s.mock.siren.preset = preset;
                s.mock.siren.edited = false;
                s.mock.siren.open = false;
            },
        );
        let preset_value = SIREN_PRESETS[props.preset.min(SIREN_PRESETS.len() - 1)];
        let pill = preset_pill(
            p,
            PresetPill {
                edited: props.edited,
                open: props.open,
                wide: pill_wide(cw),
                ..PresetPill::new(
                    "module-siren-preset",
                    format!("Dub Siren preset: {preset_value}"),
                    preset_value,
                    accent,
                )
            },
        )
        .on_press(|s: &mut Gallery| {
            s.mock.siren.preset = (s.mock.siren.preset + 1) % SIREN_PRESETS.len();
            s.mock.siren.edited = false;
            s.mock.siren.open = false;
        })
        .on_double_press(|s: &mut Gallery| s.mock.siren.edited = !s.mock.siren.edited)
        .on_secondary_press(|s: &mut Gallery, _: PointerPress, _: &mut Tx| {
            s.mock.siren.open = !s.mock.siren.open;
        })
        .shrink_by(1.0)
        .min_w(36.0);
        let header = row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(4.0)
            .child(heading)
            .child(spacer())
            .child(favs)
            .child(pill);

        let make_knob = |key: &'static str,
                         caption: &'static str,
                         value_text: String,
                         fraction: f32,
                         dial: f32,
                         cell_w: f32,
                         reset: f32| {
            let get = match key {
                "module-siren-pitch" => (|g: &Gallery| g.mock.siren.pitch) as fn(&Gallery) -> f32,
                "module-siren-rate" => |g: &Gallery| g.mock.siren.rate,
                "module-siren-depth" => |g: &Gallery| g.mock.siren.depth,
                "module-siren-dry" => |g: &Gallery| g.mock.siren.dry,
                "module-siren-echo" => |g: &Gallery| g.mock.siren.echo,
                _ => |g: &Gallery| g.mock.siren.reverb,
            };
            let set = match key {
                "module-siren-pitch" => {
                    (|g: &mut Gallery, v: f32| g.mock.siren.pitch = v) as fn(&mut Gallery, f32)
                }
                "module-siren-rate" => |g: &mut Gallery, v: f32| g.mock.siren.rate = v,
                "module-siren-depth" => |g: &mut Gallery, v: f32| g.mock.siren.depth = v,
                "module-siren-dry" => |g: &mut Gallery, v: f32| g.mock.siren.dry = v,
                "module-siren-echo" => |g: &mut Gallery, v: f32| g.mock.siren.echo = v,
                _ => |g: &mut Gallery, v: f32| g.mock.siren.reverb = v,
            };
            mock_knob(
                p,
                key.to_owned(),
                caption,
                value_text,
                fraction,
                accent,
                KnobArc::Unipolar,
                false,
                dial,
                cell_w,
                reset,
                get,
                set,
            )
        };

        let make_trigger = |stack_w: f32| {
            col()
                .w(stack_w)
                .min_w(stack_w)
                .items_center()
                .gap(4.0)
                .child(
                    momentary_button::<Gallery, _>(
                        p,
                        "module-siren-fire",
                        "FIRE",
                        props.firing,
                        accent,
                        10.5,
                        |s: &mut Gallery, down: bool| s.mock.siren.firing = down,
                    )
                    .w(stack_w)
                    .min_w(stack_w)
                    .h(26.0)
                    .min_h(26.0)
                    .px(6.0)
                    .py(0.0)
                    .center()
                    .shrink_by(0.0),
                )
                .child(solid_button(
                    p,
                    "module-siren-latch",
                    "LATCH",
                    props.latch,
                    accent,
                    stack_w,
                    16.0,
                    4.0,
                    8.0,
                    |s: &mut Gallery| s.mock.siren.latch = !s.mock.siren.latch,
                ))
        };
        let make_wave = |stack_w: f32| {
            let btn_w = ((stack_w - 2.0) * 0.5).max(20.0);
            let (font, pad_x) = if btn_w >= 30.0 {
                (8.0, 2.5)
            } else if btn_w >= 26.0 {
                (7.5, 1.5)
            } else {
                (7.5, 1.0)
            };
            col()
                .w(stack_w)
                .min_w(stack_w)
                .items_center()
                .gap(2.0)
                .child(
                    row()
                        .items_center()
                        .gap(2.0)
                        .child(
                            col()
                                .w(btn_w)
                                .min_w(btn_w)
                                .items_center()
                                .child(theme::label("OSC", 7.5, 750.0, p.dim)),
                        )
                        .child(
                            col()
                                .w(btn_w)
                                .min_w(btn_w)
                                .items_center()
                                .child(theme::label("LFO", 7.5, 750.0, p.dim)),
                        ),
                )
                .child(
                    row()
                        .items_center()
                        .gap(2.0)
                        .child(solid_button(
                            p,
                            "module-siren-waveform",
                            SIREN_WAVES[props.waveform.min(SIREN_WAVES.len() - 1)],
                            props.waveform != 0,
                            accent,
                            btn_w,
                            20.0,
                            pad_x,
                            font,
                            |s: &mut Gallery| {
                                s.mock.siren.waveform =
                                    (s.mock.siren.waveform + 1) % SIREN_WAVES.len();
                            },
                        ))
                        .child(solid_button(
                            p,
                            "module-siren-lfo",
                            SIREN_LFOS[props.lfo.min(SIREN_LFOS.len() - 1)],
                            props.lfo != 0,
                            accent,
                            btn_w,
                            20.0,
                            pad_x,
                            font,
                            |s: &mut Gallery| {
                                s.mock.siren.lfo = (s.mock.siren.lfo + 1) % SIREN_LFOS.len();
                            },
                        )),
                )
        };

        let body = if orientation.is_horizontal() {
            let grid_w = (cw - 10.0).max(0.0);
            let (cols, cell_w) = grid_columns(grid_w, 8, 54.0, 8, 4.0);
            let dial = (cell_w * 0.5).clamp(28.0, 40.0);
            let knob_cells = vec![
                make_knob(
                    "module-siren-pitch",
                    "PITCH",
                    siren_pitch_text(props.pitch),
                    props.pitch,
                    dial,
                    cell_w,
                    0.42,
                ),
                make_knob(
                    "module-siren-rate",
                    "RATE",
                    siren_rate_text(props.rate),
                    props.rate,
                    dial,
                    cell_w,
                    0.28,
                ),
                make_knob(
                    "module-siren-depth",
                    "DEPTH",
                    percent_text(props.depth),
                    props.depth,
                    dial,
                    cell_w,
                    0.64,
                ),
                make_knob(
                    "module-siren-dry",
                    "DRY",
                    percent_text(props.dry),
                    props.dry,
                    dial,
                    cell_w,
                    0.55,
                ),
                make_knob(
                    "module-siren-echo",
                    "ECHO",
                    percent_text(props.echo),
                    props.echo,
                    dial,
                    cell_w,
                    0.35,
                ),
                make_knob(
                    "module-siren-verb",
                    "VERB",
                    percent_text(props.reverb),
                    props.reverb,
                    dial,
                    cell_w,
                    0.25,
                ),
            ];
            let stack_w = (cell_w - 3.0).clamp(48.0, 62.0);
            let mut cells = knob_cells;
            cells.push(make_trigger(stack_w));
            cells.push(make_wave(stack_w));
            let controls = cell_rows(cells, cols, cell_w, 4.0, 6.0);
            let rows = 8usize.div_ceil(cols.max(1));
            let meter_h = (rows as f32 * (dial + 27.0) + (rows.saturating_sub(1)) as f32 * 6.0
                - 6.0)
                .max(48.0);
            let level_meter = static_meter(props.level, (props.level + 0.08).min(1.0));
            let meter = segmented_vertical(p, &level_meter, 6.0, meter_h).shrink_by(0.0);
            module_body(orientation)
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(4.0)
                .child(col().grow(1.0).min_w(0.0).child(controls))
                .child(meter)
        } else {
            let grid_w = (cw - 10.0).max(0.0);
            let (_, v_cell_w) = grid_columns(grid_w, 6, 54.0, 3, 6.0);
            let dial = (v_cell_w * 0.42).clamp(28.0, 42.0);
            let knob_cells = vec![
                make_knob(
                    "module-siren-pitch",
                    "PITCH",
                    siren_pitch_text(props.pitch),
                    props.pitch,
                    dial,
                    v_cell_w,
                    0.42,
                ),
                make_knob(
                    "module-siren-rate",
                    "RATE",
                    siren_rate_text(props.rate),
                    props.rate,
                    dial,
                    v_cell_w,
                    0.28,
                ),
                make_knob(
                    "module-siren-depth",
                    "DEPTH",
                    percent_text(props.depth),
                    props.depth,
                    dial,
                    v_cell_w,
                    0.64,
                ),
                make_knob(
                    "module-siren-dry",
                    "DRY",
                    percent_text(props.dry),
                    props.dry,
                    dial,
                    v_cell_w,
                    0.55,
                ),
                make_knob(
                    "module-siren-echo",
                    "ECHO",
                    percent_text(props.echo),
                    props.echo,
                    dial,
                    v_cell_w,
                    0.35,
                ),
                make_knob(
                    "module-siren-verb",
                    "VERB",
                    percent_text(props.reverb),
                    props.reverb,
                    dial,
                    v_cell_w,
                    0.25,
                ),
            ];
            let knob_rows = cell_rows(knob_cells, 3, v_cell_w, 6.0, 6.0);
            let v_stack_w = 76.0;
            let stack_row = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .justify_center()
                .gap(14.0)
                .child(make_trigger(v_stack_w))
                .child(make_wave(v_stack_w));
            let grid_col = col()
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(knob_rows)
                .child(stack_row);
            let meter_h = 2.0 * dial + 138.0;
            let level_meter = static_meter(props.level, (props.level + 0.08).min(1.0));
            let meter = segmented_vertical(p, &level_meter, 6.0, meter_h).shrink_by(0.0);
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(4.0)
                .child(grid_col)
                .child(meter)
        };
        let body = body.opacity(if props.enabled { 1.0 } else { BYPASSED_OPACITY });

        let content = content_col(width, orientation).child(header).child(body);
        module_card("module-siren", p, width).child(content)
    }
}

// ── Isolator Bay ─────────────────────────────────────────────────────────────

fn with_isolator_band(
    state: &mut Gallery,
    three: bool,
    index: usize,
    edit: impl FnOnce(&mut super::mock::IsolatorBand),
) {
    let isolator = if three {
        &mut state.mock.isolator3
    } else {
        &mut state.mock.isolator4
    };
    if let Some(band) = isolator.bands.get_mut(index) {
        edit(band);
    }
}

/// Thin mock wrapper around the shared fader track and LED meter.
fn isolator_fader(
    p: &Palette,
    props: &super::mock::IsolatorProps,
    three: bool,
    index: usize,
    fader_h: f32,
    accent: Color,
    band: super::mock::IsolatorBand,
) -> El {
    let prefix = if three { "iso3" } else { "iso4" };
    let fraction = band.gain.clamp(0.0, 1.0);
    let fill = Live::new(fraction.max(BAND_FILL_FLOOR));
    let thumb = Live::new(fader_thumb_rect(fader_h, fraction));
    let track = vertical_fader_track::<Gallery>(p, accent, &fill, &thumb, UNITY_FADER_FRACTION);
    let meter = static_meter(
        if band.kill || band.hold {
            0.0
        } else {
            band.level
        },
        if band.kill || band.hold {
            0.0
        } else {
            (band.level + 0.12).min(1.0)
        },
    );
    let meter_el = segmented_vertical(p, &meter, 6.0, 48.0)
        .h_full()
        .absolute(54.0, 0.0);
    let aria = format!("{} {} gain", props.title, band.label);
    let fader_key = format!("module-{prefix}-band-{index}-fader");
    wheel_edit::<Gallery>(
        el().key(fader_key)
            .role("slider")
            .label(aria)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .size(BAND_FADER_W, fader_h)
            .shrink_by(0.0)
            .on_drag(move |state: &mut Gallery, drag: &mut Drag, _| {
                if drag.phase == Phase::Down {
                    let current = if three {
                        state.mock.isolator3.bands[index].gain
                    } else {
                        state.mock.isolator4.bands[index].gain
                    };
                    drag.data = current;
                }
                let travel = if drag.h > 1.0 {
                    drag.h
                } else {
                    BAND_FADER_TRAVEL
                };
                let next = (drag.data - drag.dy / travel).clamp(0.0, 1.0);
                with_isolator_band(state, three, index, |band| band.gain = next);
            })
            .on_double_press(move |state: &mut Gallery| {
                with_isolator_band(state, three, index, |band| band.gain = UNITY_FADER_FRACTION);
            })
            .child(track)
            .child(meter_el),
        |_: &Gallery| false,
        |_: &mut Gallery| {},
        move |state: &mut Gallery, notches: f32| {
            let current = if three {
                state.mock.isolator3.bands[index].gain
            } else {
                state.mock.isolator4.bands[index].gain
            };
            let next = wheel_moved(current, notches * WHEEL_STEP, 0.0, 1.0);
            with_isolator_band(state, three, index, |band| band.gain = next);
        },
    )
}

fn isolator_kill_hold(
    p: &Palette,
    three: bool,
    index: usize,
    band: super::mock::IsolatorBand,
) -> [El; 2] {
    let prefix = if three { "iso3" } else { "iso4" };
    let kill_key = format!("module-{prefix}-band-{index}-kill");
    let hold_key = format!("module-{prefix}-band-{index}-hold");
    let kill_label = format!("Kill {}", band.label);
    let hold_label = format!("Hold to kill {}", band.label);
    let kill = tiny_button::<Gallery, _>(
        p,
        kill_key,
        "KILL",
        band.kill,
        p.red,
        move |state: &mut Gallery| {
            with_isolator_band(state, three, index, |band| band.kill = !band.kill);
        },
    )
    .label(kill_label)
    .w(BAND_BUTTON_W)
    .min_w(BAND_BUTTON_W)
    .h(BAND_BUTTON_H)
    .min_h(BAND_BUTTON_H)
    .px(4.0)
    .py(0.0)
    .center()
    .shrink_by(0.0);
    let hold = momentary_button::<Gallery, _>(
        p,
        hold_key,
        "HOLD",
        band.hold,
        p.red,
        TYPE_BUTTON_SMALL,
        move |state: &mut Gallery, down: bool| {
            with_isolator_band(state, three, index, |band| band.hold = down);
        },
    )
    .label(hold_label)
    .w(BAND_BUTTON_W)
    .min_w(BAND_BUTTON_W)
    .h(BAND_BUTTON_H)
    .min_h(BAND_BUTTON_H)
    .px(4.0)
    .py(0.0)
    .center()
    .shrink_by(0.0);
    [kill, hold]
}

/// Horizontal rack-strip band: one header line (name + dB), short fader with KILL / HOLD
/// stacked beside it.
fn isolator_band_horizontal(
    p: &Palette,
    props: &super::mock::IsolatorProps,
    three: bool,
    index: usize,
    band: super::mock::IsolatorBand,
) -> El {
    let accent = p.band_colors[band.color_index.min(3)];
    let fraction = band.gain.clamp(0.0, 1.0);
    let head = row()
        .items_center()
        .justify_center()
        .gap(4.0)
        .shrink_by(0.0)
        .child(theme::label(band.label, 10.5, 800.0, accent))
        .child(theme::mono(
            band_gain_text(fraction, props.cap_db),
            9.5,
            600.0,
            if band.kill { p.dim } else { p.muted },
        ));
    let fader = isolator_fader(
        p,
        props,
        three,
        index,
        ISOLATOR_FADER_H_HORIZONTAL,
        accent,
        band,
    );
    let [kill, hold] = isolator_kill_hold(p, three, index, band);
    let buttons = col()
        .h(ISOLATOR_FADER_H_HORIZONTAL)
        .justify_center()
        .items_center()
        .gap(4.0)
        .child(kill)
        .child(hold);
    col()
        .key(format!(
            "module-{}-band-{index}",
            if three { "iso3" } else { "iso4" }
        ))
        .items_center()
        .gap(4.0)
        .child(head)
        .child(
            row()
                .items_center()
                .gap(4.0)
                .shrink_by(0.0)
                .child(fader)
                .child(buttons),
        )
}

/// Vertical unit-card band: name, dB, tall fader, then KILL and HOLD below.
fn isolator_band_vertical(
    p: &Palette,
    props: &super::mock::IsolatorProps,
    three: bool,
    index: usize,
    band: super::mock::IsolatorBand,
) -> El {
    let accent = p.band_colors[band.color_index.min(3)];
    let fraction = band.gain.clamp(0.0, 1.0);
    let head = col()
        .items_center()
        .gap(0.0)
        .child(theme::label(band.label, 10.5, 800.0, accent))
        .child(theme::mono(
            band_gain_text(fraction, props.cap_db),
            9.5,
            600.0,
            if band.kill { p.dim } else { p.muted },
        ));
    let fader = isolator_fader(
        p,
        props,
        three,
        index,
        ISOLATOR_FADER_H_VERTICAL,
        accent,
        band,
    );
    let [kill, hold] = isolator_kill_hold(p, three, index, band);
    col()
        .key(format!(
            "module-{}-band-{index}",
            if three { "iso3" } else { "iso4" }
        ))
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(6.0)
        .child(head)
        .child(fader)
        .child(
            row()
                .items_center()
                .gap(4.0)
                .shrink_by(0.0)
                .child(kill)
                .child(hold),
        )
}

fn isolator_rows(cells: Vec<El>, cols: usize, gap: f32, row_gap: f32) -> El {
    let cols = cols.max(1);
    let mut grid = col().w_full().min_w(0.0).gap(row_gap);
    let mut iter = cells.into_iter();
    let mut row_index = 0usize;
    loop {
        let mut cells_row = row()
            .key(format!("iso-row-{row_index}"))
            .w_full()
            .min_w(0.0)
            .items_start()
            .gap(gap);
        let mut any = false;
        for _ in 0..cols {
            let Some(cell) = iter.next() else { break };
            any = true;
            cells_row = cells_row.child(cell);
        }
        if !any {
            break;
        }
        grid = grid.child(cells_row);
        row_index += 1;
    }
    grid
}

fn isolator_cell(cell: El, cell_w: f32) -> El {
    col()
        .w(cell_w)
        .min_w(cell_w)
        .shrink_by(0.0)
        .items_center()
        .child(cell)
}

impl Gallery {
    /// Isolator Bay: horizontal bands sit side by side with KILL / HOLD stacked beside a short
    /// fader; vertical bands stack name, dB, tall fader and KILL / HOLD below.
    pub(crate) fn module_isolator(
        &self,
        props: &super::mock::IsolatorProps,
        orientation: ResolvedOrientation,
        width: f32,
    ) -> El {
        let p = theme::palette(self.theme);
        let cw = content_width(width, orientation);
        let count = props.count.clamp(1, 4);
        let three = count != 4;
        let key = if three {
            "module-isolator3"
        } else {
            "module-isolator4"
        };

        let header = row()
            .w_full()
            .min_w(0.0)
            .h(18.0)
            .min_h(18.0)
            .items_center()
            .gap(6.0)
            .child(
                theme::label(props.title, TYPE_SECTION_TITLE, 800.0, p.ink)
                    .nowrap()
                    .shrink_by(0.0),
            )
            .child(spacer())
            .child(badge(p, Badge::outline(props.tag, p.muted)));

        let body = if orientation.is_horizontal() {
            let gap = 6.0;
            let min_cell = 106.0;
            let fit = grid_columns(cw, count, min_cell, 4, gap).0;
            let cols = if count == 4 && fit == 3 { 2 } else { fit };
            let cell_w = ((cw - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(0.0);
            let cells: Vec<El> = (0..count)
                .map(|index| {
                    isolator_cell(
                        isolator_band_horizontal(p, props, three, index, props.bands[index]),
                        cell_w,
                    )
                })
                .collect();
            let grid = isolator_rows(cells, cols, gap, 8.0);
            module_body(orientation).w_full().min_w(0.0).child(grid)
        } else {
            let gap = 6.0;
            let min_cell = 100.0;
            let fit = grid_columns(cw, count, min_cell, 4, gap).0;
            let cols = if count == 4 {
                if fit >= 4 { 4 } else { 2 }
            } else {
                fit.clamp(1, count)
            };
            let cell_w = ((cw - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(0.0);
            let cells: Vec<El> = (0..count)
                .map(|index| {
                    isolator_cell(
                        isolator_band_vertical(p, props, three, index, props.bands[index]),
                        cell_w,
                    )
                })
                .collect();
            let grid = isolator_rows(cells, cols, gap, 10.0);
            module_body(orientation).w_full().min_w(0.0).child(grid)
        };

        let content = content_col(width, orientation).child(header).child(body);
        module_card(key, p, width).child(content)
    }
}

// ── Mixer Centre Strip ───────────────────────────────────────────────────────

fn gr_strip(p: &Palette, gr_db: f32, width: f32) -> El {
    let fraction = (gr_db / 12.0).clamp(0.0, 1.0);
    let meter = static_meter(fraction, fraction);
    let bar_w = (width - 16.0).clamp(80.0, 220.0);
    col()
        .key("module-mixer-gr")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(2.0)
        .child(theme::label("MASTER", TYPE_META, 800.0, p.ink))
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .px(4.0)
                .py(2.0)
                .gap(2.0)
                .items_center()
                .radius(HARDWARE_RADIUS)
                .fill(p.well)
                .border(1.0, p.line)
                .child(theme::mono(gr_text(gr_db), 9.5, 700.0, p.muted))
                .child(segmented_horizontal(p, &meter, bar_w, 8.0)),
        )
}

/// Compact gain-reduction block for the horizontal rack strip (fixed 104 pt wide).
fn gr_strip_compact(p: &Palette, gr_db: f32) -> El {
    let fraction = (gr_db / 12.0).clamp(0.0, 1.0);
    let meter = static_meter(fraction, fraction);
    col()
        .key("module-mixer-gr")
        .w(104.0)
        .min_w(104.0)
        .shrink_by(0.0)
        .items_center()
        .gap(2.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_center()
                .gap(4.0)
                .child(theme::label("MASTER", 8.5, 800.0, p.ink))
                .child(theme::mono(gr_text(gr_db), 9.0, 600.0, p.muted)),
        )
        .child(
            col()
                .w_full()
                .px(4.0)
                .py(2.0)
                .items_center()
                .radius(HARDWARE_RADIUS)
                .fill(p.well)
                .border(1.0, p.line)
                .child(segmented_horizontal(p, &meter, 96.0, 8.0)),
        )
}

fn mixer_meter_col(p: &Palette, caption: &'static str, level: f32, meter_h: f32) -> El {
    let meter = static_meter(level, (level + 0.10).min(1.0));
    col()
        .w(20.0)
        .min_w(20.0)
        .items_center()
        .gap(3.0)
        .shrink_by(0.0)
        .child(segmented_vertical(p, &meter, MIXER_METER_W, meter_h))
        .child(theme::mono(caption.to_owned(), 9.0, 800.0, p.muted))
}

fn mixer_cues(p: &Palette, props: &super::mock::MixerProps, column: bool) -> El {
    let cue_a = slktr_ui::button::deck_state_button::<Gallery, _>(
        p,
        "module-mixer-cue-a",
        "CUE A",
        props.cue_a,
        false,
        p.deck_a,
        |s: &mut Gallery| s.mock.mixer.cue_a = !s.mock.mixer.cue_a,
    )
    .label("Cue deck A");
    let split = slktr_ui::button::deck_state_button::<Gallery, _>(
        p,
        "module-mixer-split",
        "SPLIT",
        props.split,
        false,
        p.amber,
        |s: &mut Gallery| s.mock.mixer.split = !s.mock.mixer.split,
    )
    .label("Split cue");
    let cue_b = slktr_ui::button::deck_state_button::<Gallery, _>(
        p,
        "module-mixer-cue-b",
        "CUE B",
        props.cue_b,
        false,
        p.deck_b,
        |s: &mut Gallery| s.mock.mixer.cue_b = !s.mock.mixer.cue_b,
    )
    .label("Cue deck B");
    if column {
        col()
            .items_center()
            .gap(3.0)
            .shrink_by(0.0)
            .child(cue_a)
            .child(split)
            .child(cue_b)
    } else {
        row()
            .items_center()
            .gap(8.0)
            .shrink_by(0.0)
            .child(cue_a)
            .child(split)
            .child(cue_b)
    }
}

fn mixer_fx_hold(p: &Palette, props: &super::mock::MixerProps, column: bool) -> El {
    let hold_a = slktr_ui::button::fx_hold_paddle_face(
        p,
        "module-mixer-hold-a",
        "Deck A FX HOLD (momentary)",
        props.fx_hold_a,
        p.deck_a,
    )
    .on_drag(|s: &mut Gallery, drag: &mut Drag, _| match drag.phase {
        Phase::Down => s.mock.mixer.fx_hold_a = true,
        Phase::Up => s.mock.mixer.fx_hold_a = false,
        Phase::Move => {}
    });
    let hold_b = slktr_ui::button::fx_hold_paddle_face(
        p,
        "module-mixer-hold-b",
        "Deck B FX HOLD (momentary)",
        props.fx_hold_b,
        p.deck_b,
    )
    .on_drag(|s: &mut Gallery, drag: &mut Drag, _| match drag.phase {
        Phase::Down => s.mock.mixer.fx_hold_b = true,
        Phase::Up => s.mock.mixer.fx_hold_b = false,
        Phase::Move => {}
    });
    if column {
        col()
            .items_center()
            .gap(3.0)
            .shrink_by(0.0)
            .child(theme::label("FX HOLD", 8.0, 800.0, p.dim).nowrap())
            .child(
                row()
                    .items_center()
                    .gap(3.0)
                    .child(theme::label("A", 9.0, 800.0, p.deck_a))
                    .child(hold_a),
            )
            .child(
                row()
                    .items_center()
                    .gap(3.0)
                    .child(theme::label("B", 9.0, 800.0, p.deck_b))
                    .child(hold_b),
            )
    } else {
        row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(4.0)
            .child(theme::label("FX HOLD", 8.5, 800.0, p.dim).nowrap())
            .child(spacer())
            .child(theme::label("A", 9.5, 800.0, p.deck_a))
            .child(hold_a)
            .child(theme::label("B", 9.5, 800.0, p.deck_b))
            .child(hold_b)
    }
}

fn mixer_xf_core(p: &Palette, props: &super::mock::MixerProps, wide: bool) -> El {
    let fraction = ((props.crossfader.clamp(-1.0, 1.0) + 1.0) * 0.5).clamp(0.0, 1.0);
    let thumb = Live::new(crossfader_thumb_rect(fraction));
    let slider = wheel_edit::<Gallery>(
        el().key("module-mixer-crossfader")
            .role("slider")
            .label("Crossfader, minus one Deck A to plus one Deck B")
            .focusable(true)
            .cursor(Cursor::Pointer)
            .size(crossfader_travel(), CROSSFADER_SLIDER_H)
            .shrink_by(0.0)
            .on_drag(|s: &mut Gallery, drag: &mut Drag, _| {
                if drag.w > 0.0 {
                    s.mock.mixer.crossfader = crossfader_position_at(drag.x, drag.w);
                }
            })
            .on_double_press(|s: &mut Gallery| s.mock.mixer.crossfader = 0.0)
            .children(crossfader_track_children::<Gallery>(
                p, fraction, false, false, &thumb,
            )),
        |_: &Gallery| false,
        |_: &mut Gallery| {},
        |s: &mut Gallery, notches: f32| {
            let position = (s.mock.mixer.crossfader + 1.0) * 0.5;
            let next = wheel_moved(position, notches * WHEEL_STEP, 0.0, 1.0);
            s.mock.mixer.crossfader = next * 2.0 - 1.0;
        },
    );
    let side_a = crossfader_side_button_face(
        p,
        "module-mixer-xf-a",
        "A",
        "Auto-crossfade to Deck A",
        props.crossfader <= -0.999,
        p.deck_a,
        props.hidden_fader_a,
    )
    .on_press(|s: &mut Gallery| s.mock.mixer.crossfader = -1.0);
    let side_b = crossfader_side_button_face(
        p,
        "module-mixer-xf-b",
        "B",
        "Auto-crossfade to Deck B",
        props.crossfader >= 0.999,
        p.deck_b,
        props.hidden_fader_b,
    )
    .on_press(|s: &mut Gallery| s.mock.mixer.crossfader = 1.0);
    if wide {
        row()
            .w(CROSSFADER_TOTAL_W)
            .min_w(CROSSFADER_TOTAL_W)
            .h(CROSSFADER_WIDGET_H)
            .min_h(CROSSFADER_WIDGET_H)
            .shrink_by(0.0)
            .items_center()
            .gap(CROSSFADER_GAP)
            .child(side_a)
            .child(
                col()
                    .w(crossfader_travel())
                    .min_w(crossfader_travel())
                    .h(CROSSFADER_WIDGET_H)
                    .justify_center()
                    .items_center()
                    .shrink_by(0.0)
                    .child(slider),
            )
            .child(side_b)
    } else {
        col()
            .w(crossfader_travel())
            .min_w(crossfader_travel())
            .shrink_by(0.0)
            .items_center()
            .gap(4.0)
            .child(
                row()
                    .w(crossfader_travel())
                    .items_center()
                    .justify_between()
                    .child(side_a)
                    .child(side_b),
            )
            .child(slider)
    }
}

fn mixer_xf_section(p: &Palette, props: &super::mock::MixerProps, wide: bool, label_w: f32) -> El {
    let label_row = row()
        .w(label_w)
        .min_w(0.0)
        .items_center()
        .child(theme::label("CROSSFADER", 8.5, 800.0, p.dim))
        .child(spacer())
        .child(
            theme::mono(crossfader_text(props.crossfader), 8.5, 600.0, p.muted)
                .nowrap()
                .shrink_by(0.0),
        );
    col()
        .key("module-mixer-crossfader-section")
        .items_center()
        .gap(4.0)
        .child(label_row)
        .child(mixer_xf_core(p, props, wide))
}

impl Gallery {
    /// Mixer centre strip: horizontal is one strip at FULL, two rows at 540 and wraps below
    /// that; vertical is the app-style master column in a 420 pt card.
    pub(crate) fn module_mixer(
        &self,
        props: &super::mock::MixerProps,
        orientation: ResolvedOrientation,
        width: f32,
    ) -> El {
        let p = theme::palette(self.theme);
        let cw = content_width(width, orientation);

        let header = row()
            .w_full()
            .min_w(0.0)
            .h(18.0)
            .min_h(18.0)
            .items_center()
            .gap(6.0)
            .child(
                theme::label("MIXER CENTRE", TYPE_SECTION_TITLE, 800.0, p.ink)
                    .nowrap()
                    .shrink_by(0.0),
            )
            .child(spacer())
            .child(badge(p, Badge::outline("STEREO", p.muted)));

        let make_knobs = |cell_w: f32, dial: f32| -> Vec<El> {
            let knob = |key: &'static str,
                        caption: &'static str,
                        value_text: String,
                        fraction: f32,
                        accent: Color,
                        arc: KnobArc,
                        center_detent: bool,
                        reset: f32| {
                let get = match key {
                    "module-mixer-master" => {
                        (|g: &Gallery| g.mock.mixer.master) as fn(&Gallery) -> f32
                    }
                    "module-mixer-mic" => |g: &Gallery| g.mock.mixer.mic,
                    "module-mixer-phones" => |g: &Gallery| g.mock.mixer.phones,
                    _ => |g: &Gallery| g.mock.mixer.cue_mix,
                };
                let set = match key {
                    "module-mixer-master" => {
                        (|g: &mut Gallery, v: f32| g.mock.mixer.master = v) as fn(&mut Gallery, f32)
                    }
                    "module-mixer-mic" => |g: &mut Gallery, v: f32| g.mock.mixer.mic = v,
                    "module-mixer-phones" => |g: &mut Gallery, v: f32| g.mock.mixer.phones = v,
                    _ => |g: &mut Gallery, v: f32| g.mock.mixer.cue_mix = v,
                };
                mock_knob(
                    p,
                    key.to_owned(),
                    caption,
                    value_text,
                    fraction,
                    accent,
                    arc,
                    center_detent,
                    dial,
                    cell_w,
                    reset,
                    get,
                    set,
                )
            };
            vec![
                knob(
                    "module-mixer-master",
                    "MASTER",
                    percent_text(props.master),
                    props.master,
                    p.green,
                    KnobArc::Unipolar,
                    false,
                    0.66,
                ),
                knob(
                    "module-mixer-mic",
                    "MIC",
                    percent_text(props.mic),
                    props.mic,
                    p.violet,
                    KnobArc::Unipolar,
                    false,
                    0.42,
                ),
                knob(
                    "module-mixer-phones",
                    "PHONES",
                    percent_text(props.phones),
                    props.phones,
                    p.amber,
                    KnobArc::Unipolar,
                    false,
                    0.58,
                ),
                knob(
                    "module-mixer-cue-mix",
                    "CUE MIX",
                    percent_text(props.cue_mix),
                    props.cue_mix,
                    p.amber,
                    KnobArc::Bipolar,
                    true,
                    0.50,
                ),
            ]
        };

        let body = if orientation.is_horizontal() {
            if cw >= MIXER_ONE_ROW_MIN_W {
                let knobs = col().w(250.0).min_w(250.0).shrink_by(0.0).child(cell_rows(
                    make_knobs(58.0, 30.0),
                    4,
                    58.0,
                    6.0,
                    6.0,
                ));
                let strip = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(6.0)
                    .child(mixer_meter_col(p, "L", props.meter_l, 60.0))
                    .child(gr_strip_compact(p, props.gr_db))
                    .child(knobs)
                    .child(mixer_cues(p, props, true))
                    .child(mixer_fx_hold(p, props, true))
                    .child(mixer_xf_core(p, props, true))
                    .child(mixer_meter_col(p, "R", props.meter_r, 60.0));
                module_body(orientation).w_full().min_w(0.0).child(strip)
            } else if cw >= MIXER_TWO_ROW_MIN_W {
                let knobs = col().w(250.0).min_w(250.0).shrink_by(0.0).child(cell_rows(
                    make_knobs(58.0, 30.0),
                    4,
                    58.0,
                    6.0,
                    6.0,
                ));
                let row1 = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(8.0)
                    .child(mixer_meter_col(p, "L", props.meter_l, 60.0))
                    .child(gr_strip_compact(p, props.gr_db))
                    .child(knobs)
                    .child(mixer_meter_col(p, "R", props.meter_r, 60.0));
                let row2 = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(8.0)
                    .child(mixer_cues(p, props, true))
                    .child(mixer_fx_hold(p, props, true))
                    .child(mixer_xf_section(p, props, true, CROSSFADER_TOTAL_W));
                module_body(ResolvedOrientation::Vertical)
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(6.0)
                    .child(row1)
                    .child(row2)
            } else {
                let meter_h = 56.0;
                let row_a = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(6.0)
                    .child(mixer_meter_col(p, "L", props.meter_l, meter_h))
                    .child(gr_strip_compact(p, props.gr_db))
                    .child(mixer_meter_col(p, "R", props.meter_r, meter_h));
                let (fit, _) = grid_columns(cw, 4, 60.0, 4, 6.0);
                let (cols, cell_w) = if fit >= 4 {
                    (4, (cw - 18.0) / 4.0)
                } else {
                    (2, (cw - 6.0) / 2.0)
                };
                let dial = (cell_w * 0.45).clamp(28.0, 36.0);
                let knobs = cell_rows(make_knobs(cell_w, dial), cols, cell_w, 6.0, 6.0);
                let row_c = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_center()
                    .gap(12.0)
                    .child(mixer_cues(p, props, true))
                    .child(mixer_fx_hold(p, props, true));
                let xf_wide = cw >= CROSSFADER_TOTAL_W;
                let label_w = if xf_wide {
                    CROSSFADER_TOTAL_W
                } else {
                    cw.max(crossfader_travel())
                };
                let row_d = mixer_xf_section(p, props, xf_wide, label_w);
                module_body(ResolvedOrientation::Vertical)
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(6.0)
                    .child(row_a)
                    .child(knobs)
                    .child(row_c)
                    .child(row_d)
            }
        } else {
            let knob_gap = 6.0;
            let meter_gutter = 20.0 * 2.0 + knob_gap * 2.0;
            let knob_area = (cw - meter_gutter).max(0.0);
            let (cols, cell_w) = grid_columns(knob_area, 4, 62.0, 4, knob_gap);
            let dial = (cell_w * 0.45).clamp(30.0, 38.0);
            let knobs = cell_rows(make_knobs(cell_w, dial), cols, cell_w, knob_gap, knob_gap);
            let meter_h = if cols >= 4 { 64.0 } else { 116.0 };
            let meters_row = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(knob_gap)
                .child(mixer_meter_col(p, "L", props.meter_l, meter_h))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(col().w(knob_area).min_w(0.0).shrink_by(0.0).child(knobs)),
                )
                .child(mixer_meter_col(p, "R", props.meter_r, meter_h));
            let xf_wide = cw >= CROSSFADER_TOTAL_W;
            let label_w = if xf_wide {
                CROSSFADER_TOTAL_W
            } else {
                cw.max(crossfader_travel())
            };
            module_body(orientation)
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(gr_strip(p, props.gr_db, cw))
                .child(meters_row)
                .child(mixer_cues(p, props, false))
                .child(mixer_fx_hold(p, props, false))
                .child(mixer_xf_section(p, props, xf_wide, label_w))
        };

        let content = content_col(width, orientation).child(header).child(body);
        module_card("module-mixer", p, width).child(content)
    }
}

// ── Deck Header + Transport Strip ────────────────────────────────────────────

fn deck_meta_row(p: &Palette, props: &DeckProps) -> El {
    row()
        .items_center()
        .gap(8.0)
        .min_w(0.0)
        .shrink_by(1.0)
        .child(
            theme::label(props.artist, 9.5, 600.0, p.muted)
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(
            theme::mono(format!("{:.1} BPM", props.bpm), 9.5, 700.0, p.muted)
                .nowrap()
                .shrink_by(0.0),
        )
        .child(
            theme::label(props.key, 9.5, 800.0, p.amber)
                .nowrap()
                .shrink_by(0.0),
        )
}

fn deck_rew(p: &Palette) -> El {
    compact_rewind_face(
        p,
        "module-deck-rew".to_owned(),
        "Return to track start",
        &icons::REWIND,
    )
    .on_press(|s: &mut Gallery| s.mock.deck.playing = false)
}

fn deck_play(
    p: &Palette,
    props: &DeckProps,
    accent: Color,
    pad_x: f32,
    fill: bool,
    pulse: &Live<f32>,
) -> El {
    let look = if !props.loaded {
        PlayLook::Disabled
    } else if props.playing {
        PlayLook::Solid
    } else {
        PlayLook::Waiting
    };
    let (caption, glyph) = if props.loaded && props.playing {
        ("PAUSE", &icons::PAUSE)
    } else {
        ("PLAY", &icons::PLAY)
    };
    let visual = resolve_play_visual(p, accent, look);
    let face = play_face(PlayFaceSpec {
        key: "module-deck-play".to_owned(),
        caption,
        glyph,
        visual,
        button_px: pad_x,
        pulse: Some(pulse),
    })
    .on_press(|s: &mut Gallery| {
        if s.mock.deck.loaded {
            s.mock.deck.playing = !s.mock.deck.playing;
        }
    });
    if fill {
        face.grow(1.35).min_w(0.0)
    } else {
        face
    }
}

fn deck_cue(p: &Palette, props: &DeckProps, pad_x: f32) -> El {
    labeled_icon_button(
        p,
        "module-deck-cue",
        "CUE",
        &icons::CUE,
        props.cue_held,
        p.amber,
    )
    .px(pad_x)
    .on_drag(|s: &mut Gallery, drag: &mut Drag, _| match drag.phase {
        Phase::Down => {
            s.mock.deck.playing = false;
            s.mock.deck.cue_held = true;
        }
        Phase::Up => s.mock.deck.cue_held = false,
        Phase::Move => {}
    })
}

fn deck_prev(p: &Palette, accent: Color, pad_x: f32) -> El {
    labeled_icon_button(
        p,
        "module-deck-prev",
        "PREV",
        &icons::PREVIOUS_TRACK,
        false,
        accent,
    )
    .px(pad_x)
    .on_press(|s: &mut Gallery| {
        let count = super::mock::MOCK_TRACKS.len();
        let index = (s.mock.deck.track_index + count - 1) % count;
        s.mock.deck.set_track(index);
    })
}

fn deck_next(p: &Palette, accent: Color, pad_x: f32) -> El {
    labeled_icon_button_trailing(
        p,
        "module-deck-next",
        "NEXT",
        &icons::NEXT_TRACK,
        false,
        accent,
    )
    .px(pad_x)
    .on_press(|s: &mut Gallery| {
        let count = super::mock::MOCK_TRACKS.len();
        let index = (s.mock.deck.track_index + 1) % count;
        s.mock.deck.set_track(index);
    })
}

fn deck_loop_cluster(p: &Palette, props: &DeckProps, accent: Color) -> El {
    let loop_index = props.loop_index.min(LOOP_BEATS.len() - 1);
    let beats = deck_loop_beats(loop_index);
    let count_caption = match beats {
        1 => "1",
        2 => "2",
        4 => "4",
        8 => "8",
        16 => "16",
        _ => "32",
    };
    let loop_button = loop_face(
        p,
        LoopFaceSpec {
            key: "module-deck-loop".to_owned(),
            accessible: format!("Auto-loop {beats} beats"),
            caption: count_caption,
            glyph: &icons::LOOP,
            accent,
            active: props.loop_on,
            disabled: false,
        },
    )
    .on_press(|s: &mut Gallery| s.mock.deck.loop_on = !s.mock.deck.loop_on);
    row()
        .items_center()
        .gap(2.0)
        .shrink_by(0.0)
        .child(solid_button(
            p,
            "module-deck-loop-half",
            "1/2",
            false,
            accent,
            32.0,
            24.0,
            4.0,
            9.5,
            |s: &mut Gallery| {
                s.mock.deck.loop_index = s.mock.deck.loop_index.saturating_sub(1);
                s.mock.deck.loop_on = true;
            },
        ))
        .child(loop_button)
        .child(solid_button(
            p,
            "module-deck-loop-double",
            "2x",
            false,
            accent,
            32.0,
            24.0,
            4.0,
            9.5,
            |s: &mut Gallery| {
                let max = LOOP_BEATS.len() - 1;
                s.mock.deck.loop_index = (s.mock.deck.loop_index + 1).min(max);
                s.mock.deck.loop_on = true;
            },
        ))
}

fn deck_loop_row(p: &Palette, props: &DeckProps, accent: Color) -> El {
    row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(6.0)
        .child(theme::label("AUTO LOOP", 8.5, 800.0, p.dim).nowrap())
        .child(spacer())
        .child(deck_loop_cluster(p, props, accent))
}

/// Playback buttons in one row. `fill` stretches PLAY to fill the row (vertical cards);
/// otherwise PLAY keeps its natural width (horizontal strip).
fn deck_playback_row(
    p: &Palette,
    props: &DeckProps,
    accent: Color,
    pad_x: f32,
    fill: bool,
    pulse: &Live<f32>,
) -> El {
    let row_el = row().min_w(0.0).items_center().gap(4.0);
    let row_el = if fill { row_el.w_full() } else { row_el };
    row_el
        .child(deck_rew(p))
        .child(deck_play(p, props, accent, pad_x, fill, pulse))
        .child(deck_cue(p, props, pad_x))
        .child(deck_prev(p, accent, pad_x))
        .child(deck_next(p, accent, pad_x))
}

impl Gallery {
    /// Shared deck platter marker: classic, DVS with its ring look, or sonar. Clicking cycles
    /// the mock platter choice.
    fn deck_platter_marker(&self, p: &Palette, props: &DeckProps, accent: Color, size: f32) -> El {
        let mut marker = el()
            .key("module-deck-platter")
            .role("img")
            .label(format!("Deck platter: {}", props.platter.name()))
            .size(size, size)
            .min_w(size)
            .min_h(size)
            .shrink_by(0.0)
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut Gallery| s.mock.deck.platter = s.mock.deck.platter.next());
        match props.platter {
            PlatterMode::Classic => {
                let rev = LiveRev::new();
                let angle = Live::new(0.35);
                marker = marker.child(classic_platter_face(
                    p,
                    "module-deck-platter-face".to_owned(),
                    &rev,
                    &angle,
                    accent,
                    !props.playing || !props.loaded,
                ));
            }
            PlatterMode::Dvs => {
                let rev = LiveRev::new();
                let angle = Live::new(0.35);
                let cue_color = accent.alpha(if props.playing { 0.95 } else { 0.55 });
                marker = marker
                    .child(dvs_platter_face(
                        p,
                        "module-deck-platter-face".to_owned(),
                        &rev,
                        &angle,
                        cue_color,
                        accent,
                    ))
                    .child(platter_ring_face(
                        "module-deck-platter-ring".to_owned(),
                        resolve_platter_ring_visual(
                            p,
                            accent,
                            if props.loaded && props.playing {
                                PlatterRingLook::Solid
                            } else {
                                PlatterRingLook::Dimmed
                            },
                        ),
                        size,
                        &self.play_pulse,
                    ));
            }
            PlatterMode::SonarAccent | PlatterMode::SonarAmber => {
                let color = if props.platter == PlatterMode::SonarAccent {
                    accent
                } else {
                    p.amber
                };
                for child in sonar_face(p, "module-deck-platter", color, &self.play_pulse) {
                    marker = marker.child(child);
                }
            }
        }
        marker
    }

    fn deck_status_badge(p: &Palette, props: &DeckProps) -> El {
        let (caption, color) = if !props.loaded {
            ("NO TRACK", p.dim)
        } else if props.playing {
            ("PLAYING", p.green)
        } else {
            ("PAUSED", p.amber)
        };
        badge(p, Badge::tinted(caption, color, 0.18, 0.65))
    }

    fn deck_toggles(&self, p: &Palette, props: &DeckProps, accent: Color, pad: f32) -> El {
        row()
            .items_center()
            .gap(3.0)
            .shrink_by(0.0)
            .child(
                toggle_face(
                    p,
                    ToggleSpec {
                        key: "module-deck-q".to_owned(),
                        caption: "Q",
                        active: props.quantize,
                        accent: p.amber,
                        disabled: false,
                        pad,
                    },
                )
                .label("Quantize cues and loops")
                .on_press(|s: &mut Gallery| s.mock.deck.quantize = !s.mock.deck.quantize),
            )
            .child(
                toggle_face(
                    p,
                    ToggleSpec {
                        key: "module-deck-sync".to_owned(),
                        caption: "SYNC",
                        active: props.sync,
                        accent,
                        disabled: false,
                        pad,
                    },
                )
                .label("Tempo and phase sync")
                .on_press(|s: &mut Gallery| s.mock.deck.sync = !s.mock.deck.sync),
            )
            .child(
                toggle_face(
                    p,
                    ToggleSpec {
                        key: "module-deck-master".to_owned(),
                        caption: "MASTER",
                        active: props.master,
                        accent,
                        disabled: false,
                        pad,
                    },
                )
                .label("Master clock")
                .on_press(|s: &mut Gallery| s.mock.deck.master = !s.mock.deck.master),
            )
    }

    fn deck_meters(&self, p: &Palette, props: &DeckProps, accent: Color) -> El {
        let quality = Live::new(props.signal_quality.clamp(0.0, 1.0));
        let signal = el()
            .key("module-deck-signal")
            .role("img")
            .label(format!(
                "Timecode signal, quality {:.0} percent",
                props.signal_quality.clamp(0.0, 1.0) * 100.0
            ))
            .h(18.0)
            .px(4.0)
            .center()
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, p.line)
            .shrink_by(0.0)
            .child(signal_meter(
                p,
                "module-deck",
                props.loaded,
                &quality,
                accent,
            ));
        let beat_phase = Live::new(props.beat_phase.clamp(0.0, 1.0));
        let (beat_border, beat_bar, beat_lamp, beat_aria) = if props.beat_locked {
            (
                p.green.alpha(0.7),
                p.green,
                p.green,
                "Beat phase locked".to_owned(),
            )
        } else if props.master {
            (p.line, accent, accent, "Master beat phase".to_owned())
        } else {
            (p.line, p.muted, p.dim, "Beat phase".to_owned())
        };
        let beat = beat_pulse_indicator(
            p,
            BeatPulseSpec {
                key: "module-deck-beat-pulse".to_owned(),
                accessible: beat_aria,
                border: beat_border,
                dot_color: p.amber,
                bar_color: beat_bar,
                lamp_color: beat_lamp,
                pulse: &self.play_pulse,
                phase: &beat_phase,
            },
        );
        row()
            .items_center()
            .gap(4.0)
            .shrink_by(0.0)
            .child(signal)
            .child(beat)
    }

    fn deck_knob_cluster(&self, p: &Palette, props: &DeckProps, accent: Color) -> El {
        let gain_mode = props.knob_mode == KnobMode::Gain;
        let vol_mode = !gain_mode;
        let warning = vol_mode && props.hidden_fader_low;
        let gain_tone = if gain_mode {
            SegmentTone::Active
        } else {
            SegmentTone::Idle
        };
        let vol_tone = if warning {
            SegmentTone::Warning
        } else if vol_mode {
            SegmentTone::Active
        } else {
            SegmentTone::Idle
        };
        let seg_gain = segment_face(
            p,
            SegmentSpec {
                key: "module-deck-mode-gain".to_owned(),
                caption: "GAIN",
                accessible: "Deck A knob: gain trim".to_owned(),
                tone: gain_tone,
                accent,
                checked: gain_mode,
                pulse: None,
            },
        )
        .on_press(|s: &mut Gallery| s.mock.deck.knob_mode = KnobMode::Gain);
        let seg_vol = segment_face(
            p,
            SegmentSpec {
                key: "module-deck-mode-vol".to_owned(),
                caption: "VOL",
                accessible: "Deck A knob: channel volume".to_owned(),
                tone: vol_tone,
                accent,
                checked: vol_mode,
                pulse: if warning {
                    Some(&self.play_pulse)
                } else {
                    None
                },
            },
        )
        .on_press(|s: &mut Gallery| {
            if s.mock.deck.knob_mode == KnobMode::Vol {
                s.mock.deck.hidden_fader_low = !s.mock.deck.hidden_fader_low;
            } else {
                s.mock.deck.knob_mode = KnobMode::Vol;
            }
        });
        let segments = row()
            .w(68.0)
            .min_w(68.0)
            .gap(2.0)
            .child(seg_gain)
            .child(seg_vol);
        let use_gain = gain_mode;
        let (caption, value_text, fraction, arc, center_detent, reset) = if use_gain {
            (
                "GAIN",
                deck_gain_text(props.knob_gain),
                props.knob_gain,
                KnobArc::Bipolar,
                true,
                0.5,
            )
        } else {
            (
                "VOL",
                deck_vol_text(props.knob_vol),
                props.knob_vol,
                KnobArc::Unipolar,
                false,
                1.0,
            )
        };
        let aux_knob = mock_knob(
            p,
            "module-deck-knob".to_owned(),
            caption,
            value_text,
            fraction,
            accent,
            arc,
            center_detent,
            28.0,
            52.0,
            reset,
            move |g: &Gallery| {
                if use_gain {
                    g.mock.deck.knob_gain
                } else {
                    g.mock.deck.knob_vol
                }
            },
            move |g: &mut Gallery, v: f32| {
                if use_gain {
                    g.mock.deck.knob_gain = v;
                } else {
                    g.mock.deck.knob_vol = v;
                }
            },
        );
        let mut knob_side = col().items_center().gap(3.0).child(segments);
        if warning {
            knob_side = knob_side.child(
                warning_pill(
                    p,
                    WarningPillSpec {
                        key: "module-deck-hidden-pill".to_owned(),
                        caption: "A VOL",
                        accessible: "Deck A channel fader is low and hidden".to_owned(),
                        pulse: Some(&self.play_pulse),
                    },
                )
                .on_press(|s: &mut Gallery| s.mock.deck.hidden_fader_low = false),
            );
        }
        row()
            .items_center()
            .gap(4.0)
            .shrink_by(0.0)
            .child(aux_knob)
            .child(knob_side)
    }

    /// Deck header and transport strip. Horizontal is a rack strip (one row at FULL, two
    /// rows at 540, wraps below); vertical is a stacked unit card capped at 420 pt.
    pub(crate) fn module_deck(
        &self,
        props: &DeckProps,
        orientation: ResolvedOrientation,
        width: f32,
    ) -> El {
        let p = theme::palette(self.theme);
        let cw = content_width(width, orientation);
        let accent = p.deck_a;
        let pad = if cw < 300.0 { 4.0 } else { 6.0 };
        let deck_label = format!("DECK {}", props.deck);

        let content = if orientation.is_horizontal() {
            let platter_size = 36.0;
            let header = if cw >= 380.0 {
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(8.0)
                    .child(self.deck_platter_marker(p, props, accent, platter_size))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(1.0)
                            .child(
                                row()
                                    .items_center()
                                    .gap(5.0)
                                    .child(
                                        theme::label(&deck_label, 9.5, 800.0, accent)
                                            .nowrap()
                                            .shrink_by(0.0),
                                    )
                                    .child(Self::deck_status_badge(p, props)),
                            )
                            .child(
                                theme::label(props.title, TYPE_TRACK, 650.0, p.ink)
                                    .truncate()
                                    .min_w(0.0),
                            ),
                    )
                    .child(deck_meta_row(p, props))
            } else {
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(6.0)
                    .child(self.deck_platter_marker(p, props, accent, platter_size))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(1.0)
                            .child(
                                row()
                                    .items_center()
                                    .gap(5.0)
                                    .child(
                                        theme::label(&deck_label, 9.5, 800.0, accent)
                                            .nowrap()
                                            .shrink_by(0.0),
                                    )
                                    .child(Self::deck_status_badge(p, props)),
                            )
                            .child(
                                theme::label(props.title, TYPE_TRACK, 650.0, p.ink)
                                    .truncate()
                                    .min_w(0.0),
                            )
                            .child(deck_meta_row(p, props)),
                    )
            };

            let body = if cw >= DECK_ONE_ROW_MIN_W {
                let strip = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(8.0)
                    .child(self.deck_toggles(p, props, accent, pad))
                    .child(self.deck_meters(p, props, accent))
                    .child(self.deck_knob_cluster(p, props, accent))
                    .child(deck_playback_row(
                        p,
                        props,
                        accent,
                        pad,
                        false,
                        &self.play_pulse,
                    ))
                    .child(deck_loop_cluster(p, props, accent));
                module_body(orientation).w_full().min_w(0.0).child(strip)
            } else if cw >= DECK_TWO_ROW_MIN_W {
                let row1 = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(8.0)
                    .child(self.deck_toggles(p, props, accent, pad))
                    .child(self.deck_meters(p, props, accent))
                    .child(self.deck_knob_cluster(p, props, accent));
                let row2 = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(8.0)
                    .child(deck_playback_row(
                        p,
                        props,
                        accent,
                        pad,
                        false,
                        &self.play_pulse,
                    ))
                    .child(deck_loop_cluster(p, props, accent));
                module_body(ResolvedOrientation::Vertical)
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(6.0)
                    .child(row1)
                    .child(row2)
            } else if cw >= DECK_GAIN_ROW_MIN_W {
                let row1 = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(6.0)
                    .child(self.deck_toggles(p, props, accent, pad))
                    .child(self.deck_meters(p, props, accent))
                    .child(self.deck_knob_cluster(p, props, accent));
                let row2 = deck_playback_row(p, props, accent, pad, true, &self.play_pulse);
                module_body(ResolvedOrientation::Vertical)
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(6.0)
                    .child(row1)
                    .child(row2)
                    .child(deck_loop_row(p, props, accent))
            } else {
                let row1 = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(6.0)
                    .child(self.deck_toggles(p, props, accent, pad))
                    .child(self.deck_meters(p, props, accent));
                let row2 = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_center()
                    .child(self.deck_knob_cluster(p, props, accent));
                let row3 = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(4.0)
                    .child(deck_rew(p))
                    .child(deck_play(p, props, accent, pad, true, &self.play_pulse));
                let row4 = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(4.0)
                    .child(deck_cue(p, props, pad))
                    .child(deck_prev(p, accent, pad))
                    .child(deck_next(p, accent, pad))
                    .child(spacer());
                module_body(ResolvedOrientation::Vertical)
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(6.0)
                    .child(row1)
                    .child(row2)
                    .child(row3)
                    .child(row4)
                    .child(deck_loop_row(p, props, accent))
            };

            col()
                .w(cw)
                .min_w(0.0)
                .items_center()
                .gap(MODULE_GAP)
                .child(header)
                .child(body)
        } else {
            let platter_size = 44.0;
            let header = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(self.deck_platter_marker(p, props, accent, platter_size))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(
                            row()
                                .items_center()
                                .gap(5.0)
                                .child(
                                    theme::label(&deck_label, 9.5, 800.0, accent)
                                        .nowrap()
                                        .shrink_by(0.0),
                                )
                                .child(Self::deck_status_badge(p, props)),
                        )
                        .child(
                            theme::label(props.title, TYPE_TRACK, 650.0, p.ink)
                                .truncate()
                                .min_w(0.0),
                        ),
                );
            let meta_row = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .child(deck_meta_row(p, props).grow(1.0));
            let toggle_row = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .child(self.deck_toggles(p, props, accent, pad));
            let meter_row = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .child(self.deck_meters(p, props, accent));
            let gain_row = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .justify_center()
                .child(self.deck_knob_cluster(p, props, accent));
            let line1 = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(4.0)
                .child(deck_rew(p))
                .child(deck_play(p, props, accent, pad, true, &self.play_pulse))
                .child(deck_cue(p, props, pad));
            let line2 = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(4.0)
                .child(deck_prev(p, accent, pad))
                .child(deck_next(p, accent, pad))
                .child(spacer());
            content_col(width, orientation)
                .child(header)
                .child(meta_row)
                .child(toggle_row)
                .child(meter_row)
                .child(gain_row)
                .child(line1)
                .child(line2)
                .child(deck_loop_row(p, props, accent))
        };

        module_card("module-deck", p, width).child(content)
    }
}

// ── MODULES tab ──────────────────────────────────────────────────────────────

/// Inner width of the MODULES scroll content: body 1328 minus the 12 pt scrollbar gutter.
const MODULES_CONTENT_W: f32 = 1316.0;

/// Complete MODULES tab body: a clear MOCK DATA badge, paired horizontal rack strips of
/// similar height, and vertical unit cards below. Scrolls with the shared scroll bar.
pub(crate) fn modules_body(state: &Gallery, p: &Palette) -> El {
    let mock = state.mock;
    let h = ResolvedOrientation::Horizontal;
    let v = ResolvedOrientation::Vertical;
    let pair_w = (MODULES_CONTENT_W - 12.0) * 0.5;
    let triple_w = (MODULES_CONTENT_W - 2.0 * 12.0) / 3.0;

    let toolbar = row()
        .key("gallery-modules-toolbar")
        .w_full()
        .h(30.0)
        .min_h(30.0)
        .shrink_by(0.0)
        .items_center()
        .gap(10.0)
        .child(badge(p, Badge::solid("MOCK DATA", p.amber)))
        .child(
            theme::label(
                "Hardware modules built only from slktr-ui parts. Every control edits local demo state; no audio or MIDI.",
                9.5,
                600.0,
                p.muted,
            )
            .truncate()
            .min_w(0.0),
        )
        .child(spacer())
        .child(
            theme::mono("DRAG · WHEEL · CLICK".to_owned(), 8.5, 600.0, p.dim)
                .nowrap()
                .shrink_by(0.0),
        );

    let pair = |key: &'static str, left: El, right: El| {
        row()
            .key(key)
            .w_full()
            .min_w(0.0)
            .items_stretch()
            .gap(12.0)
            .child(left)
            .child(right)
    };

    let row_h1 = pair(
        "modules-row-echo-siren",
        state.module_tape_echo(&mock.echo, h, pair_w),
        state.module_dub_siren(&mock.siren, h, pair_w),
    );
    let row_h2 = row()
        .key("modules-row-mixer")
        .w_full()
        .min_w(0.0)
        .items_stretch()
        .child(state.module_mixer(&mock.mixer, h, MODULES_CONTENT_W));
    let row_h3 = pair(
        "modules-row-filter-deck",
        state.module_dub_filter(&mock.filter, h, pair_w),
        state.module_deck(&mock.deck, h, pair_w),
    );
    let row_h4 = pair(
        "modules-row-isolator4-iso3",
        state.module_isolator(&mock.isolator4, h, pair_w),
        state.module_isolator(&mock.isolator3, h, pair_w),
    );

    let vertical_row = |key: &'static str, cards: Vec<El>| {
        row()
            .key(key)
            .w_full()
            .min_w(0.0)
            .items_start()
            .gap(12.0)
            .children(cards)
    };
    let vertical_1 = vertical_row(
        "modules-row-vertical-fx",
        vec![
            state.module_tape_echo(&mock.echo, v, triple_w),
            state.module_dub_filter(&mock.filter, v, triple_w),
            state.module_dub_siren(&mock.siren, v, triple_w),
        ],
    );
    let vertical_2 = vertical_row(
        "modules-row-vertical-mix",
        vec![
            state.module_deck(&mock.deck, v, pair_w),
            state.module_mixer(&mock.mixer, v, pair_w),
        ],
    );
    let vertical_3 = vertical_row(
        "modules-row-vertical-isolator",
        vec![
            state.module_isolator(&mock.isolator4, v, pair_w),
            state.module_isolator(&mock.isolator3, v, pair_w),
        ],
    );

    let content = col()
        .key("gallery-modules-content")
        .w_full()
        .min_w(0.0)
        .pr(12.0)
        .gap(12.0)
        .child(row_h1)
        .child(row_h2)
        .child(row_h3)
        .child(row_h4)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(theme::label("VERTICAL UNIT CARDS", 9.0, 800.0, p.dim))
                .child(spacer())
                .child(theme::label("ALL SEVEN MODULES · SECOND FORM", 8.5, 600.0, p.dim).nowrap()),
        )
        .child(vertical_1)
        .child(vertical_2)
        .child(vertical_3);

    let viewport = col()
        .key("gallery-modules-viewport")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .on_layout_tx(|state: &mut Gallery, _rect: [f32; 4], tx: &mut Tx| {
            apply_initial_scroll(state, tx, "gallery-modules-viewport");
        })
        .child(content);
    let scroller = with_scroll_bar::<Gallery>(
        p,
        &state.modules_scroll,
        "gallery-modules-viewport",
        "Scroll hardware modules",
        viewport,
    );

    col()
        .key("gallery-modules")
        .w_full()
        .h(BODY_H)
        .shrink_by(0.0)
        .gap(10.0)
        .child(toolbar)
        .child(scroller)
}

/// Applies `SLKTR_GALLERY_SCROLL` once, on the first layout of a scroll viewport.
pub(crate) fn apply_initial_scroll(state: &mut Gallery, tx: &mut Tx, viewport_key: &'static str) {
    if state.initial_scroll > 0.0 && !state.scroll_applied {
        state.scroll_applied = true;
        tx.scroll_to_y(viewport_key, state.initial_scroll);
    }
}
