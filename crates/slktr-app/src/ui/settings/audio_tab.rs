//! Audio Routing: backend and device, rate and buffer, booth trim, split-mono cueing, and the
//! channel pair of every output bus and capture slot.

#![forbid(unsafe_code)]

use super::{SettingsTab, hairline, pane, section_title};
use crate::audio::capture::CaptureState;
use crate::ipc_host::AudioEngineState;
use crate::ui::audio_settings::{AudioRoutingUiState, Slot, buffer_hint, rate_mismatch_note};
use crate::ui::controls::{dropdown_trigger, wheel_notches};
use crate::ui::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono};
use crate::ui::tooltip::TooltipExt;
use crate::{DropdownId, State};
use rune::{Cursor, Drag, El, Phase, Tx, WheelEvent, col, el, row};
use slktr_core::asio_detect::{
    ASIO4ALL_URL, AudioBackend, FLEXASIO_URL, SLKTR_ASIO_GUIDE_URL, asio_status_copy,
};
use slktr_core::audio::track::ENGINE_RATE;
use slktr_core::i18n::reason;
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_ipc::protocol::{AudioStatusResult, HotplugState};
use slktr_ui::badge::{Badge, badge};
use slktr_ui::button::{TextButton, TextButtonColors, text_button};
use slktr_ui::pill::{DeviceButton, device_button as device_face};
use slktr_ui::settings::{ToggleSwitchSpec, toggle_switch};

const FIELD_H: f32 = 24.0;
/// Columns of a routing row: bus name, device (takes the rest) and channel pair.
const BUS_W: f32 = 96.0;
const PAIR_W: f32 = 84.0;
/// The booth trim the slider covers. The engine tops out at +6 dB.
const BOOTH_MIN_DB: f32 = -24.0;
const BOOTH_MAX_DB: f32 = 6.0;
const BOOTH_STEP_DB: f32 = 0.5;
const SLIDER_W: f32 = 110.0;

fn button(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    primary: bool,
    enabled: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let accent = p.deck_a;
    let face = text_button(
        TextButton {
            height: Some(FIELD_H),
            min_height: Some(FIELD_H),
            pad_x: 9.0,
            font: TYPE_BUTTON_SMALL,
            weight: if primary { 700.0 } else { 500.0 },
            press_on_return: true,
            disabled: !enabled,
            disabled_opacity: 0.4,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: if primary { accent } else { p.panel_hi },
            border: Some(if primary { accent } else { p.line }),
            ink: if primary { p.bg } else { p.muted },
            hover_fill: Some(if primary {
                accent.alpha(0.86)
            } else {
                p.control_hover
            }),
            hover_border: Some(if primary {
                accent
            } else {
                p.control_hover_line
            }),
            press_fill: Some(if primary { accent.alpha(0.82) } else { p.well }),
        },
    );
    if enabled {
        face.on_press(move |state: &mut State| on_press(state))
    } else {
        face
    }
}

fn device_button(state: &State, p: &Palette, ui: &AudioRoutingUiState, slot: Slot) -> El {
    let locale = state.settings.locale;
    let id = DropdownId::AudioMatrix(slot);
    let caption = ui.device_caption(slot);
    let caption = caption.get(locale);
    device_face(
        p,
        DeviceButton {
            key: format!("audio-settings-{}-device", slot.id()),
            label: say::SettingsAudioSlotDevice {
                slot: slot.name().get(locale),
                device: caption,
            }
            .with(locale),
            value: caption.to_owned(),
            open: state.dropdown_is_open(id),
            off: AudioRoutingUiState::route(&ui.draft, slot).is_none(),
            accent: p.deck_a,
        },
    )
    .tooltip_with_note(TooltipId::AudioSettingsDevice, caption)
    .on_press(move |state: &mut State| {
        state.toggle_dropdown(id);
    })
    .on_layout(move |state: &mut State, rect: [f32; 4]| {
        state.set_dropdown_anchor(id, rect);
    })
}

/// One segment of the `WASAPI | ASIO` backend switch. A locked segment says why in its tooltip.
#[allow(clippy::too_many_arguments)]
fn backend_segment(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    accessible: &'static str,
    active: bool,
    tooltip: TooltipId,
    locked: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let face = text_button(
        TextButton {
            label: accessible.to_owned(),
            height: Some(20.0),
            min_height: Some(20.0),
            pad_x: 7.0,
            font: TYPE_META,
            weight: if active { 700.0 } else { 500.0 },
            mono: true,
            checked: Some(active),
            press_on_return: true,
            disabled: locked,
            disabled_opacity: 0.45,
            ..TextButton::new(key, caption)
        },
        TextButtonColors {
            fill: if active { p.deck_a } else { p.panel_hi },
            border: Some(if active { p.deck_a } else { p.line }),
            ink: if active { p.bg } else { p.muted },
            hover_fill: Some(if active { p.deck_a } else { p.control_hover }),
            hover_border: Some(if active {
                p.deck_a
            } else {
                p.control_hover_line
            }),
            press_fill: Some(if active { p.deck_a.alpha(0.82) } else { p.well }),
        },
    );
    if locked {
        return face.tooltip(tooltip);
    }
    face.on_press(move |state: &mut State| on_press(state))
        .tooltip(tooltip)
}

/// Compact `WASAPI | ASIO` switch on the backend row, with `ASIO SDK` when both ASIO backends are
/// compiled in. ASIO is locked in WASAPI-only builds.
fn backend_switcher(
    locale: Locale,
    p: &Palette,
    ui: &AudioRoutingUiState,
    compiled: &[AudioBackend],
) -> El {
    let wasapi = backend_segment(
        p,
        "audio-settings-backend-wasapi",
        "WASAPI",
        TextKey::SettingsAudioWasapiAudioBackend.text(locale),
        ui.backend == AudioBackend::Wasapi,
        TooltipId::AudioBackendWasapi,
        false,
        |state| state.edit_audio_settings(|ui| ui.set_backend(AudioBackend::Wasapi)),
    );
    let mut asio = compiled.iter().copied().filter(|backend| backend.is_asio());
    // The only ASIO backend of a build is simply called ASIO.
    let first = asio.next();
    let primary = first.unwrap_or(AudioBackend::AsioNew);
    let asio_segment = backend_segment(
        p,
        "audio-settings-backend-asio",
        "ASIO",
        if first.is_some() {
            TextKey::SettingsAudioAsioAudioBackend.text(locale)
        } else {
            TextKey::SettingsAudioAsioAudioBackendUnavailableInThis.text(locale)
        },
        ui.backend == primary,
        if first.is_some() {
            TooltipId::AudioBackendAsio
        } else {
            TooltipId::AudioBackendAsioLocked
        },
        first.is_none(),
        move |state| state.edit_audio_settings(|ui| ui.set_backend(primary)),
    );
    let sdk_segment = asio.next().map(|sdk| {
        backend_segment(
            p,
            "audio-settings-backend-asio-sdk",
            sdk.caption(),
            TextKey::SettingsAudioAsioAudioBackendThroughTheSteinberg.text(locale),
            ui.backend == sdk,
            TooltipId::AudioBackendAsioSdk,
            false,
            move |state| state.edit_audio_settings(|ui| ui.set_backend(sdk)),
        )
    });
    row()
        .key("audio-settings-backend")
        .shrink_by(0.0)
        .items_center()
        .gap(2.0)
        .px(2.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(wasapi)
        .child(asio_segment)
        .children(sdk_segment)
}

fn asio_section(p: &Palette, state: &State) -> El {
    let locale = state.settings.locale;
    let probe = state.asio_probe();
    let probing = state.asio_probing();
    let drivers: Vec<&str> = probe.map_or_else(Vec::new, |snapshot| {
        snapshot
            .drivers
            .iter()
            .map(|driver| driver.name.as_str())
            .collect()
    });
    let copy = asio_status_copy(probe, probing);
    let status = copy.badge;
    let status_hint = copy.summary;
    let status_ink = match status.en() {
        "WINDOWS ONLY" => p.dim,
        "SCANNING" => p.muted,
        "ASIO READY" | "ASIO READY (SDK)" => p.green,
        _ => p.amber,
    };
    let show_install_links = copy.show_driver_links;

    let drivers_text = if probing || probe.is_none() {
        TextKey::SettingsAudioScanning.text(locale).to_owned()
    } else if drivers.is_empty() {
        TextKey::AudioNoAsio.text(locale).to_owned()
    } else {
        drivers.join(" · ")
    };
    let drivers_ink = if probing || drivers.is_empty() {
        p.muted
    } else {
        p.ink
    };

    let asio_chip = |key: &'static str,
                     caption: &'static str,
                     enabled: bool,
                     tooltip: TooltipId,
                     on_press: fn(&mut State)| {
        el().key(key)
            .role("button")
            .label(caption)
            .tooltip(tooltip)
            .focusable(enabled)
            .press_on_return()
            .h(FIELD_H)
            .min_h(FIELD_H)
            .px(8.0)
            .shrink_by(0.0)
            .center()
            .radius(HARDWARE_RADIUS)
            .fill(p.panel_hi)
            .border(1.0, p.line)
            .hover_fill(if enabled { p.control_hover } else { p.panel_hi })
            .hover_border(if enabled {
                p.control_hover_line
            } else {
                p.line
            })
            .cursor(if enabled {
                Cursor::Pointer
            } else {
                Cursor::Default
            })
            .on_press(move |state: &mut State| {
                if enabled {
                    on_press(state);
                }
            })
            .child(label(
                caption,
                TYPE_BUTTON_SMALL,
                500.0,
                if enabled { p.ink } else { p.dim },
            ))
    };

    let build_actions = |full_width: bool| {
        let mut actions = row().shrink_by(0.0).items_center().gap(6.0);
        if full_width {
            actions = actions.w_full();
        }
        actions = actions.child(asio_chip(
            "audio-settings-asio-rescan",
            TextKey::AudioRescanAsio.text(locale),
            !probing,
            TooltipId::AudioAsioRescan,
            |state: &mut State| state.trigger_asio_rescan(),
        ));
        if show_install_links {
            actions = actions
                .child(asio_chip(
                    "audio-settings-asio-flexasio",
                    "FLEXASIO",
                    true,
                    TooltipId::AudioAsioFlexAsio,
                    |state: &mut State| state.open_external_url(FLEXASIO_URL),
                ))
                .child(asio_chip(
                    "audio-settings-asio-asio4all",
                    "ASIO4ALL",
                    true,
                    TooltipId::AudioAsioAsio4All,
                    |state: &mut State| state.open_external_url(ASIO4ALL_URL),
                ))
                .child(asio_chip(
                    "audio-settings-asio-guide",
                    TextKey::AudioAsioGuide.text(locale),
                    true,
                    TooltipId::AudioAsioGuide,
                    |state: &mut State| state.open_external_url(SLKTR_ASIO_GUIDE_URL),
                ));
        }
        actions
    };

    let status_badge =
        badge(p, Badge::well(status.get(locale), status_ink)).key("audio-settings-asio-status");
    let status_text = label(status_hint.get(locale), TYPE_META, 500.0, p.dim)
        .truncate()
        .grow(1.0)
        .min_w(0.0);

    let mut section = col()
        .key("audio-settings-asio")
        .w_full()
        .shrink_by(0.0)
        .gap(5.0);
    if show_install_links {
        section = section
            .child(
                row()
                    .w_full()
                    .shrink_by(0.0)
                    .items_center()
                    .gap(6.0)
                    .child(status_badge)
                    .child(status_text),
            )
            .child(build_actions(true));
    } else {
        section = section.child(
            row()
                .w_full()
                .shrink_by(0.0)
                .items_center()
                .gap(6.0)
                .child(status_badge)
                .child(status_text)
                .child(build_actions(false)),
        );
    }
    section.child(
        col()
            .key("audio-settings-asio-drivers")
            .w_full()
            .shrink_by(0.0)
            .gap(2.0)
            .px(8.0)
            .py(4.0)
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, p.line)
            .child(
                label(
                    TextKey::AudioDrivers.text(locale),
                    TYPE_META,
                    700.0,
                    p.muted,
                )
                .key("audio-settings-asio-drivers-title"),
            )
            .child(
                label(&drivers_text, TYPE_BUTTON_SMALL, 500.0, drivers_ink)
                    .key("audio-settings-asio-drivers-list")
                    .wrap()
                    .w_full(),
            ),
    )
}

// ── Sections ────────────────────────────────────────────────────────────────────────────────

fn active_badge(
    locale: Locale,
    p: &Palette,
    engine: AudioEngineState,
    status: &AudioStatusResult,
) -> El {
    let (text, color) = match (engine, status.hotplug) {
        (AudioEngineState::Stopped, _) => (TextKey::AudioStopped.text(locale), p.red),
        (AudioEngineState::Stalled, _) => (TextKey::AudioStalled.text(locale), p.amber),
        (_, HotplugState::Ready) => (TextKey::AudioActive.text(locale), p.green),
        (_, HotplugState::Fallback) => (TextKey::AudioFallback.text(locale), p.amber),
        (_, HotplugState::Lost) => (TextKey::AudioLost.text(locale), p.red),
        (_, HotplugState::Recovering) => (TextKey::AudioWait.text(locale), p.amber),
    };
    badge(p, Badge::well(text, color)).key("audio-settings-engine")
}

fn device_section(
    state: &State,
    p: &Palette,
    ui: &AudioRoutingUiState,
    status: &AudioStatusResult,
) -> El {
    let locale = state.settings.locale;
    let connected = match &status.output {
        Some(output) => say::AudioConnected { device: output }.with(locale),
        None => TextKey::AudioNoOutput.text(locale).to_owned(),
    };
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(5.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .child(
                    label(
                        TextKey::AudioBackendDevice.text(locale),
                        TYPE_BUTTON_SMALL,
                        700.0,
                        p.ink,
                    )
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
                )
                .child(active_badge(locale, p, state.audio_engine_state(), status))
                .child(backend_switcher(locale, p, ui, AudioBackend::compiled())),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    label(&connected, TYPE_META, 500.0, p.dim)
                        .truncate()
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    button(
                        p,
                        "audio-settings-rescan",
                        TextKey::AudioRescanDevices.text(locale),
                        false,
                        true,
                        State::rescan_audio_routing,
                    )
                    .tooltip(TooltipId::AudioSettingsRefresh),
                ),
        )
}

fn rate_section(
    state: &State,
    p: &Palette,
    ui: &AudioRoutingUiState,
    status: &AudioStatusResult,
) -> El {
    let locale = state.settings.locale;
    let latency = match status.output_latency_ms {
        Some(ms) => say::AudioEstimatedLatency {
            ms: format!("{ms:.1}"),
        }
        .with(locale),
        None => buffer_hint(ui.draft.buffer_frames, ui.draft_rate())
            .get(locale)
            .to_owned(),
    };
    row()
        .w_full()
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(label(
                    TextKey::AudioSampleRateBuffer.text(locale),
                    TYPE_BUTTON_SMALL,
                    700.0,
                    p.ink,
                ))
                .child(
                    label(&latency, TYPE_META, 500.0, p.dim)
                        .truncate()
                        .min_w(0.0),
                ),
        )
        .child(dropdown_trigger(
            state,
            p,
            DropdownId::AudioRate,
            p.deck_a,
            88.0,
        ))
        .child(dropdown_trigger(
            state,
            p,
            DropdownId::AudioBuffer,
            p.deck_a,
            88.0,
        ))
}

fn booth_fraction(db: f32) -> f32 {
    ((db - BOOTH_MIN_DB) / (BOOTH_MAX_DB - BOOTH_MIN_DB)).clamp(0.0, 1.0)
}

/// Booth trim: name, slider and readout.
fn booth_control(state: &State, p: &Palette) -> El {
    let db = state.settings.audio_routing.booth_gain_db();
    let fraction = booth_fraction(db);
    let thumb_x = (fraction * (SLIDER_W - 6.0)).round();
    let track = el()
        .key("settings-booth-gain")
        .role("slider")
        .label(
            say::SettingsAudioBoothGainDB {
                db: format!("{:+.1}", db),
            }
            .with(state.settings.locale),
        )
        .w(SLIDER_W)
        .h(16.0)
        .shrink_by(0.0)
        .cursor(Cursor::Pointer)
        .on_drag(|state: &mut State, drag: &mut Drag, _| {
            if drag.cancelled() || drag.w <= 0.0 {
                return;
            }
            let span = BOOTH_MAX_DB - BOOTH_MIN_DB;
            let raw = BOOTH_MIN_DB + (drag.x / drag.w).clamp(0.0, 1.0) * span;
            let db = (raw / BOOTH_STEP_DB).round() * BOOTH_STEP_DB;
            state.set_booth_gain(db, drag.phase == Phase::Up);
        })
        .on_double_press(|state: &mut State| state.set_booth_gain(0.0, true))
        .on_wheel(|state: &mut State, event: WheelEvent, _: &mut Tx| {
            let notches = wheel_notches(&event);
            if event.momentum || notches == 0.0 {
                return false;
            }
            let db = state.settings.audio_routing.booth_gain_db() + notches * BOOTH_STEP_DB;
            state.set_booth_gain(db.clamp(BOOTH_MIN_DB, BOOTH_MAX_DB), true);
            true
        })
        .text_tooltip(
            TextKey::SettingsAudioBoothGain.say(),
            Some(TextKey::SettingsAudioTrimsTheBoothOutputDoubleClick.say()),
        )
        .child(el().absolute(0.0, 7.0).size(SLIDER_W, 2.0).fill(p.line))
        .child(
            el().absolute(0.0, 7.0)
                .size(thumb_x + 3.0, 2.0)
                .fill(p.deck_a),
        )
        .child(el().absolute(thumb_x, 1.0).size(6.0, 14.0).fill(p.ink));
    row()
        .shrink_by(0.0)
        .items_center()
        .gap(8.0)
        .child(label("Booth", TYPE_BUTTON_SMALL, 500.0, p.muted))
        .child(track)
        .child(row().w(52.0).justify_end().child(mono(
            format!("{db:+.1} dB"),
            TYPE_META,
            500.0,
            p.deck_a,
        )))
}

impl State {
    /// Turns split-mono cueing on or off and saves it, for Settings and the console alike.
    pub(crate) fn toggle_cue_split_saved(&mut self) {
        let split = crate::params::ParamId::CUE_SPLIT_MONO;
        let before = self.params.get_bool(split);
        self.toggle_cue_split();
        let on = self.params.get_bool(split);
        // Unchanged means the press only armed MIDI Learn.
        if on == before {
            return;
        }
        self.settings.deck_mixer.split_mono_cue = on;
        if let Err(error) = self.save_mixer_choice() {
            self.status = say::StatusSettingsSaveFailed {
                error: reason(&error),
            }
            .say();
        }
    }
}

/// Split-mono cueing: name and switch, at the right end of the row.
fn split_control(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let on = state
        .params
        .get_bool(crate::params::ParamId::CUE_SPLIT_MONO);
    let switch = toggle_switch(
        p,
        ToggleSwitchSpec {
            key: "settings-split-mono".to_owned(),
            label: TextKey::AudioSplitMono.text(locale).to_owned(),
            on,
            on_label: TextKey::CommonSwitchOn.text(locale).to_owned(),
            off_label: TextKey::CommonSwitchOff.text(locale).to_owned(),
            disabled: false,
            accent: None,
        },
        State::toggle_cue_split_saved,
    )
    .text_tooltip(
        TextKey::SettingsAudioSplitMonoCueing.say(),
        Some(TextKey::SettingsAudioMasterInTheLeftEarCue.say()),
    );
    row()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .justify_end()
        .gap(8.0)
        .child(
            label(
                TextKey::SettingsAudioSplitMono.text(locale),
                TYPE_BUTTON_SMALL,
                500.0,
                p.muted,
            )
            .min_w(0.0)
            .truncate(),
        )
        .child(switch)
}

/// LIVE while the capture stream is open, WAIT while SLKTR waits for a lost input to return.
fn input_state_badge(locale: Locale, p: &Palette, capture: &CaptureState) -> Option<El> {
    if capture.is_failure() {
        Some(badge(
            p,
            Badge::well(TextKey::AudioWait.text(locale), p.amber),
        ))
    } else {
        capture
            .device()
            .map(|_| badge(p, Badge::well("LIVE", p.green)))
    }
}

fn capture_of(state: &State, slot: Slot) -> Option<&CaptureState> {
    match slot {
        Slot::DeckA => Some(&state.deck_input_status[0]),
        Slot::DeckB => Some(&state.deck_input_status[1]),
        Slot::Mic => Some(&state.mic_input_status),
        _ => None,
    }
}

fn slot_name(locale: Locale, slot: Slot) -> &'static str {
    match slot {
        Slot::Master => TextKey::CommonStemMaster.text(locale),
        Slot::Cue => TextKey::AudioCuePhones.text(locale),
        Slot::Booth => "Booth",
        Slot::DeckA => TextKey::DeckNamedA.text(locale),
        Slot::DeckB => TextKey::DeckNamedB.text(locale),
        Slot::Mic => TextKey::CommonStemMic.text(locale),
    }
}

/// One bus on one line: name and state badge, device, channel pair.
fn route_row(state: &State, p: &Palette, ui: &AudioRoutingUiState, slot: Slot) -> El {
    let badge = capture_of(state, slot)
        .and_then(|capture| input_state_badge(state.settings.locale, p, capture));
    let name = row()
        .w(BUS_W)
        .min_w(BUS_W)
        .shrink_by(0.0)
        .items_center()
        .gap(4.0)
        .child(
            label(
                slot_name(state.settings.locale, slot),
                TYPE_BUTTON_SMALL,
                500.0,
                p.muted,
            )
            .min_w(0.0)
            .truncate(),
        )
        .children(badge);
    // A bus that is off has no channels to pick, but keeps its column so the devices line up.
    let pair = if AudioRoutingUiState::route(&ui.draft, slot).is_some() {
        dropdown_trigger(state, p, DropdownId::AudioPair(slot), p.deck_a, PAIR_W).shrink_by(0.0)
    } else {
        el().w(PAIR_W).h(FIELD_H).shrink_by(0.0)
    };
    row()
        .w_full()
        .h(FIELD_H)
        .min_h(FIELD_H)
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(name)
        .child(
            device_button(state, p, ui, slot)
                .grow(1.0)
                .w(0.0)
                .min_w(0.0),
        )
        .child(pair)
}

fn matrix(state: &State, p: &Palette, ui: &AudioRoutingUiState) -> El {
    let locale = state.settings.locale;
    let group = |title: &str, slots: [Slot; 3]| {
        col()
            .w_full()
            .shrink_by(0.0)
            .gap(4.0)
            .child(section_title(p, title))
            .children(slots.map(|slot| route_row(state, p, ui, slot)))
    };
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(8.0)
        .child(group(TextKey::AudioOutputs.text(locale), Slot::OUTPUTS))
        .child(group(TextKey::AudioLiveInputs.text(locale), Slot::INPUTS))
}

/// What the user should know now, worst first, with APPLY and REVERT while there is something to
/// apply. `None` when all is well.
fn banner(
    state: &State,
    p: &Palette,
    ui: &AudioRoutingUiState,
    status: &AudioStatusResult,
) -> Option<El> {
    let locale = state.settings.locale;
    let mut lines = Vec::new();
    if let Some(error) = &ui.error {
        lines.push((p.red, error.get(locale).to_owned()));
    }
    if let Some(error) = &status.last_error {
        lines.push((p.red, reason(error).get(locale).to_owned()));
    }
    let problem = ui.validation_error();
    if let Some(problem) = &problem {
        // Waiting for a driver, or for the user to pick one, is not an error.
        let ink = if ui.needs_driver() || ui.is_checking() {
            p.amber
        } else {
            p.red
        };
        lines.push((ink, problem.get(locale).to_owned()));
    }
    match status.hotplug {
        HotplugState::Ready => {}
        HotplugState::Fallback => lines.push((
            p.amber,
            TextKey::AudioOutputSubstitute.text(locale).to_owned(),
        )),
        HotplugState::Lost => lines.push((p.red, TextKey::AudioOutputLost.text(locale).to_owned())),
        HotplugState::Recovering => {
            lines.push((p.amber, TextKey::AudioReconnecting.text(locale).to_owned()));
        }
    }
    let mut waiting = false;
    for slot in Slot::INPUTS {
        if capture_of(state, slot).is_some_and(CaptureState::is_failure)
            && let Some((_, pair)) = AudioRoutingUiState::route(&ui.draft, slot)
        {
            waiting = true;
            lines.push((
                p.amber,
                say::SettingsAudioInWaitingForInputCheckThe {
                    input: slot_name(locale, slot),
                    pair: pair.to_string(),
                }
                .with(locale),
            ));
        }
    }
    let saved_rate = state
        .settings
        .audio_routing
        .sample_rate
        .unwrap_or(ENGINE_RATE);
    if status.running
        && let Some(note) = rate_mismatch_note(saved_rate, status.engine_sample_rate)
    {
        lines.push((p.amber, note.get(locale).to_owned()));
    }
    lines.extend(
        ui.rate_warning()
            .map(|note| (p.amber, note.get(locale).to_owned())),
    );
    lines.extend(
        ui.channel_warning()
            .map(|note| (p.amber, note.get(locale).to_owned())),
    );
    if status.device_generation != ui.devices.generation {
        lines.push((
            p.amber,
            TextKey::AudioDevicesChanged.text(locale).to_owned(),
        ));
    }
    if let Some(notice) = &ui.notice {
        lines.push((p.muted, notice.get(locale).to_owned()));
    }
    let pending = !ui.changed_params().is_empty();
    let retry = status.hotplug != HotplugState::Ready;
    if pending {
        lines.push((
            p.muted,
            TextKey::AudioChangesPending.text(locale).to_owned(),
        ));
    }
    let edge = lines.first()?.0;
    let mut card = col()
        .key("audio-settings-banner")
        .w_full()
        .shrink_by(0.0)
        .gap(4.0)
        .px(9.0)
        .py(7.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, edge)
        .children(
            lines
                .into_iter()
                .map(|(ink, line)| label(&line, TYPE_BUTTON_SMALL, 500.0, ink).wrap().w_full()),
        );
    let mut actions = row()
        // The number of warning lines above must not change which row this is.
        .key("audio-settings-banner-actions")
        .w_full()
        .items_center()
        .gap(6.0);
    if waiting {
        actions = actions.child(
            button(
                p,
                "settings-audio-diagnostics",
                TextKey::SettingsAudioDiagnostics.text(locale),
                false,
                true,
                |state| state.select_settings_tab(SettingsTab::Diagnostics),
            )
            .text_tooltip(TextKey::SettingsAudioOpenDiagnostics.say(), None),
        );
    }
    actions = actions.child(el().grow(1.0).min_w(0.0));
    if pending || retry {
        actions = actions
            .child(
                button(
                    p,
                    "audio-settings-cancel",
                    TextKey::AudioRevert.text(locale),
                    false,
                    true,
                    State::reload_audio_routing_ui,
                )
                .tooltip(TooltipId::AudioSettingsCancel),
            )
            .child(
                button(
                    p,
                    "audio-settings-apply",
                    TextKey::AudioApply.text(locale),
                    true,
                    problem.is_none(),
                    State::apply_audio_routing_draft,
                )
                .tooltip(TooltipId::AudioSettingsApply),
            );
    }
    if waiting || pending || retry {
        card = card.child(actions);
    }
    Some(card)
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let ui = &state.audio_routing_ui;
    let status = state.ipc_audio_status();
    let shows = |words| state.settings_shows(SettingsTab::Audio, words);
    let mut body = pane().gap(8.0);
    let device = shows("audio backend device wasapi asio rescan");
    if device {
        body = body
            .child(device_section(state, p, ui, &status))
            .child(hairline(p));
    }
    if shows("sample rate buffer latency") {
        body = body
            .child(rate_section(state, p, ui, &status))
            .child(hairline(p));
    }
    // The master's device lives in the matrix, so a search for "device" must keep it.
    if device
        || shows("output pairs master cue phones booth channel")
        || shows("live mic inputs deck a deck b channel")
    {
        body = body.child(matrix(state, p, ui));
    }
    // APPLY and REVERT stay right under the routing they act on.
    if let Some(banner) = banner(state, p, ui, &status) {
        body = body.child(banner);
    }
    let booth = shows("booth gain");
    let split = shows("split-mono cueing headphones");
    if booth || split {
        // Keyed, like the ASIO section: the banner above comes and goes.
        let mut line = row()
            .key("audio-settings-mix-line")
            .w_full()
            .min_h(32.0)
            .shrink_by(0.0)
            .items_center()
            .gap(12.0);
        if booth {
            line = line.child(booth_control(state, p));
        }
        if split {
            line = line.child(split_control(state, p));
        }
        body = body.child(hairline(p)).child(line);
    }
    if device {
        body = body
            .child(hairline(p))
            .child(asio_section(p, state).key("audio-settings-asio"));
    }
    body
}
