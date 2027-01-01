//! DVS: the master switch and deck tabs, the chosen deck's live X-Y scope, then its tracking and
//! calibration options side by side. Everything fits the popup without scrolling.

#![forbid(unsafe_code)]

use super::{SettingsTab, section_title};
use crate::ui::controls::dropdown_trigger;
use crate::ui::dvs_scope::{
    GOOD_QUALITY, NOMINAL_RPM, PhaseHealth, SCOPE_POINTS, ScopeDrawing, action_chip,
    calibration_control, chip, draw_scope, edit_settings, level_bar, level_stepper, level_text,
    phase_health, reset_sticker_lock, set_sticker_lock, small_chip, threshold_radius,
    timecode_text, unit,
};
use crate::ui::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono};
use crate::ui::tooltip::{Text, TooltipExt, tr};
use crate::{DropdownId, State};
use rune::{Color, Cursor, El, canvas_with, col, el, row};
use slktr_core::audio::dvs::{
    DvsDeckSettings, DvsMode, DvsTelemetrySnapshot, LockState, PhonoEq, SignalLossPolicy,
};
use slktr_core::i18n::TextKey;
use slktr_core::say;
use slktr_core::tooltips::Locale;
use slktr_core::tooltips::TooltipId;
use slktr_ui::settings::{ToggleSwitchSpec, toggle_switch};

const ENABLE_WORDS: &str = "enable dvs timecode vinyl";
/// The scope card, which is always shown.
const HERO_WORDS: &str = "signal xy scope riaa correction phono";
const TRACKING_WORDS: &str = "lead-in sticker lock signal-loss hold auto re-lock";
const TUNING_WORDS: &str = "signal calibration input gain threshold swap channels phase level";
pub(super) const KEYWORDS: &[&str] = &[ENABLE_WORDS, HERO_WORDS, TRACKING_WORDS, TUNING_WORDS];

const SCOPE_SIZE: f32 = 176.0;
/// Height of the scope with the L and R meters under it.
const HERO_H: f32 = 189.0;
/// Keeps the two option cards level and reaching the bottom of the popup.
const CARD_MIN_H: f32 = 270.0;
const FORMAT_W: f32 = 130.0;
const ROW_H: f32 = 24.0;
const LEAD_IN_STEP_SECS: f32 = 0.5;
const HOLD_STEP_MS: u16 = 50;

fn deck_name(deck: usize) -> &'static str {
    if deck == 0 { "Deck A" } else { "Deck B" }
}

/// The Spanish of [`deck_name`], for tooltips.
fn deck_es(deck: usize) -> &'static str {
    if deck == 0 { "deck A" } else { "deck B" }
}

fn deck_accent(p: &Palette, deck: usize) -> Color {
    if deck == 0 { p.deck_a } else { p.deck_b }
}

/// Whether timecode drives this deck.
fn deck_on(state: &State, deck: usize) -> bool {
    state.settings.dvs_enabled && state.dvs_settings(deck).mode != DvsMode::Int
}

/// Turns timecode on or off for one deck. Turning off the last one turns DVS off.
fn set_deck_on(state: &mut State, deck: usize, on: bool) {
    if on {
        state.set_dvs_enabled(true);
        let last = state.last_dvs_file_mode[deck];
        let mode = if last == DvsMode::Int {
            DvsMode::Abs
        } else {
            last
        };
        state.select_dvs_mode(deck, mode);
    } else {
        state.dvs_force_int(deck);
        if state.dvs_settings(1 - deck).mode == DvsMode::Int {
            state.set_dvs_enabled(false);
        }
    }
}

/// The master switch. Turning DVS on also starts every deck that is not on a live input.
fn toggle_dvs(state: &mut State) {
    let on = !state.settings.dvs_enabled;
    state.set_dvs_enabled(on);
    if on {
        for deck in 0..2 {
            if !state.deck_source_live(deck) {
                set_deck_on(state, deck, true);
            }
        }
    }
}

fn switch(
    locale: Locale,
    p: &Palette,
    key: String,
    name: String,
    on: bool,
    on_toggle: impl Fn(&mut State) + 'static,
) -> El {
    toggle_switch(
        p,
        ToggleSwitchSpec {
            key,
            label: name,
            on,
            on_label: TextKey::SwitchOn.text(locale).to_owned(),
            off_label: TextKey::SwitchOff.text(locale).to_owned(),
            disabled: false,
            accent: None,
        },
        on_toggle,
    )
}

/// One of the two tabs that pick the deck shown. Its dot is coloured while timecode is on.
fn deck_tab(state: &State, p: &Palette, deck: usize) -> El {
    let accent = deck_accent(p, deck);
    let active = state.settings_ui.dvs_deck.min(1) == deck;
    let on = deck_on(state, deck);
    row()
        .key(if deck == 0 {
            "settings-dvs-tab-a"
        } else {
            "settings-dvs-tab-b"
        })
        .role("button")
        .label(
            if on {
                TextKey::UiTimecodeIsOn
            } else {
                TextKey::UiTimecodeIsOff
            }
            .with(
                state.settings.locale,
                &[crate::deck_text(deck).get(state.settings.locale)],
            ),
        )
        .checked(active)
        .focusable(true)
        .press_on_return()
        .h(ROW_H)
        .min_h(ROW_H)
        .px(12.0)
        .gap(6.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent.alpha(0.18) } else { p.panel })
        .border(1.0, if active { accent } else { p.line })
        .hover_fill(if active {
            accent.alpha(0.24)
        } else {
            p.control_hover
        })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            state.close_dropdown();
            state.settings_ui.wheel_rest = 0.0;
            state.settings_ui.dvs_deck = deck;
        })
        .child(
            el().size(6.0, 6.0)
                .shrink_by(0.0)
                .radius(3.0)
                .fill(if on { accent } else { p.dim }),
        )
        .child(label(
            crate::deck_text(deck).get(state.settings.locale),
            TYPE_BUTTON_SMALL,
            if active { 700.0 } else { 500.0 },
            if active { p.ink } else { p.muted },
        ))
        .tooltip(TooltipId::DvsScopeDeckSelect)
}

fn top_strip(state: &State, p: &Palette, enable: bool) -> El {
    let locale = state.settings.locale;
    let mut strip = row().w_full().shrink_by(0.0).items_center().gap(8.0);
    if enable {
        strip = strip
            .child(
                switch(
                    state.settings.locale,
                    p,
                    "settings-dvs-enable".to_owned(),
                    TextKey::DvsEnable.text(locale).to_owned(),
                    state.settings.dvs_enabled,
                    toggle_dvs,
                )
                .tooltip(TooltipId::DvsEnableToggle),
            )
            .child(label(
                TextKey::DvsEnable.text(locale),
                TYPE_BUTTON_SMALL,
                500.0,
                p.muted,
            ));
    }
    strip.child(el().grow(1.0).min_w(0.0)).child(
        row()
            // Keeps the deck tabs the same elements when a search hides the switch before them.
            .key("settings-dvs-deck-tabs")
            .shrink_by(0.0)
            .gap(2.0)
            .children([0, 1].map(|deck| deck_tab(state, p, deck))),
    )
}

/// The scope with its tags, and the L and R meters under it.
fn scope_column(state: &State, p: &Palette, deck: usize, snap: &DvsTelemetrySnapshot) -> El {
    let locale = state.settings.locale;
    let accent = deck_accent(p, deck);
    let settings = state.dvs_settings(deck);
    let handles = state.engine.dvs_read_handles();
    let health = phase_health(snap);
    let quality = unit(snap.signal_quality);
    let reading = settings.mode != DvsMode::Int;
    let locked = reading && snap.lock == LockState::Locked;
    let trace = match (snap.lock, health) {
        (_, PhaseHealth::Reversed | PhaseHealth::Distorted) => p.red,
        (LockState::Locked, _) if quality >= GOOD_QUALITY => accent,
        (LockState::Locked | LockState::Acquiring, _) => p.amber,
        (LockState::Unlocked, _) => p.dim,
    };
    let drawing = ScopeDrawing {
        points: handles.scope[deck].read_points(SCOPE_POINTS),
        trace,
        graticule: p.line,
        reference: p.dim,
        threshold: threshold_radius(settings.threshold_db(), snap.level_db)
            .map(|radius| (radius, p.amber.alpha(0.55))),
    };
    let (badge, badge_color) = if locked {
        (format!("{:.0}%", quality * 100.0), accent)
    } else if reading {
        (TextKey::AudioWait.text(locale).to_owned(), p.amber)
    } else {
        (TextKey::SwitchOff.text(locale).to_owned(), p.dim)
    };
    let mut well = el()
        .key(format!("dvs-scope-well-{deck}"))
        .role("img")
        .label(
            TextKey::UiTimecodePhaseScopeLeftChannelAcross
                .with(locale, &[crate::deck_text(deck).get(locale)]),
        )
        .size(SCOPE_SIZE, SCOPE_SIZE)
        .shrink_by(0.0)
        .fill(p.well)
        .border(1.0, p.line)
        .clip_x()
        .clip_y()
        .child(
            canvas_with(move |[width, height], _scale| draw_scope(width, height, &drawing))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .inert(),
        )
        .child(
            mono("XY SCOPE".to_owned(), 9.0, 700.0, p.dim)
                .absolute(5.0, 3.0)
                .inert(),
        )
        .child(
            row()
                .pin(None, Some(3.0), Some(5.0), None)
                .inert()
                .child(mono(badge, TYPE_META, 700.0, badge_color)),
        );
    if !reading || health == PhaseHealth::NoSignal {
        well = well.child(
            col()
                .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                .center()
                .inert()
                .child(label(
                    TextKey::DvsNoSignal.text(locale),
                    TYPE_META,
                    500.0,
                    p.muted,
                )),
        );
    }
    let threshold = settings.threshold_db();
    col()
        .w(SCOPE_SIZE)
        .min_w(SCOPE_SIZE)
        .shrink_by(0.0)
        .gap(5.0)
        .child(well)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(level_bar(locale, p, "L", snap.level_db[0], threshold))
                .child(level_bar(locale, p, "R", snap.level_db[1], threshold)),
        )
}

fn telemetry_box(p: &Palette, snap: &DvsTelemetrySnapshot) -> El {
    let (rpm, pitch) = if snap.velocity.is_finite() && snap.velocity.abs() >= 0.001 {
        (
            format!("{:.2}", snap.velocity * NOMINAL_RPM),
            format!("{:+.2}%", (snap.velocity - 1.0) * 100.0),
        )
    } else {
        ("0.00".to_owned(), "--.--%".to_owned())
    };
    let figure = |name: &str, value: String| {
        row()
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .justify_between()
            .child(mono(name.to_owned(), TYPE_META, 500.0, p.dim))
            .child(mono(value, TYPE_META, 500.0, p.muted))
    };
    let line = |left: El, right: El| row().w_full().gap(8.0).child(left).child(right);
    col()
        .w_full()
        .shrink_by(0.0)
        .px(7.0)
        .py(5.0)
        .gap(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.bg)
        .border(1.0, p.line)
        .child(line(figure("RPM", rpm), figure("PITCH", pitch)))
        .child(line(
            figure("TC", timecode_text(snap.position_seconds)),
            figure(
                "DROP/REL",
                format!("{} / {}", snap.dropped_frames, snap.relocks),
            ),
        ))
}

/// A name on the left and `control` on the right.
fn option_row(p: &Palette, name: &str, control: El) -> El {
    row()
        .w_full()
        .min_h(ROW_H)
        .shrink_by(0.0)
        .items_center()
        .justify_between()
        .gap(4.0)
        .child(
            label(name, TYPE_BUTTON_SMALL, 500.0, p.muted)
                .truncate()
                .min_w(0.0),
        )
        .child(control)
}

/// Deck state, input, telemetry, timecode format and RIAA: the right half of the hero card.
fn info_column(state: &State, p: &Palette, deck: usize, snap: &DvsTelemetrySnapshot) -> El {
    let locale = state.settings.locale;
    let accent = deck_accent(p, deck);
    let settings = state.dvs_settings(deck);
    let reading = settings.mode != DvsMode::Int;
    let (status, status_color) = if !reading {
        (TextKey::UiOffPlain.text(locale), p.dim)
    } else if snap.lock == LockState::Locked {
        (TextKey::UiLocked.text(locale), accent)
    } else {
        (TextKey::UiWaiting.text(locale), p.amber)
    };
    let (health, health_color) = match phase_health(snap) {
        _ if !reading => (TextKey::DvsIntMode, p.muted),
        PhaseHealth::Reversed => (TextKey::DvsTrySwap, p.red),
        PhaseHealth::Distorted => (TextKey::DvsCheckNeedle, p.red),
        PhaseHealth::NoSignal => (TextKey::DvsNoSignal, p.muted),
        PhaseHealth::Good => (TextKey::DvsSignalGood, p.muted),
    };
    let pair = state.hardware_input_pair_label(deck);
    let input = say!(TextKey::DvsInput, pair, health);
    let riaa = settings.riaa == PhonoEq::Riaa;
    let head = row()
        .w_full()
        .items_center()
        .gap(6.0)
        .child(label(
            crate::deck_text(deck).get(locale),
            12.0,
            700.0,
            p.ink,
        ))
        .child(mono(status.to_owned(), TYPE_META, 700.0, status_color))
        .child(el().grow(1.0).min_w(0.0))
        .child(
            switch(
                state.settings.locale,
                p,
                format!("settings-dvs-deck-{deck}"),
                TextKey::UiTimecodeOn.with(locale, &[crate::deck_text(deck).get(locale)]),
                deck_on(state, deck),
                move |state| set_deck_on(state, deck, !deck_on(state, deck)),
            )
            .text_tooltip(
                tr(
                    format!("Timecode on {}", deck_name(deck)),
                    format!("Timecode en el {}", deck_es(deck)),
                ),
                None,
            ),
        );
    let routing = row()
        .w_full()
        .items_center()
        .gap(6.0)
        .child(
            label(input.get(locale), TYPE_META, 500.0, health_color)
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .text_tooltip(input, None),
        )
        .child(
            chip(
                p,
                "settings-dvs-routing",
                TextKey::UiRouting.text(locale),
                TextKey::UiOpenAudioRouting.text(locale),
                None,
                p.deck_a,
                |state| state.select_settings_tab(SettingsTab::Audio),
            )
            .h(22.0)
            .min_h(22.0)
            .text_tooltip(
                tr("Choose the input pairs", "Elegir los pares de entrada"),
                None,
            ),
        );
    col()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .h(HERO_H)
        .justify_between()
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(head)
                .child(el().w_full().h(1.0).fill(p.line)),
        )
        .child(routing)
        .child(telemetry_box(p, snap))
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(option_row(
                    p,
                    "Timecode",
                    dropdown_trigger(state, p, DropdownId::DvsFormat(deck), accent, FORMAT_W),
                ))
                .child(option_row(
                    p,
                    TextKey::UiRiaaPhonoEq.text(locale),
                    switch(
                        state.settings.locale,
                        p,
                        format!("settings-dvs-riaa-{deck}"),
                        TextKey::UiRiaaCorrection
                            .with(locale, &[crate::deck_text(deck).get(locale)]),
                        riaa,
                        move |state| {
                            edit_settings(state, deck, |next| {
                                next.riaa = if riaa { PhonoEq::Line } else { PhonoEq::Riaa };
                            });
                        },
                    )
                    .tooltip(TooltipId::DvsScopeRiaaToggle),
                )),
        )
}

fn hero_card(state: &State, p: &Palette, deck: usize) -> El {
    let snap = state.engine.dvs_read_handles().telemetry[deck].snapshot();
    row()
        .key(format!("settings-dvs-scope-{deck}"))
        .w_full()
        .shrink_by(0.0)
        .padding(9.0)
        .gap(10.0)
        .items_start()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(scope_column(state, p, deck, &snap))
        .child(info_column(state, p, deck, &snap))
}

/// `[−] value [+]`
fn stepper(p: &Palette, down: El, value: String, up: El) -> El {
    row()
        .shrink_by(0.0)
        .items_center()
        .gap(3.0)
        .child(down)
        .child(
            row()
                .w(44.0)
                .justify_center()
                .child(mono(value, TYPE_META, 500.0, p.muted)),
        )
        .child(up)
}

fn step_button(
    locale: Locale,
    p: &Palette,
    key: String,
    caption: &str,
    name: Text,
    edit: impl Fn(&mut DvsDeckSettings) + 'static,
    deck: usize,
) -> El {
    small_chip(p, key, caption, name.get(locale).to_owned(), move |state| {
        edit_settings(state, deck, &edit);
    })
    .text_tooltip(name, None)
}

/// One option card: a heading, then rows parted by hairlines.
fn card(p: &Palette, title: &str) -> El {
    col()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .min_h(CARD_MIN_H)
        .px(9.0)
        .py(8.0)
        .gap(6.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(section_title(p, title))
        .child(el().w_full().h(1.0).shrink_by(0.0).fill(p.line))
}

fn divider(p: &Palette) -> El {
    el().w_full().h(1.0).shrink_by(0.0).fill(p.line.alpha(0.6))
}

fn tracking_card(state: &State, p: &Palette, deck: usize) -> El {
    let settings = state.dvs_settings(deck);
    let accent = deck_accent(p, deck);
    let lead = |key: &str, caption: &str, delta: f32| {
        step_button(
            state.settings.locale,
            p,
            format!("settings-dvs-lead-{key}-{deck}"),
            caption,
            tr(
                format!("{} lead-in {delta:+.1} s", deck_name(deck)),
                format!("Lead-in del {}: {delta:+.1} s", deck_es(deck)),
            ),
            move |next| next.set_lead_in_seconds(next.lead_in_seconds() + delta),
            deck,
        )
    };
    let hold = |key: &str, caption: &str, longer: bool| {
        let sign = if longer { '+' } else { '-' };
        step_button(
            state.settings.locale,
            p,
            format!("settings-dvs-hold-{key}-{deck}"),
            caption,
            tr(
                format!(
                    "{} signal-loss hold {sign}{HOLD_STEP_MS} ms",
                    deck_name(deck)
                ),
                format!(
                    "Espera sin señal del {}: {sign}{HOLD_STEP_MS} ms",
                    deck_es(deck)
                ),
            ),
            move |next| {
                next.hold_ms = if longer {
                    next.hold_ms.saturating_add(HOLD_STEP_MS)
                } else {
                    next.hold_ms.saturating_sub(HOLD_STEP_MS)
                };
            },
            deck,
        )
    };
    let sticker = row()
        .shrink_by(0.0)
        .items_center()
        .gap(3.0)
        .child(
            mono(
                format!("{:.2}s", settings.lead_in_offset_secs()),
                TYPE_META,
                500.0,
                p.ink,
            )
            .pr(2.0),
        )
        .child(
            action_chip(
                p,
                format!("dvs-sticker-lock-set-{deck}"),
                TextKey::UiMarkCaps.text(state.settings.locale),
                TextKey::UiSetStickerLockToTheCurrent.text(state.settings.locale),
                true,
                move |state| set_sticker_lock(state, deck),
            )
            .h(20.0)
            .min_h(20.0)
            .px(2.0)
            .tooltip(TooltipId::DvsStickerLockSet),
        )
        .child(
            small_chip(
                p,
                format!("dvs-sticker-lock-reset-{deck}"),
                "×",
                TextKey::UiResetStickerLockOffsetToZero
                    .text(state.settings.locale)
                    .to_owned(),
                move |state| reset_sticker_lock(state, deck),
            )
            .tooltip(TooltipId::DvsStickerLockReset),
        );
    let loss = [
        (
            SignalLossPolicy::FallbackInt,
            "INT",
            "On signal loss, keep playing at the pitch fader's speed",
            "Sin señal, sigue a la velocidad del fader de pitch",
        ),
        (
            SignalLossPolicy::Hold,
            "HOLD",
            "On signal loss, hold the playhead until the signal returns",
            "Sin señal, detiene el cabezal hasta que vuelva",
        ),
        (
            SignalLossPolicy::Stop,
            "STOP",
            "On signal loss, pause the deck",
            "Sin señal, pone el deck en pausa",
        ),
    ]
    .map(|(policy, face, accessible, spanish)| {
        chip(
            p,
            format!("dvs-loss-{policy:?}-{deck}"),
            face,
            tr(accessible, spanish).get(state.settings.locale),
            Some(settings.on_signal_loss == policy),
            accent,
            move |state| edit_settings(state, deck, |next| next.on_signal_loss = policy),
        )
        .h(21.0)
        .min_h(21.0)
        .px(5.0)
        .text_tooltip(Text::from(face), Some(tr(accessible, spanish)))
    });
    card(
        p,
        TextKey::UiTrackingRecoveryCaps.text(state.settings.locale),
    )
    .child(option_row(
        p,
        "Lead-in",
        stepper(
            p,
            lead("down", "−", -LEAD_IN_STEP_SECS),
            format!("{:.1} s", settings.lead_in_seconds()),
            lead("up", "+", LEAD_IN_STEP_SECS),
        ),
    ))
    .child(divider(p))
    // One slot for the row and its note, so the note never moves the rows below to new
    // identities.
    .child(
        col()
            .key("settings-dvs-sticker")
            .w_full()
            .shrink_by(0.0)
            .gap(6.0)
            .child(option_row(p, "Sticker Lock", sticker))
            .children(state.settings_ui.sticker_note[deck].as_ref().map(|note| {
                label(note.get(state.settings.locale), TYPE_META, 500.0, p.muted)
                    .key("settings-dvs-sticker-note")
                    .wrap()
                    .w_full()
                    .shrink_by(0.0)
            })),
    )
    .child(divider(p))
    .child(option_row(
        p,
        TextKey::UiSignalLoss.text(state.settings.locale),
        row().shrink_by(0.0).gap(2.0).children(loss),
    ))
    .child(divider(p))
    .child(option_row(
        p,
        TextKey::UiHoldTime.text(state.settings.locale),
        stepper(
            p,
            hold("down", "−", false),
            format!("{}ms", settings.hold_ms),
            hold("up", "+", true),
        ),
    ))
    .child(divider(p))
    .child(option_row(
        p,
        TextKey::UiAutoReLock.text(state.settings.locale),
        switch(
            state.settings.locale,
            p,
            format!("settings-dvs-relock-{deck}"),
            TextKey::UiAutoReLock2.with(
                state.settings.locale,
                &[crate::deck_text(deck).get(state.settings.locale)],
            ),
            settings.auto_relock,
            move |state| {
                edit_settings(state, deck, |next| next.auto_relock = !next.auto_relock);
            },
        )
        .text_tooltip(
            tr("Auto re-lock", "Detección automática"),
            Some(tr(
                "Return to timecode by itself when the signal comes back.",
                "Vuelve solo al timecode cuando regresa la señal.",
            )),
        ),
    ))
}

fn calibration_card(state: &State, p: &Palette, deck: usize) -> El {
    let settings = state.dvs_settings(deck);
    let accent = deck_accent(p, deck);
    let handles = state.engine.dvs_read_handles();
    let snap = handles.telemetry[deck].snapshot();
    let swapped = settings.swap_channels;
    let phase = row()
        .shrink_by(0.0)
        .items_center()
        .gap(5.0)
        .child(mono(
            if swapped {
                TextKey::UiSwapped.text(state.settings.locale)
            } else {
                TextKey::UiNormal.text(state.settings.locale)
            }
            .to_owned(),
            TYPE_META,
            700.0,
            if swapped { p.amber } else { accent },
        ))
        .child(
            chip(
                p,
                format!("dvs-swap-channels-{deck}"),
                TextKey::UiSwapLR.text(state.settings.locale),
                TextKey::UiSwapLeftAndRightChannels.text(state.settings.locale),
                Some(swapped),
                p.amber,
                move |state| {
                    edit_settings(state, deck, |next| {
                        next.swap_channels = !next.swap_channels;
                    });
                },
            )
            .h(20.0)
            .min_h(20.0)
            .px(6.0)
            .text_tooltip(
                tr("Swap channels", "Intercambiar canales"),
                Some(tr(
                    "Swap the left and right timecode channels.",
                    "Intercambia los canales izquierdo y derecho del timecode.",
                )),
            ),
        );
    let threshold_db = settings.threshold_db();
    let threshold = if threshold_db.fract() == 0.0 {
        format!("{threshold_db:.0} dB")
    } else {
        format!("{threshold_db:.1} dB")
    };
    let levels = format!(
        "{} / {} dB",
        level_text(snap.level_db[0]),
        level_text(snap.level_db[1])
    );
    card(
        p,
        TextKey::UiCalibrationInputCaps.text(state.settings.locale),
    )
    .child(option_row(
        p,
        TextKey::UiPhase.text(state.settings.locale),
        phase,
    ))
    .child(divider(p))
    .child(option_row(
        p,
        TextKey::UiInputGain.text(state.settings.locale),
        level_stepper(
            state.settings.locale,
            p,
            TextKey::UiInputGain2.text(state.settings.locale),
            "dvs-gain",
            format!("{:.1} dB", settings.input_gain_db()),
            TooltipId::DvsScopeGainTrim,
            Some(0),
            deck,
            |next| &mut next.input_gain_tenths_db,
        ),
    ))
    .child(divider(p))
    .child(option_row(
        p,
        TextKey::UiThreshold.text(state.settings.locale),
        level_stepper(
            state.settings.locale,
            p,
            TextKey::UiThreshold.text(state.settings.locale),
            "dvs-threshold",
            threshold,
            TooltipId::DvsScopeNoiseThreshold,
            None,
            deck,
            |next| &mut next.threshold_tenths_db,
        ),
    ))
    .child(divider(p))
    .child(option_row(
        p,
        TextKey::UiLevelLR.text(state.settings.locale),
        mono(levels, TYPE_META, 500.0, p.muted),
    ))
    // Anchors the button to the bottom of the card.
    .child(el().grow(1.0).min_h(0.0))
    .child(calibration_control(
        state.settings.locale,
        p,
        deck,
        &settings,
        handles.status[deck].calibration(),
        accent,
    ))
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let shows = |words| state.settings_shows(SettingsTab::Dvs, words);
    let deck = state.settings_ui.dvs_deck.min(1);
    let tracking = shows(TRACKING_WORDS);
    let tuning = shows(TUNING_WORDS);
    let half = || col().grow(1.0).w(0.0).min_w(0.0);
    col()
        .w_full()
        .shrink_by(0.0)
        .pt(4.0)
        .gap(8.0)
        .child(top_strip(state, p, shows(ENABLE_WORDS)))
        .child(hero_card(state, p, deck))
        .child(
            row()
                .w_full()
                .shrink_by(0.0)
                .items_stretch()
                .gap(10.0)
                .child(if tracking {
                    tracking_card(state, p, deck)
                } else {
                    half()
                })
                .child(if tuning {
                    calibration_card(state, p, deck)
                } else {
                    half()
                }),
        )
}
