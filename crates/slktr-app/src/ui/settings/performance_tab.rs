//! Performance settings: the waveform refresh cap, what pauses out of sight, and a live readout of
//! how often the interface updates.

#![forbid(unsafe_code)]

use super::{SettingsTab, hairline, pane, section_title, setting_line};
use crate::State;
use crate::preset::{PerformanceSettings, WaveformFpsCap};
use crate::ui::theme::{Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono};
use rune::{Color, El, col, el, row};
use slktr_core::i18n::TextKey;
use slktr_core::tooltips::Locale;
use slktr_ui::popover::settings_segmented_button as popover_segmented_button;
use slktr_ui::settings::{ToggleSwitchSpec, toggle_switch};
use std::cell::RefCell;
use std::time::Instant;

pub(super) const GRAPHICS_WORDS: &str = "graphics rendering waveform refresh cap fps frame rate reduce when minimized pause hidden previews";
pub(super) const BUDGET_WORDS: &str =
    "performance fps frame rate waveform refresh minimized previews render budget live frame time";

/// A longer gap means the interface had nothing to redraw, so it is not a frame time.
const IDLE_GAP_MS: f32 = 500.0;
/// Weight of the newest interval in the rolling average.
const EMA_WEIGHT: f32 = 0.1;

#[derive(Default)]
struct FrameMeter {
    last: Option<Instant>,
    average_ms: Option<f32>,
}

impl FrameMeter {
    fn sample(&mut self, now: Instant) {
        if let Some(last) = self.last {
            let ms = now.duration_since(last).as_secs_f32() * 1_000.0;
            if ms <= IDLE_GAP_MS {
                self.average_ms = Some(
                    self.average_ms
                        .map_or(ms, |average| average + EMA_WEIGHT * (ms - average)),
                );
            }
        }
        self.last = Some(now);
    }
}

thread_local! {
    static FRAMES: RefCell<FrameMeter> = RefCell::default();
}

/// Counts one build of the view. UI thread only, so the audio thread is never touched.
pub(crate) fn record_ui_frame() {
    FRAMES.with_borrow_mut(|frames| frames.sample(Instant::now()));
}

fn edit(state: &mut State, change: impl FnOnce(&mut PerformanceSettings)) {
    change(&mut state.settings.performance);
    state.save_settings();
}

fn section(p: &Palette, title: &str) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(4.0)
        .child(section_title(p, title))
}

fn switch(
    locale: Locale,
    p: &Palette,
    key: &str,
    name: &str,
    on: bool,
    toggle: fn(&mut PerformanceSettings),
) -> El {
    let control = toggle_switch(
        p,
        ToggleSwitchSpec {
            key: key.to_owned(),
            label: name.to_owned(),
            on,
            on_label: TextKey::CommonSwitchOn.text(locale).to_owned(),
            off_label: TextKey::CommonSwitchOff.text(locale).to_owned(),
            disabled: false,
            accent: None,
        },
        move |state: &mut State| edit(state, toggle),
    );
    setting_line(p, name, control)
}

fn graphics(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let settings = state.settings.performance;
    let caps = WaveformFpsCap::ALL.map(|cap| {
        let key = match cap {
            WaveformFpsCap::Fps30 => "settings-performance-fps-30",
            WaveformFpsCap::Fps60 => "settings-performance-fps-60",
            WaveformFpsCap::DisplayRate => "settings-performance-fps-display",
        };
        popover_segmented_button(
            p,
            key,
            if cap == WaveformFpsCap::DisplayRate {
                TextKey::SettingsPerformanceDisplayRate.text(locale)
            } else {
                cap.label()
            },
            settings.waveform_fps_cap == cap,
            p.muted,
            move |state: &mut State| {
                edit(state, |performance| performance.waveform_fps_cap = cap);
            },
        )
    });
    section(p, TextKey::SettingsPerformanceGraphics.text(locale))
        .child(setting_line(
            p,
            TextKey::SettingsPerformanceWaveRefresh.text(locale),
            row().gap(2.0).children(caps),
        ))
        .child(switch(
            state.settings.locale,
            p,
            "settings-performance-minimized",
            TextKey::SettingsPerformanceMinimized.text(locale),
            settings.reduce_when_minimized,
            |performance| performance.reduce_when_minimized ^= true,
        ))
        .child(switch(
            state.settings.locale,
            p,
            "settings-performance-previews",
            TextKey::SettingsPerformanceHiddenPreview.text(locale),
            settings.pause_hidden_previews,
            |performance| performance.pause_hidden_previews ^= true,
        ))
}

fn readout(p: &Palette, name: &str, value: String) -> El {
    row()
        .w_full()
        .min_h(22.0)
        .shrink_by(0.0)
        .items_center()
        .justify_between()
        .child(label(name, TYPE_BUTTON_SMALL, 500.0, p.muted))
        .child(mono(value, TYPE_BUTTON_SMALL, 500.0, p.muted))
}

fn budget(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let cap = state.settings.performance.waveform_fps_cap;
    let average = FRAMES.with_borrow(|frames| frames.average_ms);
    let target = cap.frame_budget_ms();
    let (target_text, scale) = if cap.target_fps().is_some() {
        (format!("{target:.1} ms"), target)
    } else {
        // No fixed budget, so the bar is scaled to a 60 Hz frame and never warns.
        (
            TextKey::SettingsAppearanceDisplay.text(locale).to_owned(),
            WaveformFpsCap::Fps60.frame_budget_ms(),
        )
    };
    let fraction = average.map_or(0.0, |ms| (ms / scale).clamp(0.0, 1.0));
    // 5 % of slack keeps timer jitter from flickering the warning.
    let fill: Color = match average {
        Some(ms) if cap.target_fps().is_some() && ms > target * 1.05 => p.amber,
        _ => p.green,
    };
    section(p, TextKey::SettingsPerformanceBudget.text(locale))
        .child(readout(
            p,
            TextKey::SettingsPerformanceFrameTime.text(locale),
            average.map_or_else(|| "—".to_owned(), |ms| format!("{ms:.1} ms")),
        ))
        .child(readout(
            p,
            TextKey::SettingsPerformanceFps.text(locale),
            average
                .filter(|ms| *ms > 0.0)
                .map_or_else(|| "—".to_owned(), |ms| format!("{:.0}", 1_000.0 / ms)),
        ))
        .child(readout(
            p,
            TextKey::SettingsPerformanceTarget.text(locale),
            target_text,
        ))
        .child(
            row()
                .key("settings-performance-budget-bar")
                .w_full()
                .h(6.0)
                .shrink_by(0.0)
                .fill(p.well)
                .child(el().w_frac(fraction).h_full().fill(fill)),
        )
        .child(
            label(
                TextKey::SettingsPerformanceFrameHint.text(locale),
                TYPE_META,
                500.0,
                p.muted,
            )
            .wrap()
            .w_full()
            .shrink_by(0.0),
        )
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let shows = |words| state.settings_shows(SettingsTab::Performance, words);
    let mut body = pane();
    if shows(GRAPHICS_WORDS) {
        body = body.child(graphics(state, p));
    }
    if shows(BUDGET_WORDS) {
        if shows(GRAPHICS_WORDS) {
            body = body.child(hairline(p));
        }
        body = body.child(budget(state, p));
    }
    body
}

#[cfg(test)]
mod tests {}
