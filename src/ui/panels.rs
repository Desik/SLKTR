//! Rack sections: deck isolators, the post-isolator sends and the five FX modules.

use super::controls::{band_fader, compact_knob, momentary_button, stacked_knob, tiny_button};
use super::theme::{
    HARDWARE_RADIUS, Palette, divider, label, mono, palette, panel_col, section_title,
};
use crate::State;
use crate::audio::Band;
use crate::audio::tape_echo::division_seconds;
use crate::params::{ParamId, format_gain_db};
use crate::preset::{LayoutMode, ModuleKind};
use rune::{Color, Cursor, El, col, el, row};

const ECHO_DIVISION_LABELS: [&str; 3] = ["1/4", "1/8D", "1/8"];
const FILTER_MODE_LABELS: [&str; 3] = ["LP", "HP", "BP"];
const FILTER_MODE_KEYS: [&str; 3] = ["filter-mode-lp", "filter-mode-hp", "filter-mode-bp"];
const SIREN_WAVE_LABELS: [&str; 3] = ["SINE", "SQR", "SAW"];

/// The dual-deck rack gives every card one fixed vertical rhythm: a header band, a reserved
/// group-label eyebrow, a primary knob row anchored at the same Y, then a secondary group
/// pinned to the card's bottom baseline.
const CARD_HEADER_H: f32 = 18.0;
const CARD_EYEBROW_H: f32 = 9.0;
const CARD_PRIMARY_H: f32 = 56.0;
const CARD_SECONDARY_H: f32 = 58.0;
const CARD_GAP: f32 = 3.0;
const CARD_BOTTOM_PAD: f32 = 2.0;
const CARD_KNOB: f32 = 28.0;
const CARD_SIREN_KNOB: f32 = 28.0;

/// The single-deck rack's primary dial sizes and internal module gap; every module is laid
/// out on four equal column guides through `grid_cell` and `knob_grid`.
const RACK_KNOB: f32 = 28.0;
const RACK_SIREN_KNOB: f32 = 24.0;
const MODULE_GAP: f32 = 2.0;

/// An equal-width cell in a module's column grid, centring its control.
fn grid_cell(children: impl IntoIterator<Item = El>) -> El {
    col().grow(1.0).min_w(0.0).items_center().children(children)
}

/// An empty column cell; keeps the remaining guides at equal widths.
fn grid_blank() -> El {
    el().grow(1.0).min_w(0.0)
}

/// A row of equal-width knob cells, anchored at the top so every dial shares one Y.
fn knob_grid(children: impl IntoIterator<Item = El>) -> El {
    row().w_full().items_start().children(children)
}

/// The fixed-height header band shared by all five horizontal cards.
fn card_header(children: impl IntoIterator<Item = El>) -> El {
    row()
        .w_full()
        .h(CARD_HEADER_H)
        .min_h(CARD_HEADER_H)
        .items_center()
        .children(children)
}

/// The reserved group-label band; only Aux Punch uses it in the horizontal rack.
fn card_eyebrow(title: Option<(&str, Color)>) -> El {
    let band = row()
        .w_full()
        .h(CARD_EYEBROW_H)
        .min_h(CARD_EYEBROW_H)
        .items_center();
    match title {
        Some((text, accent)) => band.child(label(text, 6.5, 800.0, accent)),
        None => band,
    }
}

/// The primary row: fixed height, knobs anchored at its top edge.
fn card_primary(children: impl IntoIterator<Item = El>) -> El {
    row()
        .w_full()
        .h(CARD_PRIMARY_H)
        .min_h(CARD_PRIMARY_H)
        .items_start()
        .children(children)
}

/// The secondary group: fixed height, content pinned to the bottom baseline.
fn card_secondary(children: impl IntoIterator<Item = El>) -> El {
    col()
        .w_full()
        .h(CARD_SECONDARY_H)
        .min_h(CARD_SECONDARY_H)
        .justify_end()
        .children(children)
}

/// One horizontal FX card with the shared header / eyebrow / primary / secondary rhythm.
fn card_root(children: impl IntoIterator<Item = El>) -> El {
    col()
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .gap(CARD_GAP)
        .pb(CARD_BOTTOM_PAD)
        .children(children)
}

fn band_strip(state: &State, deck: usize, index: usize) -> El {
    let p = palette(state.settings.theme);
    let band = Band::ALL[index];
    let accent = p.band_colors[index];
    let kill = state.params.get_bool(ParamId::BAND_KILLS[deck][index]);
    let momentary = state
        .params
        .get_bool(ParamId::BAND_KILL_MOMENTARIES[deck][index]);
    let gain_text = format_gain_db(state.param(ParamId::BAND_GAINS[deck][index]));
    let single = state.settings.layout == LayoutMode::SingleDeck;

    // Both layouts stack the band name over its dB readout, centred above the fader.
    let head = col()
        .items_center()
        .gap(1.0)
        .child(label(
            band.label(),
            if single { 12.0 } else { 9.5 },
            800.0,
            accent,
        ))
        .child(mono(
            gain_text,
            if single { 8.5 } else { 7.2 },
            600.0,
            p.muted,
        ));

    col()
        .key(format!("band-{deck}-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .items_center()
        .gap(if single { 3.0 } else { 2.0 })
        .child(head)
        .child(band_fader(state, deck, index))
        .child(
            row()
                .gap(3.0)
                .items_center()
                .child(tiny_button(
                    p,
                    format!("band-{deck}-{index}-kill"),
                    "KILL",
                    kill,
                    p.red,
                    move |state| state.toggle_band_kill(deck, index),
                ))
                .child(momentary_button(
                    p,
                    format!("band-{deck}-{index}-mom"),
                    "MOM",
                    momentary,
                    p.red,
                    move |state, active| state.set_band_momentary_kill(deck, index, active),
                )),
        )
}

/// One deck's four-way isolator with its post-isolator echo/reverb sends.
pub(crate) fn deck_isolator(state: &State, deck: usize) -> El {
    let p = palette(state.settings.theme);
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let deck_caption = if deck == 0 { "DECK A" } else { "DECK B" };
    let title = if single {
        "FOUR-WAY ISOLATOR".to_owned()
    } else {
        format!("{deck_caption} ISOLATOR")
    };
    let hint = if single {
        "SUB · BASS · MIDS · TOPS"
    } else {
        "4 BAND"
    };
    let strips = row().w_full().grow(1.0).min_h(0.0).children(
        Band::ALL
            .into_iter()
            .map(|band| band_strip(state, deck, band.index())),
    );
    let knob_size = if single { 34.0 } else { 20.0 };
    let send_hint = if single {
        format!("{deck_caption} · ECHO / REVERB")
    } else {
        "ECHO · VERB".to_owned()
    };
    // Deck B mirrors the strip: sends sit on the inner/left edge, the legend on the outer/right.
    let mirrored = !single && deck == 1;

    let legend = col().gap(1.0);
    let legend = if mirrored {
        legend.items_end()
    } else {
        legend.items_start()
    };
    let legend = legend
        .child(label(
            "POST-ISOLATOR",
            if single { 6.5 } else { 5.4 },
            800.0,
            p.muted,
        ))
        .child(label(
            &send_hint,
            if single { 5.8 } else { 5.2 },
            600.0,
            p.dim,
        ));
    let sends = row()
        .gap(if single { 12.0 } else { 8.0 })
        .items_center()
        .child(stacked_knob(
            state,
            format!("deck-{deck}-echo-send"),
            "ECHO",
            ParamId::DECK_ECHO_SENDS[deck],
            p.green,
            knob_size,
        ))
        .child(stacked_knob(
            state,
            format!("deck-{deck}-reverb-send"),
            "VERB",
            ParamId::DECK_REVERB_SENDS[deck],
            p.violet,
            knob_size,
        ));
    let send_strip = row().w_full().items_center().gap(6.0);
    let send_strip = if mirrored {
        send_strip.child(sends).child(el().grow(1.0)).child(legend)
    } else {
        send_strip.child(legend).child(el().grow(1.0)).child(sends)
    };

    let title_group = row().gap(8.0).items_center().child(label(
        &title,
        if single { 12.0 } else { 8.5 },
        800.0,
        p.ink,
    ));
    // The single-deck header keeps its Deck A tag; the dual headers already name the deck.
    let title_group = if single {
        title_group.child(label(deck_caption, 8.0, 750.0, accent))
    } else {
        title_group
    };

    panel_col(p)
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .padding(if single { 10.0 } else { 4.0 })
        .gap(if single { 6.0 } else { 4.0 })
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(title_group)
                .child(label(hint, if single { 7.5 } else { 5.5 }, 600.0, p.dim)),
        )
        .child(divider(p))
        .child(strips)
        .child(divider(p))
        .child(
            el().w_full()
                .px(if single { 8.0 } else { 3.0 })
                .py(if single { 4.0 } else { 2.0 })
                .fill(p.well)
                .border(1.0, p.line)
                .radius(HARDWARE_RADIUS)
                .child(send_strip),
        )
}

fn preset_step_button(
    p: &Palette,
    key: String,
    caption: &'static str,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    tiny_button(p, key, caption, false, p.muted, on_press)
}

fn preset_name_button(
    state: &State,
    p: &Palette,
    module: ModuleKind,
    accent: Color,
    name_width: f32,
) -> El {
    let caption = state.module_preset_label(module);
    let active =
        state.module_presets[module.index()].is_some() && !state.module_preset_tweaked(module);
    el().key(format!("{}-module-preset", module.key()))
        .role("button")
        .label(caption.clone())
        .focusable(true)
        .px(4.0)
        .py(1.0)
        .radius(HARDWARE_RADIUS)
        .fill(if active {
            accent.alpha(0.16)
        } else {
            p.panel_hi
        })
        .border(1.0, if active { accent } else { p.line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| state.cycle_module_preset(module, true))
        .child(
            label(&caption, 7.0, 700.0, if active { accent } else { p.muted })
                .truncate()
                .max_w(name_width),
        )
}

fn module_preset_cycler(
    state: &State,
    p: &Palette,
    module: ModuleKind,
    accent: Color,
    name_width: f32,
) -> El {
    row()
        .gap(2.0)
        .items_center()
        .child(preset_step_button(
            p,
            format!("{}-preset-prev", module.key()),
            "<",
            move |state| state.cycle_module_preset(module, false),
        ))
        .child(preset_name_button(state, p, module, accent, name_width))
        .child(preset_step_button(
            p,
            format!("{}-preset-next", module.key()),
            ">",
            move |state| state.cycle_module_preset(module, true),
        ))
}

fn module_header(
    state: &State,
    p: &Palette,
    title: &str,
    module: ModuleKind,
    accent: Color,
    name_width: f32,
    title_size: f32,
) -> El {
    row()
        .w_full()
        .justify_between()
        .items_center()
        .gap(4.0)
        .child(label(title, title_size, 750.0, p.ink))
        .child(module_preset_cycler(state, p, module, accent, name_width))
}

/// TAPE ECHO: TIME/FB/TONE/RET on the four column guides in the vertical rack, with MOD in
/// column one; in the horizontal card the same four knobs are the primary row and MOD/TAP
/// share the lower baseline.
fn echo_section(state: &State, p: &Palette, vertical: bool) -> El {
    let sync = state.params.get_bool(ParamId::ECHO_SYNC);
    let division = state.params.get_choice(ParamId::ECHO_DIVISION);
    let bpm = state.param(ParamId::TEMPO_BPM);
    let display_ms = if sync {
        division_seconds(bpm, division) * 1_000.0
    } else {
        state.param(ParamId::ECHO_TIME_MS)
    };
    let knob = if vertical { RACK_KNOB } else { CARD_KNOB };
    let tap_row = row()
        .gap(3.0)
        .items_center()
        .child(tiny_button(p, "echo-tap", "TAP", false, p.green, |state| {
            state.tap_tempo()
        }))
        .child(tiny_button(
            p,
            "echo-sync",
            "SYNC",
            sync,
            p.green,
            |state| state.toggle_echo_sync(),
        ))
        .child(tiny_button(
            p,
            "echo-division",
            ECHO_DIVISION_LABELS[division.min(2)],
            sync,
            p.green,
            |state| state.cycle_echo_division(),
        ));
    let readout = mono(
        format!(
            "{display_ms:.0} ms · {} · {bpm:.1} BPM",
            ECHO_DIVISION_LABELS[division.min(2)]
        ),
        6.6,
        600.0,
        p.dim,
    );

    if vertical {
        return col()
            .w_full()
            .min_w(0.0)
            .gap(MODULE_GAP)
            .child(module_header(
                state,
                p,
                "TAPE ECHO",
                ModuleKind::Echo,
                p.green,
                96.0,
                10.5,
            ))
            .child(knob_grid([
                grid_cell([compact_knob(
                    state,
                    "echo-time",
                    "TIME",
                    ParamId::ECHO_TIME_MS,
                    p.green,
                    knob,
                )]),
                grid_cell([compact_knob(
                    state,
                    "echo-feedback",
                    "FB",
                    ParamId::ECHO_FEEDBACK,
                    p.green,
                    knob,
                )]),
                grid_cell([compact_knob(
                    state,
                    "echo-tone",
                    "TONE",
                    ParamId::ECHO_TONE,
                    p.green,
                    knob,
                )]),
                grid_cell([compact_knob(
                    state,
                    "echo-return",
                    "RET",
                    ParamId::ECHO_RETURN,
                    p.green,
                    knob,
                )]),
            ]))
            .child(
                row()
                    .w_full()
                    .items_end()
                    .gap(4.0)
                    .child(grid_cell([compact_knob(
                        state,
                        "echo-mod",
                        "MOD",
                        ParamId::ECHO_MODULATION,
                        p.green,
                        knob,
                    )]))
                    .child(
                        col()
                            .grow(3.0)
                            .min_w(0.0)
                            .items_end()
                            .gap(2.0)
                            .child(tap_row)
                            .child(readout),
                    ),
            );
    }

    card_root([
        card_header([module_header(
            state,
            p,
            "TAPE ECHO",
            ModuleKind::Echo,
            p.green,
            58.0,
            9.5,
        )]),
        card_eyebrow(None),
        card_primary([
            grid_cell([compact_knob(
                state,
                "echo-time",
                "TIME",
                ParamId::ECHO_TIME_MS,
                p.green,
                knob,
            )]),
            grid_cell([compact_knob(
                state,
                "echo-feedback",
                "FB",
                ParamId::ECHO_FEEDBACK,
                p.green,
                knob,
            )]),
            grid_cell([compact_knob(
                state,
                "echo-tone",
                "TONE",
                ParamId::ECHO_TONE,
                p.green,
                knob,
            )]),
            grid_cell([compact_knob(
                state,
                "echo-return",
                "RET",
                ParamId::ECHO_RETURN,
                p.green,
                knob,
            )]),
        ]),
        el().grow(1.0).min_h(0.0),
        card_secondary([row()
            .w_full()
            .items_center()
            .child(grid_cell([compact_knob(
                state,
                "echo-mod",
                "MOD",
                ParamId::ECHO_MODULATION,
                p.green,
                knob,
            )]))
            .child(grid_blank())
            .child(
                col()
                    .grow(2.0)
                    .min_w(0.0)
                    .items_end()
                    .gap(2.0)
                    .child(tap_row)
                    .child(readout),
            )]),
    ])
}

/// REVERB: four knobs on columns one to four, with the spring/room switch and its legend on
/// the lower baseline.
fn reverb_section(state: &State, p: &Palette, vertical: bool) -> El {
    let spring = state.params.get_choice(ParamId::REVERB_TYPE) == 0;
    let knob = if vertical { RACK_KNOB } else { CARD_KNOB };
    let caption = if spring {
        "dispersive tank".to_owned()
    } else {
        "freeverb room".to_owned()
    };
    let type_button = tiny_button(
        p,
        "reverb-type",
        if spring { "SPRING" } else { "ROOM" },
        spring,
        p.violet,
        |state| state.toggle_reverb_type(),
    );

    if vertical {
        return col()
            .w_full()
            .min_w(0.0)
            .gap(MODULE_GAP)
            .child(module_header(
                state,
                p,
                "REVERB",
                ModuleKind::Reverb,
                p.violet,
                96.0,
                10.5,
            ))
            .child(knob_grid([
                grid_cell([compact_knob(
                    state,
                    "reverb-size",
                    "DECAY",
                    ParamId::REVERB_DECAY,
                    p.violet,
                    knob,
                )]),
                grid_cell([compact_knob(
                    state,
                    "reverb-tone",
                    "TONE",
                    ParamId::REVERB_TONE,
                    p.violet,
                    knob,
                )]),
                grid_cell([compact_knob(
                    state,
                    "reverb-damp",
                    "DAMP",
                    ParamId::REVERB_DAMPING,
                    p.violet,
                    knob,
                )]),
                grid_cell([compact_knob(
                    state,
                    "reverb-return",
                    "RET",
                    ParamId::REVERB_RETURN,
                    p.violet,
                    knob,
                )]),
            ]))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(4.0)
                    .child(grid_cell([type_button]))
                    .child(
                        col()
                            .grow(3.0)
                            .min_w(0.0)
                            .items_end()
                            .child(mono(caption, 6.6, 600.0, p.dim)),
                    ),
            );
    }

    card_root([
        card_header([module_header(
            state,
            p,
            "REVERB",
            ModuleKind::Reverb,
            p.violet,
            58.0,
            9.5,
        )]),
        card_eyebrow(None),
        card_primary([
            grid_cell([compact_knob(
                state,
                "reverb-size",
                "DECAY",
                ParamId::REVERB_DECAY,
                p.violet,
                knob,
            )]),
            grid_cell([compact_knob(
                state,
                "reverb-tone",
                "TONE",
                ParamId::REVERB_TONE,
                p.violet,
                knob,
            )]),
            grid_cell([compact_knob(
                state,
                "reverb-damp",
                "DAMP",
                ParamId::REVERB_DAMPING,
                p.violet,
                knob,
            )]),
            grid_cell([compact_knob(
                state,
                "reverb-return",
                "RET",
                ParamId::REVERB_RETURN,
                p.violet,
                knob,
            )]),
        ]),
        el().grow(1.0).min_h(0.0),
        card_secondary([row()
            .w_full()
            .items_end()
            .gap(4.0)
            .child(type_button)
            .child(el().grow(1.0))
            .child(mono(caption, 6.6, 600.0, p.dim))]),
    ])
}

/// DUB FILTER: CUT/RES own columns one and two; the mode buttons take column three and the
/// OFF/MUSIC routing column four, with the cutoff readout under them.
fn filter_section(state: &State, p: &Palette, vertical: bool) -> El {
    let cutoff = state.param(ParamId::FILTER_CUTOFF_HZ);
    let cutoff_text = if cutoff >= 1_000.0 {
        format!("{:.1} kHz", cutoff / 1_000.0)
    } else {
        format!("{cutoff:.0} Hz")
    };
    let mode = state.params.get_choice(ParamId::FILTER_MODE).min(2);
    let master = state.params.get_choice(ParamId::DUB_FILTER_ROUTING) == 1;
    let enabled = state.params.get_bool(ParamId::FILTER_ENABLED);
    let knob = if vertical { RACK_KNOB } else { CARD_KNOB };
    let mode_row = row().gap(1.5).items_center().children((0..3).map(|index| {
        tiny_button(
            p,
            FILTER_MODE_KEYS[index],
            FILTER_MODE_LABELS[index],
            mode == index,
            p.amber,
            move |state| state.set_filter_mode(index),
        )
    }));
    let toggle_row = row()
        .gap(2.0)
        .items_center()
        .child(tiny_button(
            p,
            "filter-toggle",
            if enabled { "ON" } else { "OFF" },
            enabled,
            p.amber,
            |state| state.toggle_filter(),
        ))
        .child(tiny_button(
            p,
            "filter-routing",
            if master { "MASTER" } else { "MUSIC" },
            master,
            p.amber,
            |state| state.toggle_filter_routing(),
        ));
    let readout = mono(
        format!(
            "{cutoff_text} · {}",
            if master { "MASTER" } else { "MUSIC" }
        ),
        6.6,
        600.0,
        p.dim,
    );

    if vertical {
        return col()
            .w_full()
            .min_w(0.0)
            .gap(MODULE_GAP)
            .child(module_header(
                state,
                p,
                "DUB FILTER",
                ModuleKind::Filter,
                p.amber,
                108.0,
                10.5,
            ))
            .child(knob_grid([
                grid_cell([compact_knob(
                    state,
                    "filter-cutoff",
                    "CUT",
                    ParamId::FILTER_CUTOFF_HZ,
                    p.amber,
                    knob,
                )]),
                grid_cell([compact_knob(
                    state,
                    "filter-resonance",
                    "RES",
                    ParamId::FILTER_RESONANCE,
                    p.amber,
                    knob,
                )]),
                grid_blank(),
                grid_blank(),
            ]))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .child(grid_blank())
                    .child(grid_blank())
                    .child(grid_cell([mode_row]))
                    .child(grid_cell([toggle_row])),
            )
            .child(row().w_full().justify_end().child(readout));
    }

    card_root([
        card_header([module_header(
            state,
            p,
            "DUB FILTER",
            ModuleKind::Filter,
            p.amber,
            68.0,
            9.5,
        )]),
        card_eyebrow(None),
        card_primary([row()
            .w_full()
            .items_start()
            .justify_center()
            .gap(14.0)
            .child(compact_knob(
                state,
                "filter-cutoff",
                "CUT",
                ParamId::FILTER_CUTOFF_HZ,
                p.amber,
                knob,
            ))
            .child(compact_knob(
                state,
                "filter-resonance",
                "RES",
                ParamId::FILTER_RESONANCE,
                p.amber,
                knob,
            ))]),
        el().grow(1.0).min_h(0.0),
        card_secondary([col()
            .w_full()
            .items_center()
            .gap(2.0)
            .child(
                row()
                    .gap(8.0)
                    .items_center()
                    .child(mode_row)
                    .child(toggle_row),
            )
            .child(readout)]),
    ])
}

#[allow(clippy::too_many_arguments)]
fn send_group(
    state: &State,
    p: &Palette,
    title: &str,
    accent: Color,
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
    let knob = 22.0;
    col()
        .w_full()
        .gap(1.0)
        .child(label(title, 6.5, 800.0, accent))
        .child(knob_grid([
            grid_cell([stacked_knob(state, send_key, "SEND", send_id, accent, knob)]),
            grid_cell([stacked_knob(state, hz_key, "BP", hz_id, accent, knob)]),
            grid_cell([stacked_knob(state, q_key, "Q", q_id, accent, knob)]),
            grid_cell([col().items_center().pt(3.0).child(momentary_button(
                p,
                punch_key,
                "PUNCH",
                punch,
                accent,
                move |state, active| state.set_punch(punch_id, active),
            ))]),
        ]))
}

/// One horizontal AUX send row: a quiet tag on the outer edge, SEND/BP/Q on three equal
/// central cells, and PUNCH flush to the right edge and centred on the knob row.
#[allow(clippy::too_many_arguments)]
fn aux_send_row(
    state: &State,
    p: &Palette,
    tag: &'static str,
    accent: Color,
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
    row()
        .w_full()
        .items_center()
        .child(
            col()
                .w(44.0)
                .items_start()
                .child(label(tag, 7.0, 800.0, accent)),
        )
        .child(grid_cell([compact_knob(
            state, send_key, "SEND", send_id, accent, CARD_KNOB,
        )]))
        .child(grid_cell([compact_knob(
            state, hz_key, "BP", hz_id, accent, CARD_KNOB,
        )]))
        .child(grid_cell([compact_knob(
            state, q_key, "Q", q_id, accent, CARD_KNOB,
        )]))
        .child(col().w(44.0).items_end().child(momentary_button(
            p,
            punch_key,
            "PUNCH",
            punch,
            accent,
            move |state, active| state.set_punch(punch_id, active),
        )))
}

/// AUX PUNCH: both send rows share one centred five-part row — inline ECHO/VERB micro-tag,
/// SEND/BP/Q on three equal central cells, and a PUNCH button flush right.
fn aux_section(state: &State, p: &Palette, vertical: bool) -> El {
    let title_size = if vertical { 10.5 } else { 9.5 };
    let header = row()
        .w_full()
        .justify_between()
        .items_center()
        .child(label("AUX PUNCH", title_size, 750.0, p.ink))
        .child(label("GLOBAL", 6.2, 600.0, p.dim));

    if vertical {
        return col()
            .w_full()
            .min_w(0.0)
            .gap(MODULE_GAP)
            .child(header)
            .child(send_group(
                state,
                p,
                "ECHO SEND",
                p.green,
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
                p,
                "REVERB SEND",
                p.violet,
                ParamId::REVERB_SEND,
                ParamId::REVERB_PUNCH,
                ParamId::REVERB_SEND_BANDPASS_HZ,
                ParamId::REVERB_SEND_BANDPASS_Q,
                "aux-reverb-send",
                "aux-reverb-hz",
                "aux-reverb-q",
                "aux-reverb-punch",
            ));
    }

    card_root([
        card_header([header]),
        card_eyebrow(None),
        card_primary([aux_send_row(
            state,
            p,
            "ECHO",
            p.green,
            ParamId::ECHO_SEND,
            ParamId::ECHO_PUNCH,
            ParamId::ECHO_SEND_BANDPASS_HZ,
            ParamId::ECHO_SEND_BANDPASS_Q,
            "aux-echo-send",
            "aux-echo-hz",
            "aux-echo-q",
            "aux-echo-punch",
        )]),
        el().grow(1.0).min_h(0.0),
        card_secondary([aux_send_row(
            state,
            p,
            "VERB",
            p.violet,
            ParamId::REVERB_SEND,
            ParamId::REVERB_PUNCH,
            ParamId::REVERB_SEND_BANDPASS_HZ,
            ParamId::REVERB_SEND_BANDPASS_Q,
            "aux-reverb-send",
            "aux-reverb-hz",
            "aux-reverb-q",
            "aux-reverb-punch",
        )]),
    ])
}

fn siren_meter(state: &State, p: &Palette) -> El {
    el().grow(1.0)
        .h(5.0)
        .fill(p.well)
        .border(1.0, p.line)
        .child(el().h(3.0).w(1.0).fill(p.red).live_width(&state.live_siren))
}

/// DUB SIREN: six knobs share the primary row; FIRE/LATCH/SINE and the meter stay together on
/// the lower baseline.
fn siren_section(state: &State, p: &Palette, vertical: bool) -> El {
    let waveform = state.params.get_choice(ParamId::SIREN_WAVEFORM).min(2);
    let latch = state.params.get_bool(ParamId::SIREN_LATCH);
    let on = state.params.get_bool(ParamId::SIREN_TRIGGER);
    let knob = if vertical {
        RACK_SIREN_KNOB
    } else {
        CARD_SIREN_KNOB
    };
    let fire_row = row()
        .w_full()
        .items_center()
        .gap(4.0)
        .child(momentary_button(
            p,
            "siren-fire",
            "FIRE",
            on,
            p.red,
            |state, active| state.siren_fire(active),
        ))
        .child(tiny_button(
            p,
            "siren-latch",
            "LATCH",
            latch,
            p.red,
            |state| state.toggle_siren_latch(),
        ))
        .child(tiny_button(
            p,
            "siren-waveform",
            SIREN_WAVE_LABELS[waveform],
            waveform != 0,
            p.red,
            |state| state.cycle_siren_waveform(),
        ))
        .child(siren_meter(state, p));
    let siren_knobs = [
        stacked_knob(
            state,
            "siren-pitch",
            "PITCH",
            ParamId::SIREN_PITCH_HZ,
            p.red,
            knob,
        ),
        stacked_knob(
            state,
            "siren-rate",
            "RATE",
            ParamId::SIREN_RATE_HZ,
            p.red,
            knob,
        ),
        stacked_knob(
            state,
            "siren-depth",
            "DEPTH",
            ParamId::SIREN_DEPTH,
            p.red,
            knob,
        ),
        stacked_knob(state, "siren-dry", "DRY", ParamId::SIREN_DRY, p.red, knob),
        stacked_knob(
            state,
            "siren-echo",
            "ECHO",
            ParamId::SIREN_ECHO_SEND,
            p.red,
            knob,
        ),
        stacked_knob(
            state,
            "siren-reverb",
            "VERB",
            ParamId::SIREN_REVERB_SEND,
            p.red,
            knob,
        ),
    ];
    let header = module_header(
        state,
        p,
        "DUB SIREN",
        ModuleKind::Siren,
        p.red,
        if vertical { 92.0 } else { 58.0 },
        if vertical { 10.5 } else { 9.5 },
    );

    if vertical {
        return col()
            .w_full()
            .min_w(0.0)
            .gap(MODULE_GAP)
            .child(header)
            .child(knob_grid(
                siren_knobs.into_iter().map(|knob| grid_cell([knob])),
            ))
            .child(fire_row);
    }

    // Two symmetrical three-knob rows; row one starts on the shared primary-row Y.
    let top_row = [
        grid_cell([compact_knob(
            state,
            "siren-pitch",
            "PITCH",
            ParamId::SIREN_PITCH_HZ,
            p.red,
            knob,
        )]),
        grid_cell([compact_knob(
            state,
            "siren-rate",
            "RATE",
            ParamId::SIREN_RATE_HZ,
            p.red,
            knob,
        )]),
        grid_cell([compact_knob(
            state,
            "siren-depth",
            "DEPTH",
            ParamId::SIREN_DEPTH,
            p.red,
            knob,
        )]),
    ];
    let bottom_row = [
        grid_cell([compact_knob(
            state,
            "siren-dry",
            "DRY",
            ParamId::SIREN_DRY,
            p.red,
            knob,
        )]),
        grid_cell([compact_knob(
            state,
            "siren-echo",
            "ECHO",
            ParamId::SIREN_ECHO_SEND,
            p.red,
            knob,
        )]),
        grid_cell([compact_knob(
            state,
            "siren-reverb",
            "VERB",
            ParamId::SIREN_REVERB_SEND,
            p.red,
            knob,
        )]),
    ];
    card_root([
        card_header([header]),
        card_eyebrow(None),
        col()
            .w_full()
            .gap(CARD_GAP)
            .child(knob_grid(top_row))
            .child(knob_grid(bottom_row)),
        el().grow(1.0).min_h(0.0),
        fire_row,
    ])
}

fn rack_column(children: impl IntoIterator<Item = El>) -> El {
    col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .px(3.0)
        .gap(4.0)
        .children(children)
}

fn rack_rule(p: &Palette) -> El {
    el().w(1.0).h_full().fill(p.line)
}

/// The single-deck centre rack: five modules stacked in one hardware column, all knobs on the
/// same four vertical column guides.
pub(crate) fn effects_rack_vertical(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .w(400.0)
        .min_w(360.0)
        .h_full()
        .min_h(0.0)
        .padding(8.0)
        .gap(1.0)
        .justify_between()
        .child(section_title(p, "EFFECTS RACK", "POST-ISOLATOR · SERIES"))
        .child(divider(p))
        .child(echo_section(state, p, true))
        .child(divider(p))
        .child(reverb_section(state, p, true))
        .child(divider(p))
        .child(filter_section(state, p, true))
        .child(divider(p))
        .child(aux_section(state, p, true))
        .child(divider(p))
        .child(siren_section(state, p, true))
}

/// The dual-deck full-width five-column FX rack: every card shares one header height, one
/// primary knob-row Y and one secondary lower baseline.
pub(crate) fn effects_rack_horizontal(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p).w_full().h(180.0).padding(8.0).gap(6.0).child(
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(4.0)
            .child(rack_column([echo_section(state, p, false)]))
            .child(rack_rule(p))
            .child(rack_column([reverb_section(state, p, false)]))
            .child(rack_rule(p))
            .child(rack_column([filter_section(state, p, false)]))
            .child(rack_rule(p))
            .child(rack_column([aux_section(state, p, false)]))
            .child(rack_rule(p))
            .child(rack_column([siren_section(state, p, false)])),
    )
}
