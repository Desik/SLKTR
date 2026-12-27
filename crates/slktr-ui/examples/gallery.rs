#![forbid(unsafe_code)]

//! Standalone SLKTR UI hardware gallery built directly on `rune` and `slktr-ui`.
//!
//! Run interactively with `cargo run -p slktr-ui --example gallery`, or headless through Rune
//! tooling: `--size 1360x720 --scale 1 --fps 12 --at 0.50 --snap gallery.png --tree tree.json`.
//! The layout is pinned to the 1360x720 reference viewport so every control, palette and meter
//! can be reviewed without compiling audio, SQLite or MIDI crates.

use rune::{
    AppSpec, Color, Cursor, Cx, Drag, El, Live, Phase, ScrollSpec, TextStyle, Tx, col, el, row,
    spacer, text,
};
use slktr_ui::button::{
    self, button_face, deck_state_button, dense_chip, icon_momentary_button, momentary_button,
    tiny_button,
};
use slktr_ui::crossfader::{
    CROSSFADER_GAP, CROSSFADER_SLIDER_H, CROSSFADER_TOTAL_W, CROSSFADER_WIDGET_H,
    crossfader_position_at, crossfader_thumb_rect, crossfader_track_children, crossfader_travel,
};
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
};
use slktr_ui::popover::{
    palette_swatches, popover_divider, popover_section_header, popover_segmented_button,
    popover_shell, skin_palette_preview,
};
use slktr_ui::scrollbar::{ScrollBarState, with_scroll_bar};
use slktr_ui::theme::{
    self, CONTROL_H, HARDWARE_RADIUS, Palette, TYPE_BRAND, TYPE_BUTTON, TYPE_BUTTON_SMALL, ThemeId,
};
use slktr_ui::wheel::{WHEEL_STEP, wheel_edit, wheel_moved};

const GALLERY_W: f32 = 1360.0;
const GALLERY_H: f32 = 720.0;
const HEADER_H: f32 = 36.0;
const BODY_H: f32 = 640.0;
const FADER_HEIGHT: f32 = 212.0;
const LIST_ROWS: usize = 20;
const LIST_ROW_H: f32 = 26.0;

struct Gallery {
    theme: ThemeId,
    knobs: [f32; 5],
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

impl Default for Gallery {
    fn default() -> Self {
        let faders = [UNITY_FADER_FRACTION, 0.60, 0.81];
        let crossfader = -0.18;
        let gallery = Self {
            theme: ThemeId::Matte,
            knobs: [0.62, 0.68, 0.66, 0.50, 0.42],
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

fn poll(state: &mut Gallery, t: f64, _tx: &mut Tx) -> bool {
    state.update_meters(t);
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
    let p = theme::palette(state.theme);
    col()
        .key("gallery-root")
        .w_full()
        .h_full()
        .fill(p.bg)
        .padding(16.0)
        .gap(12.0)
        .child(header(state, p))
        .child(
            row()
                .key("gallery-body")
                .w_full()
                .h(BODY_H)
                .shrink_by(0.0)
                .gap(12.0)
                .child(left_column(state, p))
                .child(middle_column(state, p))
                .child(right_column(state, p)),
        )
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
        .child(spacer())
        .child(theme::label("PALETTE", 9.5, 750.0, p.dim))
        .child(row().items_center().gap(6.0).children(themes))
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
        .w(344.0)
        .min_w(344.0)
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
        ),
        (
            KnobSpec {
                arc: KnobArc::Unipolar,
                ..KnobSpec::new(state.knobs[1], p.amber, 56.0)
            },
            "UNIPOLAR",
            format!("{:.2}", state.knobs[1]),
            0.68,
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
        ),
        (
            KnobSpec {
                learning: true,
                ..KnobSpec::new(state.knobs[4], p.learn, 56.0)
            },
            "MIDI LEARN",
            "LEARN".to_owned(),
            0.42,
        ),
    ];
    let main_knobs =
        row()
            .w_full()
            .items_start()
            .gap(8.0)
            .children(specs.into_iter().enumerate().map(
                |(index, (spec, caption, value, reset))| {
                    let study = knob_layout_view::<Gallery>(
                        p,
                        spec,
                        caption,
                        value,
                        KnobLayout::Stacked(102.0),
                    );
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
            "KnobArc::None matches v0.2.0. Arcs, detents and learn are opt-in.",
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

fn crossfader_side_button(
    p: &Palette,
    key: &'static str,
    letter: &'static str,
    label: &'static str,
    active: bool,
    accent: Color,
) -> El {
    button_face(p, key, label, active, accent)
        .w(26.0)
        .h(26.0)
        .min_w(26.0)
        .min_h(26.0)
        .shrink_by(0.0)
        .center()
        .on_press(move |state: &mut Gallery| {
            state.crossfader = if letter == "A" { -1.0 } else { 1.0 };
        })
        .child(
            text(letter)
                .font(TextStyle::new(12.0, 800.0))
                .color(if active { p.bg } else { accent }),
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
            false,
            false,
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
        .child(crossfader_side_button(
            p,
            "gallery-xf-a",
            "A",
            "Auto-crossfade to Deck A",
            a_active,
            p.deck_a,
        ))
        .child(center)
        .child(crossfader_side_button(
            p,
            "gallery-xf-b",
            "B",
            "Auto-crossfade to Deck B",
            b_active,
            p.deck_b,
        ));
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
            ("L", &state.meter_l),
            ("R", &state.meter_r),
            ("GR", &state.meter_h),
        ]
        .into_iter()
        .map(|(caption, meter)| {
            col()
                .w(30.0)
                .min_w(30.0)
                .items_center()
                .gap(4.0)
                .child(segmented_vertical(p, meter, 18.0, 196.0))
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
            "popover_shell · 12 pt padding · 1 px hairline · soft shadow",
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
            button_face(p, "gallery-face-filter", "Filter", state.filter, p.green)
                .h(CONTROL_H)
                .px(9.0)
                .center()
                .on_press(|s: &mut Gallery| s.filter = !s.filter)
                .child(button::button_label(p, "FILTER", state.filter, TYPE_BUTTON)),
        )
        .child(
            button_face(p, "gallery-face-rec", "Record", state.rec, p.red)
                .h(CONTROL_H)
                .px(9.0)
                .center()
                .on_press(|s: &mut Gallery| s.rec = !s.rec)
                .child(button::button_label(p, "REC", state.rec, TYPE_BUTTON)),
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
