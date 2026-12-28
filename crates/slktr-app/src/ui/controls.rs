//! Reusable rack controls. These are intentionally local to SLKTR rather than generic
//! toolkit widgets: the fader and knob gestures are part of the instrument's feel.
//!
//! Every control is matte hardware: sharp housings, a single silkscreen hairline and a
//! backlit LED only when the control is active.

use super::icons::{MENU_DOWN, MODIFIED_MARKER, POWER_OFF, POWER_ON};
pub(super) use super::icons::{MINUS as MINUS_ICON, PLUS as PLUS_ICON};
use super::learn::LearnControl;
use super::theme::{
    CONTROL_H, DROPDOWN_MAX_ROWS, DROPDOWN_PAD, DROPDOWN_ROW_H, HARDWARE_RADIUS, ICON_LG, ICON_MD,
    ICON_SM, ICON_XS, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_KNOB, TYPE_VALUE,
};
use super::tooltip::TooltipExt;
use crate::State;
use crate::autodj::CrossfadeDirection;
use crate::midi::mapping::MidiAction;
use crate::params::{
    GAIN_UNITY_FADER, IsolatorMode, ParamId, ParamStore, band_fader_from_db, band_fader_to_db,
    band_knob_from_db, band_knob_to_db, channel_fader_from_db, channel_fader_to_db, format_gain_db,
};
use crate::preset::{ModuleKind, Theme};
use crate::{DropdownAction, DropdownId, PhonesMenuChoice, SOUND_PRESET_LABELS, SoundPresetChoice};
use rune::{
    Color, Cursor, Drag, El, Live, LiveText, Phase, ScrollSpec, TextStyle, WheelEvent, col, el,
    icon, row, text,
};
use slktr_core::audio::dvs::DvsMode;
use slktr_core::tooltips::{Locale, TooltipId, tooltip_for};
pub(crate) use slktr_ui::button::ChevronDirection;
use slktr_ui::button::{button_face, chevron};
pub(super) use slktr_ui::button::{
    deck_button_colors, down_chevron, labeled_icon_button, labeled_icon_button_trailing,
};
use slktr_ui::crossfader::{
    CROSSFADER_BUTTON_SIZE, CROSSFADER_GAP, CROSSFADER_SLIDER_H, CROSSFADER_TOTAL_W,
    CROSSFADER_WIDGET_H, crossfader_thumb_rect, crossfader_track_children, crossfader_travel,
};
pub(crate) use slktr_ui::fader::BAND_FADER_TRAVEL;
use slktr_ui::fader::{
    BAND_FADER_MIN_H, BAND_FILL_FLOOR, fader_thumb_rect, vertical_fader_fill, vertical_fader_slot,
    vertical_fader_thumb, vertical_fader_unity_marks,
};
pub(super) use slktr_ui::knob::KnobLayout;
use slktr_ui::knob::{KnobArc, KnobSpec, knob_dial, stacked_compact_stack};
pub(crate) use slktr_ui::meter::{
    segmented_horizontal, segmented_horizontal_flex, segmented_vertical,
};
pub(super) use slktr_ui::popover::{
    POPOVER_DROPDOWN_H, palette_swatches, popover_divider, popover_section_header,
};
#[cfg(test)]
use slktr_ui::wheel::WHEEL_FINE;
use slktr_ui::wheel::WHEEL_STEP;
pub(super) use slktr_ui::wheel::{wheel_moved, wheel_notches};

pub(crate) fn dense_chip<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    slktr_ui::button::dense_chip(p, key, caption, active, accent, on_press)
}

pub(crate) fn tiny_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    slktr_ui::button::tiny_button(p, key, caption, active, accent, on_press)
}

/// Uppercase module header silkscreen: smaller caps with a touch of positive tracking so the
/// reduced headings stay crisp and readable.
pub(crate) fn module_header_label(title: &str, size: f32, weight: f32, color: Color) -> El {
    text(title.to_owned())
        .font(TextStyle::new(size, weight).tracking(0.4))
        .color(color)
}

pub(super) fn deck_state_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    disabled: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    slktr_ui::button::deck_state_button(p, key, caption, active, disabled, accent, on_press)
}

pub(crate) fn tiny_button_tx<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State, &mut rune::Tx) + 'static,
{
    slktr_ui::button::tiny_button_tx(p, key, caption, active, accent, on_press)
}

pub(crate) fn momentary_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    active: bool,
    accent: Color,
    font_size: f32,
    on_change: F,
) -> El
where
    F: Fn(&mut State, bool) + 'static,
{
    slktr_ui::button::momentary_button(p, key, caption, active, accent, font_size, on_change)
}

pub(crate) fn icon_momentary_button<F>(
    p: &Palette,
    key: impl Into<String>,
    label: &'static str,
    glyph: &'static rune::Icon,
    active: bool,
    accent: Color,
    on_change: F,
) -> El
where
    F: Fn(&mut State, bool) + 'static,
{
    slktr_ui::button::icon_momentary_button(p, key, label, glyph, active, accent, on_change)
}

pub(super) fn popover_segmented_button<F>(
    p: &Palette,
    key: impl Into<String>,
    caption: &str,
    active: bool,
    accent: Color,
    on_press: F,
) -> El
where
    F: Fn(&mut State) + 'static,
{
    slktr_ui::popover::popover_segmented_button(p, key, caption, active, accent, on_press)
}

/// Recessed chip surface derived from the active skin's module panel so preset pills and
/// inactive favorite squares stay darker than the card while keeping the skin's exact hue.
pub(crate) const fn module_chip_fill(p: &Palette) -> Color {
    Color {
        r: p.panel.r * 0.62,
        g: p.panel.g * 0.62,
        b: p.panel.b * 0.62,
        a: 1.0,
    }
}

/// Compact `20 pt` FX preset pill: the active preset name on the left and, on wide windows
/// (`>= 1480 pt`), a solid downward triangle on the right. Narrow windows show text only so the
/// preset name keeps the full pill width. Left-click opens the preset popover, right-click steps
/// forward (`Shift` steps back), and the mouse wheel steps through presets while the pointer
/// rests on the pill.
pub(crate) fn fx_preset_step_pill(
    state: &State,
    p: &Palette,
    module: ModuleKind,
    accent: Color,
) -> El {
    let id = DropdownId::ModulePreset(module);
    let open = state.dropdown_is_open(id);
    let full_value = dropdown_value(state, id);
    let accessible_label = format!("{}: {full_value}", dropdown_name(id));
    let (value, tweaked) = match full_value.strip_suffix(" *") {
        Some(value) => (value.to_owned(), true),
        None => (full_value.clone(), false),
    };
    let wide = state.window_size()[0] >= 1480.0;
    let text_color = if open { accent } else { p.muted };
    let mut pill = row()
        .key(format!("dropdown-trigger-{}", id.index()))
        .role("button")
        .label(accessible_label)
        .focusable(true)
        .h(20.0)
        .min_h(20.0)
        .px(6.0)
        .gap(if tweaked || wide { 4.0 } else { 0.0 })
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(if open {
            accent.alpha(0.18)
        } else {
            module_chip_fill(p)
        })
        .border(1.0, if open { accent } else { Color::TRANSPARENT })
        .hover_fill(accent.alpha(0.16))
        .hover_border(accent)
        .hover_group()
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            state.toggle_dropdown(id);
        })
        .on_secondary_press(
            move |state: &mut State, _: rune::PointerPress, _: &mut rune::Tx| {
                state.cycle_module_preset(module, !state.shift_held);
            },
        )
        .on_wheel(move |state: &mut State, event: WheelEvent, tx| {
            if event.touch {
                return false;
            }
            state.tooltip.dismiss();
            let notches = if event.momentum || state.wheel_edits_blocked() {
                0.0
            } else {
                wheel_notches(&event)
            };
            if notches == 0.0 {
                tx.live_only();
            } else {
                // Wheel up is positive, so a downward scroll moves to the next preset.
                state.cycle_module_preset(module, notches < 0.0);
            }
            true
        })
        .on_layout(move |state: &mut State, rect: [f32; 4]| {
            state.set_dropdown_anchor(id, rect);
        })
        .tooltip_with_note(TooltipId::FxPresetStepPill, full_value)
        .child(
            super::theme::label(&value, TYPE_BUTTON_SMALL, 700.0, text_color)
                .key(format!("fx-preset-pill-label-{}", module.key()))
                .group_color(accent)
                .truncate()
                .shrink_by(1.0)
                .min_w(0.0),
        );
    if tweaked {
        pill = pill.child(
            icon(&MODIFIED_MARKER, ICON_XS)
                .color(accent)
                .group_color(accent)
                .shrink_by(0.0),
        );
    }
    if wide {
        pill = pill.child(
            icon(&MENU_DOWN, ICON_SM)
                .key(format!("fx-preset-pill-glyph-{}", module.key()))
                .color(text_color)
                .group_color(accent)
                .shrink_by(0.0),
        );
    }
    pill
}

/// Square enable switch used beside rack and master insert titles.
pub(super) fn power_button(
    p: &Palette,
    key: impl Into<String>,
    title: &str,
    id: ParamId,
    enabled: bool,
    accent: Color,
) -> El {
    param_tooltip(button_face(p, key, title, enabled, accent), id)
        .role("switch")
        .checked(enabled)
        .size(18.0, 18.0)
        .min_w(18.0)
        .center()
        .on_press(move |state: &mut State| state.toggle_param(id))
        .child(
            icon(if enabled { &POWER_ON } else { &POWER_OFF }, ICON_MD).color(if enabled {
                p.bg
            } else {
                p.muted
            }),
        )
}

/// A tooltip that names the current choice and explains it with `id`'s localized text.
fn named_tooltip(element: El, state: &State, title: String, id: TooltipId) -> El {
    let detail = tooltip_for(id, state.settings.locale).detail;
    element.dynamic_tooltip(title, Some(detail.to_owned()))
}

/// The tooltip for a control bound to `id`. Every knob, band fader and power switch goes
/// through here, so callers of those helpers must not attach a second tooltip.
fn param_tooltip(element: El, id: ParamId) -> El {
    use TooltipId as Tip;
    if ParamId::DECK_GAINS.contains(&id) {
        return element.tooltip(Tip::DeckTrimGain);
    }
    if ParamId::DECK_FADERS.contains(&id) {
        return element.tooltip(Tip::MixerChannelFader);
    }
    if ParamId::SAMPLE_GAIN.contains(&id) {
        return element.tooltip(Tip::SamplerGain);
    }
    let tip = match id {
        ParamId::MASTER_GAIN => Tip::MixerMasterGain,
        ParamId::PHONES_LEVEL => Tip::MixerPhonesGain,
        ParamId::CUE_MIX => Tip::MixerCueMix,
        ParamId::MIC_ENABLED => Tip::MixerMicMute,
        ParamId::MIC_GAIN_DB => Tip::MixerMicGain,
        ParamId::MIC_HPF_HZ => return element.tooltip_with_note(Tip::MixerMicTone, "Low cut"),
        ParamId::MIC_EQ_LOW_DB => return element.tooltip_with_note(Tip::MixerMicTone, "Low tone"),
        ParamId::MIC_EQ_HIGH_DB => {
            return element.tooltip_with_note(Tip::MixerMicTone, "High tone");
        }
        ParamId::MIC_ECHO_SEND => return element.tooltip_with_note(Tip::MixerMicFxSend, "Echo"),
        ParamId::MIC_REVERB_SEND => {
            return element.tooltip_with_note(Tip::MixerMicFxSend, "Reverb");
        }
        ParamId::ECHO_ENABLED => Tip::FxTapeEchoToggle,
        ParamId::ECHO_TIME_MS => Tip::FxTapeEchoTime,
        ParamId::ECHO_FEEDBACK => Tip::FxTapeEchoFeedback,
        ParamId::ECHO_RETURN => Tip::FxTapeEchoMix,
        ParamId::ECHO_SEND_BANDPASS_HZ | ParamId::ECHO_SEND_BANDPASS_Q => Tip::FxTapeEchoFilter,
        ParamId::REVERB_ENABLED => Tip::FxReverbToggle,
        ParamId::REVERB_DECAY => Tip::FxReverbDecay,
        ParamId::REVERB_DAMPING => Tip::FxReverbDamp,
        ParamId::REVERB_RETURN => Tip::FxReverbMix,
        ParamId::FILTER_ENABLED => Tip::FxDubFilterToggle,
        ParamId::FILTER_CUTOFF_HZ => Tip::FxDubFilterFreq,
        ParamId::FILTER_RESONANCE => Tip::FxDubFilterRes,
        ParamId::AUX_PUNCH_ENABLED => Tip::FxAuxPunch,
        ParamId::SIREN_PITCH_HZ => Tip::FxDubSirenFreq,
        ParamId::SIREN_RATE_HZ => Tip::FxDubSirenRate,
        ParamId::SIREN_DEPTH => Tip::FxDubSirenDepth,
        _ => return element.dynamic_tooltip(id.name(), None),
    };
    element.tooltip(tip)
}

/// Tooltip for a knob or fader that can show a band gain. Sound System keeps the four dedicated
/// band tooltips; Club and Standard name the band with the current mode's own label so a
/// control never names the wrong band.
fn param_tooltip_in(element: El, state: &State, id: ParamId) -> El {
    use TooltipId as Tip;
    if let Some((_, band)) = id.band_gain_slot() {
        const BANDS: [TooltipId; 4] = [
            TooltipId::MixerIsoLow,
            TooltipId::MixerIsoMidLow,
            TooltipId::MixerIsoMid,
            TooltipId::MixerIsoHigh,
        ];
        let mode = state.params.isolator_mode();
        if mode == IsolatorMode::SoundSystem {
            return element.tooltip(BANDS[band.min(3)]);
        }
        let note = match state.settings.locale {
            Locale::En => format!("Band: {}", mode.band_label(band)),
            Locale::Es => format!("Banda: {}", mode.band_label(band)),
        };
        return element.tooltip_with_note(Tip::MixerIsoBand, note);
    }
    param_tooltip(element, id)
}

/// Whether a knob steps around a 0 dB detent at 12 o'clock (band gains and deck trim).
fn is_centred_knob(id: ParamId) -> bool {
    id.band_gain_slot().is_some() || ParamId::DECK_GAINS.contains(&id)
}

/// Keeps a step that crosses 12 o'clock on a centred knob at exactly 0 dB.
fn stop_at_unity(position: f32, next: f32) -> f32 {
    if (position < 0.5 && next > 0.5) || (position > 0.5 && next < 0.5) {
        0.5
    } else {
        next
    }
}

/// Where a knob bound to `id` sits on its 0..1 travel. Band gains use the 12 o'clock isolator
/// curve, capped by the current mode and showing the gain that really plays. Channel faders use
/// the channel-fader curve. Every other parameter keeps its own spec curve.
fn knob_position(state: &State, id: ParamId) -> f32 {
    if let Some((deck, band)) = id.band_gain_slot() {
        let mode = state.params.isolator_mode();
        return band_knob_from_db(state.params.effective_band_db(deck, band), mode.cap_db());
    }
    if ParamId::DECK_FADERS.contains(&id) {
        return channel_fader_from_db(state.param(id));
    }
    id.spec().normalize(state.param(id))
}

/// The value to store for a knob bound to `id` at `position`. Inverse of [`knob_position`].
fn knob_value_at(state: &State, id: ParamId, position: f32) -> f32 {
    let position = position.clamp(0.0, 1.0);
    if id.band_gain_slot().is_some() {
        let cap = state.params.isolator_mode().cap_db();
        return band_knob_to_db(position, cap);
    }
    if ParamId::DECK_FADERS.contains(&id) {
        return channel_fader_to_db(position);
    }
    id.spec().denormalize(position)
}

/// The value a knob reads out: the capped gain a band really plays at, or the stored value.
fn knob_shown_value(state: &State, id: ParamId) -> f32 {
    if let Some((deck, band)) = id.band_gain_slot() {
        state.params.effective_band_db(deck, band)
    } else {
        state.param(id)
    }
}

/// Mouse-wheel editing for knobs and faders.
pub(super) trait WheelControl: Sized {
    /// Calls `edit` with the notches turned; it returns whether anything changed. The control
    /// takes every wheel over it, so a scrolling panel around it stays still even when the edit
    /// is blocked or the value is at its limit.
    fn wheel_edit(self, edit: impl Fn(&mut State, f32) -> bool + 'static) -> El;

    /// Steps a 0..1 control position, read fresh for each event.
    fn wheel_position(
        self,
        read: impl Fn(&State) -> f32 + 'static,
        write: impl Fn(&mut State, f32) + 'static,
    ) -> El {
        self.wheel_edit(move |state, notches| {
            let position = read(state);
            let next = wheel_moved(position, notches * WHEEL_STEP, 0.0, 1.0);
            let changed = next != position;
            if changed {
                write(state, next);
            }
            changed
        })
    }

    /// Steps a parameter along its own curve. `MIC_HPF_HZ` steps straight from `OFF` (`0 Hz`)
    /// to `20 Hz` on scroll up and snaps back to `OFF` below `20 Hz` on scroll down.
    fn wheel_param(self, id: ParamId) -> El {
        if id == ParamId::MIC_HPF_HZ {
            return self.wheel_edit(move |state, notches| {
                const MIN_ACTIVE_HZ: f32 = 20.0;
                let spec = id.spec();
                let current = state.param(id);
                let next = if current < MIN_ACTIVE_HZ {
                    if notches > 0.0 { MIN_ACTIVE_HZ } else { 0.0 }
                } else {
                    let position = spec.normalize(current);
                    let stepped = wheel_moved(position, notches * WHEEL_STEP, 0.0, 1.0);
                    let hz = spec.denormalize(stepped);
                    if notches < 0.0 && hz < MIN_ACTIVE_HZ {
                        0.0
                    } else {
                        hz.clamp(MIN_ACTIVE_HZ, spec.max)
                    }
                };
                let changed = (next - current).abs() > 1.0e-5;
                if changed {
                    state.set_param(id, next);
                }
                changed
            });
        }
        let centred = is_centred_knob(id);
        self.wheel_edit(move |state, notches| {
            let position = knob_position(state, id);
            let next = wheel_moved(position, notches * WHEEL_STEP, 0.0, 1.0);
            let next = if centred {
                stop_at_unity(position, next)
            } else {
                next
            };
            let changed = next != position;
            if changed {
                state.set_param(id, knob_value_at(state, id, next));
            }
            changed
        })
    }
}

impl WheelControl for El {
    fn wheel_edit(self, edit: impl Fn(&mut State, f32) -> bool + 'static) -> El {
        self.on_wheel(move |state: &mut State, event: WheelEvent, tx| {
            if event.touch {
                return false;
            }
            // Returning `true` stops the chain before the tooltip's own wheel handler.
            state.tooltip.dismiss();
            // Coasting after the fingers lift must not keep turning a control.
            let notches = if event.momentum || state.wheel_edits_blocked() {
                0.0
            } else {
                wheel_notches(&event)
            };
            if notches == 0.0 || !edit(state, notches) {
                tx.live_only();
            }
            true
        })
    }
}

pub(super) fn knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
    layout: KnobLayout,
) -> El {
    knob_with_format(
        state,
        key,
        caption,
        id,
        accent,
        size,
        layout,
        move |value| id.spec().format(value),
    )
}

/// Returns `(KnobArc, center_detent)` for a parameter dial.
///
/// Centered controls (trim gain, band isolators, cue mix, bipolar LP/HP filters, tone, mic EQ,
/// pitch) use a bipolar arc with a 12 o'clock center detent. Channel faders and all other
/// continuous dials use a unipolar arc starting from 7:30 so live values read at a glance on the
/// colored ring.
pub(crate) fn knob_arc_for_param(id: ParamId) -> (KnobArc, bool) {
    if ParamId::DECK_GAINS.contains(&id)
        || id.band_gain_slot().is_some()
        || matches!(
            id,
            ParamId::CUE_MIX
                | ParamId::COLOR_FILTER_SWEEP
                | ParamId::ECHO_TONE
                | ParamId::REVERB_TONE
                | ParamId::MIC_EQ_LOW_DB
                | ParamId::MIC_EQ_HIGH_DB
                | ParamId::CROSSFADER
        )
    {
        (KnobArc::Bipolar, true)
    } else {
        (KnobArc::Unipolar, false)
    }
}

/// Attaches drag, wheel, double-press reset, MIDI Learn highlight and tooltip to a param knob.
fn bind_param_knob(
    control: El,
    state: &State,
    key: impl Into<String>,
    caption: impl Into<String>,
    id: ParamId,
) -> El {
    let spec = id.spec();
    let control = control
        .learn_area(super::learn::selection(state, id))
        .key(key)
        .role("slider")
        .label(caption)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = knob_position(state, id);
            }
            let next = (drag.data - drag.dy / 150.0).clamp(0.0, 1.0);
            let mut denorm = knob_value_at(state, id, next);
            if id == ParamId::MIC_HPF_HZ && denorm < 20.0 {
                denorm = 0.0;
            }
            state.set_param(id, denorm);
        })
        .wheel_param(id)
        .on_double_press(move |state: &mut State| {
            state.set_param(id, spec.default);
        });
    param_tooltip_in(control, state, id)
}

/// A knob whose readout is formatted by the caller instead of the parameter's own unit. The
/// formatter runs once while the view is built, so it can read live state (such as a pad's
/// sample length) without storing a closure in the element tree.
#[allow(clippy::too_many_arguments)]
pub(super) fn knob_with_format<F>(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
    layout: KnobLayout,
    format: F,
) -> El
where
    F: Fn(f32) -> String + 'static,
{
    let p = super::theme::palette(state.settings.theme);
    let value = knob_shown_value(state, id);
    let fraction = knob_position(state, id);
    let (arc, center_detent) = knob_arc_for_param(id);
    let dial = knob_dial::<State>(
        p,
        KnobSpec {
            arc,
            center_detent,
            ..KnobSpec::new(fraction, accent, size)
        },
    );

    let caption_el = super::theme::label(caption, TYPE_KNOB, 700.0, p.muted);
    let value_size = if matches!(layout, KnobLayout::SideLabel { .. }) {
        9.0
    } else {
        TYPE_VALUE
    };
    let value_color = if value_size < TYPE_VALUE {
        p.muted
    } else {
        p.dim
    };
    let value_text = format(value);
    let value_el = super::theme::mono(value_text.clone(), value_size, 600.0, value_color);
    let control = match layout {
        KnobLayout::Stacked(width) => col().w(width).items_center().gap(2.0).child(dial).child(
            col()
                .items_center()
                .gap(0.0)
                .child(caption_el.truncate().max_w(width))
                .child(value_el),
        ),
        KnobLayout::StackedCompact(width, slot_height) => {
            let dial = if slot_height > size {
                el().w_full().h(slot_height).center().child(dial)
            } else {
                dial
            };
            stacked_compact_stack::<State>(p, dial, caption, value_text, width)
        }
        KnobLayout::SideLabel {
            dial_slot,
            dial_on_right,
        } => {
            let labels = col().grow(1.0).min_w(0.0).child(caption_el).child(value_el);
            let dial = el()
                .size(dial_slot, size)
                .shrink_by(0.0)
                .center()
                .child(dial);
            let content = if dial_on_right {
                [labels.items_end(), dial]
            } else {
                [dial, labels.items_start()]
            };
            row().w_full().items_center().gap(3.0).children(content)
        }
    };
    bind_param_knob(control, state, key, caption, id)
}

/// Compact knob without a caption, for the deck knob named by its GAIN | VOL switch.
pub(super) fn bare_knob(
    state: &State,
    key: impl Into<String>,
    accessible_label: &str,
    id: ParamId,
    accent: Color,
    size: f32,
    width: f32,
) -> El {
    let p = super::theme::palette(state.settings.theme);
    let (arc, center_detent) = knob_arc_for_param(id);
    let dial = knob_dial::<State>(
        p,
        KnobSpec {
            arc,
            center_detent,
            ..KnobSpec::new(knob_position(state, id), accent, size)
        },
    );
    let value = id.spec().format(knob_shown_value(state, id));
    let control = col()
        .w(width)
        .shrink_by(0.0)
        .items_center()
        .child(dial)
        .child(super::theme::mono(value, 8.5, 600.0, p.muted));
    bind_param_knob(control, state, key, accessible_label, id)
}

pub(super) fn compact_knob_width(size: f32) -> f32 {
    (size + 26.0).max(58.0)
}

/// A tighter knob for dense rack rows. Still draggable and double-click resettable.
pub(crate) fn compact_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
) -> El {
    knob(
        state,
        key,
        caption,
        id,
        accent,
        size,
        KnobLayout::Stacked(compact_knob_width(size)),
    )
}

/// A compact knob with its caption and value under the dial, for crowded aux rows.
pub(crate) fn stacked_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    size: f32,
) -> El {
    knob(
        state,
        key,
        caption,
        id,
        accent,
        size,
        KnobLayout::Stacked((size + 26.0).max(54.0)),
    )
}

/// A compact stacked knob with tighter caption and 9 pt readout rhythm for dense toolbars.
#[allow(clippy::too_many_arguments)]
pub(super) fn stacked_compact_knob(
    state: &State,
    key: impl Into<String>,
    caption: &'static str,
    id: ParamId,
    accent: Color,
    dial_size: f32,
    slot_width: f32,
) -> El {
    knob(
        state,
        key,
        caption,
        id,
        accent,
        dial_size,
        KnobLayout::StackedCompact(slot_width, dial_size),
    )
}

/// A compact stacked knob for controls not backed by a `ParamId` (such as the deck zoom dial),
/// using the shared compact stack with caller-owned drag and reset handlers. The caller adds the
/// wheel with [`WheelControl::wheel_position`].
#[allow(clippy::too_many_arguments)]
pub(super) fn custom_stacked_compact_knob(
    p: &Palette,
    key: impl Into<String>,
    caption: &'static str,
    value_text: impl Into<String>,
    fraction: f32,
    accent: Color,
    dial_size: f32,
    slot_width: f32,
    on_drag: impl Fn(&mut State, f32) + 'static,
    on_reset: impl Fn(&mut State) + 'static,
) -> El {
    let fraction = fraction.clamp(0.0, 1.0);
    let dial = knob_dial::<State>(
        p,
        KnobSpec {
            arc: KnobArc::Unipolar,
            center_detent: false,
            ..KnobSpec::new(fraction, accent, dial_size)
        },
    );
    col()
        .w(slot_width)
        .shrink_by(0.0)
        .items_center()
        .gap(1.0)
        .child(dial)
        .child(
            col()
                .items_center()
                .gap(0.0)
                .child(
                    super::theme::label(caption, 7.5, 700.0, p.muted)
                        .truncate()
                        .max_w(slot_width),
                )
                .child(super::theme::mono(value_text.into(), 8.0, 600.0, p.dim)),
        )
        .key(key)
        .role("slider")
        .label(caption)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                drag.data = fraction;
            }
            let next = (drag.data - drag.dy / 150.0).clamp(0.0, 1.0);
            on_drag(state, next);
        })
        .on_double_press(move |state: &mut State| on_reset(state))
}

pub(crate) fn band_fader(state: &State, deck: usize, index: usize) -> El {
    let p = super::theme::palette(state.settings.theme);
    let live = state.live_controls();
    live.publish_band(&state.params, deck, index);
    let id = ParamId::BAND_GAINS[deck][index];
    let mode = state.params.isolator_mode();
    let learning = state.learn.is_selected(id);
    let accent = if learning {
        p.learn
    } else {
        p.band_colors[index]
    };
    let track = vertical_fader_slot(p);
    let fill = vertical_fader_fill(accent, &live.band_fill[deck][index]);
    let thumb = vertical_fader_thumb(p, accent, &live.band_thumb[deck][index]);
    let [unity_mark, unity_label] = vertical_fader_unity_marks(p, GAIN_UNITY_FADER);

    let meter = segmented_vertical(p, &state.live_band_segments[deck][index], 6.0, 48.0).h_full();

    let fader = el()
        .key(format!("fader-{deck}-{index}"))
        .role("slider")
        .label(format!(
            "Deck {} {} gain",
            if deck == 0 { "A" } else { "B" },
            mode.band_label(index)
        ))
        .focusable(true)
        .w(64.0)
        .grow(1.0)
        .min_h(BAND_FADER_MIN_H)
        .cursor(Cursor::Pointer)
        .on_layout_tx(
            move |state: &mut State, rect: [f32; 4], tx: &mut rune::Tx| {
                state
                    .live_controls()
                    .set_band_height(&state.params, deck, index, rect[3]);
                tx.live_only();
            },
        )
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.phase == Phase::Down {
                let mode = state.params.isolator_mode();
                drag.data =
                    band_fader_from_db(state.params.effective_band_db(deck, index), mode.cap_db());
            }
            let travel = if drag.h > 1.0 {
                drag.h
            } else {
                BAND_FADER_TRAVEL
            };
            let next_position = (drag.data - drag.dy / travel).clamp(0.0, 1.0);
            let cap = state.params.isolator_mode().cap_db();
            state.set_param(id, band_fader_to_db(next_position, cap));
        })
        .wheel_position(
            move |state| {
                let mode = state.params.isolator_mode();
                band_fader_from_db(state.params.effective_band_db(deck, index), mode.cap_db())
            },
            move |state, position| {
                let cap = state.params.isolator_mode().cap_db();
                state.set_param(id, band_fader_to_db(position, cap));
            },
        )
        .on_double_press(move |state: &mut State| {
            state.set_param(id, 0.0);
        })
        .child(track)
        .child(fill)
        .child(thumb)
        .child(unity_mark)
        .child(unity_label)
        .child(meter.absolute(54.0, 0.0));
    param_tooltip_in(fader, state, id)
}

/// One master channel strip: clickable `CLIP` latch, vertical segmented LED ladder and `L`/`R`
/// caption. `channel` is clamped to 0 (left) or 1 (right).
pub(super) fn master_channel_meter(state: &State, channel: usize, width: f32) -> El {
    let ch = channel.min(1);
    let p = super::theme::palette(state.settings.theme);
    let clip = state.clip_hold_lr[ch];
    let clip_label = if ch == 0 {
        "Reset left master clip hold"
    } else {
        "Reset right master clip hold"
    };
    let caption = if ch == 0 { "L" } else { "R" };
    let clip_pill_w = 22.0;
    let ladder_width = width.max(super::dj_master::METER_WIDTH);
    let column_width = ladder_width.max(clip_pill_w);

    let clip_pill = el()
        .key(if ch == 0 {
            "master-clip-l"
        } else {
            "master-clip-r"
        })
        .role("button")
        .label(clip_label)
        .dynamic_tooltip(clip_label, Some("Clear the clip warning light.".to_owned()))
        .focusable(true)
        .size(clip_pill_w, 14.0)
        .min_w(clip_pill_w)
        .min_h(13.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(if clip { p.red } else { p.well })
        .border(1.0, if clip { p.red } else { p.line })
        .hover_fill(if clip { p.red } else { p.control_hover })
        .hover_border(if clip { p.red } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .center()
        .on_press(move |state: &mut State| state.reset_clip_channel(ch))
        .child(
            text("CLIP")
                .font(TextStyle::new(8.0, 800.0))
                .color(if clip { p.bg } else { p.dim }),
        );

    let meter = segmented_vertical(p, &state.live_master_segments[ch], ladder_width, 160.0)
        .h_full()
        .grow(1.0)
        .min_h(80.0);

    col()
        .h_full()
        .w(column_width)
        .min_w(column_width)
        .items_center()
        .gap(3.0)
        .shrink_by(0.0)
        .child(clip_pill)
        .child(meter)
        .child(
            el().w(ladder_width)
                .center()
                .shrink_by(0.0)
                .child(super::theme::mono(caption.to_owned(), 9.0, 800.0, p.muted)),
        )
}

fn band_thumb_rect(height: f32, fraction: f32) -> [f32; 4] {
    fader_thumb_rect(height, fraction)
}

/// Height of the center-bay channel fader cap. Matches `CAP_H` in `panels.rs`.
const CHANNEL_FADER_CAP_H: f32 = 14.0;
/// Center-bay channel fader height used until its first layout pass reports the real height.
const CHANNEL_FADER_MIN_H: f32 = CHANNEL_FADER_CAP_H + 8.0;

/// Geometry `[x, y, w, h]` of the center-bay channel fader cap inside its `height`-point slider.
/// `fraction` is the channel-fader position (0 at the mute, 1 at 0 dB).
fn channel_fader_thumb_rect(height: f32, fraction: f32) -> [f32; 4] {
    let height = if height.is_finite() {
        height.max(0.0)
    } else {
        CHANNEL_FADER_MIN_H
    };
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0).max(BAND_FILL_FLOOR)
    } else {
        BAND_FILL_FLOOR
    };
    let travel = (height - CHANNEL_FADER_CAP_H).max(0.0);
    [8.0, travel * (1.0 - fraction), 24.0, CHANNEL_FADER_CAP_H]
}

/// Latest-wins presentation handles for the continuous controls AutoDJ moves. The handles live
/// per `ParamStore` in a small registry so the toolbar and isolator views share them across
/// rebuilds; [`State::publish_live_controls`] runs on the 30 Hz poll next to the meter updates,
/// while layout callbacks record the faders' laid-out height so no fader motion needs a
/// structural rebuild.
pub(super) struct LiveControls {
    pub(super) crossfader_thumb: Live<[f32; 4]>,
    pub(super) band_fill: [[Live<f32>; 4]; 2],
    pub(super) band_thumb: [[Live<[f32; 4]>; 4]; 2],
    pub(super) band_height: [[Live<f32>; 4]; 2],
    pub(super) band_text: [[LiveText; 4]; 2],
    /// Per-deck channel faders (`A VOL` / `B VOL`): fill, cap, laid-out height and dB readout.
    pub(super) fader_fill: [Live<f32>; 2],
    pub(super) fader_thumb: [Live<[f32; 4]>; 2],
    pub(super) fader_height: [Live<f32>; 2],
    pub(super) fader_text: [LiveText; 2],
}

impl Default for LiveControls {
    fn default() -> Self {
        let rest_fraction = GAIN_UNITY_FADER;
        let unity_fraction = channel_fader_from_db(0.0);
        Self {
            crossfader_thumb: Live::new(crossfader_thumb_rect(0.5)),
            band_fill: std::array::from_fn(|_| {
                std::array::from_fn(|_| Live::new(rest_fraction.max(BAND_FILL_FLOOR)))
            }),
            band_thumb: std::array::from_fn(|_| {
                std::array::from_fn(|_| Live::new(band_thumb_rect(BAND_FADER_MIN_H, rest_fraction)))
            }),
            band_height: std::array::from_fn(|_| {
                std::array::from_fn(|_| Live::new(BAND_FADER_MIN_H))
            }),
            band_text: std::array::from_fn(|_| {
                std::array::from_fn(|_| LiveText::new(format_gain_db(0.0)))
            }),
            fader_fill: std::array::from_fn(|_| Live::new(unity_fraction.max(BAND_FILL_FLOOR))),
            fader_thumb: std::array::from_fn(|_| {
                Live::new(channel_fader_thumb_rect(
                    CHANNEL_FADER_MIN_H,
                    unity_fraction,
                ))
            }),
            fader_height: std::array::from_fn(|_| Live::new(CHANNEL_FADER_MIN_H)),
            fader_text: std::array::from_fn(|_| LiveText::new(format_gain_db(0.0))),
        }
    }
}

impl LiveControls {
    /// Publishes every continuous control value. Equal values do not wake the window.
    pub(crate) fn publish(&self, params: &ParamStore) {
        self.publish_crossfader(params);
        for deck in 0..2 {
            self.publish_deck_fader(params, deck);
            for index in 0..4 {
                self.publish_band(params, deck, index);
            }
        }
    }

    pub(super) fn publish_crossfader(&self, params: &ParamStore) {
        let value = params.get(ParamId::CROSSFADER).clamp(-1.0, 1.0);
        self.crossfader_thumb
            .set(crossfader_thumb_rect((value + 1.0) * 0.5));
    }

    pub(super) fn publish_deck_fader(&self, params: &ParamStore, deck: usize) {
        let value = params.get(ParamId::DECK_FADERS[deck]);
        let fraction = channel_fader_from_db(value);
        self.fader_fill[deck].set(fraction.max(BAND_FILL_FLOOR));
        let height = self.fader_height[deck].get();
        self.fader_thumb[deck].set(channel_fader_thumb_rect(height, fraction));
        self.fader_text[deck].set(format_gain_db(value));
    }

    pub(super) fn publish_band(&self, params: &ParamStore, deck: usize, index: usize) {
        let mode = params.isolator_mode();
        let value = params.effective_band_db(deck, index);
        let fraction = band_fader_from_db(value, mode.cap_db());
        self.band_fill[deck][index].set(fraction.max(BAND_FILL_FLOOR));
        let height = self.band_height[deck][index].get();
        self.band_thumb[deck][index].set(band_thumb_rect(height, fraction));
        self.band_text[deck][index].set(format_gain_db(value));
    }

    /// Records the laid-out band fader height from `on_layout_tx` and keeps the thumb aligned
    /// with the current gain without triggering a view rebuild.
    pub(super) fn set_band_height(
        &self,
        params: &ParamStore,
        deck: usize,
        index: usize,
        height: f32,
    ) {
        let height = if height.is_finite() {
            height.max(0.0)
        } else {
            BAND_FADER_MIN_H
        };
        self.band_height[deck][index].set(height);
        self.publish_band(params, deck, index);
    }

    /// Records the laid-out center-bay fader slider height and keeps its cap aligned with the
    /// current level without triggering a view rebuild.
    pub(super) fn set_fader_height(&self, params: &ParamStore, deck: usize, height: f32) {
        let height = if height.is_finite() {
            height.max(0.0)
        } else {
            CHANNEL_FADER_MIN_H
        };
        self.fader_height[deck].set(height);
        self.publish_deck_fader(params, deck);
    }
}

type LiveControlsKey = usize;
type LiveControlsEntry = (
    LiveControlsKey,
    std::sync::Weak<ParamStore>,
    std::sync::Arc<LiveControls>,
);
static LIVE_CONTROLS: std::sync::OnceLock<std::sync::Mutex<Vec<LiveControlsEntry>>> =
    std::sync::OnceLock::new();

fn live_controls_for(state: &State) -> std::sync::Arc<LiveControls> {
    let registry = LIVE_CONTROLS.get_or_init(|| std::sync::Mutex::new(Vec::new()));
    let mut entries = registry
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    entries.retain(|(_, params, _)| params.strong_count() > 0);
    let key = std::sync::Arc::as_ptr(&state.params) as LiveControlsKey;
    if let Some((_, _, controls)) = entries.iter().find(|(entry, _, _)| *entry == key) {
        return std::sync::Arc::clone(controls);
    }
    let controls = std::sync::Arc::new(LiveControls::default());
    entries.push((
        key,
        std::sync::Arc::downgrade(&state.params),
        std::sync::Arc::clone(&controls),
    ));
    controls
}

impl State {
    pub(super) fn live_controls(&self) -> std::sync::Arc<LiveControls> {
        live_controls_for(self)
    }

    /// Publishes continuous control values for the 30 Hz `Tx::live_only` poll path.
    pub(crate) fn publish_live_controls(&self) {
        live_controls_for(self).publish(&self.params);
    }
}

/// Small static amber dot on a crossfader end button while that deck's hidden channel fader
/// is below 0 dB. It sits on top of the button face and never takes pointer events.
fn hidden_fader_mark(p: &Palette) -> El {
    el().pin(None, Some(1.0), Some(1.0), None)
        .size(7.0, 7.0)
        .radius(3.5)
        .fill(p.amber)
        .border(1.0, p.bg)
        .inert()
}

#[allow(clippy::too_many_arguments)]
fn crossfader_side_button(
    p: &Palette,
    locale: Locale,
    key: &'static str,
    letter: &'static str,
    label: &'static str,
    active: bool,
    accent: Color,
    hidden_fader: Option<f32>,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let note = match (hidden_fader, locale) {
        (None, Locale::En) => label.to_owned(),
        (None, Locale::Es) => format!("Auto-crossfade al plato {letter}"),
        (Some(db), Locale::En) => format!(
            "{label}. {letter} VOL is at {}. That fader is not on screen now.",
            format_gain_db(db)
        ),
        (Some(db), Locale::Es) => format!(
            "Auto-crossfade al plato {letter}. {letter} VOL está a {}. Ese fader no está ahora en pantalla.",
            format_gain_db(db)
        ),
    };
    let border = if hidden_fader.is_some() {
        p.amber
    } else if active {
        accent
    } else {
        p.line
    };
    let button = el()
        .key(key)
        .role("button")
        .label(label)
        .tooltip_with_note(TooltipId::MixerCrossfader, note)
        .focusable(true)
        .w(CROSSFADER_BUTTON_SIZE)
        .h(CROSSFADER_BUTTON_SIZE)
        .min_w(CROSSFADER_BUTTON_SIZE)
        .min_h(CROSSFADER_BUTTON_SIZE)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, border)
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .child(
            text(letter)
                .font(TextStyle::new(12.0, 800.0))
                .color(if active { p.bg } else { accent }),
        );
    if hidden_fader.is_some() {
        button.child(hidden_fader_mark(p))
    } else {
        button
    }
}

pub(super) fn crossfader_widget(state: &State) -> El {
    let p = super::theme::palette(state.settings.theme);
    state.publish_live_controls();
    let live = state.live_controls();
    let visual = state.cached_autodj_visual();
    let auto_owns = visual.auto_owns_crossfader;
    let auto_dir = if auto_owns {
        visual.sweep_direction
    } else {
        None
    };
    let value = state.param(ParamId::CROSSFADER).clamp(-1.0, 1.0);
    let fraction = (value + 1.0) * 0.5;

    let a_active = state.crossfader_button_active(-1.0);
    let b_active = state.crossfader_button_active(1.0);
    let a_hidden = state
        .hidden_fader_low(0)
        .then(|| state.param(ParamId::DECK_FADERS[0]));
    let b_hidden = state
        .hidden_fader_low(1)
        .then(|| state.param(ParamId::DECK_FADERS[1]));
    let locale = state.settings.locale;
    let total_width = CROSSFADER_TOTAL_W;
    let travel = crossfader_travel();
    let slider_h = CROSSFADER_SLIDER_H;

    let slider = el()
        .learn_area(super::learn::selection(state, ParamId::CROSSFADER))
        .key("crossfader")
        .role("slider")
        .label("Crossfader, minus one Deck A to plus one Deck B")
        .focusable(true)
        .size(travel, slider_h)
        .shrink_by(0.0)
        .cursor(Cursor::Pointer)
        .on_drag(|state: &mut State, drag: &mut Drag, _| {
            state.handle_manual_crossfader_touch();
            if drag.w > 0.0 {
                let position = (drag.x / drag.w).clamp(0.0, 1.0) * 2.0 - 1.0;
                state.set_param(ParamId::CROSSFADER, position);
            }
        })
        .wheel_param(ParamId::CROSSFADER)
        .tooltip(TooltipId::MixerCrossfader)
        .on_double_press(State::reset_crossfader)
        .children(crossfader_track_children::<State>(
            p,
            fraction,
            auto_dir.is_some(),
            auto_owns,
            &live.crossfader_thumb,
        ));

    let mut center = col()
        .w(travel)
        .min_w(travel)
        .shrink_by(0.0)
        .h(CROSSFADER_WIDGET_H)
        .justify_center()
        .items_center();
    if let Some(direction) = auto_dir {
        let arrow = match direction {
            CrossfadeDirection::AToB => ChevronDirection::Right,
            CrossfadeDirection::BToA => ChevronDirection::Left,
        };
        center = center.child(
            row()
                .key("crossfader-auto-dir")
                .items_center()
                .gap(2.0)
                .shrink_by(0.0)
                .child(super::theme::mono("A".to_owned(), 8.0, 750.0, p.green))
                .child(chevron(arrow, ICON_SM, p.green))
                .child(super::theme::mono("B".to_owned(), 8.0, 750.0, p.green)),
        );
    }
    center = center.child(slider);

    row()
        .key("crossfader-widget")
        .w(total_width)
        .min_w(total_width)
        .h(CROSSFADER_WIDGET_H)
        .min_h(CROSSFADER_WIDGET_H)
        .shrink_by(0.0)
        .items_center()
        .gap(CROSSFADER_GAP)
        .child(crossfader_side_button(
            p,
            locale,
            "crossfader-a",
            "A",
            "Auto-crossfade to Deck A",
            a_active,
            p.deck_a,
            a_hidden,
            |state| state.start_auto_crossfade(-1.0),
        ))
        .child(center)
        .child(crossfader_side_button(
            p,
            locale,
            "crossfader-b",
            "B",
            "Auto-crossfade to Deck B",
            b_active,
            p.deck_b,
            b_hidden,
            |state| state.start_auto_crossfade(1.0),
        ))
}

/// A floating hardware menu. The root overlay positions `el` at the trigger anchor; the
/// control only decides its size and rows.
pub(crate) struct DropdownMenu {
    pub el: El,
    pub width: f32,
    pub height: f32,
}

struct MenuOption {
    label: String,
    action: DropdownAction,
    active: bool,
    /// Exactly five swatches for the skin menu: faceplate background plus four accents.
    swatches: Option<[Color; 5]>,
}

fn dropdown_width(state: &State, id: DropdownId) -> f32 {
    match id {
        DropdownId::Output | DropdownId::PhonesOutput => 250.0,
        DropdownId::DeckInput(_) | DropdownId::MicInput => 230.0,
        DropdownId::Skin => 150.0,
        DropdownId::SoundPreset => 220.0,
        DropdownId::SampleKit => 160.0,
        DropdownId::ModulePreset(_) => 210.0,
        DropdownId::DvsMode(_) => 80.0,
        DropdownId::MidiPreset => 170.0,
        DropdownId::AudioMatrix(_) => state.dropdown_anchor(id)[2].max(270.0),
    }
}

fn dvs_mode_label(mode: DvsMode) -> &'static str {
    match mode {
        DvsMode::Int => "INT",
        DvsMode::Abs => "ABS",
        DvsMode::Rel => "REL",
        DvsMode::Thru => "THRU",
    }
}

fn dvs_mode_slug(mode: DvsMode) -> &'static str {
    match mode {
        DvsMode::Int => "int",
        DvsMode::Abs => "abs",
        DvsMode::Rel => "rel",
        DvsMode::Thru => "thru",
    }
}

fn dvs_mode_tooltip(mode: DvsMode) -> TooltipId {
    match mode {
        DvsMode::Int => TooltipId::DeckDvsInt,
        DvsMode::Abs => TooltipId::DeckDvsAbs,
        DvsMode::Rel => TooltipId::DeckDvsRel,
        DvsMode::Thru => TooltipId::DeckDvsThru,
    }
}

fn dropdown_height(row_count: usize) -> f32 {
    row_count.min(DROPDOWN_MAX_ROWS) as f32 * DROPDOWN_ROW_H + 2.0 * DROPDOWN_PAD
}

/// Five representative colours for one skin: the faceplate background plus the four isolator
/// LED accents. `Theme::ALL` order matters only for the row order, not for this palette.
fn skin_palette_preview(theme: Theme) -> [Color; 5] {
    slktr_ui::popover::skin_palette_preview(super::theme::theme_id(theme))
}

fn module_accent(p: &Palette, module: ModuleKind) -> Color {
    match module {
        ModuleKind::Siren => p.red,
        ModuleKind::Echo => p.green,
        ModuleKind::Reverb => p.violet,
        ModuleKind::Filter => p.amber,
    }
}

fn dropdown_accent(p: &Palette, id: DropdownId) -> Color {
    match id {
        DropdownId::Output | DropdownId::SoundPreset => p.green,
        DropdownId::PhonesOutput | DropdownId::SampleKit => p.amber,
        DropdownId::Skin | DropdownId::MicInput => p.violet,
        DropdownId::DeckInput(0) | DropdownId::DvsMode(0) => p.deck_a,
        DropdownId::DeckInput(_) | DropdownId::DvsMode(_) => p.deck_b,
        DropdownId::ModulePreset(module) => module_accent(p, module),
        DropdownId::MidiPreset => p.learn,
        DropdownId::AudioMatrix(_) => p.deck_a,
    }
}

fn dropdown_name(id: DropdownId) -> &'static str {
    match id {
        DropdownId::Output => "Master output",
        DropdownId::PhonesOutput => "Phones output",
        DropdownId::Skin => "Skin",
        DropdownId::SoundPreset => "Sound preset",
        DropdownId::SampleKit => "Sample preset",
        DropdownId::DeckInput(0) => "Deck A input",
        DropdownId::DeckInput(_) => "Deck B input",
        DropdownId::MicInput => "Mic input",
        DropdownId::ModulePreset(ModuleKind::Siren) => "Dub siren preset",
        DropdownId::ModulePreset(ModuleKind::Echo) => "Tape echo preset",
        DropdownId::ModulePreset(ModuleKind::Reverb) => "Reverb preset",
        DropdownId::ModulePreset(ModuleKind::Filter) => "Dub filter preset",
        DropdownId::DvsMode(0) => "Deck A DVS mode",
        DropdownId::DvsMode(_) => "Deck B DVS mode",
        DropdownId::MidiPreset => "MIDI preset",
        DropdownId::AudioMatrix(slot) => slot.caption(),
    }
}

fn dropdown_value(state: &State, id: DropdownId) -> String {
    match id {
        DropdownId::Output => state.output_device_label(),
        DropdownId::PhonesOutput => state.phones_output_label(),
        DropdownId::DeckInput(deck) => state.deck_input_device_name(deck),
        DropdownId::MicInput => state.mic_input_device_name(),
        DropdownId::Skin => state.settings.theme.label().to_owned(),
        DropdownId::SoundPreset => state.sound_preset_label(),
        DropdownId::SampleKit => {
            if state.sample_loads.kit_is_loading() {
                "LOADING…".to_owned()
            } else if let Some(index) = state.sample_kit {
                crate::sample_kit::KITS[index].0.to_owned()
            } else if let Some(name) = state.custom_sample_kit_name.as_deref() {
                name.to_owned()
            } else if state.sample_names.iter().any(|name| !name.is_empty()) {
                "CUSTOM".to_owned()
            } else {
                "PRESET".to_owned()
            }
        }
        DropdownId::ModulePreset(module) => state.module_preset_label(module),
        DropdownId::DvsMode(deck) => dvs_mode_label(state.dvs_settings(deck).mode).to_owned(),
        DropdownId::MidiPreset => state.midi_host.active_preset.clone(),
        DropdownId::AudioMatrix(slot) => state
            .audio_settings_editor()
            .map_or_else(String::new, |modal| modal.device_caption(slot)),
    }
}

/// Unified elevated shell for header popovers (`AUTO`, `MIX`, `Settings`).
pub(super) fn popover_shell(key: &'static str, p: &Palette, width: f32) -> El {
    slktr_ui::popover::popover_shell::<State>(key, p, width)
}

/// Uniform `26 px` recessed dropdown trigger for popover routing rows (`MAIN / MASTER OUT`,
/// `PHONES OUT`, `MIC INPUT`), ensuring identical `p.well` surface, border, and typography.
pub(super) fn popover_dropdown_trigger(
    state: &State,
    p: &Palette,
    id: crate::DropdownId,
    accent: Color,
    width: f32,
) -> El {
    let open = state.dropdown_is_open(id);
    dropdown_trigger_impl(state, p, id, accent)
        .w(width)
        .min_w(width)
        .h(POPOVER_DROPDOWN_H)
        .min_h(POPOVER_DROPDOWN_H)
        .px(8.0)
        .gap(6.0)
        .fill(p.well)
        .border(1.0, if open { accent } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { accent } else { p.control_hover_line })
}

pub(crate) fn dropdown_trigger(
    state: &State,
    p: &Palette,
    id: crate::DropdownId,
    accent: Color,
    width: f32,
) -> El {
    dropdown_trigger_impl(state, p, id, accent).w(width)
}

fn dropdown_trigger_impl(state: &State, p: &Palette, id: crate::DropdownId, accent: Color) -> El {
    let open = state.dropdown_is_open(id);
    let full_value = dropdown_value(state, id);
    let label = format!("{}: {full_value}", dropdown_name(id));
    let (value, tweaked) = match full_value.strip_suffix(" *") {
        Some(value) => (value.to_owned(), true),
        None => (full_value, false),
    };
    let input = matches!(id, DropdownId::DeckInput(_) | DropdownId::MicInput);
    let skin_swatches =
        (id == DropdownId::Skin).then(|| skin_palette_preview(state.settings.theme));
    let height = if skin_swatches.is_some() {
        // Match the compact header chips beside it rather than a full value field.
        20.0
    } else {
        CONTROL_H
    };
    let mut trigger = row()
        .key(format!("dropdown-trigger-{}", id.index()))
        .role("button")
        .label(label.clone())
        .focusable(true)
        .h(height)
        .min_h(height)
        .px(8.0)
        .items_center()
        .gap(6.0)
        .radius(HARDWARE_RADIUS)
        .fill(if input { p.well } else { p.panel_hi })
        .border(1.0, if open { accent } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            state.toggle_dropdown(id);
        })
        .on_layout(move |state: &mut State, rect: [f32; 4]| {
            state.set_dropdown_anchor(id, rect);
        });
    // Long device and preset names are cut off on the trigger, so the tooltip spells them out.
    trigger = match id {
        DropdownId::SoundPreset => trigger.tooltip_with_note(TooltipId::PresetMenu, value.clone()),
        DropdownId::Skin => trigger.tooltip_with_note(TooltipId::ThemeToggle, value.clone()),
        DropdownId::ModulePreset(_) | DropdownId::DvsMode(_) | DropdownId::MidiPreset => {
            trigger.dynamic_tooltip(label, None)
        }
        DropdownId::SampleKit => named_tooltip(trigger, state, label, TooltipId::SamplerBank),
        DropdownId::Output
        | DropdownId::PhonesOutput
        | DropdownId::DeckInput(_)
        | DropdownId::MicInput
        | DropdownId::AudioMatrix(_) => {
            named_tooltip(trigger, state, label, TooltipId::AudioSettingsDevice)
        }
    };
    if id == DropdownId::SoundPreset {
        trigger = trigger.justify_center();
        return if state.window_size()[0] < super::FULL_HEADER_WIDTH {
            trigger.child(icon(&super::icons::PRESET, ICON_LG).color(p.muted))
        } else {
            trigger
                .child(super::theme::label("PRESET", 9., 750., p.ink))
                .child(down_chevron(ICON_XS, p.muted))
        };
    }
    if let Some(colors) = skin_swatches {
        // The skin face is a palette strip only: no value label and no chevron.
        return trigger
            .justify_center()
            .child(palette_swatches(p, colors, 8.0, 2.0));
    }
    trigger = trigger.justify_between().child(
        super::theme::label(
            &value,
            if input { 11. } else { TYPE_BUTTON },
            if input { 500. } else { 650. },
            if input { p.muted } else { p.ink },
        )
        .truncate()
        .grow(1.0)
        .min_w(0.0),
    );
    if tweaked {
        trigger = trigger.child(icon(&MODIFIED_MARKER, ICON_XS).color(accent));
    }
    trigger.child(chevron(ChevronDirection::Down, ICON_SM, p.muted).shrink_by(0.0))
}

fn dropdown_options(state: &State, id: DropdownId) -> Vec<MenuOption> {
    let mut options = Vec::new();
    match id {
        DropdownId::Output => {
            let current = state.settings.output_device.as_deref();
            options.push(MenuOption {
                label: "System Default".to_owned(),
                action: DropdownAction::SelectOutput(0),
                active: current.is_none(),
                swatches: None,
            });
            options.extend(
                state
                    .output_devices
                    .iter()
                    .enumerate()
                    .map(|(index, device)| MenuOption {
                        label: device.name.clone(),
                        action: DropdownAction::SelectOutput(index + 1),
                        active: current == Some(device.name.as_str()),
                        swatches: None,
                    }),
            );
        }
        DropdownId::PhonesOutput => {
            let current = &state.settings.phones_output;
            options.push(MenuOption {
                label: "Off / Split".to_owned(),
                action: DropdownAction::SelectPhonesOutput(PhonesMenuChoice::Off),
                active: current.is_off(),
                swatches: None,
            });
            if state.main_ch34_available {
                options.push(MenuOption {
                    label: "Main Ch 3/4".to_owned(),
                    action: DropdownAction::SelectPhonesOutput(PhonesMenuChoice::MainCh34),
                    active: matches!(current, crate::preset::PhonesOutput::MainCh34),
                    swatches: None,
                });
            }
            options.extend(state.phones_output_devices.iter().enumerate().map(
                |(index, device)| MenuOption {
                    label: device.name.clone(),
                    action: DropdownAction::SelectPhonesOutput(PhonesMenuChoice::Device(index)),
                    active: current.device_name() == Some(device.name.as_str()),
                    swatches: None,
                },
            ));
        }
        DropdownId::DeckInput(deck) => {
            let saved = if deck == 0 {
                state.settings.deck_a_input_device.as_deref()
            } else {
                state.settings.deck_b_input_device.as_deref()
            };
            options.push(MenuOption {
                label: "System Default".to_owned(),
                action: DropdownAction::SelectDeckInput { deck, index: 0 },
                active: saved.is_none(),
                swatches: None,
            });
            options.extend(
                state
                    .input_devices
                    .iter()
                    .enumerate()
                    .map(|(index, device)| MenuOption {
                        label: device.name().to_owned(),
                        action: DropdownAction::SelectDeckInput {
                            deck,
                            index: index + 1,
                        },
                        active: saved == Some(device.name()),
                        swatches: None,
                    }),
            );
        }
        DropdownId::MicInput => {
            let saved = state.settings.mic_input_device.as_deref();
            options.push(MenuOption {
                label: "System Default".to_owned(),
                action: DropdownAction::SelectMicInput(0),
                active: saved.is_none(),
                swatches: None,
            });
            options.extend(
                state
                    .input_devices
                    .iter()
                    .enumerate()
                    .map(|(index, device)| MenuOption {
                        label: device.name().to_owned(),
                        action: DropdownAction::SelectMicInput(index + 1),
                        active: saved == Some(device.name()),
                        swatches: None,
                    }),
            );
        }
        DropdownId::Skin => {
            options.extend(
                Theme::ALL
                    .iter()
                    .enumerate()
                    .map(|(index, theme)| MenuOption {
                        label: theme.label().to_owned(),
                        action: DropdownAction::SelectSkin(index),
                        active: state.settings.theme == *theme,
                        swatches: Some(skin_palette_preview(*theme)),
                    }),
            );
        }
        DropdownId::SampleKit => {
            for (index, &(name, _)) in crate::sample_kit::KITS.iter().enumerate() {
                options.push(MenuOption {
                    label: name.to_owned(),
                    action: DropdownAction::SelectSampleKit(index),
                    active: state.sample_kit == Some(index),
                    swatches: None,
                });
            }
        }
        DropdownId::SoundPreset => {
            options.extend(super::presets::COMMANDS.map(|command| MenuOption {
                label: format!("{command:?}"),
                action: DropdownAction::Preset(command),
                active: false,
                swatches: None,
            }));
            options.extend(
                SOUND_PRESET_LABELS
                    .iter()
                    .enumerate()
                    .map(|(index, label)| MenuOption {
                        label: (*label).to_owned(),
                        action: DropdownAction::SelectSoundPreset(SoundPresetChoice::Factory(
                            index,
                        )),
                        active: state.sound_preset_active
                            == Some(SoundPresetChoice::Factory(index)),
                        swatches: None,
                    }),
            );
            if let Some(name) = &state.user_preset_name {
                options.push(MenuOption {
                    label: if name == "User" {
                        "User".to_owned()
                    } else {
                        format!("User · {name}")
                    },
                    action: DropdownAction::SelectSoundPreset(SoundPresetChoice::User),
                    active: state.sound_preset_active == Some(SoundPresetChoice::User),
                    swatches: None,
                });
            }
        }
        DropdownId::ModulePreset(module) => {
            let active_index = state.module_presets[module.index()];
            let tweaked = state.module_preset_tweaked(module);
            options.extend(module.presets().iter().enumerate().map(|(index, preset)| {
                let active = active_index == Some(index);
                let mut label = preset.name.to_owned();
                if active && tweaked {
                    label.push_str(" *");
                }
                MenuOption {
                    label,
                    action: DropdownAction::SelectModulePreset { module, index },
                    active,
                    swatches: None,
                }
            }));
        }
        DropdownId::DvsMode(deck) => {
            let wanted = state.dvs_settings(deck).mode;
            options.extend(
                [DvsMode::Int, DvsMode::Abs, DvsMode::Rel, DvsMode::Thru].map(|mode| MenuOption {
                    label: dvs_mode_label(mode).to_owned(),
                    action: DropdownAction::SelectDvsMode { deck, mode },
                    active: mode == wanted,
                    swatches: None,
                }),
            );
        }
        DropdownId::MidiPreset => {
            let active = &state.midi_host.active_preset;
            options.extend(
                super::learn::midi_preset_names()
                    .into_iter()
                    .enumerate()
                    .map(|(index, name)| {
                        let is_active = name.eq_ignore_ascii_case(active);
                        MenuOption {
                            label: name,
                            action: DropdownAction::SelectMidiPreset(index),
                            active: is_active,
                            swatches: None,
                        }
                    }),
            );
        }
        DropdownId::AudioMatrix(slot) => {
            if let Some(modal) = state.audio_settings_editor() {
                options.extend(modal.dropdown_options(slot).into_iter().enumerate().map(
                    |(index, (label, active))| MenuOption {
                        label,
                        action: DropdownAction::SelectAudioMatrixDevice { slot, index },
                        active,
                        swatches: None,
                    },
                ));
            }
        }
    }
    options
}

static STAR_OUTLINE: rune::Icon = rune::Icon {
    name: "slktr-star-outline",
    view: 16.0,
    body: r#"<path d="M8 1.7l1.85 3.75 4.15.6-3 2.92.71 4.13L8 11.15 4.29 13.1 5 8.97 2 6.05l4.15-.6L8 1.7z" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>"#,
};

fn dropdown_row(
    state: &State,
    p: &Palette,
    accent: Color,
    id: DropdownId,
    index: usize,
    option: MenuOption,
) -> El {
    let MenuOption {
        label,
        action,
        active,
        swatches,
    } = option;
    let dvs = match (id, action) {
        (DropdownId::DvsMode(deck), DropdownAction::SelectDvsMode { mode, .. }) => {
            Some((deck, mode))
        }
        _ => None,
    };
    let module_preset = match (id, action) {
        (
            DropdownId::ModulePreset(module),
            DropdownAction::SelectModulePreset {
                index: preset_index,
                ..
            },
        ) => Some((module, preset_index)),
        _ => None,
    };
    let marker = match swatches {
        Some(colors) => palette_swatches(p, colors, 10.0, 2.0),
        None => el()
            .size(6.0, 6.0)
            .radius(3.0)
            .fill(if active { accent } else { p.line })
            .shrink_by(0.0),
    };
    // DVS mode rows are tighter than other menus so `THRU` plus the active dot fits inside the
    // compact 80 px popover with room to spare at 1.0x and 1.5x display scale.
    let (row_px, row_gap) = if dvs.is_some() {
        (6.0, 5.0)
    } else {
        (8.0, 7.0)
    };
    let mut built = row()
        .key(match dvs {
            Some((deck, mode)) => format!("dj-deck-{deck}-dvs-{}", dvs_mode_slug(mode)),
            None => format!("dropdown-row-{}-{index}", id.index()),
        })
        .role("button")
        .label(match dvs {
            Some((_, mode)) => format!("DVS mode {}", dvs_mode_label(mode)),
            None => label.clone(),
        })
        .focusable(true)
        .h(DROPDOWN_ROW_H)
        .min_h(DROPDOWN_ROW_H)
        .px(row_px)
        .gap(row_gap)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(if active {
            accent.alpha(0.13)
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(p.panel_hi)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State, tx: &mut rune::Tx| state.select_dropdown(action, tx));
    built = match dvs {
        Some((deck, mode)) => built
            .tooltip(dvs_mode_tooltip(mode))
            .learn_press(state, MidiAction::DeckDvsMode { deck, mode }),
        None => built.dynamic_tooltip(label.clone(), None),
    };
    let select_label = super::theme::label(&label, TYPE_BUTTON, 650.0, p.ink)
        .truncate()
        .grow(1.0)
        .min_w(0.0);
    let Some((module, preset_index)) = module_preset else {
        return built.child(marker).child(select_label).w_full();
    };
    let select_row = built.child(select_label);
    let favorites = state.fx_preset_favorites(module);
    let favorite_slot = favorites.iter().position(|&index| index == preset_index);
    let starred = favorite_slot.is_some();
    let max_favs = module.max_favorites();
    let can_star = starred || favorites.len() < max_favs;
    let star_title = if starred {
        "Remove favorite"
    } else if can_star {
        "Favorite"
    } else {
        "Favorites full"
    };
    let star_btn = el()
        .key(format!("dropdown-star-{}-{preset_index}", module.key()))
        .role("button")
        .label(star_title)
        .dynamic_tooltip(star_title, None)
        .focusable(true)
        .size(22.0, DROPDOWN_ROW_H)
        .min_w(22.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .hover_fill(p.control_hover)
        .cursor(if can_star {
            Cursor::Pointer
        } else {
            Cursor::Default
        })
        .on_press(move |state: &mut State| {
            state.toggle_fx_preset_favorite(module, preset_index);
        });
    let star_btn = if let Some(slot) = favorite_slot {
        // Favorited rows wear the same numbered tinted square as the module header favorites.
        let caption = (slot + 1).clamp(1, 4);
        star_btn.child(
            el().size(20.0, 20.0)
                .radius(HARDWARE_RADIUS)
                .fill(accent.alpha(0.20))
                .center()
                .child(super::theme::mono(
                    caption.to_string(),
                    TYPE_BUTTON_SMALL,
                    750.0,
                    p.ink,
                )),
        )
    } else {
        let star_color = if can_star { p.muted } else { p.dim.alpha(0.45) };
        star_btn.child(icon(&STAR_OUTLINE, ICON_SM).color(star_color))
    };
    row()
        .w_full()
        .h(DROPDOWN_ROW_H)
        .min_h(DROPDOWN_ROW_H)
        .items_center()
        .gap(2.0)
        .child(select_row.grow(1.0).min_w(0.0))
        .child(star_btn)
}

/// The open hardware menu, if any. The root overlay owns positioning; this only builds the
/// surface and reports the width/height it must reserve for flipping.
pub(crate) fn dropdown_menu(state: &State) -> Option<DropdownMenu> {
    let id = state.dropdown_open()?;
    let p = super::theme::palette(state.settings.theme);
    let accent = dropdown_accent(p, id);
    let options = dropdown_options(state, id);
    let width = dropdown_width(state, id);
    let height = dropdown_height(options.len());

    let list = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(1.0)
        .scroll(ScrollSpec::default())
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, option)| dropdown_row(state, p, accent, id, index, option)),
        );

    let el = col()
        .w(width)
        .min_w(width)
        .h(height)
        .min_h(height)
        .padding(DROPDOWN_PAD)
        .fill(p.panel_hi)
        .border(1.0, accent)
        .radius(HARDWARE_RADIUS)
        // The padding and gaps between rows are part of the menu, not the scrim behind it.
        .on_background_press(|_: &mut State| {})
        .child(list);

    Some(DropdownMenu { el, width, height })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PendingModal;

    const FRAME: f64 = 1.0 / 60.0;

    /// One mouse-wheel notch as Windows delivers it: Shift turns the points sideways.
    fn notch(up: f32, shift: bool) -> WheelEvent {
        let mods = rune::Mods {
            shift,
            ..Default::default()
        };
        let points = up * 100.0;
        if shift {
            WheelEvent::new(points, 0.0).unrouted_dy(Some(points))
        } else {
            WheelEvent::new(0.0, points)
        }
        .ticks(Some(up))
        .notch(true)
        .mods(mods)
    }

    #[test]
    fn wheel_steps_scale_with_shift_and_clamp() {
        assert_eq!(wheel_notches(&notch(1.0, false)), 1.0);
        assert_eq!(wheel_notches(&notch(-2.0, false)), -2.0);
        assert_eq!(wheel_notches(&notch(1.0, true)), WHEEL_FINE);
        assert_eq!(wheel_notches(&notch(-1.0, true)), -WHEEL_FINE);
        // A touchpad reports points only, and a sideways tilt is not a vertical turn.
        let touchpad = WheelEvent::new(0.0, 50.0).precise(true);
        assert_eq!(wheel_notches(&touchpad), 0.5);
        assert_eq!(wheel_notches(&WheelEvent::new(100.0, 0.0)), 0.0);
        assert_eq!(wheel_notches(&WheelEvent::new(0.0, f32::NAN)), 0.0);

        assert_eq!(wheel_moved(0.99, 0.02, 0.0, 1.0), 1.0);
        assert_eq!(wheel_moved(0.01, -0.02, 0.0, 1.0), 0.0);
        // Away from unity and back lands on 0 dB exactly, not near it.
        let mut position = GAIN_UNITY_FADER;
        for _ in 0..7 {
            position = wheel_moved(position, WHEEL_STEP, 0.0, 1.0);
        }
        for _ in 0..7 {
            position = wheel_moved(position, -WHEEL_STEP, 0.0, 1.0);
        }
        assert_eq!(band_fader_to_db(position, 12.0), 0.0);
        assert!(wheel_moved(0.1, -0.1, -8.0, 8.0).is_sign_positive());
    }

    struct Rig(rune::Runtime<State>);

    impl Rig {
        fn new(size: (f32, f32), setup: impl FnOnce(&mut State)) -> Self {
            let mut rt = crate::app().headless_runtime(size, rune::Env::default());
            rt.update(|state, _| setup(state));
            rt.frame(FRAME);
            rt.frame(FRAME);
            Self(rt)
        }

        fn rects(&self) -> std::collections::HashMap<String, [f32; 4]> {
            self.0
                .elements()
                .into_iter()
                .filter_map(|element| Some((element.key?.to_string(), element.rect)))
                .collect()
        }

        fn rect(&self, key: &str) -> [f32; 4] {
            self.rects()
                .remove(key)
                .unwrap_or_else(|| panic!("no {key}"))
        }

        /// Turns the wheel over a control; several events arrive within one frame.
        fn wheel<const N: usize>(&mut self, key: &str, events: [WheelEvent; N]) {
            let [x, y, w, h] = self.rect(key);
            let (x, y) = (x + w * 0.5, y + h * 0.5);
            self.0.pointer_move(x, y);
            // A new gesture picks its own target. Waiting out the last one costs many frames.
            self.0.wheel_began();
            for event in events {
                self.0.wheel_event(event.at(x, y));
            }
            self.0.frame(FRAME);
        }
    }

    #[test]
    fn wheel_moves_each_kind_of_control_through_its_own_law() {
        type Read = fn(&State) -> f32;
        type Law = fn(f32) -> f32;
        let band_fader: Law = |db| band_fader_from_db(db, 12.0);
        let channel_fader: Law = channel_fader_from_db;
        let same: Law = |value| value;
        // key, stored value, value to control position, position moved by one notch
        let controls: [(&str, Read, Law, f32); 6] = [
            (
                "dj-deck-0-gain",
                |s| s.param(ParamId::DECK_GAINS[0]),
                |v| ParamId::DECK_GAINS[0].spec().normalize(v),
                WHEEL_STEP,
            ),
            (
                "fader-0-1",
                |s| s.param(ParamId::BAND_GAINS[0][1]),
                band_fader,
                WHEEL_STEP,
            ),
            (
                "center-bay-deck-1-volume",
                |s| s.param(ParamId::DECK_FADERS[1]),
                channel_fader,
                WHEEL_STEP,
            ),
            (
                "crossfader",
                |s| s.param(ParamId::CROSSFADER),
                same,
                WHEEL_STEP * 2.0,
            ),
            (
                "dj-deck-1-pitch",
                |s| s.param(ParamId::DECK_PITCHES[1]),
                same,
                0.1,
            ),
            (
                "dj-deck-0-zoom",
                |s| s.deck_wave_zoom_fraction(0),
                same,
                WHEEL_STEP,
            ),
        ];
        let mut rig = Rig::new((1600.0, 960.0), |state| {
            state.library_visible = false;
            // Start the channel fader below 0 dB so the wheel has room to move up from it.
            state.params.set(ParamId::DECK_FADERS[1], -12.0);
        });
        for (key, read, position, step) in controls {
            let at = |rig: &Rig| position(read(&rig.0.state));
            let start = at(&rig);
            // Events in one frame each build on the one before.
            rig.wheel(key, [notch(1.0, false), notch(1.0, false)]);
            let up = at(&rig);
            assert!(
                (up - start - step * 2.0).abs() < 1.0e-4,
                "{key}: {start} {up}"
            );
            rig.wheel(key, [notch(-1.0, true)]);
            let fine = at(&rig);
            assert!(
                (up - fine - step * WHEEL_FINE).abs() < 1.0e-4,
                "{key}: {up} {fine}"
            );
            rig.wheel(key, [notch(500.0, false)]);
            let top = at(&rig);
            // Turning on past the limit must not have to be unwound first.
            rig.wheel(key, [notch(1.0, false), notch(-1.0, false)]);
            assert!((top - at(&rig) - step).abs() < 1.0e-4, "{key} comes back");
        }
    }

    /// Mic, FX and LIVE controls. Both high-pass knobs jump between OFF and 20 Hz.
    #[test]
    fn wheel_edits_mic_fx_and_live_knobs_and_steps_high_pass_out_of_off() {
        let mut rig = Rig::new((1600.0, 960.0), |state| {
            state.library_visible = false;
            state.mic_visible = true;
            state.fx_visible = true;
            state.params.set(ParamId::MIC_HPF_HZ, 0.0);
            state.params.set(ParamId::DECK_SOURCES[0], 1.0);
        });
        type Read = fn(&State) -> f32;
        let filters: [(&str, Read); 2] = [
            ("mic-hpf", |s| s.param(ParamId::MIC_HPF_HZ)),
            ("deck-0-live-hpf", |s| s.live_hpf_hz[0]),
        ];
        for (key, read) in filters {
            assert_eq!(read(&rig.0.state), 0.0, "{key}");
            // Even a Shift-fine notch up from OFF steps straight to 20 Hz.
            rig.wheel(key, [notch(1.0, true)]);
            assert_eq!(read(&rig.0.state), 20.0, "{key}");
            rig.wheel(key, [notch(1.0, false)]);
            assert!(read(&rig.0.state) > 20.0, "{key}");
            rig.wheel(key, [notch(-1.0, false), notch(-1.0, false)]);
            assert_eq!(read(&rig.0.state), 0.0, "{key} snaps back to OFF");
        }
        for (key, id) in MIC_AND_FX_KNOBS {
            let before = rig.0.state.param(id);
            let up = if before < id.spec().max { 1.0 } else { -1.0 };
            rig.wheel(key, [notch(up, false)]);
            assert_ne!(rig.0.state.param(id), before, "{key} ignored the wheel");
        }
    }

    const MIC_AND_FX_KNOBS: [(&str, ParamId); 14] = [
        ("mic-gain", ParamId::MIC_GAIN_DB),
        ("mic-hpf", ParamId::MIC_HPF_HZ),
        ("mic-eq-low", ParamId::MIC_EQ_LOW_DB),
        ("mic-eq-high", ParamId::MIC_EQ_HIGH_DB),
        ("mic-talkover-depth", ParamId::MIC_TALKOVER_DEPTH_DB),
        ("mic-talkover-threshold", ParamId::MIC_TALKOVER_THRESHOLD_DB),
        ("mic-echo-send", ParamId::MIC_ECHO_SEND),
        ("mic-reverb-send", ParamId::MIC_REVERB_SEND),
        ("dj-master-mic", ParamId::MIC_GAIN_DB),
        ("echo-saturation", ParamId::ECHO_SATURATION),
        ("echo-to-reverb", ParamId::ECHO_TO_REVERB_SEND),
        ("reverb-pre-delay", ParamId::REVERB_PRE_DELAY_MS),
        ("fx-return-hpf", ParamId::FX_RETURN_HPF_HZ),
        ("fx-return-level", ParamId::FX_RETURN_LEVEL),
    ];

    /// Nothing covers the knobs during MIDI Learn, so every one is tried there. Each other block
    /// is tried on one knob per panel.
    #[test]
    fn wheel_is_ignored_behind_modals_armed_reset_and_midi_learn() {
        type Toggle = fn(&mut State);
        let blocks: [(&str, Toggle, Toggle); 4] = [
            ("MIDI Learn", State::toggle_midi_learn, |s| {
                assert_eq!(s.learn.armed(), None, "the wheel never arms Learn");
                s.toggle_midi_learn();
            }),
            (
                "confirm modal",
                |s| s.ask(PendingModal::Stop),
                |s| s.modal = None,
            ),
            ("editor modal", State::open_smart_crate_modal_create, |s| {
                s.modal = None
            }),
            (
                "armed RESET LIBRARY",
                |s| {
                    s.toggle_hamburger();
                    s.arm_library_reset(true);
                },
                State::close_hamburger,
            ),
        ];
        let mut knobs = vec![("dj-deck-0-gain", ParamId::DECK_GAINS[0])];
        knobs.extend(MIC_AND_FX_KNOBS);
        let mut rig = Rig::new((1600.0, 960.0), |state| {
            state.library_visible = false;
            state.mic_visible = true;
            state.fx_visible = true;
        });
        for (block, open, close) in blocks {
            rig.0.update(|state, _| open(state));
            assert!(rig.0.state.wheel_edits_blocked(), "{block}");
            rig.0.frame(FRAME);
            for &(key, id) in &knobs {
                let before = rig.0.state.param(id);
                let up = if before < id.spec().max { 1.0 } else { -1.0 };
                rig.wheel(key, [notch(up, false)]);
                assert_eq!(rig.0.state.param(id), before, "{key} behind {block}");
            }
            knobs
                .retain(|(key, _)| ["dj-deck-0-gain", "mic-gain", "echo-saturation"].contains(key));
            rig.0.update(|state, _| close(state));
            assert!(!rig.0.state.wheel_edits_blocked(), "{block} closed");
        }
    }

    #[test]
    fn wheel_stops_at_zero_db_on_trim_and_band_knobs() {
        let mut rig = Rig::new((1600.0, 960.0), |state| {
            state.library_visible = false;
            state.settings.console_mode = crate::preset::ConsoleMode::Dj;
            state.master_side_mode = [crate::MasterSideMode::Iso; 2];
            state.params.set(ParamId::DECK_GAINS[0], 0.3);
            state.params.set(ParamId::BAND_GAINS[0][3], 0.2);
        });
        let trim = ParamId::DECK_GAINS[0];
        let trim_key = "dj-deck-0-gain";
        assert!(rig.0.state.param(trim) > 0.0);
        rig.wheel(trim_key, [notch(-1.0, false)]);
        assert_eq!(
            rig.0.state.param(trim),
            0.0,
            "trim stops at 0 dB from above"
        );
        rig.wheel(trim_key, [notch(-1.0, false)]);
        assert!(
            rig.0.state.param(trim) < -0.1,
            "a second step moves below 0 dB"
        );
        rig.wheel(trim_key, [notch(1.0, false)]);
        assert_eq!(
            rig.0.state.param(trim),
            0.0,
            "trim stops at 0 dB from below"
        );

        let band = ParamId::BAND_GAINS[0][3];
        let band_key = "dj-master-deck-a-high";
        assert!(rig.0.state.param(band) > 0.0);
        rig.wheel(band_key, [notch(-1.0, false)]);
        assert_eq!(
            rig.0.state.param(band),
            0.0,
            "band knob stops at 0 dB from above"
        );
        rig.wheel(band_key, [notch(-1.0, false)]);
        assert!(
            rig.0.state.param(band) < -0.1,
            "a second step moves below 0 dB"
        );
        rig.wheel(band_key, [notch(1.0, false)]);
        assert_eq!(
            rig.0.state.param(band),
            0.0,
            "band knob stops at 0 dB from below"
        );
    }

    #[test]
    fn vol_knob_and_bay_fader_share_one_channel_fader() {
        let mut rig = Rig::new((1600.0, 960.0), |state| {
            state.library_visible = false;
            state.settings.deck_knob_mode[0] = crate::preset::DeckKnobMode::Vol;
            state.params.set(ParamId::DECK_FADERS[0], 0.0);
        });
        let fader = ParamId::DECK_FADERS[0];
        rig.wheel("dj-deck-0-vol", [notch(-1.0, false)]);
        let from_knob = rig.0.state.param(fader);
        assert!(
            (from_knob - channel_fader_to_db(1.0 - WHEEL_STEP)).abs() < 1.0e-4,
            "VOL knob uses the channel fader curve: {from_knob}"
        );
        assert!(from_knob < 0.0);

        rig.0.update(|state, _| state.params.set(fader, 0.0));
        rig.0.frame(FRAME);
        rig.wheel("center-bay-deck-0-volume", [notch(-1.0, false)]);
        assert_eq!(
            rig.0.state.param(fader),
            from_knob,
            "VOL and A VOL move the same stored channel fader"
        );

        rig.0.update(|state, _| {
            state.params.set(fader, 0.0);
            state.settings.deck_knob_mode[0] = crate::preset::DeckKnobMode::Gain;
        });
        rig.0.frame(FRAME);
        rig.wheel("dj-deck-0-gain", [notch(1.0, false)]);
        assert!(rig.0.state.param(ParamId::DECK_GAINS[0]) > 0.0);
        assert_eq!(rig.0.state.param(fader), 0.0, "trim never moves the fader");
    }

    #[test]
    fn hidden_low_volume_warns_and_a_double_tap_on_vol_restores_it() {
        let fader = ParamId::DECK_FADERS[0];
        let mut rig = Rig::new(crate::MIN_WINDOW_SIZE, |state| {
            state.library_visible = true;
            state.params.set(ParamId::DECK_FADERS[0], -60.0);
        });
        assert!(rig.0.state.hidden_fader_low(0) && !rig.0.state.hidden_fader_low(1));
        let [x, y, w, h] = rig.rect("dj-deck-0-knob-mode-vol");
        let (x, y) = (x + w * 0.5, y + h * 0.5);
        for (tap, level) in [(1, -60.0), (2, 0.0)] {
            rig.0.pointer_move(x, y);
            rig.0.pointer_down(x, y);
            rig.0.pointer_up(x, y);
            rig.0.frame(FRAME);
            assert_eq!(rig.0.state.param(fader), level, "tap {tap}");
            // The first tap puts the fader on the knob, so there is nothing left to warn about.
            assert!(!rig.0.state.hidden_fader_low(0), "tap {tap}");
        }
    }

    #[test]
    fn standard_isolator_shows_three_wider_strips_without_sub() {
        let setup = |state: &mut State, mode: IsolatorMode| {
            state.library_visible = false;
            state.settings.console_mode = crate::preset::ConsoleMode::Dj;
            state.master_side_mode = [crate::MasterSideMode::Iso; 2];
            state.params.apply_isolator_mode(mode);
        };
        let standard = Rig::new((1600.0, 960.0), |state| {
            setup(state, IsolatorMode::Standard)
        });
        let rects = standard.rects();
        for deck in 0..2 {
            assert!(rects.contains_key(&format!("band-{deck}-1")), "LOW strip");
            assert!(rects.contains_key(&format!("band-{deck}-2")), "MID strip");
            assert!(rects.contains_key(&format!("band-{deck}-3")), "HIGH strip");
            assert!(
                !rects.contains_key(&format!("band-{deck}-0")),
                "no SUB strip"
            );
        }
        assert!(!rects.contains_key("dj-master-deck-a-sub"));
        assert!(rects.contains_key("dj-master-deck-a-low"));
        assert!(rects.contains_key("dj-master-deck-a-mid"));
        assert!(rects.contains_key("dj-master-deck-a-high"));
        assert!(
            rects.contains_key("dj-master-deck-a-filter"),
            "Standard fills the fourth ISO slot with FILTER"
        );

        let sound = Rig::new((1600.0, 960.0), |state| {
            setup(state, IsolatorMode::SoundSystem)
        });
        assert!(
            standard.rect("band-0-2")[2] > sound.rect("band-0-2")[2] + 1.0,
            "three strips share the bay width wider than four"
        );
    }

    #[test]
    fn wheel_over_a_knob_never_scrolls_the_console() {
        let mut rig = Rig::new(crate::MIN_WINDOW_SIZE, |state| {
            state.library_visible = false;
            state.fx_visible = true;
            state.sampler_drawer = true;
        });
        let id = ParamId::DECK_GAINS[0];
        let key = "dj-deck-0-gain";
        let resting = rig.rect(key);
        rig.wheel(key, [notch(-1.0, false)]);
        let lowered = rig.0.state.param(id);
        assert!(lowered < 0.0);
        // At its lowest value, or blocked by Learn, the knob still takes the wheel.
        rig.0.update(|state, _| state.params.set(id, id.spec().min));
        rig.wheel(key, [notch(-1.0, false)]);
        rig.0.frame(0.11);
        assert_eq!(rig.rect(key), resting);
        rig.0.update(|state, _| state.toggle_midi_learn());
        rig.0.frame(FRAME);
        let learning = rig.rect(key);
        rig.wheel(key, [notch(-1.0, false)]);
        assert_eq!(rig.rect(key), learning);
        rig.0.update(|state, _| state.toggle_midi_learn());
        rig.0.frame(FRAME);
        // The same wheel beside the knob does scroll, so the check above means something.
        let [x, y, ..] = rig.rect("console-scroll");
        let at = (x + 2.0, y + 2.0);
        rig.0.pointer_move(at.0, at.1);
        rig.0.wheel_began();
        rig.0
            .wheel_event(WheelEvent::new(0.0, -100.0).precise(true).at(at.0, at.1));
        rig.0.frame(FRAME);
        assert!(rig.rect(key)[1] < resting[1]);
    }

    #[test]
    fn narrow_step_pill_reclaims_glyph_space_and_wide_keeps_triangle() {
        let populate = |state: &mut State| {
            state.library_visible = false;
            state.fx_visible = true;
            state.settings.fx_preset_favorites.clear();
            for index in 0..3 {
                assert!(state.settings.toggle_fx_favorite(ModuleKind::Echo, index));
            }
        };

        let narrow = Rig::new(crate::MIN_WINDOW_SIZE, populate);
        assert_eq!(
            narrow.0.state.fx_preset_favorites(ModuleKind::Echo).len(),
            3
        );
        let rects = narrow.rects();
        assert!(
            !rects.contains_key("fx-preset-pill-glyph-echo"),
            "narrow Step Pill must not keep a triangle glyph slot"
        );
        let pill = narrow.rect("dropdown-trigger-8");
        let lbl = narrow.rect("fx-preset-pill-label-echo");
        let left_inset = lbl[0] - pill[0];
        let right_inset = (pill[0] + pill[2]) - (lbl[0] + lbl[2]);
        assert!(
            (left_inset - 6.0).abs() <= 2.0
                && (right_inset - 6.0).abs() <= 2.0
                && right_inset <= 8.0,
            "pill padding should be symmetric at 6 pt: pill={pill:?} label={lbl:?} \
             left={left_inset} right={right_inset}"
        );
        assert!(
            pill[2] <= lbl[2] + 14.0 && pill[2] <= 60.0,
            "short PRESET pill should auto-fit its text without wasted space: pill={pill:?} label={lbl:?}"
        );
        // Selecting a longer preset expands the pill cleanly into the remaining header width.
        let mut narrow_long = Rig::new(crate::MIN_WINDOW_SIZE, |state| {
            populate(state);
            state.apply_module_preset(ModuleKind::Echo, 3);
        });
        narrow_long.0.frame(FRAME);
        let long_pill = narrow_long.rect("dropdown-trigger-8");
        let long_lbl = narrow_long.rect("fx-preset-pill-label-echo");
        // The system font is wider on Linux and can leave the header with no room to give.
        let grows =
            long_pill[2] > pill[2] || (cfg!(target_os = "linux") && long_pill[2] == pill[2]);
        assert!(
            grows && long_lbl[2] >= long_pill[2] - 15.0,
            "long preset should expand to reclaim header width: short={pill:?} long={long_pill:?} label={long_lbl:?}"
        );
        // A short label ("PRESET") on an unfavorited module must auto-size to its text instead
        // of stretching across the header with dead black padding.
        let siren_pill = narrow.rect("dropdown-trigger-7");
        let siren_lbl = narrow.rect("fx-preset-pill-label-siren");
        assert!(
            siren_pill[2] <= siren_lbl[2] + 16.0 && siren_pill[2] <= 72.0,
            "short PRESET pill should auto-fit its text without wasted space: pill={siren_pill:?} label={siren_lbl:?}"
        );

        let wide = Rig::new((1920.0, 1080.0), populate);
        let wide_rects = wide.rects();
        let pill = wide.rect("dropdown-trigger-8");
        let lbl = wide.rect("fx-preset-pill-label-echo");
        let glyph = *wide_rects
            .get("fx-preset-pill-glyph-echo")
            .expect("wide Step Pill keeps the dropdown triangle");
        assert!(
            rect_inside(glyph, pill, 1.0),
            "glyph {glyph:?} should sit inside pill {pill:?}"
        );
        assert!(
            glyph[0] >= lbl[0] + lbl[2] - 0.5,
            "glyph {glyph:?} should sit to the right of label {lbl:?}"
        );
    }

    fn rect_inside(child: [f32; 4], parent: [f32; 4], eps: f32) -> bool {
        child[0] >= parent[0] - eps
            && child[1] >= parent[1] - eps
            && child[0] + child[2] <= parent[0] + parent[2] + eps
            && child[1] + child[3] <= parent[1] + parent[3] + eps
    }

    fn rects_overlap(a: [f32; 4], b: [f32; 4], eps: f32) -> bool {
        let x_overlap = a[0] + a[2] > b[0] + eps && b[0] + b[2] > a[0] + eps;
        let y_overlap = a[1] + a[3] > b[1] + eps && b[1] + b[3] > a[1] + eps;
        x_overlap && y_overlap
    }

    #[test]
    fn mic_fx_and_master_layouts_fit_without_overflow_or_overlap_at_min_window_size() {
        // The panel that must hold the controls (the whole window when empty), then the controls.
        let groups: [(&str, &[&str]); 3] = [
            (
                "mic-channel-strip",
                &[
                    "mic-enabled",
                    "mic-capture-badge",
                    "mic-gain",
                    "mic-hpf",
                    "mic-eq-low",
                    "mic-eq-high",
                    "mic-mute",
                    "mic-ptt",
                    "mic-talkover",
                    "mic-talkover-depth",
                    "mic-talkover-threshold",
                    "mic-echo-send",
                    "mic-reverb-send",
                    "mic-level-meter",
                ],
            ),
            (
                "",
                &[
                    "echo-time",
                    "echo-feedback",
                    "echo-tone",
                    "echo-saturation",
                    "echo-mod",
                    "echo-to-reverb",
                    "echo-return",
                    "echo-tap",
                    "echo-sync",
                    "echo-division",
                    "echo-clock-sync",
                    "echo-ping-pong",
                    "reverb-size",
                    "reverb-tone",
                    "reverb-damp",
                    "reverb-return",
                    "reverb-pre-delay",
                    "fx-return-hpf",
                    "fx-return-level",
                    "reverb-type",
                    "fx-return-kill",
                ],
            ),
            (
                "dj-master",
                &[
                    "dj-master-gr",
                    "dj-master-gain",
                    "dj-master-mic",
                    "dj-phones-level",
                    "dj-master-cue-mix",
                    "dj-master-cue-split",
                ],
            ),
        ];
        let (win_w, win_h) = crate::MIN_WINDOW_SIZE;
        let window = [0.0, 0.0, win_w, win_h];
        for layout in [
            crate::preset::LayoutMode::DualDeck,
            crate::preset::LayoutMode::SingleDeck,
        ] {
            for library_visible in [false, true] {
                let case = format!("{layout:?} lib={library_visible}");
                let mut rig = Rig::new(crate::MIN_WINDOW_SIZE, |state| {
                    state.settings.layout = layout;
                    state.library_visible = library_visible;
                    state.mic_visible = true;
                    state.fx_visible = true;
                });
                // Extra frame after layout settles.
                rig.0.frame(FRAME);
                let rects = rig.rects();
                let rect =
                    |key: &str| *rects.get(key).unwrap_or_else(|| panic!("{case}: no {key}"));
                for (panel, keys) in groups {
                    let (bounds, slack) = if panel.is_empty() {
                        (window, 1.0)
                    } else {
                        (rect(panel), 1.5)
                    };
                    assert!(
                        rect_inside(bounds, window, 1.0),
                        "{case}: {panel} {bounds:?} overflowed the window"
                    );
                    for (index, key) in keys.iter().enumerate() {
                        let own = rect(key);
                        assert!(own[2] > 0.0 && own[3] > 0.0, "{case}: {key} collapsed");
                        assert!(
                            rect_inside(own, bounds, slack),
                            "{case}: {key} {own:?} overflowed {panel} {bounds:?}"
                        );
                        for other in &keys[index + 1..] {
                            assert!(
                                !rects_overlap(own, rect(other), 0.5),
                                "{case}: {key} {own:?} overlapped {other} {:?}",
                                rect(other)
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pitch_range_aligns_with_transport_row_at_every_deck_height() {
        for size in [
            (1360.0, 680.0),
            (1360.0, 720.0),
            (1600.0, 960.0),
            (1920.0, 1080.0),
        ] {
            let rig = Rig::new(size, |state| {
                state.library_visible = true;
                state.fx_visible = true;
            });
            let transport_btn = rig.rect("deck-0-loop-double");
            let pitch_btn = rig.rect("pitch-range-0");
            assert!(
                (transport_btn[1] - pitch_btn[1]).abs() <= 0.5
                    && (transport_btn[3] - pitch_btn[3]).abs() <= 0.5,
                "at {size:?}: pitch-range-0 {pitch_btn:?} must match deck-0-loop-double {transport_btn:?}"
            );
            let key_btn = rig.rect("dj-deck-0-key-lock");
            let zoom_knob = rig.rect("dj-deck-0-zoom");
            assert!(
                zoom_knob[1] >= key_btn[1] + key_btn[3] + 2.5,
                "at {size:?}: zoom {zoom_knob:?} must stay clear of KEY {key_btn:?}"
            );
            let cue_mix = rig.rect("dj-master-cue-mix");
            let cue_split = rig.rect("dj-master-cue-split");
            assert!(
                cue_split[1] >= cue_mix[1] + cue_mix[3] + 1.5,
                "at {size:?}: SPLIT {cue_split:?} must not clip CUE MIX {cue_mix:?}"
            );
        }
    }
}
