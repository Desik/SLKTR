//! Rack sections: isolator, effects, siren and MIDI status.

use super::controls::{
    chip, compact_knob, momentary_button, param_knob, stacked_knob, tiny_button,
};
use super::theme::{
    AMBER, BAND_COLORS, DIM, GREEN, INK, LINE, MUTED, PANEL_HI, RED, VIOLET, divider, label, mono,
    panel_col, section_title,
};
use crate::State;
use crate::audio::Band;
use crate::audio::tape_echo::division_seconds;
use crate::params::{ParamId, format_gain_db};
use crate::preset::ModuleKind;
use rune::{Color, Cursor, El, col, el, row};

pub(crate) fn band_strip(state: &State, index: usize) -> El {
    let band = Band::ALL[index];
    let accent = BAND_COLORS[index];
    let kill = state.params.get_bool(ParamId::BAND_KILL[index]);
    let momentary = state.params.get_bool(ParamId::BAND_KILL_MOMENTARY[index]);
    let gain_text = format_gain_db(state.param(ParamId::BAND_GAIN[index]));

    col()
        .key(format!("band-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .justify_center()
        .gap(7.0)
        .child(label(band.label(), 12.0, 800.0, accent))
        .child(super::controls::band_fader(state, index))
        .child(mono(gain_text, 10.0, 600.0, MUTED))
        .child(
            row()
                .gap(4.0)
                .items_center()
                .child(chip(
                    match index {
                        0 => "kill-sub",
                        1 => "kill-bass",
                        2 => "kill-mids",
                        _ => "kill-tops",
                    },
                    "KILL",
                    kill,
                    RED,
                    move |state| state.toggle_kill(index),
                ))
                .child(momentary_button(
                    match index {
                        0 => "mom-sub",
                        1 => "mom-bass",
                        2 => "mom-mids",
                        _ => "mom-tops",
                    },
                    "MOM",
                    momentary,
                    RED,
                    move |state, active| state.set_momentary_kill(index, active),
                )),
        )
        .child(
            row()
                .gap(10.0)
                .items_center()
                .child(param_knob(
                    state,
                    match index {
                        0 => "echo-sub",
                        1 => "echo-bass",
                        2 => "echo-mids",
                        _ => "echo-tops",
                    },
                    "ECHO",
                    ParamId::BAND_ECHO_SEND[index],
                    accent,
                    40.0,
                ))
                .child(param_knob(
                    state,
                    match index {
                        0 => "verb-sub",
                        1 => "verb-bass",
                        2 => "verb-mids",
                        _ => "verb-tops",
                    },
                    "VERB",
                    ParamId::BAND_REVERB_SEND[index],
                    accent,
                    40.0,
                )),
        )
}

pub(crate) fn isolator(state: &State) -> El {
    let title = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(
            row()
                .gap(10.0)
                .items_center()
                .child(label("FOUR-WAY ISOLATOR", 13.0, 800.0, INK))
                .child(label("SUB · BASS · MIDS · TOPS", 9.0, 600.0, MUTED)),
        )
        // The crossover now reads these values from ParamStore; this label reflects the defaults.
        .child(label("CROSSOVERS 90 / 300 / 3K", 9.0, 600.0, DIM));

    let strips = row().w_full().grow(1.0).min_h(0.0).gap(4.0).children(
        Band::ALL
            .into_iter()
            .map(|band| band_strip(state, band.index())),
    );

    panel_col()
        .grow(1.0)
        .min_w(0.0)
        .gap(10.0)
        .child(title)
        .child(strips)
}

const ECHO_DIVISION_LABELS: [&str; 3] = ["1/4", "1/8D", "1/8"];
const FILTER_MODE_LABELS: [&str; 3] = ["LP", "HP", "BP"];
const FILTER_MODE_KEYS: [&str; 3] = ["filter-mode-lp", "filter-mode-hp", "filter-mode-bp"];

fn preset_step_button(
    key: String,
    caption: &'static str,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .px(4.0)
        .py(1.0)
        .radius(3.0)
        .fill(PANEL_HI)
        .border(1.0, LINE)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(label(caption, 8.0, 750.0, MUTED))
}

fn preset_name_button(state: &State, module: ModuleKind, accent: Color, name_width: f32) -> El {
    let caption = state.module_preset_label(module);
    let color =
        if state.module_presets[module.index()].is_some() && !state.module_preset_tweaked(module) {
            accent
        } else {
            MUTED
        };
    el().key(format!("{}-module-preset", module.key()))
        .role("button")
        .label(caption.clone())
        .focusable(true)
        .px(4.0)
        .py(1.0)
        .radius(3.0)
        .fill(PANEL_HI)
        .border(1.0, LINE)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.cycle_module_preset(module, true))
        .child(
            label(&caption, 8.0, 700.0, color)
                .truncate()
                .max_w(name_width),
        )
}

fn module_preset_cycler(state: &State, module: ModuleKind, accent: Color, name_width: f32) -> El {
    row()
        .gap(2.0)
        .items_center()
        .child(preset_step_button(
            format!("{}-preset-prev", module.key()),
            "<",
            move |state| state.cycle_module_preset(module, false),
        ))
        .child(preset_name_button(state, module, accent, name_width))
        .child(preset_step_button(
            format!("{}-preset-next", module.key()),
            ">",
            move |state| state.cycle_module_preset(module, true),
        ))
}

fn module_header(
    state: &State,
    title: &str,
    module: ModuleKind,
    accent: Color,
    name_width: f32,
) -> El {
    row()
        .w_full()
        .justify_between()
        .items_center()
        .child(label(title, 11.0, 750.0, INK))
        .child(module_preset_cycler(state, module, accent, name_width))
}

pub(crate) fn echo_rack(state: &State) -> El {
    let sync = state.params.get_bool(ParamId::ECHO_SYNC);
    let division = state.params.get_choice(ParamId::ECHO_DIVISION);
    let bpm = state.param(ParamId::TEMPO_BPM);
    let display_ms = if sync {
        division_seconds(bpm, division) * 1_000.0
    } else {
        state.param(ParamId::ECHO_TIME_MS)
    };
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(module_header(
            state,
            "TAPE ECHO",
            ModuleKind::Echo,
            GREEN,
            68.0,
        ))
        .child(
            row()
                .w_full()
                .justify_between()
                .child(compact_knob(
                    state,
                    "echo-time",
                    "TIME",
                    ParamId::ECHO_TIME_MS,
                    GREEN,
                    38.0,
                ))
                .child(compact_knob(
                    state,
                    "echo-feedback",
                    "FB",
                    ParamId::ECHO_FEEDBACK,
                    GREEN,
                    38.0,
                )),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .child(compact_knob(
                    state,
                    "echo-tone",
                    "TONE",
                    ParamId::ECHO_TONE,
                    GREEN,
                    38.0,
                ))
                .child(compact_knob(
                    state,
                    "echo-return",
                    "RET",
                    ParamId::ECHO_RETURN,
                    GREEN,
                    38.0,
                )),
        )
        .child(
            row()
                .w_full()
                .gap(4.0)
                .items_center()
                .child(tiny_button("echo-tap", "TAP", false, GREEN, |state| {
                    state.tap_tempo()
                }))
                .child(tiny_button("echo-sync", "SYNC", sync, GREEN, |state| {
                    state.toggle_echo_sync()
                }))
                .child(tiny_button(
                    "echo-division",
                    ECHO_DIVISION_LABELS[division.min(2)],
                    sync,
                    GREEN,
                    |state| state.cycle_echo_division(),
                )),
        )
        .child(mono(
            format!(
                "{display_ms:.0} ms · {} · {bpm:.1} BPM",
                ECHO_DIVISION_LABELS[division.min(2)]
            ),
            8.0,
            600.0,
            DIM,
        ))
}

pub(crate) fn reverb_rack(state: &State) -> El {
    let spring = state.params.get_choice(ParamId::REVERB_TYPE) == 0;

    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(module_header(
            state,
            "REVERB",
            ModuleKind::Reverb,
            VIOLET,
            68.0,
        ))
        .child(
            row()
                .w_full()
                .justify_between()
                .child(compact_knob(
                    state,
                    "reverb-size",
                    "DECAY",
                    ParamId::REVERB_DECAY,
                    VIOLET,
                    38.0,
                ))
                .child(compact_knob(
                    state,
                    "reverb-tone",
                    "TONE",
                    ParamId::REVERB_TONE,
                    VIOLET,
                    38.0,
                )),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .child(compact_knob(
                    state,
                    "reverb-damp",
                    "DAMP",
                    ParamId::REVERB_DAMPING,
                    VIOLET,
                    38.0,
                ))
                .child(compact_knob(
                    state,
                    "reverb-return",
                    "RET",
                    ParamId::REVERB_RETURN,
                    VIOLET,
                    38.0,
                )),
        )
        .child(row().w_full().gap(4.0).items_center().child(tiny_button(
            "reverb-type",
            if spring { "SPRING" } else { "ROOM" },
            spring,
            VIOLET,
            |state| state.toggle_reverb_type(),
        )))
        .child(mono(
            if spring {
                "dispersive tank".to_owned()
            } else {
                "freeverb room".to_owned()
            },
            8.0,
            600.0,
            DIM,
        ))
}

pub(crate) fn filter_rack(state: &State) -> El {
    let cutoff = state.param(ParamId::FILTER_CUTOFF_HZ);
    let cutoff_text = if cutoff >= 1_000.0 {
        format!("{:.1} kHz", cutoff / 1_000.0)
    } else {
        format!("{cutoff:.0} Hz")
    };
    let mode = state.params.get_choice(ParamId::FILTER_MODE).min(2);
    let master = state.params.get_choice(ParamId::DUB_FILTER_ROUTING) == 1;
    let enabled = state.params.get_bool(ParamId::FILTER_ENABLED);

    col()
        .gap(6.0)
        .child(module_header(
            state,
            "DUB FILTER",
            ModuleKind::Filter,
            AMBER,
            100.0,
        ))
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(param_knob(
                    state,
                    "filter-cutoff",
                    "CUT",
                    ParamId::FILTER_CUTOFF_HZ,
                    AMBER,
                    42.0,
                ))
                .child(param_knob(
                    state,
                    "filter-resonance",
                    "RES",
                    ParamId::FILTER_RESONANCE,
                    AMBER,
                    42.0,
                ))
                .child(
                    col()
                        .gap(4.0)
                        .child(row().gap(3.0).items_center().children((0..3).map(|index| {
                            tiny_button(
                                FILTER_MODE_KEYS[index],
                                FILTER_MODE_LABELS[index],
                                mode == index,
                                AMBER,
                                move |state| state.set_filter_mode(index),
                            )
                        })))
                        .child(
                            row()
                                .gap(3.0)
                                .items_center()
                                .child(tiny_button(
                                    "filter-toggle",
                                    if enabled { "ON" } else { "OFF" },
                                    enabled,
                                    AMBER,
                                    |state| state.toggle_filter(),
                                ))
                                .child(tiny_button(
                                    "filter-routing",
                                    if master { "MASTER" } else { "MUSIC" },
                                    master,
                                    AMBER,
                                    |state| state.toggle_filter_routing(),
                                )),
                        ),
                ),
        )
        .child(mono(
            format!(
                "{cutoff_text} · {}",
                if master { "MASTER" } else { "MUSIC" }
            ),
            8.0,
            600.0,
            DIM,
        ))
}

#[allow(clippy::too_many_arguments)]
fn send_group(
    state: &State,
    title: &str,
    accent: rune::Color,
    send_id: ParamId,
    punch_id: ParamId,
    hz_id: ParamId,
    q_id: ParamId,
    send_key: &'static str,
    hz_key: &'static str,
    q_key: &'static str,
    punch_key: &'static str,
) -> El {
    let punch = state.params.get_bool(punch_id);
    col()
        .gap(2.0)
        .child(label(title, 8.0, 700.0, accent))
        .child(
            row()
                .gap(4.0)
                .items_center()
                .child(stacked_knob(state, send_key, "SEND", send_id, accent, 28.0))
                .child(stacked_knob(state, hz_key, "BP", hz_id, accent, 28.0))
                .child(stacked_knob(state, q_key, "Q", q_id, accent, 28.0))
                .child(momentary_button(
                    punch_key,
                    "PUNCH",
                    punch,
                    accent,
                    move |state, active| state.set_punch(punch_id, active),
                )),
        )
}

pub(crate) fn aux_rack(state: &State) -> El {
    col()
        .gap(6.0)
        .child(section_title("AUX SENDS", "global · punch bandpass"))
        .child(
            row()
                .w_full()
                .justify_between()
                .child(send_group(
                    state,
                    "ECHO",
                    GREEN,
                    ParamId::ECHO_SEND,
                    ParamId::ECHO_PUNCH,
                    ParamId::ECHO_SEND_BANDPASS_HZ,
                    ParamId::ECHO_SEND_BANDPASS_Q,
                    "aux-echo-send",
                    "aux-echo-hz",
                    "aux-echo-q",
                    "aux-echo-punch",
                ))
                .child(send_group(
                    state,
                    "REVERB",
                    VIOLET,
                    ParamId::REVERB_SEND,
                    ParamId::REVERB_PUNCH,
                    ParamId::REVERB_SEND_BANDPASS_HZ,
                    ParamId::REVERB_SEND_BANDPASS_Q,
                    "aux-reverb-send",
                    "aux-reverb-hz",
                    "aux-reverb-q",
                    "aux-reverb-punch",
                )),
        )
}

const SIREN_WAVE_LABELS: [&str; 3] = ["SINE", "SQR", "SAW"];

pub(crate) fn siren_rack(state: &State) -> El {
    let waveform = state.params.get_choice(ParamId::SIREN_WAVEFORM).min(2);
    let latch = state.params.get_bool(ParamId::SIREN_LATCH);
    let on = state.params.get_bool(ParamId::SIREN_TRIGGER);

    col()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(label("DUB SIREN", 11.0, 750.0, INK))
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .child(module_preset_cycler(state, ModuleKind::Siren, RED, 108.0))
                        .child(label("WAVE", 8.0, 700.0, MUTED))
                        .child(tiny_button(
                            "siren-waveform",
                            SIREN_WAVE_LABELS[waveform],
                            waveform != 0,
                            RED,
                            |state| state.cycle_siren_waveform(),
                        )),
                ),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(stacked_knob(
                    state,
                    "siren-pitch",
                    "PITCH",
                    ParamId::SIREN_PITCH_HZ,
                    RED,
                    26.0,
                ))
                .child(stacked_knob(
                    state,
                    "siren-rate",
                    "RATE",
                    ParamId::SIREN_RATE_HZ,
                    RED,
                    26.0,
                ))
                .child(stacked_knob(
                    state,
                    "siren-depth",
                    "DEPTH",
                    ParamId::SIREN_DEPTH,
                    RED,
                    26.0,
                ))
                .child(stacked_knob(
                    state,
                    "siren-dry",
                    "DRY",
                    ParamId::SIREN_DRY,
                    RED,
                    26.0,
                ))
                .child(stacked_knob(
                    state,
                    "siren-echo",
                    "ECHO",
                    ParamId::SIREN_ECHO_SEND,
                    RED,
                    26.0,
                ))
                .child(stacked_knob(
                    state,
                    "siren-reverb",
                    "VERB",
                    ParamId::SIREN_REVERB_SEND,
                    RED,
                    26.0,
                ))
                .child(momentary_button(
                    "siren-fire",
                    "FIRE",
                    on,
                    RED,
                    |state, active| state.siren_fire(active),
                ))
                .child(tiny_button("siren-latch", "LATCH", latch, RED, |state| {
                    state.toggle_siren_latch()
                })),
        )
        .child(
            el().w_full()
                .h(3.0)
                .radius(1.5)
                .fill(DIM.alpha(0.55))
                .child(
                    el().h_full()
                        .w(1.0)
                        .radius(1.5)
                        .fill(RED)
                        .live_width(&state.live_siren),
                ),
        )
}

pub(crate) fn effects_rack(state: &State) -> El {
    panel_col()
        .w(430.0)
        .min_w(430.0)
        .h_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(14.0)
                .child(echo_rack(state))
                .child(el().w(1.0).h_full().fill(LINE))
                .child(reverb_rack(state)),
        )
        .child(divider())
        .child(filter_rack(state))
        .child(divider())
        .child(aux_rack(state))
        .child(divider())
        .child(siren_rack(state))
}
