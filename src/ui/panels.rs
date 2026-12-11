//! Rack sections: deck isolators and the FX modules.

use super::controls::{
    ChevronDirection, band_fader, compact_knob, dropdown_trigger_ghost, momentary_button,
    preset_step_button, segmented_horizontal, stacked_knob, tiny_button,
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
use rune::{Color, El, col, el, row};

const ECHO_DIVISION_LABELS: [&str; 3] = ["1/4", "1/8D", "1/8"];
const FILTER_MODE_LABELS: [&str; 3] = ["LP", "HP", "BP"];
const FILTER_MODE_KEYS: [&str; 3] = ["filter-mode-lp", "filter-mode-hp", "filter-mode-bp"];
const SIREN_WAVE_LABELS: [&str; 4] = ["SINE", "SQR", "SAW", "TRI"];
const SIREN_LFO_LABELS: [&str; 5] = ["SINE", "SQR", "DOWN", "UP", "CHOP"];

/// Every horizontal FX card shares one fixed vertical rhythm: a single inline header band and
/// two 58 pt control rows distributed with space-evenly, so the space above, between and below
/// the rows stays equal whether the card is 184 pt tall in the dual rack or fills a taller
/// single-deck cell.
const CARD_HEADER_H: f32 = 28.0;
const CARD_ROW_H: f32 = 58.0;
const CARD_GAP: f32 = 3.0;
const CARD_BOTTOM_PAD: f32 = 2.0;
const CARD_KNOB: f32 = 26.0;
/// Width of the inline preset field in a horizontal FX card. Two 21 pt step buttons flank
/// it, so 68 pt keeps the whole cycler inside the narrowest 1360 px rack column.
const CARD_PRESET_W: f32 = 68.0;
/// Fixed height of the single-deck rack's full-width Dub Filter strip: one 28 pt inline
/// header plus a single 58 pt control row.
const FILTER_STRIP_H: f32 = 92.0;

/// Dub Siren's right-hand action strip mirrors the AUX PUNCH column width; the meter takes a
/// narrow gutter beyond it.
const SIREN_ACTION_W: f32 = 56.0;
const SIREN_ACTION_H: f32 = 22.0;
const SIREN_METER_W: f32 = 6.0;
const SIREN_ROW_GAP: f32 = 4.0;
/// Dub Siren's four action buttons plus the LFO tag read as one deliberate cluster: a 5 pt gap
/// inside the stretched body instead of `justify_between` pinning them to the card edges. The
/// shorter 22 pt faces keep the whole cluster inside the 135 pt body of the 184 pt dual-rack
/// card without clipping or forcing the card taller.
const SIREN_ACTION_GAP: f32 = 5.0;

/// An equal-width cell in a module's column grid, centring its control.
fn grid_cell(children: impl IntoIterator<Item = El>) -> El {
    col().grow(1.0).min_w(0.0).items_center().children(children)
}

/// The fixed-height header band for cards without a preset selector.
fn card_header(children: impl IntoIterator<Item = El>) -> El {
    row()
        .w_full()
        .h(CARD_HEADER_H)
        .min_h(CARD_HEADER_H)
        .items_center()
        .children(children)
}

/// One full-width control row at the shared 58 pt height. The row centres its content, so
/// every dial and button inside it lands on one band.
fn card_row(children: impl IntoIterator<Item = El>) -> El {
    row()
        .w_full()
        .h(CARD_ROW_H)
        .min_h(CARD_ROW_H)
        .items_center()
        .children(children)
}

/// The two-row card body: grows into whatever height the card is given and distributes equal
/// space above, between and below its rows.
fn card_body(row1: El, row2: El) -> El {
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .justify_evenly()
        .child(row1)
        .child(row2)
}

/// One horizontal FX card with the shared header / balanced two-row body rhythm.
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

/// One deck's four-way isolator. The per-deck sends live in the master Zone 1, so the whole
/// lower height flows directly into the four band faders.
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

fn module_header(state: &State, p: &Palette, title: &str, module: ModuleKind, accent: Color) -> El {
    let enabled = match module {
        ModuleKind::Echo => ParamId::ECHO_ENABLED,
        ModuleKind::Reverb => ParamId::REVERB_ENABLED,
        ModuleKind::Filter => ParamId::FILTER_ENABLED,
        ModuleKind::Siren => ParamId::SIREN_ENABLED,
    };
    let heading = module_heading(state, p, title, enabled, accent);
    // Echo and Reverb carry the compact post-FX return ladder in the header rather than a
    // second body row: a 56 pt three-zone strip under the title, still within the 28 pt band.
    let heading = match module {
        ModuleKind::Echo | ModuleKind::Reverb => {
            let (meter, key, caption, color) = if module == ModuleKind::Echo {
                (
                    &state.live_echo_return_segment,
                    "echo-return-meter",
                    "RET",
                    p.green,
                )
            } else {
                (
                    &state.live_reverb_return_segment,
                    "reverb-return-meter",
                    "RET",
                    p.violet,
                )
            };
            col().items_start().gap(1.0).child(heading).child(
                row()
                    .items_center()
                    .gap(3.0)
                    .child(label(caption, TYPE_META, 700.0, color))
                    .child(segmented_horizontal(p, meter, 56.0, 8.0).key(key)),
            )
        }
        _ => heading,
    };
    let presets = module_preset_cycler(state, p, module, accent, CARD_PRESET_W);
    // One fixed header row shared by every card: title group left, compact preset cycler
    // right. Keeping it a single row aligns all five modules' first knob row.
    row()
        .w_full()
        .h(CARD_HEADER_H)
        .min_h(CARD_HEADER_H)
        .items_center()
        .gap(4.0)
        .child(heading)
        .child(el().grow(1.0))
        .child(presets)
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

/// TAPE ECHO: TIME/FB/TONE/RET on the shared top row, then MOD beside the TAP/SYNC/division
/// group and its millisecond readout, centred on the lower row.
fn echo_section(state: &State, p: &Palette) -> El {
    let sync = state.params.get_bool(ParamId::ECHO_SYNC);
    let division = state.params.get_choice(ParamId::ECHO_DIVISION);
    let bpm = state.param(ParamId::TEMPO_BPM);
    let display_ms = if sync {
        division_seconds(bpm, division) * 1_000.0
    } else {
        state.param(ParamId::ECHO_TIME_MS)
    };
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

    card_root([
        module_header(state, p, "TAPE ECHO", ModuleKind::Echo, p.green),
        card_body(
            card_row([
                grid_cell([compact_knob(
                    state,
                    "echo-time",
                    "TIME",
                    ParamId::ECHO_TIME_MS,
                    p.green,
                    CARD_KNOB,
                )]),
                grid_cell([compact_knob(
                    state,
                    "echo-feedback",
                    "FB",
                    ParamId::ECHO_FEEDBACK,
                    p.green,
                    CARD_KNOB,
                )]),
                grid_cell([compact_knob(
                    state,
                    "echo-tone",
                    "TONE",
                    ParamId::ECHO_TONE,
                    p.green,
                    CARD_KNOB,
                )]),
                grid_cell([compact_knob(
                    state,
                    "echo-return",
                    "RET",
                    ParamId::ECHO_RETURN,
                    p.green,
                    CARD_KNOB,
                )]),
            ]),
            card_row([
                grid_cell([compact_knob(
                    state,
                    "echo-mod",
                    "MOD",
                    ParamId::ECHO_MODULATION,
                    p.green,
                    CARD_KNOB,
                )]),
                col()
                    .grow(3.0)
                    .min_w(0.0)
                    .items_center()
                    .gap(2.0)
                    .child(tap_row)
                    .child(readout),
            ]),
        ),
    ])
}

/// REVERB: DECAY/TONE/DAMP/RET on the shared top row, with the spring/room switch and its
/// legend centred on the lower row.
fn reverb_section(state: &State, p: &Palette) -> El {
    let spring = state.params.get_choice(ParamId::REVERB_TYPE) == 0;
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

    card_root([
        module_header(state, p, "REVERB", ModuleKind::Reverb, p.violet),
        card_body(
            card_row([
                grid_cell([compact_knob(
                    state,
                    "reverb-size",
                    "DECAY",
                    ParamId::REVERB_DECAY,
                    p.violet,
                    CARD_KNOB,
                )]),
                grid_cell([compact_knob(
                    state,
                    "reverb-tone",
                    "TONE",
                    ParamId::REVERB_TONE,
                    p.violet,
                    CARD_KNOB,
                )]),
                grid_cell([compact_knob(
                    state,
                    "reverb-damp",
                    "DAMP",
                    ParamId::REVERB_DAMPING,
                    p.violet,
                    CARD_KNOB,
                )]),
                grid_cell([compact_knob(
                    state,
                    "reverb-return",
                    "RET",
                    ParamId::REVERB_RETURN,
                    p.violet,
                    CARD_KNOB,
                )]),
            ]),
            card_row([row()
                .w_full()
                .items_center()
                .justify_center()
                .gap(8.0)
                .child(type_button)
                .child(mono(caption, TYPE_META, 600.0, p.dim))]),
        ),
    ])
}

fn filter_mode_row(p: &Palette, mode: usize) -> El {
    row().gap(1.5).items_center().children((0..3).map(|index| {
        tiny_button(
            p,
            FILTER_MODE_KEYS[index],
            FILTER_MODE_LABELS[index],
            mode == index,
            p.amber,
            move |state| state.set_filter_mode(index),
        )
    }))
}

fn filter_routing_button(p: &Palette, master: bool) -> El {
    tiny_button(
        p,
        "filter-routing",
        if master { "MASTER" } else { "MUSIC" },
        master,
        p.amber,
        |state| state.toggle_filter_routing(),
    )
}

/// The centred CUT/RES pair shared by both Dub Filter layouts.
fn filter_knobs(state: &State, p: &Palette) -> El {
    row()
        .items_center()
        .gap(16.0)
        .child(compact_knob(
            state,
            "filter-cutoff",
            "CUT",
            ParamId::FILTER_CUTOFF_HZ,
            p.amber,
            CARD_KNOB,
        ))
        .child(compact_knob(
            state,
            "filter-resonance",
            "RES",
            ParamId::FILTER_RESONANCE,
            p.amber,
            CARD_KNOB,
        ))
}

/// DUB FILTER in the dual rack: the centred CUT/RES pair over a centred mode/routing bar.
fn filter_card(state: &State, p: &Palette) -> El {
    let mode = state.params.get_choice(ParamId::FILTER_MODE).min(2);
    let master = state.params.get_choice(ParamId::DUB_FILTER_ROUTING) == 1;
    card_root([
        module_header(state, p, "DUB FILTER", ModuleKind::Filter, p.amber),
        card_body(
            card_row([row()
                .w_full()
                .items_center()
                .justify_center()
                .child(filter_knobs(state, p))]),
            card_row([row()
                .w_full()
                .items_center()
                .justify_center()
                .gap(8.0)
                .child(filter_mode_row(p, mode))
                .child(filter_routing_button(p, master))]),
        ),
    ])
    .key("dub-filter-inserts")
}

/// DUB FILTER's full-width strip under the single-deck rack rows: the inline header and one
/// centred CUT/RES + mode/routing row with no extra vertical slack.
fn filter_strip(state: &State, p: &Palette) -> El {
    let mode = state.params.get_choice(ParamId::FILTER_MODE).min(2);
    let master = state.params.get_choice(ParamId::DUB_FILTER_ROUTING) == 1;
    col()
        .w_full()
        .h(FILTER_STRIP_H)
        .min_h(FILTER_STRIP_H)
        .min_w(0.0)
        .gap(CARD_GAP)
        .pb(CARD_BOTTOM_PAD)
        .child(module_header(
            state,
            p,
            "DUB FILTER",
            ModuleKind::Filter,
            p.amber,
        ))
        .child(
            col().w_full().grow(1.0).min_h(0.0).justify_center().child(
                row()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .gap(18.0)
                    .child(filter_knobs(state, p))
                    .child(filter_mode_row(p, mode))
                    .child(filter_routing_button(p, master)),
            ),
        )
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
fn aux_section(state: &State, p: &Palette) -> El {
    let header = module_heading(state, p, "AUX PUNCH", ParamId::AUX_PUNCH_ENABLED, p.green);

    card_root([
        card_header([header]),
        card_body(
            card_row([aux_send_row(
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
            card_row([aux_send_row(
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
        ),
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
    knobs: [(&'static str, &'static str, ParamId); 3],
) -> El {
    row()
        .w_full()
        .items_center()
        .children(knobs.into_iter().map(|(key, caption, id)| {
            grid_cell([stacked_knob(state, key, caption, id, p.red, CARD_KNOB)])
        }))
}

/// Every action button takes the full PUNCH column width and one shared height.
fn siren_action_button(button: El) -> El {
    button
        .w(SIREN_ACTION_W)
        .h(SIREN_ACTION_H)
        .min_h(SIREN_ACTION_H)
        .center()
}

/// FIRE / LATCH / carrier waveform / LFO shape, centred as one compact cluster in the AUX PUNCH
/// column so the right edge reads as the same deliberate affordance in both racks. The tiny LFO
/// tag separates the two lettered cyclers, whose labels can otherwise both read SINE at startup.
fn siren_action_column(state: &State, p: &Palette) -> El {
    let waveform = state.params.get_choice(ParamId::SIREN_WAVEFORM);
    let shape = state.params.get_choice(ParamId::SIREN_LFO_SHAPE);
    let latch = state.params.get_bool(ParamId::SIREN_LATCH);
    let on = state.params.get_bool(ParamId::SIREN_TRIGGER);
    col()
        .w(SIREN_ACTION_W)
        .min_w(SIREN_ACTION_W)
        .h_full()
        .items_center()
        .justify_center()
        .gap(SIREN_ACTION_GAP)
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
        .child(
            col()
                .items_center()
                .gap(1.0)
                .child(label("LFO", TYPE_META, 700.0, p.dim))
                .child(siren_action_button(tiny_button(
                    p,
                    "siren-lfo-shape",
                    SIREN_LFO_LABELS[shape],
                    shape != 0,
                    p.red,
                    |state| state.cycle_siren_lfo_shape(),
                ))),
        )
}

/// The far-right level well: a recessed vertical strip that stretches with the card body, its
/// bar anchored to the bottom and clipped to the well.
fn siren_meter(state: &State, p: &Palette) -> El {
    el().w(SIREN_METER_W)
        .min_w(SIREN_METER_W)
        .min_h(0.0)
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

/// DUB SIREN: two balanced rows of three knobs, a compact FIRE/LATCH/waveform/LFO cluster in
/// the right-hand action column, and a full-height level well on the far right.
fn siren_section(state: &State, p: &Palette) -> El {
    let action = siren_action_column(state, p);
    let meter = siren_meter(state, p);
    card_root([
        module_header(state, p, "DUB SIREN", ModuleKind::Siren, p.red),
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
                    .justify_evenly()
                    .child(card_row([siren_knob_row(state, p, SIREN_TOP_KNOBS)]))
                    .child(card_row([siren_knob_row(state, p, SIREN_BOTTOM_KNOBS)])),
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

/// One equal half of a single-deck rack row: the card fills its half's height.
fn rack_half(card: El) -> El {
    col().grow(1.0).min_w(0.0).h_full().min_h(0.0).child(card)
}

/// A single-deck rack row: two equal cards separated by a 1 px silkscreen rule.
fn rack_row(p: &Palette, left: El, right: El) -> El {
    row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_stretch()
        .gap(6.0)
        .child(rack_half(left))
        .child(rack_rule(p))
        .child(rack_half(right))
}

/// The single-deck rack: a full-height, no-scroll grid. Processors share the two upper rows
/// and Dub Filter runs as a full-width strip along the bottom.
pub(crate) fn effects_rack_vertical(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p)
        .w_full()
        .h_full()
        .min_w(0.0)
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
                .gap(6.0)
                .child(rack_row(
                    p,
                    echo_section(state, p),
                    reverb_section(state, p),
                ))
                .child(divider(p))
                .child(rack_row(p, aux_section(state, p), siren_section(state, p)))
                .child(divider(p))
                .child(filter_strip(state, p)),
        )
}

/// Five equal rack columns: tape echo, reverb, dub filter, aux punch and dub siren.
pub(crate) fn effects_rack_horizontal(state: &State) -> El {
    let p = palette(state.settings.theme);
    panel_col(p).w_full().h(184.0).padding(8.0).child(
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(4.0)
            .child(rack_column([echo_section(state, p)]))
            .child(rack_rule(p))
            .child(rack_column([reverb_section(state, p)]))
            .child(rack_rule(p))
            .child(rack_column([filter_card(state, p)]))
            .child(rack_rule(p))
            .child(rack_column([aux_section(state, p)]))
            .child(rack_rule(p))
            .child(rack_column([siren_section(state, p)])),
    )
}
