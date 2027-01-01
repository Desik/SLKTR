//! Reusable rack controls. These are intentionally local to SLKTR rather than generic
//! toolkit widgets: the fader and knob gestures are part of the instrument's feel.
//!
//! Every control is matte hardware: sharp housings, a single silkscreen hairline and a
//! backlit LED only when the control is active.

use super::audio_settings::{AudioRoutingUiState, BUFFER_SIZES, STANDARD_RATES, rate_label};
pub(super) use super::icons::{MINUS as MINUS_ICON, PLUS as PLUS_ICON};
use super::learn::{KeyModeControl, LearnControl};
use super::theme::{
    DROPDOWN_MAX_ROWS, DROPDOWN_PAD, DROPDOWN_ROW_H, HARDWARE_RADIUS, ICON_SM, Palette, TYPE_KNOB,
    TYPE_VALUE,
};
use super::tooltip::{Text, TooltipExt, tr};
use crate::State;
use crate::autodj::CrossfadeDirection;
use crate::midi::mapping::MidiAction;
use crate::params::{
    GAIN_UNITY_FADER, IsolatorMode, ParamId, ParamStore, band_fader_from_db, band_fader_to_db,
    band_knob_from_db, band_knob_to_db, channel_fader_from_db, channel_fader_to_db, format_gain_db,
};
use crate::preset::{ModuleKind, Theme};
use crate::{
    AudioMatrixSlot, DropdownAction, DropdownId, PhonesMenuChoice, SoundPresetChoice,
    sound_preset_labels,
};
use rune::{
    Color, Cursor, Drag, El, Live, LiveText, Phase, ScrollSpec, TextStyle, WheelEvent, col, el,
    row, text,
};
use slktr_core::actions::ActionId;
use slktr_core::audio::dvs::{DvsMode, TimecodeId};
use slktr_core::audio::routing::ChannelPair;
use slktr_core::i18n::TextKey;
use slktr_core::i18n::control_name;
use slktr_core::tooltips::{Locale, TooltipId, tooltip_for};
pub(crate) use slktr_ui::button::ChevronDirection;
use slktr_ui::button::{chevron, power_button_face};
pub(super) use slktr_ui::button::{
    deck_button_colors, down_chevron, labeled_icon_button, labeled_icon_button_trailing,
};
use slktr_ui::crossfader::{
    CROSSFADER_GAP, CROSSFADER_SLIDER_H, CROSSFADER_TOTAL_W, CROSSFADER_WIDGET_H,
    crossfader_side_button_face, crossfader_thumb_rect, crossfader_track_children,
    crossfader_travel,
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
use slktr_ui::pill::{
    DropdownFace, DropdownTrigger, FavoriteMark, MenuMarker, MenuRow, PresetPill,
    dropdown_trigger as dropdown_face, favorite_toggle, menu_row, preset_pill,
};
pub(super) use slktr_ui::popover::{popover_divider, popover_section_header};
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
    let accessible_label = format!(
        "{}: {full_value}",
        dropdown_label(id).get(state.settings.locale)
    );
    let (value, tweaked) = match full_value.strip_suffix(" *") {
        Some(value) => (value.to_owned(), true),
        None => (full_value.clone(), false),
    };
    let wide = state.window_size()[0] >= 1480.0;
    preset_pill(
        p,
        PresetPill {
            value_key: Some(format!("fx-preset-pill-label-{}", module.key())),
            glyph_key: Some(format!("fx-preset-pill-glyph-{}", module.key())),
            edited: tweaked,
            open,
            wide,
            ..PresetPill::new(
                format!("dropdown-trigger-{}", id.index()),
                accessible_label,
                value,
                accent,
            )
        },
    )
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
        let notches = if event.momentum || state.wheel_edits_blocked() || state.key_mode {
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
    param_tooltip(power_button_face(p, key, title, enabled, accent), id)
        .on_press(move |state: &mut State| state.toggle_param(id))
}

/// A tooltip that names the current choice and explains it with `id`'s localized text.
fn named_tooltip(element: El, title: Text, id: TooltipId) -> El {
    let detail = |locale| tooltip_for(id, locale).detail;
    element.text_tooltip(title, Some(tr(detail(Locale::En), detail(Locale::Es))))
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
        ParamId::MIC_ENABLED => Tip::MixerMicPower,
        ParamId::MIC_GAIN_DB => Tip::MixerMicGain,
        ParamId::MIC_HPF_HZ => {
            return element.tooltip_with_note(Tip::MixerMicTone, tr("Low cut", "Corte de graves"));
        }
        ParamId::MIC_EQ_LOW_DB => {
            return element.tooltip_with_note(Tip::MixerMicTone, tr("Low tone", "Tono grave"));
        }
        ParamId::MIC_EQ_HIGH_DB => {
            return element.tooltip_with_note(Tip::MixerMicTone, tr("High tone", "Tono agudo"));
        }
        ParamId::MIC_ECHO_SEND => {
            return element.tooltip_with_note(Tip::MixerMicFxSend, tr("Echo", "Eco"));
        }
        ParamId::MIC_REVERB_SEND => {
            return element.tooltip_with_note(Tip::MixerMicFxSend, tr("Reverb", "Reverb"));
        }
        ParamId::MIC_PITCH_ST => Tip::MixerMicPitch,
        ParamId::MIC_VOICE_FILTER => Tip::MixerMicVoice,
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
        ParamId::FILTER_DRIVE => Tip::FxDubFilterDrive,
        ParamId::FILTER_LFO_RATE_HZ => Tip::FxDubFilterLfoRate,
        ParamId::FILTER_LFO_DEPTH => Tip::FxDubFilterLfoDepth,
        ParamId::FILTER_MIX => Tip::FxDubFilterMix,
        ParamId::AUX_PUNCH_ENABLED => Tip::FxAuxPunch,
        ParamId::SIREN_PITCH_HZ => Tip::FxDubSirenFreq,
        ParamId::SIREN_RATE_HZ => Tip::FxDubSirenRate,
        ParamId::SIREN_DEPTH => Tip::FxDubSirenDepth,
        _ => return element.text_tooltip(control_name(id), None),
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
        let band = mode.band_label(band);
        let note = tr(format!("Band: {band}"), format!("Banda: {band}"));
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
    let value = id.spec().denormalize(position);
    // The Mic pitch control lands on whole semitones; MIDI and automation stay continuous.
    if id == ParamId::MIC_PITCH_ST {
        return value.round() + 0.0;
    }
    value
}

/// The next Mic pitch for a wheel turn: at least one whole semitone, from the nearest one.
fn pitch_wheel_step(current: f32, notches: f32) -> f32 {
    let spec = ParamId::MIC_PITCH_ST.spec();
    let steps = notches.abs().round().max(1.0) * notches.signum();
    (current.round() + steps).clamp(spec.min, spec.max) + 0.0
}

fn mic_pitch_text(value: f32) -> String {
    let whole = value.round() + 0.0;
    if (value - whole).abs() >= 0.05 {
        format!("{value:+.1} st")
    } else if whole == 0.0 {
        "0 st".to_owned()
    } else {
        format!("{whole:+.0} st")
    }
}

/// The readout of a parameter in the app's knobs and faders.
fn param_text(id: ParamId, value: f32) -> String {
    if id == ParamId::MIC_PITCH_ST {
        mic_pitch_text(value)
    } else {
        id.spec().format(value)
    }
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
        if id == ParamId::MIC_PITCH_ST {
            return self.wheel_edit(move |state, notches| {
                let current = state.param(id);
                let next = pitch_wheel_step(current, notches);
                let changed = next != current;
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
            let notches = if event.momentum || state.wheel_edits_blocked() || state.key_mode {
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
        move |value| param_text(id, value),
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
                | ParamId::MIC_PITCH_ST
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
    bind_param_control(control, state, key, caption, id, 0.0)
}

/// [`bind_param_knob`] where a horizontal drag also turns the value, scaled by `sideways`.
fn bind_param_control(
    control: El,
    state: &State,
    key: impl Into<String>,
    caption: impl Into<String>,
    id: ParamId,
    sideways: f32,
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
            let next = (drag.data + (drag.dx * sideways - drag.dy) / 150.0).clamp(0.0, 1.0);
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
    let p = &state.active_palette;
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
    let p = &state.active_palette;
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
    let p = &state.active_palette;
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
        .label(TextKey::UiDeckGain.with(
            state.settings.locale,
            &[(if deck == 0 { "A" } else { "B" }), mode.band_label(index)],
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
    let p = &state.active_palette;
    let clip = state.clip_hold_lr[ch];
    let clip_label = if ch == 0 {
        TextKey::UiResetLeftMasterClipHold.text(state.settings.locale)
    } else {
        TextKey::UiResetRightMasterClipHold.text(state.settings.locale)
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
        .text_tooltip(
            tr(
                clip_label,
                if ch == 0 {
                    "Borrar el aviso de saturación izquierdo del máster"
                } else {
                    "Borrar el aviso de saturación derecho del máster"
                },
            ),
            Some(tr(
                "Clear the clip warning light.",
                "Apaga la luz de saturación.",
            )),
        )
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
    crossfader_side_button_face(
        p,
        key,
        letter,
        label,
        active,
        accent,
        hidden_fader.is_some(),
    )
    .tooltip_with_note(TooltipId::MixerCrossfader, note)
    .on_press(move |state: &mut State| on_press(state))
}

pub(super) fn crossfader_widget(state: &State) -> El {
    let p = &state.active_palette;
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
        .label(TextKey::UiCrossfaderMinusOneDeckATo.text(locale))
        .focusable(true)
        .size(travel, slider_h)
        .shrink_by(0.0)
        .cursor(Cursor::Pointer)
        .on_drag(|state: &mut State, drag: &mut Drag, _| {
            // MIDI Learn only arms the control; it must not take over from AutoDJ.
            if state.arm_learn(ParamId::CROSSFADER) {
                return;
            }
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
            TextKey::UiAutoCrossfadeA.text(locale),
            a_active,
            p.deck_a,
            a_hidden,
            |state| {
                // Only the fader track arms the crossfader in MIDI Learn.
                if !state.learn.active() {
                    state.start_auto_crossfade(-1.0);
                }
            },
        ))
        .child(center)
        .child(crossfader_side_button(
            p,
            locale,
            "crossfader-b",
            "B",
            TextKey::UiAutoCrossfadeB.text(locale),
            b_active,
            p.deck_b,
            b_hidden,
            |state| {
                // Only the fader track arms the crossfader in MIDI Learn.
                if !state.learn.active() {
                    state.start_auto_crossfade(1.0);
                }
            },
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
        DropdownId::AudioRate | DropdownId::AudioBuffer | DropdownId::AudioPair(_) => {
            state.dropdown_anchor(id)[2].max(100.0)
        }
        DropdownId::DvsFormat(_) => 170.0,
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
        ModuleKind::Mic => p.violet,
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
        DropdownId::AudioMatrix(_)
        | DropdownId::AudioRate
        | DropdownId::AudioBuffer
        | DropdownId::AudioPair(_) => p.deck_a,
        DropdownId::DvsFormat(0) => p.deck_a,
        DropdownId::DvsFormat(_) => p.deck_b,
    }
}

fn dropdown_label(id: DropdownId) -> Text {
    tr(dropdown_name(id), dropdown_name_es(id))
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
        DropdownId::ModulePreset(ModuleKind::Mic) => "Microphone preset",
        DropdownId::DvsMode(0) => "Deck A DVS mode",
        DropdownId::DvsMode(_) => "Deck B DVS mode",
        DropdownId::MidiPreset => "MIDI preset",
        DropdownId::AudioMatrix(slot) => slot.caption(),
        DropdownId::AudioRate => "Sample rate",
        DropdownId::AudioBuffer => "Buffer size",
        DropdownId::AudioPair(AudioMatrixSlot::Master) => "Master channel pair",
        DropdownId::AudioPair(AudioMatrixSlot::Cue) => "Phones channel pair",
        DropdownId::AudioPair(AudioMatrixSlot::Booth) => "Booth channel pair",
        DropdownId::AudioPair(AudioMatrixSlot::DeckA) => "Deck A input channels",
        DropdownId::AudioPair(AudioMatrixSlot::DeckB) => "Deck B input channels",
        DropdownId::AudioPair(AudioMatrixSlot::Mic) => "Mic input channels",
        DropdownId::DvsFormat(0) => "Deck A timecode vinyl",
        DropdownId::DvsFormat(_) => "Deck B timecode vinyl",
    }
}

/// The Spanish of [`dropdown_name`].
fn dropdown_name_es(id: DropdownId) -> &'static str {
    match id {
        DropdownId::Output => "Salida máster",
        DropdownId::PhonesOutput => "Salida de auriculares",
        DropdownId::Skin => "Tema",
        DropdownId::SoundPreset => "Preajuste de sonido",
        DropdownId::SampleKit => "Preajuste de samples",
        DropdownId::DeckInput(0) => "Entrada del plato A",
        DropdownId::DeckInput(_) => "Entrada del plato B",
        DropdownId::MicInput => "Entrada de micrófono",
        DropdownId::ModulePreset(ModuleKind::Siren) => "Preajuste de dub siren",
        DropdownId::ModulePreset(ModuleKind::Echo) => "Preajuste de eco de cinta",
        DropdownId::ModulePreset(ModuleKind::Reverb) => "Preajuste de reverb",
        DropdownId::ModulePreset(ModuleKind::Filter) => "Preajuste de filtro dub",
        DropdownId::ModulePreset(ModuleKind::Mic) => "Preajuste de micrófono",
        DropdownId::DvsMode(0) => "Modo DVS del plato A",
        DropdownId::DvsMode(_) => "Modo DVS del plato B",
        DropdownId::MidiPreset => "Preajuste MIDI",
        DropdownId::AudioMatrix(AudioMatrixSlot::Master) => "Máster",
        DropdownId::AudioMatrix(AudioMatrixSlot::Cue) => "Auriculares",
        DropdownId::AudioMatrix(AudioMatrixSlot::Booth) => "Cabina",
        DropdownId::AudioMatrix(AudioMatrixSlot::DeckA) => "Entrada del plato A",
        DropdownId::AudioMatrix(AudioMatrixSlot::DeckB) => "Entrada del plato B",
        DropdownId::AudioMatrix(AudioMatrixSlot::Mic) => "Entrada de micrófono",
        DropdownId::AudioRate => "Frecuencia de muestreo",
        DropdownId::AudioBuffer => "Tamaño del búfer",
        DropdownId::AudioPair(AudioMatrixSlot::Master) => "Par de canales del máster",
        DropdownId::AudioPair(AudioMatrixSlot::Cue) => "Par de canales de auriculares",
        DropdownId::AudioPair(AudioMatrixSlot::Booth) => "Par de canales de cabina",
        DropdownId::AudioPair(AudioMatrixSlot::DeckA) => "Canales de entrada del plato A",
        DropdownId::AudioPair(AudioMatrixSlot::DeckB) => "Canales de entrada del plato B",
        DropdownId::AudioPair(AudioMatrixSlot::Mic) => "Canales de entrada del micrófono",
        DropdownId::DvsFormat(0) => "Vinilo de timecode del plato A",
        DropdownId::DvsFormat(_) => "Vinilo de timecode del plato B",
    }
}

fn dropdown_value(state: &State, id: DropdownId) -> String {
    match id {
        DropdownId::Output => state.output_device_label(),
        DropdownId::PhonesOutput => state.phones_output_label(),
        DropdownId::DeckInput(deck) => state.deck_input_device_name(deck),
        DropdownId::MicInput => state.mic_input_device_name(),
        DropdownId::Skin => state.active_skin_name.clone(),
        DropdownId::SoundPreset => state.sound_preset_label(),
        DropdownId::SampleKit => {
            if state.sample_loads.kit_is_loading() {
                TextKey::UiLoadingCaps
                    .text(state.settings.locale)
                    .to_owned()
            } else if let Some(index) = state.sample_kit {
                crate::sample_kit::KITS[index].0.to_owned()
            } else if let Some(name) = state.custom_sample_kit_name.as_deref() {
                name.to_owned()
            } else if state.sample_names.iter().any(|name| !name.is_empty()) {
                TextKey::UiCustomCaps.text(state.settings.locale).to_owned()
            } else {
                TextKey::UiPresetCaps.text(state.settings.locale).to_owned()
            }
        }
        DropdownId::ModulePreset(module) => state.module_preset_label(module),
        DropdownId::DvsMode(deck) => dvs_mode_label(state.dvs_settings(deck).mode).to_owned(),
        DropdownId::MidiPreset => state.midi_host.active_preset.clone(),
        DropdownId::AudioMatrix(slot) => state
            .audio_routing_ui
            .device_caption(slot)
            .get(state.settings.locale)
            .to_owned(),
        DropdownId::AudioRate => rate_label(state.audio_routing_ui.draft_rate()),
        DropdownId::AudioBuffer => state.audio_routing_ui.draft.buffer_frames.map_or_else(
            || TextKey::UiAuto.text(state.settings.locale).to_owned(),
            |frames| format!("{frames} smp"),
        ),
        DropdownId::AudioPair(slot) => {
            AudioRoutingUiState::route(&state.audio_routing_ui.draft, slot).map_or_else(
                || "--".to_owned(),
                |(_, pair)| pair_label(state.settings.locale, slot, pair),
            )
        }
        DropdownId::DvsFormat(deck) => {
            super::dvs_scope::format_caption(state.dvs_settings(deck).format).to_owned()
        }
    }
}

/// Unified elevated shell for header popovers (`AUTO`, `MIX`, `Settings`).
pub(super) fn popover_shell(key: &'static str, p: &Palette, width: f32) -> El {
    slktr_ui::popover::popover_shell::<State>(key, p, width)
}

fn pair_label(locale: Locale, slot: AudioMatrixSlot, pair: ChannelPair) -> String {
    let way = if slot.is_input() {
        TextKey::UiIn.text(locale)
    } else {
        TextKey::UiOut.text(locale)
    };
    format!("{way} {}/{}", pair.first + 1, pair.first + 2)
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
    let label = format!(
        "{}: {full_value}",
        dropdown_label(id).get(state.settings.locale)
    );
    let title = tr(
        format!("{}: {full_value}", dropdown_name(id)),
        format!("{}: {full_value}", dropdown_name_es(id)),
    );
    let (value, tweaked) = match full_value.strip_suffix(" *") {
        Some(value) => (value.to_owned(), true),
        None => (full_value, false),
    };
    let input = matches!(id, DropdownId::DeckInput(_) | DropdownId::MicInput);
    let face = match id {
        DropdownId::SoundPreset => DropdownFace::Preset {
            caption: TextKey::UiPresetCaps.text(state.settings.locale).to_owned(),
            compact: state.window_size()[0] < super::FULL_HEADER_WIDTH,
        },
        DropdownId::Skin => {
            let [a, b, c, d] = p.band_colors;
            DropdownFace::Swatches([p.bg, a, b, c, d])
        }
        _ => DropdownFace::Value {
            value: value.clone(),
            edited: tweaked,
            input,
        },
    };
    let face_builder = if id.is_settings() {
        slktr_ui::pill::settings_dropdown_trigger
    } else {
        dropdown_face
    };
    let trigger = face_builder(
        p,
        DropdownTrigger {
            key: format!("dropdown-trigger-{}", id.index()),
            label: label.clone(),
            open,
            accent,
            recessed: false,
            face,
        },
    )
    .on_press(move |state: &mut State| {
        state.toggle_dropdown(id);
    })
    .on_layout(move |state: &mut State, rect: [f32; 4]| {
        state.set_dropdown_anchor(id, rect);
    });
    // Long device and preset names are cut off on the trigger, so the tooltip spells them out.
    match id {
        DropdownId::SoundPreset => trigger.tooltip_with_note(TooltipId::PresetMenu, value.clone()),
        DropdownId::Skin => {
            let note = match state.settings.keybinds.format_label(ActionId::CycleSkin) {
                Some(key) => tr(
                    format!("{value}\n{key} switches to the next skin."),
                    format!("{value}\n{key} cambia al siguiente tema."),
                ),
                None => Text::from(value.clone()),
            };
            trigger.tooltip_with_note(TooltipId::ThemeToggle, note)
        }
        DropdownId::ModulePreset(_) | DropdownId::DvsMode(_) | DropdownId::MidiPreset => {
            trigger.text_tooltip(title, None)
        }
        DropdownId::SampleKit => named_tooltip(trigger, title, TooltipId::SamplerBank),
        DropdownId::Output
        | DropdownId::PhonesOutput
        | DropdownId::DeckInput(_)
        | DropdownId::MicInput
        | DropdownId::AudioMatrix(_) => {
            named_tooltip(trigger, title, TooltipId::AudioSettingsDevice)
        }
        DropdownId::AudioRate => named_tooltip(trigger, title, TooltipId::AudioSettingsSampleRate),
        DropdownId::AudioBuffer => {
            named_tooltip(trigger, title, TooltipId::AudioSettingsBufferSize)
        }
        DropdownId::AudioPair(_) => {
            named_tooltip(trigger, title, TooltipId::AudioSettingsChannelPair)
        }
        DropdownId::DvsFormat(_) => named_tooltip(trigger, title, TooltipId::DvsScopeFormatSelect),
    }
}

fn dropdown_options(state: &State, id: DropdownId) -> Vec<MenuOption> {
    let mut options = Vec::new();
    match id {
        DropdownId::Output => {
            let current = state.settings.output_device.as_deref();
            options.push(MenuOption {
                label: TextKey::UiSystemDefault
                    .text(state.settings.locale)
                    .to_owned(),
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
                label: TextKey::UiOffSplit.text(state.settings.locale).to_owned(),
                action: DropdownAction::SelectPhonesOutput(PhonesMenuChoice::Off),
                active: current.is_off(),
                swatches: None,
            });
            if state.main_ch34_available {
                options.push(MenuOption {
                    label: TextKey::UiPhonesMain.text(state.settings.locale).to_owned(),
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
                label: TextKey::UiSystemDefault
                    .text(state.settings.locale)
                    .to_owned(),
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
                label: TextKey::UiSystemDefault
                    .text(state.settings.locale)
                    .to_owned(),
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
                        active: state.settings.effective_skin_id() == theme.key(),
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
                sound_preset_labels()
                    .iter()
                    .enumerate()
                    .map(|(index, label)| MenuOption {
                        label: label.clone(),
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
                        TextKey::UiUser.text(state.settings.locale).to_owned()
                    } else {
                        TextKey::UiUser2.with(state.settings.locale, &[&name.to_string()])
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
            options.extend(
                state
                    .audio_routing_ui
                    .dropdown_options(slot)
                    .into_iter()
                    .enumerate()
                    .map(|(index, (label, active))| MenuOption {
                        label: label.get(state.settings.locale).to_owned(),
                        action: DropdownAction::SelectAudioMatrixDevice { slot, index },
                        active,
                        swatches: None,
                    }),
            );
        }
        DropdownId::AudioRate => {
            let ui = &state.audio_routing_ui;
            let current = ui.draft_rate();
            options.extend(
                STANDARD_RATES
                    .into_iter()
                    .filter(|rate| ui.rate_blocked_reason(*rate, current).is_none())
                    .map(|rate| MenuOption {
                        label: rate_label(rate),
                        action: DropdownAction::SelectAudioRate(rate),
                        active: rate == current,
                        swatches: None,
                    }),
            );
        }
        DropdownId::AudioBuffer => {
            let ui = &state.audio_routing_ui;
            let device = ui.device(AudioMatrixSlot::Master);
            let min = device.and_then(|device| device.buffer_frames_min);
            let max = device.and_then(|device| device.buffer_frames_max);
            options.extend(
                BUFFER_SIZES
                    .into_iter()
                    .filter(|frames| {
                        min.is_none_or(|min| *frames >= min) && max.is_none_or(|max| *frames <= max)
                    })
                    .map(|frames| MenuOption {
                        label: format!("{frames} smp"),
                        action: DropdownAction::SelectAudioBuffer(frames),
                        active: ui.draft.buffer_frames == Some(frames),
                        swatches: None,
                    }),
            );
        }
        DropdownId::AudioPair(slot) => {
            let ui = &state.audio_routing_ui;
            let current = AudioRoutingUiState::route(&ui.draft, slot).map(|(_, pair)| pair);
            if current.is_some() {
                options.extend(ui.pair_options(slot).into_iter().map(|pair| MenuOption {
                    label: pair_label(state.settings.locale, slot, pair),
                    action: DropdownAction::SelectAudioPair { slot, pair },
                    active: current == Some(pair),
                    swatches: None,
                }));
            }
        }
        DropdownId::DvsFormat(deck) => {
            let wanted = state.dvs_settings(deck).format;
            options.extend(TimecodeId::ALL.iter().copied().map(|format| MenuOption {
                label: super::dvs_scope::format_caption(format).to_owned(),
                action: DropdownAction::SelectDvsFormat { deck, format },
                active: format == wanted,
                swatches: None,
            }));
        }
    }
    options
}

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
    let key = match dvs {
        Some((deck, mode)) => format!("dj-deck-{deck}-dvs-{}", dvs_mode_slug(mode)),
        None => format!("dropdown-row-{}-{index}", id.index()),
    };
    let accessible = match dvs {
        Some((_, mode)) => TextKey::UiDvsMode.with(state.settings.locale, &[dvs_mode_label(mode)]),
        None => label.clone(),
    };
    let marker = match swatches {
        Some(colors) => MenuMarker::Swatches(colors),
        None => MenuMarker::Dot,
    };
    let row_builder = if id.is_settings() {
        slktr_ui::pill::settings_menu_row
    } else {
        menu_row
    };
    let face = row_builder(
        p,
        MenuRow {
            text: label.clone(),
            compact: dvs.is_some(),
            marker: (module_preset.is_none()).then_some(marker),
            ..MenuRow::new(key, accessible, label.clone(), active, accent)
        },
    )
    .on_press(move |state: &mut State, tx: &mut rune::Tx| state.select_dropdown(action, tx));
    let face = match dvs {
        Some((deck, mode)) => face
            .tooltip(dvs_mode_tooltip(mode))
            .learn_press(state, MidiAction::DeckDvsMode { deck, mode })
            .key_mode_press(
                state,
                ActionId::DeckDvsMode {
                    deck: deck as u8,
                    mode,
                },
            ),
        None => face.dynamic_tooltip(label.clone(), None),
    };
    let Some((module, preset_index)) = module_preset else {
        return face.w_full();
    };
    let favorites = state.fx_preset_favorites(module);
    let favorite_slot = favorites.iter().position(|&index| index == preset_index);
    let starred = favorite_slot.is_some();
    let max_favs = module.max_favorites();
    let can_star = starred || favorites.len() < max_favs;
    let (star_title, star_spanish) = if starred {
        ("Remove favorite", "Quitar de favoritos")
    } else if can_star {
        ("Favorite", "Favorito")
    } else {
        ("Favorites full", "Favoritos llenos")
    };
    let mark = match favorite_slot {
        Some(slot) => FavoriteMark::Number(slot + 1),
        None => FavoriteMark::Star {
            available: can_star,
        },
    };
    let star_btn = favorite_toggle(
        p,
        format!("dropdown-star-{}-{preset_index}", module.key()),
        tr(star_title, star_spanish).get(state.settings.locale),
        mark,
        accent,
    )
    .text_tooltip(tr(star_title, star_spanish), None)
    .on_press(move |state: &mut State| {
        state.toggle_fx_preset_favorite(module, preset_index);
    });
    row()
        .w_full()
        .h(DROPDOWN_ROW_H)
        .min_h(DROPDOWN_ROW_H)
        .items_center()
        .gap(2.0)
        .child(face.grow(1.0).min_w(0.0))
        .child(star_btn)
}

/// The open hardware menu, if any. The root overlay owns positioning; this only builds the
/// surface and reports the width/height it must reserve for flipping.
pub(crate) fn dropdown_menu(state: &State) -> Option<DropdownMenu> {
    let id = state.dropdown_open()?;
    let p = &state.active_palette;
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
    fn wheel_moves_controls_by_their_own_law_and_stops_at_unity() {
        // Wheel steps scale with shift and clamp.
        {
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

        // Wheel moves each kind of control through its own law.
        {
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

        // Mic, FX and LIVE controls. Both high-pass knobs jump between OFF and 20 Hz.
        {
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

        // Wheel stops at zero db on trim and band knobs.
        {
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

    #[test]
    fn wheel_is_gated_and_never_scrolls_the_console() {
        // Nothing covers the knobs during MIDI Learn, so every one is tried there. Each other block
        // is tried on one knob per panel.
        {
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
                        s.open_settings(crate::ui::settings::SettingsTab::Library);
                    },
                    State::close_settings,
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
                knobs.retain(|(key, _)| {
                    ["dj-deck-0-gain", "mic-gain", "echo-saturation"].contains(key)
                });
                rig.0.update(|state, _| close(state));
                assert!(!rig.0.state.wheel_edits_blocked(), "{block} closed");
            }
        }

        // Wheel over a knob never scrolls the console.
        {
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
    }

    #[test]
    fn channel_volume_stays_shared_and_recoverable() {
        // Vol knob and bay fader share one channel fader.
        {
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

        // Hidden low volume warns and a double tap on vol restores it.
        {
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
    }
}
