//! Rack sections: deck isolators and the FX modules.

use super::controls::{
    ChevronDirection, band_fader, compact_knob, dropdown_trigger_ghost, momentary_button,
    power_button, preset_step_button, segmented_horizontal, stacked_knob, tiny_button,
};
use super::learn::LearnControl;
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_KNOB, TYPE_META,
    TYPE_PANEL_TITLE, TYPE_SECTION_TITLE, TYPE_VALUE, divider, label, mono, palette, panel_col,
    section_title,
};
use crate::audio::Band;
use crate::audio::tape_echo::division_seconds;
use crate::midi::mapping::MidiAction;
use crate::params::{ParamId, format_gain_db};
use crate::preset::{LayoutMode, ModuleKind};
use crate::{DropdownId, State};
use rune::{Color, El, TextStyle, col, el, row, text};

const ECHO_DIVISION_LABELS: [&str; 3] = ["1/4", "1/8D", "1/8"];
const FILTER_MODE_LABELS: [&str; 3] = ["LP", "HP", "BP"];
const FILTER_MODE_KEYS: [&str; 3] = ["filter-mode-lp", "filter-mode-hp", "filter-mode-bp"];
const SIREN_WAVE_LABELS: [&str; 5] = ["SINE", "SQR", "SAW", "TRI", "REED"];
const SIREN_LFO_LABELS: [&str; 6] = ["SINE", "SQR", "DOWN", "UP", "CHOP", "CLASH"];

/// Every FX card shares a title and meter band, then two control rows distributed with
/// space-evenly. The dual rack grows the rows with its knobs.
const CARD_HEADER_H: f32 = 32.0;
const CARD_TITLE_H: f32 = 21.0;
const CARD_ROW_H: f32 = 58.0;
const CARD_GAP: f32 = 2.0;
const CARD_BOTTOM_PAD: f32 = 2.0;
const CARD_KNOB: f32 = 26.0;
/// Allow for rack gutters so the name alone spans at least 40% of the module.
const CARD_PRESET_FRACTION: f32 = 0.425;
/// Fixed height of the single-deck rack's full-width Dub Filter strip: one
/// header plus a single 58 pt control row.
const FILTER_STRIP_H: f32 = 90.0;
/// The dual rack keeps one 58 pt control row per card at the minimum height.
const RACK_H: f32 = 172.0;

/// Dub Siren's right-hand action strip mirrors the AUX PUNCH column width; the meter takes a
/// narrow gutter beyond it.
const SIREN_ACTION_W: f32 = 56.0;
const SIREN_ACTION_H: f32 = 22.0;
const SIREN_METER_W: f32 = 6.0;
const SIREN_ROW_GAP: f32 = 4.0;
/// Dub Siren's four action buttons plus the LFO tag read as one deliberate cluster: a 5 pt gap
/// inside the stretched body instead of `justify_between` pinning them to the card edges. The
/// shorter 22 pt faces keep the whole cluster inside the body of the 184 pt dual-rack
/// card without clipping or forcing the card taller.
const SIREN_ACTION_GAP: f32 = 5.0;

/// An equal-width cell in a module's column grid, centring its control.
fn grid_cell(children: impl IntoIterator<Item = El>) -> El {
    col().grow(1.0).min_w(0.0).items_center().children(children)
}

/// Top-align the title and preset controls, leaving a second line for return meters.
fn card_header(children: impl IntoIterator<Item = El>) -> El {
    row()
        .w_full()
        .h(CARD_HEADER_H)
        .min_h(CARD_HEADER_H)
        .items_start()
        .gap(4.0)
        .children(children)
}

/// Grow the control row by the same amount as its dial, keeping room for the labels.
fn card_row(dial: f32, children: impl IntoIterator<Item = El>) -> El {
    let height = CARD_ROW_H + (dial - CARD_KNOB);
    row()
        .w_full()
        .h(height)
        .min_h(height)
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

/// Compact beat-phase sweep, downbeat pulse and phase-lock lamp. The animated parts are live
/// bindings updated from the audio clock snapshot, so playback pulses never rebuild the view.
fn beat_lock_indicator(state: &State, p: &Palette, deck: usize, accent: Color) -> El {
    let clock = state.clock_frame();
    let index = deck.min(1);
    let locked = clock.phase_locked[index];
    let is_master = clock.active_master == index as u8;
    let bar_color = if locked {
        p.green
    } else if is_master {
        accent
    } else {
        p.muted
    };
    let label = if locked {
        "Beat phase locked"
    } else if is_master {
        "Master beat phase"
    } else {
        "Beat phase"
    };
    row()
        .key(format!("deck-{deck}-beat-lock"))
        .role("img")
        .label(label)
        .h(16.0)
        .min_h(16.0)
        .shrink_by(0.0)
        .px(2.0)
        .gap(1.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, if locked { p.green.alpha(0.7) } else { p.line })
        .child(
            el().w(10.0)
                .h(3.0)
                .shrink_by(0.0)
                .radius(1.5)
                .fill(p.line.alpha(0.65))
                .child(
                    el().w_full()
                        .h_full()
                        .radius(1.5)
                        .fill(bar_color)
                        .origin(0.0, 0.5)
                        .live_w_frac(&state.live_beat_phase),
                ),
        )
        .child(
            el().w(3.0)
                .h(3.0)
                .shrink_by(0.0)
                .radius(1.5)
                .fill(if is_master { accent } else { p.amber })
                .live_opacity(&state.live_downbeat_pulse),
        )
        .child(
            el().w(3.0)
                .h(9.0)
                .shrink_by(0.0)
                .radius(1.5)
                .fill(if locked {
                    p.green
                } else if clock.available {
                    p.dim
                } else {
                    p.line
                }),
        )
}

fn band_strip(state: &State, deck: usize, index: usize) -> El {
    let p = palette(state.settings.theme);
    let band = Band::ALL[index];
    let accent = p.band_colors[index];
    let kill = state.params.get_bool(ParamId::BAND_KILLS[deck][index]);
    let hold = state
        .params
        .get_bool(ParamId::BAND_KILL_MOMENTARIES[deck][index]);
    let gain_text = format_gain_db(state.param(ParamId::BAND_GAINS[deck][index]));
    let learned = super::learn::selection(state, ParamId::BAND_GAINS[deck][index]);
    let accent = learned.unwrap_or(accent);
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
        .child(mono(
            gain_text,
            TYPE_VALUE,
            600.0,
            learned.unwrap_or(p.muted),
        ));

    col()
        .key(format!("band-{deck}-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .items_center()
        .gap(7.0)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .items_center()
                .gap(7.0)
                .learn_region(state, ParamId::BAND_GAINS[deck][index])
                .child(head)
                .child(band_fader(state, deck, index)),
        )
        .child(
            row()
                .gap(4.0)
                .items_center()
                .child(
                    tiny_button(
                        p,
                        format!("band-{deck}-{index}-kill"),
                        "KILL",
                        kill,
                        p.red,
                        move |state| state.toggle_band_kill(deck, index),
                    )
                    .size(38.0, 20.0)
                    .padding(0.0)
                    .center()
                    .learn_press(state, ParamId::BAND_KILLS[deck][index]),
                )
                .child(
                    momentary_button(
                        p,
                        format!("band-{deck}-{index}-hold"),
                        "HOLD",
                        hold,
                        p.red,
                        TYPE_BUTTON_SMALL,
                        move |state, active| state.set_band_momentary_kill(deck, index, active),
                    )
                    .size(38.0, 20.0)
                    .padding(0.0)
                    .center()
                    .learn_press(state, ParamId::BAND_KILL_MOMENTARIES[deck][index]),
                ),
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
    let strips = row().w_full().grow(1.0).min_h(0.0).py(3.0).children(
        Band::ALL
            .into_iter()
            .map(|band| band_strip(state, deck, band.index())),
    );

    let title_group = row().grow(1.0).min_w(0.0).gap(6.0).items_center().child(
        label(&title, TYPE_SECTION_TITLE, 800.0, p.ink)
            .truncate()
            .grow(1.0)
            .min_w(0.0),
    );
    // The single-deck header keeps its Deck A tag; the dual headers already name the deck.
    let title_group = if single {
        title_group.child(
            label(deck_caption, TYPE_META, 750.0, accent)
                .truncate()
                .shrink_by(0.0),
        )
    } else {
        title_group
    };
    let clock = state.clock_frame();
    let bpm_color = if clock.phase_locked[deck.min(1)] {
        p.green
    } else {
        p.muted
    };
    let bpm_readout = text(state.live_clock_bpm[deck.min(1)].get().to_string())
        .font(TextStyle::new(TYPE_META, 700.0).mono().features("'tnum' 1"))
        .color(bpm_color)
        .live_text(&state.live_clock_bpm[deck.min(1)]);
    let sync = state.params.get_bool(ParamId::DECK_SYNCS[deck]);
    let master = state.params.get_bool(ParamId::DECK_MASTERS[deck]);
    let key_lock = state.params.get_bool(ParamId::DECK_KEY_LOCKS[deck]);
    let sync_controls = row()
        .gap(2.0)
        .items_center()
        .shrink_by(0.0)
        .child(bpm_readout.shrink_by(0.0))
        .child(beat_lock_indicator(state, p, deck, accent))
        .child(
            tiny_button(
                p,
                format!("deck-{deck}-sync"),
                "SYNC",
                sync,
                if clock.phase_locked[deck.min(1)] {
                    p.green
                } else {
                    accent
                },
                move |state| state.toggle_param(ParamId::DECK_SYNCS[deck]),
            )
            .px(4.0)
            .label("Tempo and phase sync")
            .learn_press(state, ParamId::DECK_SYNCS[deck]),
        )
        .child(
            tiny_button(
                p,
                format!("deck-{deck}-master"),
                "MASTER",
                master,
                p.green,
                move |state| state.toggle_deck_master(deck),
            )
            .px(4.0)
            .label("Master clock")
            .learn_press(state, ParamId::DECK_MASTERS[deck]),
        )
        .child(
            tiny_button(
                p,
                format!("deck-{deck}-key-lock"),
                "KEY",
                key_lock,
                p.amber,
                move |state| state.toggle_param(ParamId::DECK_KEY_LOCKS[deck]),
            )
            .px(4.0)
            .label("Key lock")
            .learn_press(state, ParamId::DECK_KEY_LOCKS[deck]),
        );

    let panel = panel_col(p)
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .padding(8.0)
        .gap(4.0)
        .child(
            row()
                .w_full()
                .h(24.0)
                .min_h(24.0)
                .justify_between()
                .items_center()
                .gap(10.0)
                .child(title_group)
                .child(sync_controls),
        )
        .child(divider(p))
        .child(strips);
    super::probe(
        panel,
        if deck == 0 {
            "isolator-a"
        } else {
            "isolator-b"
        },
    )
}

fn module_header(state: &State, p: &Palette, title: &str, module: ModuleKind, accent: Color) -> El {
    let enabled = match module {
        ModuleKind::Echo => ParamId::ECHO_ENABLED,
        ModuleKind::Reverb => ParamId::REVERB_ENABLED,
        ModuleKind::Filter => ParamId::FILTER_ENABLED,
        ModuleKind::Siren => ParamId::SIREN_ENABLED,
    };
    let heading = module_heading(state, p, title, enabled, accent);
    // Echo and Reverb align the return strip with the power button. Other
    // modules reserve the same space so their preset controls and first dial rows align.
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
            col().items_start().child(heading).child(
                row()
                    .items_center()
                    .gap(3.0)
                    .child(label(caption, TYPE_META, 700.0, color))
                    .child(segmented_horizontal(p, meter, 56.0, 8.0).key(key)),
            )
        }
        _ => heading,
    };
    // Keep the trigger directly in the header so its fraction uses the whole card.
    card_header([
        heading,
        el().grow(1.0),
        preset_step_button(
            p,
            format!("{}-preset-prev", module.key()),
            ChevronDirection::Left,
            accent,
            move |state| state.cycle_module_preset(module, false),
        ),
        dropdown_trigger_ghost(state, p, DropdownId::ModulePreset(module), accent)
            .w_frac(CARD_PRESET_FRACTION)
            .shrink_by(0.0),
        preset_step_button(
            p,
            format!("{}-preset-next", module.key()),
            ChevronDirection::Right,
            accent,
            move |state| state.cycle_module_preset(module, true),
        ),
    ])
    .gap(2.0)
}

fn module_heading(state: &State, p: &Palette, title: &str, id: ParamId, accent: Color) -> El {
    row()
        .h(CARD_TITLE_H)
        .items_center()
        .gap(4.0)
        .child(
            power_button(p, id.key(), title, id, state.params.get_bool(id), accent)
                .learn_press(state, id),
        )
        .child(label(title, TYPE_PANEL_TITLE, 750.0, p.ink))
}

/// TAPE ECHO: TIME/FB/TONE/RET on the shared top row, then MOD beside the TAP/SYNC/division
/// group and its millisecond readout, centred on the lower row.
fn echo_section(state: &State, p: &Palette, dial: f32) -> El {
    let sync = state.params.get_bool(ParamId::ECHO_SYNC);
    let clock_sync = state.params.get_bool(ParamId::ECHO_CLOCK_SYNC);
    let division = state.params.get_choice(ParamId::ECHO_DIVISION);
    let clock = state.clock_frame();
    let bpm = if clock_sync && clock.available {
        clock.master_bpm
    } else {
        state.param(ParamId::TEMPO_BPM)
    };
    let display_ms = if sync {
        division_seconds(bpm, division) * 1_000.0
    } else {
        state.param(ParamId::ECHO_TIME_MS)
    };
    let tap_row = row()
        .gap(3.0)
        .items_center()
        .child(
            tiny_button(p, "echo-tap", "TAP", false, p.green, |state| {
                state.tap_tempo()
            })
            .learn_press(state, MidiAction::TapTempo),
        )
        .child(
            tiny_button(p, "echo-sync", "SYNC", sync, p.green, |state| {
                state.toggle_echo_sync()
            })
            .learn_press(state, ParamId::ECHO_SYNC),
        )
        .child(
            tiny_button(
                p,
                "echo-division",
                ECHO_DIVISION_LABELS[division.min(2)],
                sync,
                p.green,
                |state| state.cycle_echo_division(),
            )
            .learn_press(state, ParamId::ECHO_DIVISION),
        )
        .child(
            tiny_button(p, "echo-clock-sync", "CLK", clock_sync, p.green, |state| {
                state.toggle_echo_clock_sync()
            })
            .label("Lock Tape Echo to the master clock")
            .learn_press(state, ParamId::ECHO_CLOCK_SYNC),
        );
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
            card_row(
                dial,
                [
                    grid_cell([compact_knob(
                        state,
                        "echo-time",
                        "TIME",
                        ParamId::ECHO_TIME_MS,
                        p.green,
                        dial,
                    )]),
                    grid_cell([compact_knob(
                        state,
                        "echo-feedback",
                        "FB",
                        ParamId::ECHO_FEEDBACK,
                        p.green,
                        dial,
                    )]),
                    grid_cell([compact_knob(
                        state,
                        "echo-tone",
                        "TONE",
                        ParamId::ECHO_TONE,
                        p.green,
                        dial,
                    )]),
                    grid_cell([compact_knob(
                        state,
                        "echo-return",
                        "RET",
                        ParamId::ECHO_RETURN,
                        p.green,
                        dial,
                    )]),
                ],
            ),
            card_row(
                dial,
                [
                    grid_cell([compact_knob(
                        state,
                        "echo-mod",
                        "MOD",
                        ParamId::ECHO_MODULATION,
                        p.green,
                        dial,
                    )]),
                    col()
                        .grow(3.0)
                        .min_w(0.0)
                        .items_center()
                        .gap(2.0)
                        .child(tap_row)
                        .child(readout),
                ],
            ),
        ),
    ])
}

/// REVERB: DECAY/TONE/DAMP/RET on the shared top row, with the spring/room switch and its
/// legend centred on the lower row.
fn reverb_section(state: &State, p: &Palette, dial: f32) -> El {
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
    )
    .learn_press(state, ParamId::REVERB_TYPE);

    card_root([
        module_header(state, p, "REVERB", ModuleKind::Reverb, p.violet),
        card_body(
            card_row(
                dial,
                [
                    grid_cell([compact_knob(
                        state,
                        "reverb-size",
                        "DECAY",
                        ParamId::REVERB_DECAY,
                        p.violet,
                        dial,
                    )]),
                    grid_cell([compact_knob(
                        state,
                        "reverb-tone",
                        "TONE",
                        ParamId::REVERB_TONE,
                        p.violet,
                        dial,
                    )]),
                    grid_cell([compact_knob(
                        state,
                        "reverb-damp",
                        "DAMP",
                        ParamId::REVERB_DAMPING,
                        p.violet,
                        dial,
                    )]),
                    grid_cell([compact_knob(
                        state,
                        "reverb-return",
                        "RET",
                        ParamId::REVERB_RETURN,
                        p.violet,
                        dial,
                    )]),
                ],
            ),
            card_row(
                dial,
                [row()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .gap(8.0)
                    .child(type_button)
                    .child(mono(caption, TYPE_META, 600.0, p.dim))],
            ),
        ),
    ])
}

fn filter_mode_row(state: &State, p: &Palette, mode: usize, width: f32) -> El {
    row().gap(3.0).items_center().children((0..3).map(|index| {
        tiny_button(
            p,
            FILTER_MODE_KEYS[index],
            FILTER_MODE_LABELS[index],
            mode == index,
            p.amber,
            move |state| state.set_filter_mode(index),
        )
        .size(width, 24.0)
        .px(0.0)
        .center()
        .learn_press(state, ParamId::FILTER_MODE)
    }))
}

fn filter_routing_button(state: &State, p: &Palette, master: bool, width: f32) -> El {
    tiny_button(
        p,
        "filter-routing",
        if master { "MASTER" } else { "MUSIC" },
        master,
        p.amber,
        |state| state.toggle_filter_routing(),
    )
    .size(width, 24.0)
    .px(0.0)
    .center()
    .learn_press(state, ParamId::DUB_FILTER_ROUTING)
}

/// The centred CUT/RES pair shared by both Dub Filter layouts.
fn filter_knobs(state: &State, p: &Palette, dial: f32) -> El {
    row()
        .items_center()
        .gap(16.0)
        .child(compact_knob(
            state,
            "filter-cutoff",
            "CUT",
            ParamId::FILTER_CUTOFF_HZ,
            p.amber,
            dial,
        ))
        .child(compact_knob(
            state,
            "filter-resonance",
            "RES",
            ParamId::FILTER_RESONANCE,
            p.amber,
            dial,
        ))
}

/// Centre the mode group under CUT and the route under RES, even as the dials grow.
fn filter_card(state: &State, p: &Palette, dial: f32) -> El {
    let mode = state.params.get_choice(ParamId::FILTER_MODE).min(2);
    let master = state.params.get_choice(ParamId::DUB_FILTER_ROUTING) == 1;
    let knob_spacing = super::controls::compact_knob_width(dial) + 16.0;
    let mode_width = 26.0;
    let group_width = 3.0 * mode_width + 2.0 * 3.0;
    let route_width = 48.0;
    card_root([
        module_header(state, p, "DUB FILTER", ModuleKind::Filter, p.amber),
        // Dub Filter carries no return meter, so its two rows sit tight together in the middle
        // of the card instead of inheriting the evenly-distributed slack the other cards use.
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .justify_center()
            .gap(2.0)
            .child(card_row(
                dial,
                [row()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .child(filter_knobs(state, p, dial))],
            ))
            .child(card_row(
                dial,
                [row()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .pr((group_width - route_width) * 0.5)
                    .gap(knob_spacing - (group_width + route_width) * 0.5)
                    .child(filter_mode_row(state, p, mode, mode_width))
                    .child(filter_routing_button(state, p, master, route_width))],
            )),
    ])
    .key("dub-filter-inserts")
}

/// AUX PUNCH's full-width strip under the single-deck rack rows: ECHO and VERB punch chains
/// sit side-by-side across the full width so all six knobs and both PUNCH buttons have room.
fn aux_strip(state: &State, p: &Palette, dial: f32, height: f32) -> El {
    let header = module_heading(state, p, "AUX PUNCH", ParamId::AUX_PUNCH_ENABLED, p.green);
    let divider_h = (44.0 + (dial - CARD_KNOB)).clamp(44.0, 76.0);
    col()
        .key("aux-punch")
        .w_full()
        .h(height)
        .min_h(FILTER_STRIP_H)
        .min_w(0.0)
        .gap(CARD_GAP)
        .pb(CARD_BOTTOM_PAD)
        .child(card_header([header]))
        .child(
            col().w_full().grow(1.0).min_h(0.0).justify_center().child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.0)
                    .child(
                        aux_send_row(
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
                            dial,
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(el().w(1.0).h(divider_h).fill(p.line))
                    .child(
                        aux_send_row(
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
                            dial,
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    ),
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
    dial: f32,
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
            state, send_key, "SEND", send_id, accent, dial,
        )]))
        .child(grid_cell([stacked_knob(
            state, hz_key, "BP", hz_id, accent, dial,
        )]))
        .child(grid_cell([stacked_knob(
            state, q_key, "Q", q_id, accent, dial,
        )]))
        .child(
            col().w(56.0).items_end().child(
                momentary_button(
                    p,
                    punch_key,
                    "PUNCH",
                    punch,
                    accent,
                    TYPE_BUTTON,
                    move |state, active| state.set_punch(punch_id, active),
                )
                .learn_press(state, punch_id),
            ),
        )
}

/// AUX PUNCH: both send rows share one centred five-part row — inline ECHO/VERB micro-tag,
/// SEND/BP/Q on three equal central cells, and a PUNCH button flush right.
fn aux_section(state: &State, p: &Palette, dial: f32) -> El {
    let header = module_heading(state, p, "AUX PUNCH", ParamId::AUX_PUNCH_ENABLED, p.green);

    card_root([
        card_header([header]),
        card_body(
            card_row(
                dial,
                [aux_send_row(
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
                    dial,
                )],
            ),
            card_row(
                dial,
                [aux_send_row(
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
                    dial,
                )],
            ),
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
    dial: f32,
) -> El {
    row().w_full().items_center().children(
        knobs.into_iter().map(|(key, caption, id)| {
            grid_cell([stacked_knob(state, key, caption, id, p.red, dial)])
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
        .child(
            siren_action_button(momentary_button(
                p,
                "siren-fire",
                "FIRE",
                on,
                p.red,
                TYPE_BUTTON,
                |state, active| state.siren_fire(active),
            ))
            .learn_press(state, ParamId::SIREN_TRIGGER),
        )
        .child(
            siren_action_button(tiny_button(
                p,
                "siren-latch",
                "LATCH",
                latch,
                p.red,
                |state| state.toggle_siren_latch(),
            ))
            .learn_press(state, ParamId::SIREN_LATCH),
        )
        .child(
            siren_action_button(tiny_button(
                p,
                "siren-waveform",
                SIREN_WAVE_LABELS[waveform],
                waveform != 0,
                p.red,
                |state| state.cycle_siren_waveform(),
            ))
            .learn_press(state, ParamId::SIREN_WAVEFORM),
        )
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
                )))
                .learn_press(state, ParamId::SIREN_LFO_SHAPE),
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
fn siren_section(state: &State, p: &Palette, dial: f32) -> El {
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
                    .child(card_row(
                        dial,
                        [siren_knob_row(state, p, SIREN_TOP_KNOBS, dial)],
                    ))
                    .child(card_row(
                        dial,
                        [siren_knob_row(state, p, SIREN_BOTTOM_KNOBS, dial)],
                    )),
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

/// The single-deck rack: a full-height, no-scroll grid. Echo, Reverb, Dub Filter and Dub Siren
/// share the two upper rows, and Aux Punch runs as a full-width strip along the bottom.
pub(crate) fn effects_rack_vertical(state: &State, extra_width: f32, extra_height: f32) -> El {
    let p = palette(state.settings.theme);
    // Scale the 2x2 card dials and the lower Aux Punch strip together, letting width contribute
    // on wide-short windows while keeping tall-narrow windows bounded by card width.
    let max_for_w = 44.0 + extra_width * 0.055;
    let dial = (32.0 + extra_height * 0.085 + (extra_width * 0.006).min(6.0))
        .min(max_for_w)
        .min(72.0);
    let aux_max_for_w = 38.0 + extra_width * 0.045;
    let aux_dial = (28.0 + extra_height * 0.065 + (extra_width * 0.005).min(6.0))
        .min(aux_max_for_w)
        .min(58.0);
    let aux_height = FILTER_STRIP_H + (aux_dial - CARD_KNOB) + (extra_height * 0.04).min(24.0);
    let panel = panel_col(p)
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .padding(6.0)
        .gap(4.0)
        .child(section_title(p, "EFFECTS RACK", "POST-ISOLATOR"))
        .child(divider(p))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(4.0)
                .child(rack_row(
                    p,
                    echo_section(state, p, dial),
                    reverb_section(state, p, dial),
                ))
                .child(divider(p))
                .child(rack_row(
                    p,
                    filter_card(state, p, dial),
                    siren_section(state, p, dial),
                ))
                .child(divider(p))
                .child(aux_strip(state, p, aux_dial, aux_height)),
        );
    super::probe(panel, "rack")
}

/// Five equal rack columns: tape echo, reverb, dub filter, aux punch and dub siren.
pub(crate) fn effects_rack_horizontal(state: &State, extra_width: f32, extra_height: f32) -> El {
    let p = palette(state.settings.theme);
    // Keep two rows within the added height and leave room for the Aux and Siren side controls
    // when the window is tall but narrow. Wider cards can accommodate larger dials up to a cap.
    let dial = (CARD_KNOB + (extra_height * 0.30).min(12.0 + extra_width * 0.04)).min(72.0);
    let panel = panel_col(p)
        .w_full()
        .h(RACK_H + extra_height)
        .min_h(RACK_H)
        .padding(6.0)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(4.0)
                .child(rack_column([echo_section(state, p, dial)]))
                .child(rack_rule(p))
                .child(rack_column([reverb_section(state, p, dial)]))
                .child(rack_rule(p))
                .child(rack_column([filter_card(state, p, dial)]))
                .child(rack_rule(p))
                .child(rack_column([aux_section(state, p, dial)]))
                .child(rack_rule(p))
                .child(rack_column([siren_section(state, p, dial)])),
        );
    super::probe(panel, "rack")
}
