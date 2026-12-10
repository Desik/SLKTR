//! Top transport, deck readout and master section.

use super::controls::{chip, param_knob};
use super::theme::{BLUE, DIM, GREEN, INK, LINE, MUTED, RED};
use crate::State;
use crate::params::ParamId;
use rune::{Color, Cursor, Drag, El, Live, TextStyle, col, el, row, text};

fn meter_bar(peak: &Live<f32>, rms: &Live<f32>, accent: Color) -> El {
    el().w(6.0)
        .h(52.0)
        .radius(2.0)
        .fill(Color { a: 0.8, ..DIM })
        .child(
            el().pin(None, None, None, Some(0.0))
                .w(6.0)
                .radius(2.0)
                .fill(accent)
                .live_height(peak),
        )
        .child(
            el().pin(None, None, Some(1.5), Some(0.0))
                .w(3.0)
                .radius(1.5)
                .fill(accent.alpha(0.55))
                .live_height(rms),
        )
}

fn db_scale() -> El {
    let mut scale = el().w(20.0).h(52.0);
    for (label, db) in [
        ("0", 0.0f32),
        ("-12", -12.0),
        ("-24", -24.0),
        ("-48", -48.0),
    ] {
        let y = ((0.0 - db) / 60.0) * 52.0;
        scale = scale
            .child(el().absolute(0.0, y).w(4.0).h(1.0).fill(MUTED))
            .child(
                el().absolute(5.0, (y - 3.0).max(0.0))
                    .w(15.0)
                    .child(text(label).font(TextStyle::new(6.0, 600.0)).color(DIM)),
            );
    }
    scale
}

fn master_meter(state: &State) -> El {
    let clip = el()
        .key("clip-reset")
        .role("button")
        .label("Reset clip indicator")
        .size(10.0, 10.0)
        .radius(2.0)
        .fill(if state.clip_hold { RED } else { DIM })
        .border(1.0, LINE)
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.reset_clip());

    col()
        .gap(3.0)
        .items_center()
        .child(
            row().gap(5.0).items_center().child(clip).child(
                text("GR 0.0 dB")
                    .key("gain-reduction")
                    .font(TextStyle::new(7.0, 600.0).mono().features("'tnum' 1"))
                    .color(DIM)
                    .live_text(&state.live_gr),
            ),
        )
        .child(
            row()
                .gap(4.0)
                .items_center()
                .child(
                    col()
                        .gap(1.0)
                        .items_center()
                        .child(
                            row()
                                .gap(2.0)
                                .child(meter_bar(&state.live_peak_l, &state.live_rms_l, GREEN))
                                .child(meter_bar(&state.live_peak_r, &state.live_rms_r, GREEN)),
                        )
                        .child(
                            row()
                                .gap(7.0)
                                .child(text("L").font(TextStyle::new(6.0, 600.0)).color(DIM))
                                .child(text("R").font(TextStyle::new(6.0, 600.0)).color(DIM)),
                        ),
                )
                .child(db_scale()),
        )
}

pub(crate) fn header(state: &State) -> El {
    let play_label = if state.playing { "PAUSE" } else { "PLAY" };
    let progress_fill = el()
        .h_full()
        .w(1.0)
        .radius(3.0)
        .fill(GREEN)
        .live_width(&state.live_progress);

    let progress = el()
        .key("progress")
        .role("slider")
        .label("Track position")
        .focusable(true)
        .h(6.0)
        .w(300.0)
        .radius(3.0)
        .fill(Color { a: 0.6, ..DIM })
        .cursor(Cursor::Pointer)
        .on_drag(|state: &mut State, drag: &mut Drag, _| {
            if drag.w > 0.0 {
                state.seek_fraction(drag.x / drag.w);
            }
        })
        .child(progress_fill);

    row()
        .w_full()
        .h(76.0)
        .gap(16.0)
        .items_center()
        .child(
            col()
                .gap(2.0)
                .child(
                    text("SLKTR")
                        .font(TextStyle::new(22.0, 850.0).tracking(1.0))
                        .color(INK),
                )
                .child(
                    text("OPEN DUB INSTRUMENT")
                        .font(TextStyle::new(8.5, 650.0).tracking(1.6))
                        .color(MUTED),
                ),
        )
        .child(el().w(1.0).h(40.0).fill(LINE))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(5.0)
                .child(
                    row()
                        .gap(8.0)
                        .items_center()
                        .child(
                            super::theme::label(&state.track_name, 13.0, 650.0, INK)
                                .truncate()
                                .max_w(420.0),
                        )
                        .child(if state.loading {
                            el().px(6.0)
                                .py(2.0)
                                .radius(3.0)
                                .fill(super::theme::AMBER)
                                .child(super::theme::label("LOADING", 8.0, 700.0, super::theme::BG))
                        } else if state.is_demo {
                            el().px(6.0)
                                .py(2.0)
                                .radius(3.0)
                                .fill(super::theme::PANEL_HI)
                                .child(super::theme::label("DEMO", 8.0, 700.0, MUTED))
                        } else {
                            el().size(0.0, 0.0)
                        }),
                )
                .child(
                    row().gap(10.0).items_center().child(progress).child(
                        text("0:00 / 0:00")
                            .key("time")
                            .font(TextStyle::new(10.0, 600.0).mono().features("'tnum' 1"))
                            .color(MUTED)
                            .live_text(&state.live_time),
                    ),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(chip(
                    "transport",
                    play_label,
                    state.playing,
                    GREEN,
                    |state| state.toggle_play(),
                ))
                .child(chip(
                    "loop",
                    "LOOP",
                    state.params.get_bool(ParamId::DECK_LOOP),
                    BLUE,
                    |state| state.toggle_param(ParamId::DECK_LOOP),
                ))
                .child(super::crate_panel::crate_toggle(state))
                .child(master_meter(state))
                .child(param_knob(
                    state,
                    "master",
                    "MAIN",
                    ParamId::MASTER_GAIN,
                    GREEN,
                    52.0,
                )),
        )
}
