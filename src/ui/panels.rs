//! Rack sections: deck isolators, the post-isolator sends and the FX modules.

use super::controls::{
    ChevronDirection, band_fader, compact_knob, dropdown_trigger_ghost, inline_knob,
    momentary_button, preset_step_button, stacked_knob, tiny_button,
};
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_KNOB, TYPE_META, TYPE_PANEL_TITLE, TYPE_SECTION_TITLE,
    TYPE_VALUE, divider, label, mono, palette, panel_col, section_title,
};
use crate::audio::Band;
use crate::audio::tape_echo::division_seconds;
use crate::params::{ParamId, format_gain_db};
use crate::preset::{LayoutMode, ModuleKind};
use crate::{DropdownId, State};
use rune::{Color, El, ScrollSpec, col, el, row};

const ECHO_DIVISION_LABELS: [&str; 3] = ["1/4", "1/8D", "1/8"];
const FILTER_MODE_LABELS: [&str; 3] = ["LP", "HP", "BP"];
const FILTER_MODE_KEYS: [&str; 3] = ["filter-mode-lp", "filter-mode-hp", "filter-mode-bp"];
const SIREN_WAVE_LABELS: [&str; 4] = ["SINE", "SQR", "SAW", "TRI"];

/// The dual-deck rack gives every card one fixed vertical rhythm: a header band, a reserved
/// group-label eyebrow, a primary knob row anchored at the same Y, then a secondary group
/// pinned to the card's bottom baseline.
const CARD_HEADER_H: f32 = 28.0;
const CARD_EYEBROW_H: f32 = 13.0;
const CARD_PRIMARY_H: f32 = 62.0;
const CARD_SECONDARY_H: f32 = 62.0;
const CARD_GAP: f32 = 3.0;
const CARD_BOTTOM_PAD: f32 = 2.0;
const CARD_KNOB: f32 = 26.0;
const CARD_CONTROLS_H: f32 = 177.0;

/// The single-deck rack's primary dial sizes and internal module gap; every module is laid
/// out on four equal column guides through `grid_cell` and `knob_grid`.
const RACK_KNOB: f32 = 24.0;
/// The stacked send dial shared by the vertical AUX rows and Dub Siren.
const RACK_SEND_KNOB: f32 = 20.0;
const MODULE_GAP: f32 = 2.0;

/// Dub Siren's right-hand action strip mirrors the AUX PUNCH column width; the meter takes a
/// narrow gutter beyond it.
const SIREN_ACTION_W: f32 = 56.0;
const SIREN_ACTION_H: f32 = 24.0;
const SIREN_METER_W: f32 = 6.0;
const SIREN_ROW_GAP: f32 = 4.0;
/// AUX PUNCH separates its two vertical send groups with a label band and the gaps around it,
/// giving a 67.13 pt row-to-row baseline. SIREN has no group label, so this spacer keeps the
/// same delta: 51.63 pt knob row + 15.5 pt gap.
const SIREN_RACK_ROW_GAP: f32 = 15.5;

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

/// The fixed-height header band for cards without a preset selector.
fn card_header(children: impl IntoIterator<Item = El>) -> El {
    row()
        .w_full()
        .h(CARD_HEADER_H)
        .min_h(CARD_HEADER_H)
        .items_start()
        .children(children)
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
            if single {
                TYPE_SECTION_TITLE
            } else {
                TYPE_KNOB
            },
            800.0,
            accent,
        ))
        .child(mono(gain_text, TYPE_VALUE, 600.0, p.muted));

    col()
        .key(format!("band-{deck}-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .items_center()
        .gap(7.0)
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
    let strips = row().w_full().grow(1.0).min_h(0.0).py(5.0).children(
        Band::ALL
            .into_iter()
            .map(|band| band_strip(state, deck, band.index())),
    );
    let sends = row()
        .gap(16.0)
        .items_center()
        .child(inline_knob(
            state,
            format!("deck-{deck}-echo-send"),
            "ECHO",
            ParamId::DECK_ECHO_SENDS[deck],
            p.green,
            26.0,
        ))
        .child(el().w(1.0).h(20.0).fill(p.line))
        .child(inline_knob(
            state,
            format!("deck-{deck}-reverb-send"),
            "VERB",
            ParamId::DECK_REVERB_SENDS[deck],
            p.violet,
            26.0,
        ));
    let send_strip = if single {
        col()
            .items_center()
            .gap(3.0)
            .py(5.0)
            .child(label("POST-ISOLATOR SENDS", TYPE_META, 750.0, p.muted))
            .child(sends)
    } else {
        let height = 36.0;
        row()
            .h(height)
            .items_center()
            .justify_center()
            .child(sends)
            .child(
                row()
                    .absolute(8.0, 0.0)
                    .h(height)
                    .items_center()
                    .child(label("POST-ISOLATOR", TYPE_META, 750.0, p.muted)),
            )
    };

    let title_group =
        row()
            .gap(8.0)
            .items_center()
            .child(label(&title, TYPE_PANEL_TITLE, 800.0, p.ink));
    // The single-deck header keeps its Deck A tag; the dual headers already name the deck.
    let title_group = if single {
        title_group.child(label(deck_caption, TYPE_META, 750.0, accent))
    } else {
        title_group
    };

    panel_col(p)
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .padding(10.0)
        .gap(5.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .child(title_group)
                .child(label("4 BAND", TYPE_META, 600.0, p.dim)),
        )
        .child(divider(p))
        .child(strips)
        .child(
            send_strip
                .w_full()
                .fill(p.well)
                .border(1.0, p.line)
                .radius(HARDWARE_RADIUS),
        )
}

fn module_preset_cycler(
    state: &State,
    p: &Palette,
    module: ModuleKind,
    accent: Color,
    preset_width: f32,
) -> El {
    row()
        .key(format!("{}-preset-controls", module.key()))
        .gap(2.0)
        .items_center()
        .child(preset_step_button(
            p,
            format!("{}-preset-prev", module.key()),
            ChevronDirection::Left,
            accent,
            move |state| state.cycle_module_preset(module, false),
        ))
        .child(dropdown_trigger_ghost(
            state,
            p,
            DropdownId::ModulePreset(module),
            accent,
            preset_width,
        ))
        .child(preset_step_button(
            p,
            format!("{}-preset-next", module.key()),
            ChevronDirection::Right,
            accent,
            move |state| state.cycle_module_preset(module, true),
        ))
}

fn module_header(
    state: &State,
    p: &Palette,
    title: &str,
    module: ModuleKind,
    accent: Color,
    vertical: bool,
) -> El {
    let enabled = match module {
        ModuleKind::Echo => ParamId::ECHO_ENABLED,
        ModuleKind::Reverb => ParamId::REVERB_ENABLED,
        ModuleKind::Filter => ParamId::FILTER_ENABLED,
        ModuleKind::Siren => ParamId::SIREN_ENABLED,
    };
    let heading = module_heading(state, p, title, enabled, accent);
    let presets = module_preset_cycler(
        state,
        p,
        module,
        accent,
        if vertical { 110.0 } else { 114.0 },
    );
    if vertical {
        return row()
            .w_full()
            .items_center()
            .gap(4.0)
            .child(heading)
            .child(el().grow(1.0))
            .child(presets);
    }
    let height = CARD_HEADER_H + CARD_GAP + CARD_EYEBROW_H;
    col()
        .w_full()
        .h(height)
        .min_h(height)
        .child(heading)
        .child(row().w_full().justify_end().child(presets))
}

fn module_heading(state: &State, p: &Palette, title: &str, id: ParamId, accent: Color) -> El {
    row()
        .items_center()
        .gap(4.0)
        .child(module_toggle(state, p, title, id, accent))
        .child(label(title, TYPE_PANEL_TITLE, 750.0, p.ink))
}

fn module_toggle(state: &State, p: &Palette, title: &str, id: ParamId, accent: Color) -> El {
    let enabled = state.params.get_bool(id);
    let caption = if enabled { "ON" } else { "OFF" };
    tiny_button(p, id.key(), caption, enabled, accent, move |state| {
        state.toggle_param(id);
    })
    .label(format!("{title}: {caption}"))
    .w(32.0)
    .py(2.0)
    .center()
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
        TYPE_META,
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
                true,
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
        module_header(state, p, "TAPE ECHO", ModuleKind::Echo, p.green, false),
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
            .child(
                col()
                    .grow(3.0)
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
                true,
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
                            .child(mono(caption, TYPE_META, 600.0, p.dim)),
                    ),
            );
    }

    card_root([
        module_header(state, p, "REVERB", ModuleKind::Reverb, p.violet, false),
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
            .child(mono(caption, TYPE_META, 600.0, p.dim))]),
    ])
}

/// DUB FILTER: CUT/RES own columns one and two; the mode buttons take column three and the
/// routing column four, with the cutoff readout under them.
fn filter_section(state: &State, p: &Palette, vertical: bool) -> El {
    let cutoff = state.param(ParamId::FILTER_CUTOFF_HZ);
    let cutoff_text = if cutoff >= 1_000.0 {
        format!("{:.1} kHz", cutoff / 1_000.0)
    } else {
        format!("{cutoff:.0} Hz")
    };
    let mode = state.params.get_choice(ParamId::FILTER_MODE).min(2);
    let master = state.params.get_choice(ParamId::DUB_FILTER_ROUTING) == 1;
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
    let routing_button = tiny_button(
        p,
        "filter-routing",
        if master { "MASTER" } else { "MUSIC" },
        master,
        p.amber,
        |state| state.toggle_filter_routing(),
    );
    let readout = mono(
        format!(
            "{cutoff_text} · {}",
            if master { "MASTER" } else { "MUSIC" }
        ),
        TYPE_META,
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
                true,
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
                    .child(grid_cell([routing_button])),
            )
            .child(row().w_full().justify_end().child(readout));
    }

    card_root([
        module_header(state, p, "DUB FILTER", ModuleKind::Filter, p.amber, false),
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
                    .child(routing_button),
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
    let knob = RACK_SEND_KNOB;
    col()
        .w_full()
        .gap(1.0)
        .child(label(title, TYPE_META, 800.0, accent))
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
                .w(36.0)
                .items_start()
                .child(label(tag, TYPE_META, 800.0, accent)),
        )
        .child(grid_cell([stacked_knob(
            state, send_key, "SEND", send_id, accent, CARD_KNOB,
        )]))
        .child(grid_cell([stacked_knob(
            state, hz_key, "BP", hz_id, accent, CARD_KNOB,
        )]))
        .child(grid_cell([stacked_knob(
            state, q_key, "Q", q_id, accent, CARD_KNOB,
        )]))
        .child(col().w(56.0).items_end().child(momentary_button(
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
    let header = module_heading(state, p, "AUX PUNCH", ParamId::AUX_PUNCH_ENABLED, p.green);

    if vertical {
        return col()
            .key("aux-punch")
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
        el().h(CARD_EYEBROW_H).min_h(CARD_EYEBROW_H),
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
    .key("aux-punch")
}

/// Dub Siren's two knob rows; the same six params in both layouts.
const SIREN_TOP_KNOBS: [(&str, &str, ParamId); 3] = [
    ("siren-pitch", "PITCH", ParamId::SIREN_PITCH_HZ),
    ("siren-rate", "RATE", ParamId::SIREN_RATE_HZ),
    ("siren-depth", "DEPTH", ParamId::SIREN_DEPTH),
];
const SIREN_BOTTOM_KNOBS: [(&str, &str, ParamId); 3] = [
    ("siren-dry", "DRY", ParamId::SIREN_DRY),
    ("siren-echo", "ECHO", ParamId::SIREN_ECHO_SEND),
    ("siren-reverb", "VERB", ParamId::SIREN_REVERB_SEND),
];

/// Three equal knob cells on one row, using the same stacked dial as AUX SEND.
fn siren_knob_row(
    state: &State,
    p: &Palette,
    size: f32,
    knobs: [(&'static str, &'static str, ParamId); 3],
) -> El {
    knob_grid(
        knobs.into_iter().map(|(key, caption, id)| {
            grid_cell([stacked_knob(state, key, caption, id, p.red, size)])
        }),
    )
}

/// Every action button takes the full PUNCH column width and one shared height.
fn siren_action_button(button: El) -> El {
    button
        .w(SIREN_ACTION_W)
        .h(SIREN_ACTION_H)
        .min_h(SIREN_ACTION_H)
        .center()
}

/// FIRE / LATCH / waveform, stacked in the AUX PUNCH column so the right edge reads as the
/// same deliberate affordance in both layouts.
fn siren_action_column(state: &State, p: &Palette) -> El {
    let waveform = state.params.get_choice(ParamId::SIREN_WAVEFORM);
    let latch = state.params.get_bool(ParamId::SIREN_LATCH);
    let on = state.params.get_bool(ParamId::SIREN_TRIGGER);
    col()
        .w(SIREN_ACTION_W)
        .min_w(SIREN_ACTION_W)
        .items_center()
        .justify_between()
        .child(siren_action_button(momentary_button(
            p,
            "siren-fire",
            "FIRE",
            on,
            p.red,
            |state, active| state.siren_fire(active),
        )))
        .child(siren_action_button(tiny_button(
            p,
            "siren-latch",
            "LATCH",
            latch,
            p.red,
            |state| state.toggle_siren_latch(),
        )))
        .child(siren_action_button(tiny_button(
            p,
            "siren-waveform",
            SIREN_WAVE_LABELS[waveform],
            waveform != 0,
            p.red,
            |state| state.cycle_siren_waveform(),
        )))
}

/// The far-right level well: a recessed vertical strip whose bar is anchored to the bottom of
/// the two stacked knob rows.
fn siren_meter(state: &State, p: &Palette) -> El {
    el().w(SIREN_METER_W)
        .min_w(SIREN_METER_W)
        .fill(p.well)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .clip_y()
        .child(
            el().pin(Some(1.0), None, Some(1.0), Some(1.0))
                .fill(p.red.alpha(0.78))
                .live_height(&state.live_siren),
        )
}

/// DUB SIREN: a 2×3 knob grid on the AUX PUNCH baselines, a stacked FIRE/LATCH/waveform strip
/// in the PUNCH column, and a vertical level well on the far right.
fn siren_section(state: &State, p: &Palette, vertical: bool) -> El {
    let knob = if vertical { RACK_SEND_KNOB } else { CARD_KNOB };
    let header = module_header(state, p, "DUB SIREN", ModuleKind::Siren, p.red, vertical);
    let action = siren_action_column(state, p);
    let meter = siren_meter(state, p);

    if vertical {
        return col()
            .key("dub-siren")
            .w_full()
            .min_w(0.0)
            .gap(MODULE_GAP)
            .child(header)
            .child(
                row()
                    .w_full()
                    .items_stretch()
                    .gap(SIREN_ROW_GAP)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(SIREN_RACK_ROW_GAP)
                            .child(siren_knob_row(state, p, knob, SIREN_TOP_KNOBS))
                            .child(siren_knob_row(state, p, knob, SIREN_BOTTOM_KNOBS)),
                    )
                    .child(action)
                    .child(meter),
            );
    }

    // The column stretches to the same 131 pt control bay as AUX PUNCH: card_primary starts on
    // the shared 62 pt row and card_secondary ends on the shared bottom baseline.
    card_root([
        header,
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .items_stretch()
            .gap(SIREN_ROW_GAP)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .justify_between()
                    .child(card_primary([siren_knob_row(
                        state,
                        p,
                        knob,
                        SIREN_TOP_KNOBS,
                    )]))
                    .child(card_secondary([siren_knob_row(
                        state,
                        p,
                        knob,
                        SIREN_BOTTOM_KNOBS,
                    )])),
            )
            .child(action)
            .child(meter),
    ])
    .key("dub-siren")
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

fn insert_section(
    state: &State,
    p: &Palette,
    title: &str,
    enabled: ParamId,
    accent: Color,
    knobs: [(&'static str, ParamId); 2],
) -> El {
    col()
        .key(enabled.key())
        .w_full()
        .gap(MODULE_GAP)
        .child(module_heading(state, p, title, enabled, accent))
        .child(knob_grid(knobs.into_iter().map(|(caption, id)| {
            grid_cell([inline_knob(state, id.key(), caption, id, accent, RACK_KNOB)])
        })))
}

fn drive_section(state: &State, p: &Palette) -> El {
    insert_section(
        state,
        p,
        "DUB DRIVE",
        ParamId::DUB_DRIVE_ENABLED,
        p.amber,
        [
            ("DRIVE", ParamId::DUB_DRIVE_AMOUNT),
            ("MIX", ParamId::DUB_DRIVE_MIX),
        ],
    )
}

fn tremolo_section(state: &State, p: &Palette) -> El {
    insert_section(
        state,
        p,
        "TREMOLO",
        ParamId::TREMOLO_ENABLED,
        p.violet,
        [
            ("RATE", ParamId::TREMOLO_RATE_HZ),
            ("DEPTH", ParamId::TREMOLO_DEPTH),
        ],
    )
}

/// The single-deck rack keeps processors and performance controls in two columns.
pub(crate) fn effects_rack_vertical(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .grow(2.0)
        .min_w(640.0)
        .h_full()
        .min_h(0.0)
        .padding(10.0)
        .gap(6.0)
        .child(section_title(p, "EFFECTS RACK", "POST-ISOLATOR"))
        .child(divider(p))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .scroll_edge_fade(14.0)
                .child(
                    row()
                        .w_full()
                        .items_stretch()
                        .gap(9.0)
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(8.0)
                                .child(echo_section(state, p, true))
                                .child(divider(p))
                                .child(reverb_section(state, p, true))
                                .child(divider(p))
                                .child(filter_section(state, p, true)),
                        )
                        .child(el().w(1.0).fill(p.line))
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(8.0)
                                .child(aux_section(state, p, true))
                                .child(divider(p))
                                .child(siren_section(state, p, true))
                                .child(divider(p))
                                .child(
                                    row()
                                        .gap(10.0)
                                        .child(drive_section(state, p).grow(1.0).min_w(0.0))
                                        .child(el().w(1.0).fill(p.line))
                                        .child(tremolo_section(state, p).grow(1.0).min_w(0.0)),
                                ),
                        ),
                ),
        )
}

/// Keep five main rack columns. The master inserts sit under Aux Punch and Dub Siren.
pub(crate) fn effects_rack_horizontal(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p).w_full().h(246.0).padding(8.0).child(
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
            .child(rack_column([
                aux_section(state, p, false).h(CARD_CONTROLS_H),
                divider(p),
                drive_section(state, p),
            ]))
            .child(rack_rule(p))
            .child(rack_column([
                siren_section(state, p, false).h(CARD_CONTROLS_H),
                divider(p),
                tremolo_section(state, p),
            ])),
    )
}
