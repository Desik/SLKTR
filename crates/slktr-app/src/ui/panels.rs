//! Rack sections: deck isolators and the FX modules.

use super::controls::{
    KnobLayout, WheelControl, band_fader, crossfader_widget, fx_preset_step_pill, knob_with_format,
    module_header_label, momentary_button, power_button, segmented_horizontal,
    stacked_compact_knob, stacked_knob, tiny_button,
};
use super::learn::{KeyModeControl, LearnControl};
use super::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_KNOB, TYPE_META,
    TYPE_PANEL_TITLE, TYPE_SECTION_TITLE, TYPE_VALUE, divider, label, mono, panel_col,
};
use super::tooltip::TooltipExt;
use crate::State;
use crate::held::HeldControl;
use crate::midi::mapping::MidiAction;
use crate::params::{ParamId, channel_fader_from_db, channel_fader_to_db, format_gain_db};
use crate::preset::{LayoutMode, ModuleKind, UnitSlotId};
use rune::{Color, Cursor, Drag, El, Phase, TextStyle, col, el, row, text};
use slktr_core::actions::ActionId;
use slktr_core::audio::filter::lfo_division_label;
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::TooltipId;
use slktr_ui::button::{TextButton, TextButtonColors, text_button};
use slktr_ui::layout::{SlotClass, SlotGrid, slot_rows};
use slktr_ui::pill::favorite_number_button;

const ECHO_DIVISION_LABELS: [&str; 3] = ["1/4", "1/8D", "1/8"];
const FILTER_MODE_LABELS: [&str; 3] = ["LP", "HP", "BP"];
const FILTER_MODE_KEYS: [&str; 3] = ["filter-mode-lp", "filter-mode-hp", "filter-mode-bp"];
const SIREN_WAVE_LABELS: [&str; 5] = ["SINE", "SQR", "SAW", "TRI", "REED"];
const SIREN_LFO_LABELS: [&str; 6] = ["SINE", "SQR", "DOWN", "UP", "CHOP", "CLASH"];
const FAVORITE_CAPTIONS: [&str; 4] = ["1", "2", "3", "4"];
/// Power-off dimming for a module body; headers stay at full contrast.
const BYPASSED_OPACITY: f32 = 0.50;

/// Every FX card shares a title and meter band, then two control rows distributed with
/// space-evenly. The dual rack grows the rows with its knobs.
const CARD_HEADER_H: f32 = 32.0;
const CARD_TITLE_H: f32 = 21.0;
const CARD_ROW_H: f32 = 55.0;
const CARD_GAP: f32 = 2.0;
const CARD_TOP_PAD: f32 = 5.0;
const CARD_BOTTOM_PAD: f32 = 1.0;
const CARD_KNOB: f32 = 26.0;
/// The dual rack keeps two 55 pt control rows per card at the minimum height: top pad 5 + header
/// 32 + gap 2 + two 55 pt rows + bottom pad 1 + rack vertical padding 6 = 156, inside 158.
const RACK_H: f32 = 158.0;

/// Shared outer size of every rack column-four stack (TAPE ECHO's 2x2 grid, REVERB's two
/// buttons and DUB SIREN's action and waveform blocks) so all four columns lock dead-level.
const STACK_W: f32 = 50.0;
const STACK_H: f32 = 44.0;
const STACK_BUTTON_H: f32 = 20.0;
const STACK_GAP: f32 = 4.0;
/// Dub Siren's waveform cyclers hold the longest LFO names (`CLASH`), so their paired block
/// widens just enough inside the same 44 pt box height.
const SIREN_WAVE_W: f32 = 58.0;
const SIREN_WAVE_BUTTON_W: f32 = 28.0;
const SIREN_FIRE_H: f32 = 26.0;
const SIREN_LATCH_H: f32 = 14.0;
const SIREN_ROW_GAP: f32 = 4.0;

/// An equal-width cell in a module's column grid, centring its control.
fn grid_cell(children: impl IntoIterator<Item = El>) -> El {
    col().grow(1.0).min_w(0.0).items_center().children(children)
}

/// Flat hardware button sized for the compact rack stacks (TAPE ECHO 2x2 and DUB SIREN wave
/// cyclers). It mirrors `tiny_button` at micro sizes so short labels stay inside their cells.
#[allow(clippy::too_many_arguments)]
fn stack_button<F>(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    active: bool,
    accent: Color,
    width: f32,
    height: f32,
    font_size: f32,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    text_button(
        TextButton {
            width: Some(width),
            min_width: Some(width),
            height: Some(height),
            min_height: Some(height),
            font: font_size,
            weight: 750.0,
            ..TextButton::new(key, caption)
        },
        TextButtonColors::solid(p, active, accent),
    )
    .on_press(move |state: &mut State| on_press(state))
}

/// Height below a `stacked_knob` dial (2 pt dial-to-label gap, caption and value readout).
/// Offsetting a side control's bottom padding by this amount lifts its center onto the dial
/// centerline.
fn stacked_knob_under_height(caption: &str, value: &str) -> f32 {
    let caption_h = rune::text::measure(caption, &[], TextStyle::new(TYPE_KNOB, 700.0), None).1;
    let value_h = rune::text::measure(
        value,
        &[],
        TextStyle::new(TYPE_VALUE, 600.0)
            .mono()
            .features("'tnum' 1"),
        None,
    )
    .1;
    2.0 + caption_h + value_h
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
        .pt(CARD_TOP_PAD)
        .pb(CARD_BOTTOM_PAD)
        .children(children)
}

fn band_strip(state: &State, deck: usize, index: usize) -> El {
    let p = &state.active_palette;
    let live = state.live_controls();
    live.publish_band(&state.params, deck, index);
    let mode = state.params.isolator_mode();
    let band_label = mode.band_label(index);
    let linked = mode.linked_bands(index);
    let accent = p.band_colors[index];
    let kill = linked
        .iter()
        .any(|&band| state.params.get_bool(ParamId::BAND_KILLS[deck][band]));
    let hold = linked.iter().any(|&band| {
        state
            .params
            .get_bool(ParamId::BAND_KILL_MOMENTARIES[deck][band])
    });
    let gain_text = format_gain_db(state.params.effective_band_db(deck, index));
    let learned = super::learn::selection(state, ParamId::BAND_GAINS[deck][index]);
    let accent = learned.unwrap_or(accent);
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let gain_readout = text(gain_text)
        .font(
            TextStyle::new(TYPE_VALUE, 600.0)
                .mono()
                .features("'tnum' 1"),
        )
        .color(learned.unwrap_or(p.muted))
        .live_text(&live.band_text[deck][index]);

    // Both layouts stack the band name over its dB readout, centred above the fader.
    let head = col()
        .items_center()
        .gap(1.0)
        .child(label(
            band_label,
            if single {
                TYPE_SECTION_TITLE - 1.0
            } else {
                TYPE_KNOB - 1.0
            },
            800.0,
            accent,
        ))
        .child(gain_readout);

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
                    .tooltip_with_note(
                        TooltipId::MixerIsoKill,
                        say::PanelsDeck {
                            deck: (if deck == 0 { "A" } else { "B" }),
                            band: band_label,
                        }
                        .with(state.settings.locale),
                    )
                    .learn_press(state, ParamId::BAND_KILLS[deck][index])
                    .key_mode_press(
                        state,
                        ActionId::BandKillToggle {
                            // 1-Deck mode binds the Deck A key, which acts on the visible deck.
                            deck: if single { 0 } else { deck as u8 },
                            band: index as u8,
                        },
                    ),
                )
                .child(
                    momentary_button(
                        p,
                        format!("band-{deck}-{index}-hold"),
                        "HOLD",
                        hold,
                        p.red,
                        TYPE_BUTTON_SMALL,
                        move |state, active| {
                            let band = index;
                            state.hold_with_pointer(HeldControl::BandKill { deck, band }, active);
                        },
                    )
                    .size(38.0, 20.0)
                    .padding(0.0)
                    .center()
                    .learn_press(state, ParamId::BAND_KILL_MOMENTARIES[deck][index])
                    .tooltip_with_note(
                        TooltipId::MixerIsoKill,
                        TextKey::PanelsHoldToCutReleaseToBring.text(state.settings.locale),
                    )
                    .key_mode_press(
                        state,
                        ActionId::BandKillHold {
                            deck: deck as u8,
                            band: index as u8,
                        },
                    ),
                ),
        )
}

/// One deck's four-way isolator. The per-deck sends live in the master Zone 1, so the whole
/// lower height flows directly into the four band faders.
pub(crate) fn deck_isolator(state: &State, deck: usize) -> El {
    let p = &state.active_palette;
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let accent = if deck == 0 { p.deck_a } else { p.deck_b };
    let deck_caption = if deck == 0 {
        TextKey::CommonDeckACaps.text(state.settings.locale)
    } else {
        TextKey::CommonDeckBCaps.text(state.settings.locale)
    };
    let mode = state.params.isolator_mode();
    let bands = mode.control_bands();
    let title = if single {
        if bands.len() == 3 {
            TextKey::PanelsThreeWayIsolatorCaps
                .text(state.settings.locale)
                .to_owned()
        } else {
            TextKey::PanelsFourWayIsolatorCaps
                .text(state.settings.locale)
                .to_owned()
        }
    } else {
        say::PanelsIsolatorCaps { mode: deck_caption }.with(state.settings.locale)
    };
    let strips = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .py(3.0)
        .children(bands.iter().map(|&band| band_strip(state, deck, band)));

    let title_group = row().grow(1.0).min_w(0.0).gap(6.0).items_center().child(
        module_header_label(&title, TYPE_SECTION_TITLE - 2.0, 800.0, p.ink)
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
    let panel = panel_col(p)
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .px(8.0)
        .py(4.0)
        .gap(2.0)
        .child(
            row()
                .w_full()
                .h(16.0)
                .min_h(16.0)
                .justify_between()
                .items_center()
                .gap(8.0)
                .child(title_group),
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

/// Vertical deck channel fader (`A VOL` / `B VOL`). It is the same `DECK_FADERS` control as the
/// deck knob in VOL mode: 0 dB at the top, muted at the bottom, and live handles so AutoDJ fades
/// move it without a rebuild.
fn bay_volume_fader(state: &State, p: &Palette, deck: usize) -> El {
    const W: f32 = 40.0;
    const CAP_H: f32 = 14.0;
    let id = ParamId::DECK_FADERS[deck];
    let value = state.param(id);
    let live = state.live_controls();
    live.publish_deck_fader(&state.params, deck);
    let accent = if state.learn.is_selected(id) {
        p.learn
    } else if deck == 0 {
        p.deck_a
    } else {
        p.deck_b
    };
    let (title, accessible_name, tick_x) = if deck == 0 {
        (
            "A VOL",
            TextKey::PanelsDeckAVolume.text(state.settings.locale),
            29.0,
        )
    } else {
        (
            "B VOL",
            TextKey::PanelsDeckBVolume.text(state.settings.locale),
            7.0,
        )
    };
    let slider = el()
        .key(format!("center-bay-deck-{deck}-volume"))
        .role("slider")
        .label(accessible_name)
        .focusable(true)
        .w_full()
        .grow(1.0)
        .min_h(CAP_H + 8.0)
        .cursor(Cursor::Pointer)
        .on_layout_tx(
            move |state: &mut State, rect: [f32; 4], tx: &mut rune::Tx| {
                state
                    .live_controls()
                    .set_fader_height(&state.params, deck, rect[3]);
                tx.live_only();
            },
        )
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = channel_fader_from_db(state.param(id));
            }
            let travel = (drag.h - CAP_H).max(1.0);
            let position = (drag.data - drag.dy / travel).clamp(0.0, 1.0);
            state.set_param(id, channel_fader_to_db(position));
        })
        .wheel_param(id)
        .tooltip(TooltipId::MixerChannelFader)
        .on_double_press(move |state: &mut State| {
            state.set_param(id, 0.0);
        })
        .child(
            el().pin(Some(15.0), None, None, Some(0.0))
                .w(10.0)
                .h_full()
                .radius(1.0)
                .fill(p.well)
                .border(1.0, p.line),
        )
        // 0 dB is the top stop on the channel-fader curve, so its brighter tick sits at the top.
        .children([0.25, 0.5, 0.75, 1.0].map(|tick| {
            col()
                .pin(Some(tick_x), Some(CAP_H / 2.0), None, Some(CAP_H / 2.0))
                .w(4.0)
                .justify_end()
                .child(
                    el().h_frac(tick)
                        .child(el().w_full().h(1.0).fill(if tick >= 1.0 {
                            p.muted
                        } else {
                            p.dim
                        })),
                )
        }))
        .child(
            col()
                .pin(Some(19.0), Some(CAP_H / 2.0), None, Some(CAP_H / 2.0))
                .w(2.0)
                .justify_end()
                .child(
                    el().w_full()
                        .h_full()
                        .origin(0.5, 1.0)
                        .live_h_frac(&live.fader_fill[deck])
                        .fill(accent),
                ),
        )
        .child(
            el().absolute(8.0, 0.0)
                .size(24.0, CAP_H)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(p.panel_hi)
                .border(1.0, p.muted)
                .live_rect(&live.fader_thumb[deck])
                .child(el().size(14.0, 2.0).fill(accent)),
        );
    col()
        .learn_area(super::learn::selection(state, id))
        .w(W)
        .min_w(W)
        .shrink_by(0.0)
        .h_full()
        .py(2.0)
        .gap(3.0)
        .items_center()
        .child(label(title, TYPE_META, 800.0, accent))
        .child(slider)
        .child(mono(format_gain_db(value), 8.5, 600.0, p.muted).live_text(&live.fader_text[deck]))
}

/// Center 292 px `A VOL` | `COLOR` / `GLUE` | `B VOL` + persistent Crossfader bay placed directly
/// between Deck A and Deck B Isolators whenever the Isolator row is visible (Selector Mode or DJ
/// Mode with `LIBRARY` toggled OFF). Matches `dj_master_panel`'s exact width.
pub(crate) fn center_insert_crossfader_bay(state: &State, extra_height: f32) -> El {
    let dual = state.settings.layout == LayoutMode::DualDeck;
    // Short windows: a lower crossfader row and slightly smaller dials keep the RES and MIX values
    // clear of the divider below them.
    let short = dual && extra_height < 46.0;
    // Share the extra vertical space between both dials and their surrounding gaps.
    let dial = if !dual && state.library_visible {
        (22. + extra_height * 0.25).min(36.)
    } else {
        (22.0 + extra_height * 0.35).min(50.0)
    };
    let dial = if short {
        dial.min(18.6 + extra_height * 0.5)
    } else {
        dial
    };
    let p = &state.active_palette;
    let color_on = state.params.get_bool(ParamId::COLOR_FILTER_ENABLED);
    let glue_on = state.params.get_bool(ParamId::BUS_GLUE_ENABLED);

    let color_block = col()
        .h_full()
        .min_w(0.0)
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .justify_center()
        .gap(2.0)
        .child(
            row()
                .items_center()
                .gap(5.0)
                .child(label("COLOR", TYPE_SECTION_TITLE, 800.0, p.amber))
                .child(
                    power_button(
                        p,
                        "center-bay-color-enable",
                        "COLOR",
                        ParamId::COLOR_FILTER_ENABLED,
                        color_on,
                        p.amber,
                    )
                    .learn_press(state, ParamId::COLOR_FILTER_ENABLED),
                ),
        )
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .items_center()
                .justify_evenly()
                .child(stacked_compact_knob(
                    state,
                    "center-bay-color-sweep",
                    "SWEEP",
                    ParamId::COLOR_FILTER_SWEEP,
                    p.amber,
                    dial,
                    72.0,
                ))
                .child(stacked_compact_knob(
                    state,
                    "center-bay-color-res",
                    "RES",
                    ParamId::COLOR_FILTER_RESONANCE,
                    p.amber,
                    dial,
                    72.0,
                )),
        );

    let glue_block = col()
        .h_full()
        .min_w(0.0)
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .justify_center()
        .gap(2.0)
        .child(
            row()
                .items_center()
                .gap(5.0)
                .child(
                    power_button(
                        p,
                        "center-bay-glue-enable",
                        "GLUE",
                        ParamId::BUS_GLUE_ENABLED,
                        glue_on,
                        p.green,
                    )
                    .learn_press(state, ParamId::BUS_GLUE_ENABLED),
                )
                .child(label("GLUE", TYPE_SECTION_TITLE, 800.0, p.green)),
        )
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .items_center()
                .justify_evenly()
                .child(stacked_compact_knob(
                    state,
                    "center-bay-glue-thresh",
                    "THRESH",
                    ParamId::BUS_GLUE_THRESHOLD_DB,
                    p.green,
                    dial,
                    72.0,
                ))
                .child(stacked_compact_knob(
                    state,
                    "center-bay-glue-mix",
                    "MIX",
                    ParamId::BUS_GLUE_MIX,
                    p.green,
                    dial,
                    72.0,
                )),
        );

    let inserts = row()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .px(4.0)
        .items_center()
        .justify_between()
        .child(color_block)
        .child(el().w(1.0).h_full().fill(p.line))
        .child(glue_block);

    if !dual && state.library_visible {
        let width = super::single_master_width(state.window_size()[0]);
        return panel_col(p)
            .key("single-master-inserts")
            .w(width)
            .min_w(width)
            .shrink_by(0.)
            .h_full()
            .min_h(0.)
            .padding(4.)
            .child(inserts);
    }
    let vol_b = if dual {
        bay_volume_fader(state, p, 1)
    } else {
        bay_volume_fader(state, p, 1).opacity(0.45)
    };

    let upper_row = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_stretch()
        .child(bay_volume_fader(state, p, 0))
        .child(el().w(1.0).h_full().fill(p.line))
        .child(inserts)
        .child(el().w(1.0).h_full().fill(p.line))
        .child(vol_b);

    let width = if dual {
        super::dj_master::PANEL_WIDTH
    } else {
        super::single_master_width(state.window_size()[0])
    };
    let mut bay = panel_col(p)
        .key("center-insert-crossfader-bay")
        .w(width)
        .min_w(width)
        .shrink_by(0.0)
        .h_full()
        .min_h(0.0)
        .px(4.0)
        .py(4.0)
        .justify_between()
        .gap(4.0)
        .child(upper_row);

    if dual {
        let mut crossfader = crossfader_widget(state);
        if short {
            crossfader = crossfader.h(32.0).min_h(32.0);
        }
        bay = bay.child(
            col()
                .w_full()
                .items_center()
                .pt(4.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
                .child(crossfader),
        );
    }

    bay
}

pub(super) fn module_header(
    state: &State,
    p: &Palette,
    title: &str,
    module: ModuleKind,
    accent: Color,
) -> El {
    let enabled = match module {
        ModuleKind::Echo => ParamId::ECHO_ENABLED,
        ModuleKind::Reverb => ParamId::REVERB_ENABLED,
        ModuleKind::Filter => ParamId::FILTER_ENABLED,
        ModuleKind::Siren => ParamId::SIREN_ENABLED,
        ModuleKind::Mic => ParamId::MIC_ENABLED,
    };
    let heading = if module == ModuleKind::Mic {
        super::mic::mic_heading(state, p)
    } else {
        module_heading(state, p, title, enabled, accent)
    };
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
            let return_meter = row()
                .items_center()
                .gap(3.0)
                .child(label(caption, TYPE_META, 700.0, color))
                .child(segmented_horizontal(p, meter, 56.0, 8.0).key(key));
            col().items_start().child(heading).child(return_meter)
        }
        _ => heading,
    };
    let favorites = state.fx_preset_favorites(module);
    let active_index = state.module_presets[module.index()];
    let favorite_buttons: Vec<El> = favorites
        .into_iter()
        .enumerate()
        .filter_map(|(slot, preset_index)| {
            let preset_name = module.presets().get(preset_index)?.name;
            let active = active_index == Some(preset_index);
            let label = say::PanelsFavorite {
                slot: slot + 1,
                preset: preset_name,
            }
            .with(state.settings.locale);
            Some(
                favorite_number_button(
                    p,
                    format!("{}-fav-{}", module.key(), slot + 1),
                    label.clone(),
                    FAVORITE_CAPTIONS[slot.min(FAVORITE_CAPTIONS.len() - 1)],
                    active,
                    accent,
                )
                .on_press(move |state: &mut State| {
                    state.apply_module_preset(module, preset_index);
                })
                .dynamic_tooltip(
                    label,
                    Some(
                        TextKey::PanelsRecallThisStarredPreset
                            .text(state.settings.locale)
                            .to_owned(),
                    ),
                ),
            )
        })
        .collect();
    let has_favorites = !favorite_buttons.is_empty();
    let tight = has_favorites;
    let mut children = vec![heading.shrink_by(0.0), el().grow(1.0).min_w(0.0)];
    if has_favorites {
        children.push(
            row()
                .gap(4.0)
                .items_center()
                .shrink_by(0.0)
                .children(favorite_buttons),
        );
    }
    children.push(
        fx_preset_step_pill(state, p, module, accent)
            .shrink_by(1.0)
            .min_w(40.0),
    );
    // Keep the controls directly in the header so the pill auto-sizes to its text and only
    // shrinks when the row runs out of width.
    card_header(children).gap(if tight { 1.0 } else { 2.0 })
}

fn module_heading(state: &State, p: &Palette, title: &str, id: ParamId, accent: Color) -> El {
    let action = match id {
        ParamId::ECHO_ENABLED => ActionId::ToggleEcho,
        ParamId::REVERB_ENABLED => ActionId::ToggleReverb,
        ParamId::FILTER_ENABLED => ActionId::ToggleDubFilter,
        ParamId::SIREN_ENABLED => ActionId::ToggleDubSiren,
        _ => ActionId::ToggleAuxPunch,
    };
    row()
        .h(CARD_TITLE_H)
        .items_center()
        .gap(3.0)
        .child(
            power_button(p, id.key(), title, id, state.params.get_bool(id), accent)
                .learn_press(state, id)
                .key_mode_press(state, action),
        )
        .child(module_header_label(
            title,
            TYPE_PANEL_TITLE - 2.0,
            800.0,
            p.ink,
        ))
}

/// TAPE ECHO: 4x2 left grid (TIME/FB/TONE/TAP pad over SAT/MOD/→VERB/RET) plus a 5th-column
/// vertical utility rail (TAPE/CLEAN, CLK, SYNC, division, PP).
fn echo_section(state: &State, p: &Palette, dial: f32) -> El {
    const RAIL_W: f32 = 38.0;
    const RAIL_BTN_H: f32 = 16.0;
    const RAIL_GAP: f32 = 3.5;

    let enabled = state.params.get_bool(ParamId::ECHO_ENABLED);
    let clean = state.params.get_choice(ParamId::ECHO_TIME_MODE) == 1;
    let clock_sync = state.params.get_bool(ParamId::ECHO_CLOCK_SYNC);
    let sync = state.params.get_bool(ParamId::ECHO_SYNC);
    let ping_pong = state.params.get_bool(ParamId::ECHO_PING_PONG);
    let division = state.params.get_choice(ParamId::ECHO_DIVISION);
    let compact_dial = dial.max(20.0);
    let slot_w = (compact_dial + 18.0).max(40.0);
    let green_accent = p.green;
    let violet_accent = p.violet;

    // Tactile rounded-rect TAP pad sized to match the knob column datum.
    let pad_w = (compact_dial + 10.0).max(34.0);
    let pad_h = compact_dial;
    let tap_pad = col()
        .w(slot_w)
        .min_w(slot_w)
        .items_center()
        .gap(2.0)
        .child(
            text_button(
                TextButton {
                    width: Some(pad_w),
                    min_width: Some(pad_w),
                    height: Some(pad_h),
                    min_height: Some(pad_h),
                    pad_x: 0.0,
                    font: 9.0,
                    weight: 800.0,
                    ..TextButton::new("echo-tap", "TAP")
                },
                TextButtonColors {
                    fill: p.panel_hi,
                    hover_fill: Some(p.control_hover),
                    press_fill: Some(p.green.alpha(0.28)),
                    border: Some(p.green.alpha(0.55)),
                    hover_border: Some(p.green),
                    ink: p.ink,
                },
            )
            .radius(HARDWARE_RADIUS + 2.0)
            .on_press(|state: &mut State| state.tap_tempo())
            .label(TextKey::ShortcutActionTempoTap.text(state.settings.locale))
            .learn_press(state, MidiAction::TapTempo)
            .dynamic_tooltip(
                TextKey::ShortcutActionTempoTap.text(state.settings.locale),
                Some(
                    TextKey::PanelsTapInTimeWithTheMusic
                        .text(state.settings.locale)
                        .to_owned(),
                ),
            )
            .key_mode_press(state, ActionId::TapTempo),
        )
        .child(label("TEMPO", TYPE_KNOB, 700.0, p.muted))
        .child(el().h(TYPE_VALUE));

    let mode_button = text_button(
        TextButton {
            width: Some(RAIL_W),
            min_width: Some(RAIL_W),
            height: Some(RAIL_BTN_H),
            min_height: Some(RAIL_BTN_H),
            pad_x: 0.0,
            font: 7.5,
            weight: 800.0,
            checked: Some(clean),
            ..TextButton::new("echo-time-mode", if clean { "CLEAN" } else { "TAPE" })
        },
        TextButtonColors::solid(p, true, if clean { p.blue } else { p.green }),
    )
    .on_press(move |state: &mut State| {
        state.set_param(ParamId::ECHO_TIME_MODE, if clean { 0.0 } else { 1.0 })
    })
    .label(TextKey::PanelsToggleTapeEchoTapeOrClean.text(state.settings.locale))
    .learn_press(state, ParamId::ECHO_TIME_MODE)
    .tooltip(if clean {
        TooltipId::FxTapeEchoModeClean
    } else {
        TooltipId::FxTapeEchoModeTape
    })
    .key_mode_press(state, ActionId::EchoTimeMode);

    let clock_button = stack_button(
        p,
        "echo-clock-sync",
        "CLK",
        clock_sync,
        p.green,
        RAIL_W,
        RAIL_BTN_H,
        7.5,
        |state| state.toggle_echo_clock_sync(),
    )
    .label(TextKey::PanelsLockTapeEchoToTheMaster.text(state.settings.locale))
    .learn_press(state, ParamId::ECHO_CLOCK_SYNC)
    .dynamic_tooltip(
        TextKey::PanelsEchoClock.text(state.settings.locale),
        Some(
            TextKey::PanelsFollowTheTempoOfTheMaster
                .text(state.settings.locale)
                .to_owned(),
        ),
    );

    let sync_button = stack_button(
        p,
        "echo-sync",
        "SYNC",
        sync,
        p.green,
        RAIL_W,
        RAIL_BTN_H,
        7.5,
        |state| state.toggle_echo_sync(),
    )
    .learn_press(state, ParamId::ECHO_SYNC)
    .dynamic_tooltip(
        TextKey::ShortcutActionEchoSync.text(state.settings.locale),
        Some(
            TextKey::PanelsLockTheEchoTimeToThe
                .text(state.settings.locale)
                .to_owned(),
        ),
    )
    .key_mode_press(state, ActionId::EchoSync);

    let division_button = stack_button(
        p,
        "echo-division",
        ECHO_DIVISION_LABELS[division.min(2)],
        sync,
        p.green,
        RAIL_W,
        RAIL_BTN_H,
        7.5,
        |state| state.cycle_echo_division(),
    )
    .learn_press(state, ParamId::ECHO_DIVISION)
    .tooltip_with_note(
        TooltipId::FxTapeEchoTime,
        TextKey::PanelsBeatLengthUsedWhenSyncIs.text(state.settings.locale),
    );

    let ping_pong_button = stack_button(
        p,
        "echo-ping-pong",
        "PP",
        ping_pong,
        p.green,
        RAIL_W,
        RAIL_BTN_H,
        7.5,
        |state| state.toggle_param(ParamId::ECHO_PING_PONG),
    )
    .label(TextKey::PanelsToggleTapeEchoPingPongStereo.text(state.settings.locale))
    .learn_press(state, ParamId::ECHO_PING_PONG)
    .dynamic_tooltip(
        TextKey::ShortcutActionEchoPingPong.text(state.settings.locale),
        Some(
            TextKey::PanelsBounceTheRepeatsBetweenLeftAnd
                .text(state.settings.locale)
                .to_owned(),
        ),
    )
    .key_mode_press(state, ActionId::EchoPingPong);

    let rail = col()
        .w(RAIL_W)
        .min_w(RAIL_W)
        .shrink_by(0.0)
        .items_center()
        .pt(3.0)
        .gap(RAIL_GAP)
        .child(mode_button)
        .child(clock_button)
        .child(sync_button)
        .child(division_button)
        .child(ping_pong_button);

    let knob_body = card_body(
        card_row(
            dial,
            [
                grid_cell([stacked_compact_knob(
                    state,
                    "echo-time",
                    TextKey::CommonTimeCaps.text(state.settings.locale),
                    ParamId::ECHO_TIME_MS,
                    green_accent,
                    compact_dial,
                    slot_w,
                )]),
                grid_cell([stacked_compact_knob(
                    state,
                    "echo-feedback",
                    "FB",
                    ParamId::ECHO_FEEDBACK,
                    green_accent,
                    compact_dial,
                    slot_w,
                )]),
                grid_cell([stacked_compact_knob(
                    state,
                    "echo-tone",
                    "TONE",
                    ParamId::ECHO_TONE,
                    green_accent,
                    compact_dial,
                    slot_w,
                )]),
                grid_cell([tap_pad]),
            ],
        ),
        card_row(
            dial,
            [
                grid_cell([stacked_compact_knob(
                    state,
                    "echo-saturation",
                    "SAT",
                    ParamId::ECHO_SATURATION,
                    green_accent,
                    compact_dial,
                    slot_w,
                )]),
                grid_cell([stacked_compact_knob(
                    state,
                    "echo-mod",
                    "MOD",
                    ParamId::ECHO_MODULATION,
                    green_accent,
                    compact_dial,
                    slot_w,
                )]),
                grid_cell([stacked_compact_knob(
                    state,
                    "echo-to-reverb",
                    "→VERB",
                    ParamId::ECHO_TO_REVERB_SEND,
                    violet_accent,
                    compact_dial,
                    slot_w,
                )]),
                grid_cell([stacked_compact_knob(
                    state,
                    "echo-return",
                    "RET",
                    ParamId::ECHO_RETURN,
                    green_accent,
                    compact_dial,
                    slot_w,
                )]),
            ],
        ),
    )
    .grow(1.0)
    .min_w(0.0);

    card_root([
        module_header(state, p, "TAPE ECHO", ModuleKind::Echo, p.green),
        row()
            .w_full()
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .gap(4.0)
            .items_start()
            .child(knob_body)
            .child(rail)
            .opacity(if enabled { 1.0 } else { BYPASSED_OPACITY }),
    ])
}

/// REVERB & FX RETURN: DECAY/TONE/DAMP/RET on the top row, PRE/HPF/FX LVL and SPRING/ROOM +
/// FX KILL on the lower row.
fn reverb_section(state: &State, p: &Palette, dial: f32) -> El {
    let enabled = state.params.get_bool(ParamId::REVERB_ENABLED);
    let spring = state.params.get_choice(ParamId::REVERB_TYPE) == 0;
    let return_kill = state.params.get_bool(ParamId::FX_RETURN_KILL);
    let compact_dial = dial.max(20.0);
    let slot_w = (compact_dial + 24.0).max(48.0);
    let violet_accent = p.violet;
    let amber_accent = p.amber;
    let green_accent = p.green;
    let type_button = tiny_button(
        p,
        "reverb-type",
        if spring { "SPRING" } else { "ROOM" },
        spring,
        p.violet,
        |state| state.toggle_reverb_type(),
    )
    .size(STACK_W, STACK_BUTTON_H)
    .px(0.0)
    .py(0.0)
    .center()
    .learn_press(state, ParamId::REVERB_TYPE)
    .dynamic_tooltip(
        TextKey::ShortcutActionReverbType.text(state.settings.locale),
        Some(
            TextKey::PanelsSwitchBetweenSpringAndRoomReverb
                .text(state.settings.locale)
                .to_owned(),
        ),
    )
    .key_mode_press(state, ActionId::CycleReverbType);

    let kill_button = tiny_button(
        p,
        "fx-return-kill",
        "FX KILL",
        return_kill,
        p.red,
        |state| state.toggle_param(ParamId::FX_RETURN_KILL),
    )
    .size(STACK_W, STACK_BUTTON_H)
    .px(0.0)
    .py(0.0)
    .center()
    .label(TextKey::PanelsKillBypassMasterWetFxReturn.text(state.settings.locale))
    .learn_press(state, ParamId::FX_RETURN_KILL)
    .dynamic_tooltip(
        TextKey::ShortcutActionFxKill.text(state.settings.locale),
        Some(
            TextKey::PanelsSilenceAllEffectReturns
                .text(state.settings.locale)
                .to_owned(),
        ),
    )
    .key_mode_press(state, ActionId::FxReturnKill);

    card_root([
        module_header(state, p, "REVERB", ModuleKind::Reverb, p.violet),
        card_body(
            card_row(
                dial,
                [
                    grid_cell([stacked_compact_knob(
                        state,
                        "reverb-size",
                        "DECAY",
                        ParamId::REVERB_DECAY,
                        violet_accent,
                        compact_dial,
                        slot_w,
                    )]),
                    grid_cell([stacked_compact_knob(
                        state,
                        "reverb-tone",
                        "TONE",
                        ParamId::REVERB_TONE,
                        violet_accent,
                        compact_dial,
                        slot_w,
                    )]),
                    grid_cell([stacked_compact_knob(
                        state,
                        "reverb-damp",
                        "DAMP",
                        ParamId::REVERB_DAMPING,
                        violet_accent,
                        compact_dial,
                        slot_w,
                    )]),
                    grid_cell([stacked_compact_knob(
                        state,
                        "reverb-return",
                        "RET",
                        ParamId::REVERB_RETURN,
                        violet_accent,
                        compact_dial,
                        slot_w,
                    )]),
                ],
            ),
            card_row(
                dial,
                [
                    grid_cell([stacked_compact_knob(
                        state,
                        "reverb-pre-delay",
                        "PRE",
                        ParamId::REVERB_PRE_DELAY_MS,
                        violet_accent,
                        compact_dial,
                        slot_w,
                    )]),
                    grid_cell([stacked_compact_knob(
                        state,
                        "fx-return-hpf",
                        "HPF",
                        ParamId::FX_RETURN_HPF_HZ,
                        amber_accent,
                        compact_dial,
                        slot_w,
                    )]),
                    grid_cell([stacked_compact_knob(
                        state,
                        "fx-return-level",
                        "FX LVL",
                        ParamId::FX_RETURN_LEVEL,
                        green_accent,
                        compact_dial,
                        slot_w,
                    )]),
                    grid_cell([col()
                        .w(STACK_W)
                        .min_w(STACK_W)
                        .h(STACK_H)
                        .min_h(STACK_H)
                        .items_center()
                        .justify_center()
                        .gap(STACK_GAP)
                        .child(type_button)
                        .child(kill_button)]),
                ],
            ),
        )
        .opacity(if enabled { 1.0 } else { BYPASSED_OPACITY }),
    ])
}

fn filter_routing_button(state: &State, p: &Palette, master: bool, width: f32) -> El {
    stack_button(
        p,
        "filter-routing",
        if master {
            "MASTER"
        } else {
            TextKey::PanelsMusicCaps.text(state.settings.locale)
        },
        master,
        p.amber,
        width,
        24.0,
        TYPE_META,
        |state| state.toggle_filter_routing(),
    )
    .learn_press(state, ParamId::DUB_FILTER_ROUTING)
    .dynamic_tooltip(
        TextKey::ShortcutActionFilterRouting.text(state.settings.locale),
        Some(
            TextKey::PanelsFilterTheMusicOnlyOrThe
                .text(state.settings.locale)
                .to_owned(),
        ),
    )
    .key_mode_press(state, ActionId::FilterRouting)
}

/// DUB FILTER: CUT/RES/DRIVE over RATE/DEPTH/MIX, with mode, routing and LFO buttons in a
/// side stack.
fn filter_card(state: &State, p: &Palette, dial: f32) -> El {
    let enabled = state.params.get_bool(ParamId::FILTER_ENABLED);
    let mode = state.params.get_choice(ParamId::FILTER_MODE).min(2);
    let master = state.params.get_choice(ParamId::DUB_FILTER_ROUTING) == 1;
    let sync = state.params.get_bool(ParamId::FILTER_LFO_SYNC);
    let waves = ParamId::FILTER_LFO_WAVE.spec().variants;
    let wave = state.params.get_choice(ParamId::FILTER_LFO_WAVE);
    let compact_dial = dial.max(20.0);
    let slot_w = (compact_dial + 24.0).max(46.0);
    let side_w = 80.0;
    let mode_w = (side_w - 4.0) / 3.0;
    let pair_w = (side_w - 2.0) * 0.5;

    let knob = |key: &'static str, caption: &'static str, id: ParamId, accent: Color| {
        grid_cell([stacked_compact_knob(
            state,
            key,
            caption,
            id,
            accent,
            compact_dial,
            slot_w,
        )])
    };
    let rate_id = ParamId::FILTER_LFO_RATE_HZ;
    let rate_knob = grid_cell([knob_with_format(
        state,
        "filter-lfo-rate",
        "RATE",
        rate_id,
        p.amber,
        compact_dial,
        KnobLayout::StackedCompact(slot_w, compact_dial),
        move |value| {
            if sync {
                lfo_division_label(rate_id.spec().normalize(value)).to_owned()
            } else {
                rate_id.spec().format(value)
            }
        },
    )]);

    let modes = row()
        .gap(2.0)
        .items_center()
        .children((0..3).map(|index| {
            stack_button(
                p,
                FILTER_MODE_KEYS[index],
                FILTER_MODE_LABELS[index],
                mode == index,
                p.amber,
                mode_w,
                24.0,
                TYPE_META,
                move |state| state.set_filter_mode(index),
            )
            .learn_arm(state, ParamId::FILTER_MODE)
            .tooltip(TooltipId::FxDubFilterMode)
        }))
        .learn_face(super::learn::selection(state, ParamId::FILTER_MODE))
        .key_mode_press(state, ActionId::CycleFilterMode);
    let sync_button = stack_button(
        p,
        "filter-lfo-sync",
        "SYNC",
        sync,
        p.amber,
        pair_w,
        24.0,
        TYPE_META,
        |state| state.toggle_param(ParamId::FILTER_LFO_SYNC),
    )
    .learn_press(state, ParamId::FILTER_LFO_SYNC)
    .tooltip(TooltipId::FxDubFilterLfoSync)
    .key_mode_press(state, ActionId::FilterLfoSync);
    let wave_button = stack_button(
        p,
        "filter-lfo-wave",
        waves[wave.min(waves.len() - 1)],
        false,
        p.amber,
        pair_w,
        24.0,
        TYPE_META,
        |state| state.cycle_filter_lfo_wave(),
    )
    .learn_press(state, ParamId::FILTER_LFO_WAVE)
    .tooltip(TooltipId::FxDubFilterLfoWave)
    .key_mode_press(state, ActionId::CycleFilterLfoWave);
    let side_stack = col()
        .w(side_w)
        .min_w(side_w)
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(modes)
        .child(filter_routing_button(state, p, master, side_w))
        .child(
            row()
                .items_center()
                .gap(2.0)
                .child(sync_button)
                .child(wave_button),
        );

    let grid = card_body(
        card_row(
            dial,
            [
                knob("filter-cutoff", "CUT", ParamId::FILTER_CUTOFF_HZ, p.amber),
                knob(
                    "filter-resonance",
                    "RES",
                    ParamId::FILTER_RESONANCE,
                    p.amber,
                ),
                knob("filter-drive", "DRIVE", ParamId::FILTER_DRIVE, p.red),
            ],
        ),
        card_row(
            dial,
            [
                rate_knob,
                knob(
                    "filter-lfo-depth",
                    "DEPTH",
                    ParamId::FILTER_LFO_DEPTH,
                    p.amber,
                ),
                knob("filter-mix", "MIX", ParamId::FILTER_MIX, p.green),
            ],
        ),
    );
    card_root([
        module_header(state, p, "DUB FILTER", ModuleKind::Filter, p.amber),
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .items_center()
            .gap(4.0)
            .child(col().grow(1.0).min_w(0.0).h_full().child(grid))
            .child(side_stack)
            .opacity(if enabled { 1.0 } else { BYPASSED_OPACITY }),
    ])
    .key("dub-filter-inserts")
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
    // Lift the tag and PUNCH button by half the caption/value block beneath the dial so every
    // row element shares the dial centerline while the row stays items_center.
    let under = ["SEND", "BP", "Q"]
        .into_iter()
        .zip([send_id, hz_id, q_id])
        .map(|(caption, id)| stacked_knob_under_height(caption, &id.spec().format(state.param(id))))
        .fold(0.0_f32, f32::max);
    row()
        .w_full()
        .px(8.0)
        .items_center()
        .child(
            col()
                .w(36.0)
                .items_start()
                .pb(under)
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
            col().w(56.0).items_end().pb(under).child(
                momentary_button(
                    p,
                    punch_key,
                    "PUNCH",
                    punch,
                    accent,
                    TYPE_BUTTON,
                    move |state, active| {
                        if let Some(control) = HeldControl::from_param(punch_id) {
                            state.hold_with_pointer(control, active);
                        }
                    },
                )
                .learn_press(state, punch_id)
                .tooltip_with_note(TooltipId::FxAuxPunch, tag)
                .key_mode_press(
                    state,
                    if punch_id == ParamId::ECHO_PUNCH {
                        ActionId::EchoPunchHold
                    } else {
                        ActionId::ReverbPunchHold
                    },
                ),
            ),
        )
}

/// AUX PUNCH: both send rows share one centred five-part row — inline ECHO/VERB micro-tag,
/// SEND/BP/Q on three equal central cells, and a PUNCH button flush right.
fn aux_section(state: &State, p: &Palette, dial: f32) -> El {
    let enabled = state.params.get_bool(ParamId::AUX_PUNCH_ENABLED);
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
        )
        .opacity(if enabled { 1.0 } else { BYPASSED_OPACITY }),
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

/// Three equal knob cells plus the column-four stack on one row, using the shared rack
/// `grid_cell` and stacked dial.
fn siren_knob_row(
    state: &State,
    knobs: [(&'static str, &'static str, ParamId); 3],
    accent: Color,
    dial: f32,
    column_four: El,
) -> El {
    let mut row = row().w_full().items_center();
    for (key, caption, id) in knobs {
        row = row.child(grid_cell([stacked_knob(
            state, key, caption, id, accent, dial,
        )]));
    }
    row.child(grid_cell([column_four]))
}

/// Row 1 column 4: a taller momentary FIRE above a slim LATCH toggle, filling the shared 50x44
/// stack slot so the siren action column locks level with TAPE ECHO and REVERB.
fn siren_trigger_stack(state: &State, p: &Palette) -> El {
    let latch = state.params.get_bool(ParamId::SIREN_LATCH);
    let on = state.params.get_bool(ParamId::SIREN_TRIGGER);
    col()
        .w(STACK_W)
        .min_w(STACK_W)
        .h(STACK_H)
        .min_h(STACK_H)
        .items_center()
        .justify_center()
        .gap(STACK_GAP)
        .child(
            momentary_button(
                p,
                "siren-fire",
                "FIRE",
                on,
                p.red,
                TYPE_BUTTON,
                |state, active| state.hold_with_pointer(HeldControl::Siren, active),
            )
            .w(STACK_W)
            .h(SIREN_FIRE_H)
            .min_h(SIREN_FIRE_H)
            .px(0.0)
            .py(0.0)
            .center()
            .learn_press(state, ParamId::SIREN_TRIGGER)
            .tooltip(TooltipId::FxDubSirenTrigger)
            .key_mode_press(state, ActionId::SirenHold),
        )
        .child(
            stack_button(
                p,
                "siren-latch",
                "LATCH",
                latch,
                p.red,
                STACK_W,
                SIREN_LATCH_H,
                8.5,
                |state| state.toggle_siren_latch(),
            )
            .learn_press(state, ParamId::SIREN_LATCH)
            .dynamic_tooltip(
                TextKey::ShortcutActionSirenLatch.text(state.settings.locale),
                Some(
                    TextKey::PanelsKeepTheSirenSoundingUntilYou
                        .text(state.settings.locale)
                        .to_owned(),
                ),
            )
            .key_mode_press(state, ActionId::SirenLatch),
        )
}

/// Row 2 column 4: paired `OSC` / `LFO` wave cyclers with tiny header labels inside the same
/// 44 pt box height as TAPE ECHO's 2x2 grid and REVERB's button stack.
fn siren_wave_stack(state: &State, p: &Palette) -> El {
    let waveform = state
        .params
        .get_choice(ParamId::SIREN_WAVEFORM)
        .min(SIREN_WAVE_LABELS.len() - 1);
    let shape = state
        .params
        .get_choice(ParamId::SIREN_LFO_SHAPE)
        .min(SIREN_LFO_LABELS.len() - 1);
    let header = row()
        .w(SIREN_WAVE_W)
        .items_center()
        .gap(2.0)
        .child(
            col()
                .w(SIREN_WAVE_BUTTON_W)
                .min_w(SIREN_WAVE_BUTTON_W)
                .items_center()
                .child(label("OSC", 7.5, 750.0, p.dim)),
        )
        .child(
            col()
                .w(SIREN_WAVE_BUTTON_W)
                .min_w(SIREN_WAVE_BUTTON_W)
                .items_center()
                .child(label("LFO", 7.5, 750.0, p.dim)),
        );
    col()
        .w(SIREN_WAVE_W)
        .min_w(SIREN_WAVE_W)
        .h(STACK_H)
        .min_h(STACK_H)
        .items_center()
        .justify_center()
        .gap(2.0)
        .child(header)
        .child(
            row()
                .items_center()
                .gap(2.0)
                .child(
                    stack_button(
                        p,
                        "siren-waveform",
                        SIREN_WAVE_LABELS[waveform],
                        waveform != 0,
                        p.red,
                        SIREN_WAVE_BUTTON_W,
                        STACK_BUTTON_H,
                        8.0,
                        |state| state.cycle_siren_waveform(),
                    )
                    .learn_press(state, ParamId::SIREN_WAVEFORM)
                    .tooltip(TooltipId::FxDubSirenMode)
                    .key_mode_press(state, ActionId::CycleSirenOscWave),
                )
                .child(
                    stack_button(
                        p,
                        "siren-lfo-shape",
                        SIREN_LFO_LABELS[shape],
                        shape != 0,
                        p.red,
                        SIREN_WAVE_BUTTON_W,
                        STACK_BUTTON_H,
                        8.0,
                        |state| state.cycle_siren_lfo_shape(),
                    )
                    .learn_press(state, ParamId::SIREN_LFO_SHAPE)
                    .tooltip_with_note(
                        TooltipId::FxDubSirenMode,
                        TextKey::PanelsShapeOfTheWobble.text(state.settings.locale),
                    )
                    .key_mode_press(state, ActionId::CycleSirenLfoWave),
                ),
        )
}

/// DUB SIREN: two `card_row` rows of three knobs plus a column-four stack (FIRE/LATCH above,
/// OSC/LFO wave cyclers below), and a full-height level well on the far right.
fn siren_section(state: &State, p: &Palette, dial: f32) -> El {
    let enabled = state.params.get_bool(ParamId::SIREN_ENABLED);
    let knob_accent = p.red;
    let meter = super::mic::rack_meter(p, &state.live_siren, "siren-level-meter");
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
                        [siren_knob_row(
                            state,
                            SIREN_TOP_KNOBS,
                            knob_accent,
                            dial,
                            siren_trigger_stack(state, p),
                        )],
                    ))
                    .child(card_row(
                        dial,
                        [siren_knob_row(
                            state,
                            SIREN_BOTTOM_KNOBS,
                            knob_accent,
                            dial,
                            siren_wave_stack(state, p),
                        )],
                    )),
            )
            .child(meter)
            .opacity(if enabled { 1.0 } else { BYPASSED_OPACITY }),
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

/// Narrowest rack column that still holds a full card, and the gap between columns. Five columns
/// at the smallest window are just over this.
const RACK_GRID: SlotGrid = SlotGrid {
    columns: 4,
    gap: 4.0,
    min_unit_width: 258.0,
};

/// The Mic takes a rack column only where six columns still fit; otherwise it needs a full row,
/// which is the Mic strip. `None` when the Mic panel is closed.
pub(crate) fn mic_slot_class(state: &State, window_width: f32) -> Option<SlotClass> {
    if !state.mic_visible {
        return None;
    }
    // `SlotGrid` caps its own column count at four, so the six rack columns are measured here.
    // Outer margins and rack padding take 32 pt; each divider takes 1 pt plus two gaps.
    let columns = UnitSlotId::ALL.len() as f32;
    let dividers = (columns - 1.0) * (1.0 + 2.0 * RACK_GRID.gap);
    let column = (window_width - 32.0 - dividers) / columns;
    Some(if state.fx_visible && column >= RACK_GRID.min_unit_width {
        SlotClass::Unit
    } else {
        SlotClass::FullRow
    })
}

/// One row of equal rack columns in the saved unit-slot order. By default: tape echo, reverb, dub
/// filter, aux punch and dub siren, plus the Mic when `mic_card` is set.
pub(crate) fn effects_rack_horizontal(
    state: &State,
    extra_width: f32,
    extra_height: f32,
    mic_card: bool,
) -> El {
    let p = &state.active_palette;
    // Keep two rows within the added height and leave room for the Aux and Siren side controls
    // when the window is tall but narrow. Wider cards can accommodate larger dials up to a cap.
    let dial = (CARD_KNOB + (extra_height * 0.30).min(12.0 + extra_width * 0.04)).min(72.0);
    let units: Vec<UnitSlotId> = state
        .settings
        .layout_config
        .sanitized()
        .unit_slots
        .into_iter()
        .filter(|unit| mic_card || *unit != UnitSlotId::Mic)
        .collect();
    let classes = vec![SlotClass::Unit; units.len()];
    let mut columns = Vec::with_capacity(units.len() * 2);
    for index in slot_rows(&classes, units.len()).into_iter().flatten() {
        if !columns.is_empty() {
            columns.push(rack_rule(p).key(format!("rack-rule-{:?}", units[index])));
        }
        let card = match units[index] {
            UnitSlotId::TapeEcho => echo_section(state, p, dial),
            UnitSlotId::Reverb => reverb_section(state, p, dial),
            UnitSlotId::DubFilter => filter_card(state, p, dial),
            UnitSlotId::AuxPunch => aux_section(state, p, dial),
            UnitSlotId::DubSiren => siren_section(state, p, dial),
            UnitSlotId::Mic => super::mic::mic_card(state),
        };
        columns.push(rack_column([card]).key(format!("rack-unit-{:?}", units[index])));
    }
    let panel = panel_col(p)
        .w_full()
        .h(RACK_H + extra_height)
        .min_h(RACK_H)
        .px(6.0)
        .py(3.0)
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(RACK_GRID.gap)
                .children(columns),
        );
    super::probe(panel, "rack")
}
