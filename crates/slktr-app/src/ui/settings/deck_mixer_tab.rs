//! Deck and mixer feel.

#![forbid(unsafe_code)]

use super::{SettingsTab, hairline, pane, section_title, setting_line};
use crate::State;
use crate::audio::engine::{CrossfaderCurve, crossfader_gains_with_cut_in};
use crate::params::{IsolatorMode, ParamId, band_fader_from_db, band_knob_from_db};
use crate::preset::{
    AppSettings, CrossfaderCurveSetting, CustomCrossoversHz, DeckMixerSettings, DefaultPitchRange,
};
use crate::ui::controls::wheel_notches;
use crate::ui::theme::{
    HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, TYPE_VALUE, label, mono,
};
use crate::ui::tooltip::{TooltipExt, tr};
use rune::{Cursor, Drag, El, Phase, Shape, Tx, WheelEvent, canvas_with, col, el, row};
use slktr_core::i18n::TextKey;
use slktr_core::i18n::reason;
use slktr_core::say;
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_ui::knob::{KnobArc, KnobSpec, knob_dial};
use slktr_ui::popover::settings_segmented_button as popover_segmented_button;

const ISOLATOR_WORDS: &str =
    "isolator mode crossovers frequencies sub bass mid hz isolator preview faders knobs";
const PITCH_WORDS: &str = "default pitch range 8 12";
const CURVE_WORDS: &str = "crossfader curve blend cut linear cut-in lag";
const VINYL_WORDS: &str = "vinyl start brake ramp";
pub(super) const KEYWORDS: &[&str] = &[ISOLATOR_WORDS, PITCH_WORDS, CURVE_WORDS, VINYL_WORDS];

const CURVE_H: f32 = 64.0;
const FIELD_W: f32 = 46.0;
/// Left column of the isolator preview: the row names and the fader scale.
const GUTTER_W: f32 = 44.0;
const FADER_H: f32 = 72.0;
const KNOB_SIZE: f32 = 32.0;
const KNOB_CELL_W: f32 = 72.0;
const KNOB_CELL_H: f32 = 50.0;
/// Room for the fader cap above and below its travel.
const FADER_INSET: f32 = 4.0;
/// Height of a 9 pt scale label.
const SCALE_H: f32 = 12.0;

fn persist(state: &mut State) {
    if let Err(error) = state.save_mixer_choice() {
        state.status = say!(TextKey::StatusSettingsSaveFailed, reason(&error));
    }
}

/// A numeric field: drag up or down, or turn the wheel, to step it. Double-click resets it.
/// `set` gets the new value and whether to save it now.
#[allow(clippy::too_many_arguments)]
fn stepper(
    locale: Locale,
    p: &Palette,
    key: &'static str,
    name: &'static str,
    spanish: &'static str,
    text: String,
    step: f32,
    reset: f32,
    get: impl Fn(&State) -> f32 + Copy + 'static,
    set: impl Fn(&mut State, f32, bool) + Copy + 'static,
) -> El {
    row()
        .key(key)
        .role("slider")
        .label(format!("{} {text}", tr(name, spanish).get(locale)))
        .focusable(true)
        .w(FIELD_W)
        .h(26.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_drag(move |state: &mut State, drag: &mut Drag, _| {
            if drag.cancelled() {
                return;
            }
            if drag.phase == Phase::Down {
                drag.data = get(state);
                return;
            }
            let next = drag.data + (-drag.dy / 4.0).round() * step;
            set(state, next, drag.phase == Phase::Up);
        })
        .on_wheel(move |state: &mut State, event: WheelEvent, _: &mut Tx| {
            let notches = wheel_notches(&event);
            if event.momentum || notches == 0.0 {
                return false;
            }
            let next = get(state) + notches * step;
            set(state, next, true);
            true
        })
        .on_double_press(move |state: &mut State| set(state, reset, true))
        .text_tooltip(
            tr(name, spanish),
            Some(tr(
                "Drag or scroll to change. Double-click to reset.",
                "Arrastra o usa la rueda para cambiar. Doble clic para restablecer.",
            )),
        )
        .child(mono(text, TYPE_BUTTON_SMALL, 500.0, p.muted))
}

fn unit(p: &Palette, text: &str) -> El {
    label(text, TYPE_META, 500.0, p.muted).shrink_by(0.0)
}

fn segment(
    p: &Palette,
    key: &'static str,
    caption: &str,
    active: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    popover_segmented_button(p, key, caption, active, p.muted, on_press)
}

fn isolator_row(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let pills = [
        (IsolatorMode::SoundSystem, "settings-isolator-system"),
        (IsolatorMode::Club, "settings-isolator-club"),
        (IsolatorMode::Standard, "settings-isolator-standard"),
    ]
    .map(|(mode, key)| {
        segment(
            p,
            key,
            mode.label(),
            state.settings.isolator_mode == mode,
            move |state: &mut State| state.set_isolator_mode(mode),
        )
        .tooltip(TooltipId::IsolatorMode)
    });
    setting_line(
        p,
        TextKey::MixerIsolatorMode.text(locale),
        row().gap(2.0).children(pills),
    )
}

fn crossovers(state: &State) -> [f32; 3] {
    [
        ParamId::CROSSOVER_SUB_HZ,
        ParamId::CROSSOVER_BASS_HZ,
        ParamId::CROSSOVER_MID_HZ,
    ]
    .map(|id| state.params.get(id))
}

fn set_crossover(state: &mut State, band: usize, hz: f32, save: bool) {
    let mut splits = crossovers(state);
    splits[band] = hz;
    let [sub_hz, bass_hz, mid_hz] = splits;
    let custom = CustomCrossoversHz {
        sub_hz,
        bass_hz,
        mid_hz,
    }
    .clamped();
    state.settings.deck_mixer.custom_crossovers = Some(custom);
    state
        .params
        .apply_isolator_mode_with_overrides(state.settings.isolator_mode, Some(custom));
    if save {
        persist(state);
    }
}

fn reset_crossovers(state: &mut State) {
    state.settings.deck_mixer.custom_crossovers = None;
    state
        .params
        .apply_isolator_mode(state.settings.isolator_mode);
    persist(state);
}

/// The four bands on a logarithmic 20 Hz to 20 kHz scale. With `sub_unused`, the lowest is dimmed.
fn band_bar(p: &Palette, splits: [f32; 3], sub_unused: bool) -> El {
    let mut colors = p.band_colors;
    if sub_unused {
        colors[0] = colors[0].alpha(0.3);
    }
    canvas_with(move |[width, height], _scale| {
        let position = |hz: f32| (hz.max(20.0) / 20.0).log10() / 3.0;
        let edges = [
            0.0,
            position(splits[0]),
            position(splits[1]),
            position(splits[2]),
            1.0,
        ];
        let mut shape = Shape::new();
        for (band, color) in colors.into_iter().enumerate() {
            let left = edges[band] * width;
            let span = (edges[band + 1] * width - left - 2.0).max(0.0);
            shape = shape.rect([left, 0.0, span, height], color);
        }
        shape
    })
    .w_full()
    .h(4.0)
    .shrink_by(0.0)
    .inert()
}

fn crossover_row(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let splits = crossovers(state);
    let mode = state.settings.isolator_mode;
    let defaults = mode.crossovers_hz();
    let names = [
        ("Sub crossover", "Cruce de subgraves"),
        ("Bass crossover", "Cruce de graves"),
        ("Mid crossover", "Cruce de medios"),
    ];
    let captions = ["SUB", "BASS", "MID"];
    let keys = [
        "settings-crossover-sub",
        "settings-crossover-bass",
        "settings-crossover-mid",
    ];
    let steps = [5.0, 10.0, 100.0];
    let mut fields = row().shrink_by(0.0).items_center().gap(8.0);
    for band in 0..3 {
        let mut field = row()
            .items_center()
            .gap(3.0)
            .child(unit(p, captions[band]))
            .child(stepper(
                state.settings.locale,
                p,
                keys[band],
                names[band].0,
                names[band].1,
                format!("{:.0}", splits[band]),
                steps[band],
                defaults[band],
                move |state| crossovers(state)[band],
                move |state, hz, save| set_crossover(state, band, hz, save),
            ));
        // Standard has no SUB band of its own. The split still feeds the meters.
        if band == 0 && mode == IsolatorMode::Standard {
            field = field.opacity(0.42);
        }
        fields = fields.child(field);
    }
    fields = fields.child(
        segment(
            p,
            "settings-crossover-reset",
            TextKey::UiReset.text(locale),
            false,
            reset_crossovers,
        )
        .text_tooltip(
            tr("Reset crossovers", "Restablecer cruces"),
            Some(tr(
                "Use the splits of the isolator mode.",
                "Usa los cortes del modo de aislador.",
            )),
        ),
    );
    setting_line(p, TextKey::MixerCrossovers.text(locale), fields)
}

fn hz_text(hz: f32) -> String {
    if hz < 1_000.0 {
        return format!("{hz:.0}");
    }
    let thousands = format!("{:.1}", hz / 1_000.0);
    format!("{}k", thousands.strip_suffix(".0").unwrap_or(&thousands))
}

/// The frequencies `band` controls. Standard's LOW reaches from the bottom to the bass split.
fn band_range(mode: IsolatorMode, band: usize, splits: [f32; 3]) -> String {
    let edges = [20.0, splits[0], splits[1], splits[2], 20_000.0];
    let low = if mode.linked_bands(band).len() > 1 {
        edges[0]
    } else {
        edges[band]
    };
    format!("{}–{}", hz_text(low), hz_text(edges[band + 1]))
}

/// Where a fader position sits in a preview fader's height.
fn fader_y(position: f32) -> f32 {
    FADER_INSET + (1.0 - position) * (FADER_H - 2.0 * FADER_INSET)
}

/// A still fader with its cap at `position`, `0.0` (bottom) to `1.0` (top). The hairline across
/// the column marks unity.
fn mini_fader(p: &Palette, accent: rune::Color, position: f32) -> El {
    let (well, cap, line) = (p.well, p.muted, p.line);
    canvas_with(move |[width, height], _scale| {
        let center = (width * 0.5).round();
        let y = fader_y(position);
        Shape::new()
            .rect([0.0, y.round(), width, 1.0], line)
            .rect([center - 2.0, 0.0, 4.0, height], well)
            .rect([center - 1.0, y, 2.0, height - y], accent)
            .rect([center - 8.0, y - 4.0, 16.0, 8.0], cap)
            .rect([center - 8.0, y - 1.0, 16.0, 2.0], accent)
    })
    .w_full()
    .h(FADER_H)
    .shrink_by(0.0)
    .inert()
}

fn scale_text(p: &Palette, text: String) -> El {
    mono(text, 9.0, 500.0, p.muted)
}

/// A scale label centred on `y`, kept inside the fader's height, right-aligned in the gutter.
fn gutter_mark(p: &Palette, text: String, y: f32) -> El {
    row()
        .absolute(
            0.0,
            (y - SCALE_H * 0.5).clamp(0.0, FADER_H - SCALE_H).round(),
        )
        .w(GUTTER_W - 2.0)
        .h(SCALE_H)
        .justify_end()
        .items_center()
        .child(scale_text(p, text))
}

fn gutter_name(p: &Palette, text: &str) -> El {
    label(text, 9.0, 800.0, p.muted)
}

/// A still knob at unity with its arc scale: kill bottom left, 0 at twelve o'clock, boost bottom
/// right.
fn mini_knob(p: &Palette, accent: rune::Color, cap: f32) -> El {
    let left = (KNOB_CELL_W - KNOB_SIZE) * 0.5;
    let mark = |text: String, x: f32, y: f32| {
        row()
            .absolute(x, y)
            .w(20.0)
            .h(SCALE_H)
            .center()
            .child(scale_text(p, text))
    };
    let dial = knob_dial::<State>(
        p,
        KnobSpec {
            arc: KnobArc::Unipolar,
            ..KnobSpec::new(band_knob_from_db(0.0, cap), accent, KNOB_SIZE)
        },
    )
    .inert();
    el().w(KNOB_CELL_W)
        .h(KNOB_CELL_H)
        .shrink_by(0.0)
        .child(mark("0".to_owned(), (KNOB_CELL_W - 20.0) * 0.5, 0.0))
        .child(el().absolute(left, SCALE_H + 1.0).child(dial))
        .child(mark("-∞".to_owned(), left - 18.0, KNOB_CELL_H - SCALE_H))
        .child(mark(
            format!("+{cap:.0}"),
            left + KNOB_SIZE - 2.0,
            KNOB_CELL_H - SCALE_H,
        ))
}

/// One column per band with its name, range, fader and knob, under a shared scale.
fn isolator_preview(state: &State, p: &Palette) -> El {
    let mode = state.settings.isolator_mode;
    let cap = mode.cap_db();
    let splits = crossovers(state);
    let gutter = col()
        .w(GUTTER_W)
        .min_w(GUTTER_W)
        .shrink_by(0.0)
        .gap(4.0)
        .child(el().h(26.0).shrink_by(0.0))
        .child(
            el().w(GUTTER_W)
                .h(FADER_H)
                .shrink_by(0.0)
                .child(gutter_mark(p, format!("+{cap:.0}"), fader_y(1.0)))
                .child(gutter_mark(
                    p,
                    "0".to_owned(),
                    fader_y(band_fader_from_db(0.0, cap)),
                ))
                .child(gutter_mark(p, "-∞".to_owned(), fader_y(0.0)))
                .child(
                    row()
                        .absolute(0.0, FADER_H * 0.55)
                        .child(gutter_name(p, "FADERS")),
                ),
        )
        .child(
            row()
                .h(KNOB_CELL_H)
                .shrink_by(0.0)
                .items_center()
                .child(gutter_name(
                    p,
                    TextKey::UiKnobsCaps.text(state.settings.locale),
                )),
        );
    let strips = mode.control_bands().iter().map(|&band| {
        let accent = p.band_colors[band];
        col()
            .grow(1.0)
            .w(0.0)
            .min_w(0.0)
            .items_center()
            .gap(4.0)
            .child(
                col()
                    .h(26.0)
                    .shrink_by(0.0)
                    .items_center()
                    .gap(1.0)
                    .child(label(mode.band_label(band), 10.0, 800.0, accent))
                    .child(mono(band_range(mode, band, splits), 9.0, 500.0, p.muted)),
            )
            .child(mini_fader(p, accent, band_fader_from_db(0.0, cap)))
            .child(mini_knob(p, accent, cap))
    });
    row()
        .w_full()
        .shrink_by(0.0)
        .items_start()
        .child(gutter)
        .children(strips)
}

/// Mode, splits and the preview of what they give, as one card.
fn isolator_card(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let mode = state.settings.isolator_mode;
    col()
        .w_full()
        .shrink_by(0.0)
        .px(8.0)
        .py(6.0)
        .gap(5.0)
        .radius(HARDWARE_RADIUS)
        .border(1.0, p.line)
        .child(isolator_row(state, p))
        .child(crossover_row(state, p))
        .child(band_bar(
            p,
            crossovers(state),
            mode == IsolatorMode::Standard,
        ))
        .child(
            row()
                .w_full()
                .shrink_by(0.0)
                .items_center()
                .justify_between()
                .pt(3.0)
                .child(section_title(p, TextKey::MixerIsolatorPreview.text(locale)))
                .child(mono(
                    TextKey::UiUnity0DbMaxDbCaps.with(locale, &[&format!("{:.0}", mode.cap_db())]),
                    TYPE_VALUE,
                    500.0,
                    p.muted,
                )),
        )
        .child(isolator_preview(state, p))
}

fn set_pitch_range(state: &mut State, range: DefaultPitchRange) {
    state.settings.deck_mixer.default_pitch_range = range;
    state.wide_pitch = [range == DefaultPitchRange::Pct12; 2];
    persist(state);
}

fn pitch_row(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let pills = [
        (DefaultPitchRange::Pct8, "±8%", "settings-pitch-8"),
        (DefaultPitchRange::Pct12, "±12%", "settings-pitch-12"),
    ]
    .map(|(range, caption, key)| {
        segment(
            p,
            key,
            caption,
            state.settings.deck_mixer.default_pitch_range == range,
            move |state: &mut State| set_pitch_range(state, range),
        )
        .min_w(46.0)
    });
    setting_line(
        p,
        TextKey::MixerDefaultPitch.text(locale),
        row().gap(2.0).children(pills),
    )
}

impl State {
    /// The header's curve button: steps to the next curve and saves it.
    pub(crate) fn cycle_crossfader_curve(&mut self) {
        let before = self.params.get_choice(ParamId::CROSSFADER_CURVE);
        self.toggle_crossfader_curve();
        // Unchanged means the press only armed MIDI Learn.
        if self.params.get_choice(ParamId::CROSSFADER_CURVE) != before {
            self.remember_crossfader_curve();
        }
    }

    /// Writes the curve in use to the settings file.
    pub(crate) fn remember_crossfader_curve(&mut self) {
        self.settings.deck_mixer.crossfader_curve =
            CrossfaderCurveSetting::from_choice(self.params.get_choice(ParamId::CROSSFADER_CURVE));
        persist(self);
    }

    /// Ends an AutoDJ transition, which would otherwise put the old curve back when it finishes.
    fn take_over_crossfader_curve(&mut self) {
        if self.autodj.is_busy() {
            self.disengage_manual_override();
        }
    }
}

fn set_curve(state: &mut State, choice: usize) {
    if state.arm_learn(ParamId::CROSSFADER_CURVE) {
        return;
    }
    state.take_over_crossfader_curve();
    state.params.set(ParamId::CROSSFADER_CURVE, choice as f32);
    state.remember_crossfader_curve();
}

fn set_cut_in(state: &mut State, percent: f32, save: bool) {
    let percent = percent.clamp(0.0, 25.0);
    state.params.set(ParamId::CROSSFADER_CUT_IN_PCT, percent);
    state.settings.deck_mixer.crossfader_cut_in_pct = percent;
    if save {
        persist(state);
    }
}

/// The gain of both decks across the crossfader's travel, from the mixer's own formula.
fn curve_graph(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let curve = CrossfaderCurve::from_choice(state.params.get_choice(ParamId::CROSSFADER_CURVE));
    let cut_in = state.params.get(ParamId::CROSSFADER_CUT_IN_PCT);
    let (deck_a, deck_b, grid) = (p.deck_a, p.deck_b, p.line);
    let plot = canvas_with(move |[width, height], _scale| {
        const STEPS: u16 = 96;
        const SIDE: f32 = 20.0;
        const EDGE: f32 = 8.0;
        let span_x = (width - 2.0 * SIDE).max(0.0);
        let span_y = (height - 2.0 * EDGE).max(0.0);
        let mut lines: [Vec<[f32; 2]>; 2] = [Vec::new(), Vec::new()];
        for step in 0..=STEPS {
            let t = f32::from(step) / f32::from(STEPS);
            let gains = crossfader_gains_with_cut_in(t * 2.0 - 1.0, curve, cut_in);
            for (line, gain) in lines.iter_mut().zip(gains) {
                line.push([SIDE + t * span_x, EDGE + (1.0 - gain) * span_y]);
            }
        }
        let [a, b] = lines;
        Shape::new()
            .rect([SIDE, height * 0.5, span_x, 1.0], grid)
            .rect([width * 0.5, EDGE, 1.0, span_y], grid)
            .stroke(a, 1.5, deck_a)
            .stroke(b, 1.5, deck_b)
    })
    .absolute(0.0, 0.0)
    .w_full()
    .h_full()
    .inert();
    let side = |name: &str, color| label(name, TYPE_META, 800.0, color).shrink_by(0.0);
    row()
        .key("settings-curve-graph")
        .label(TextKey::MixerCurveChart.text(locale))
        .grow(1.0)
        .min_w(0.0)
        .h(CURVE_H)
        .px(6.0)
        .items_center()
        .justify_between()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(plot)
        .child(side("A", p.deck_a))
        .child(side("B", p.deck_b))
}

fn curve_section(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let selected = state.params.get_choice(ParamId::CROSSFADER_CURVE);
    let pills = [
        ("Blend", "settings-curve-blend"),
        ("Cut", "settings-curve-cut"),
        ("Linear", "settings-curve-linear"),
    ]
    .into_iter()
    .enumerate()
    .map(|(choice, (caption, key))| {
        crate::ui::header::curve_button(p, caption, choice, selected == choice)
            .key(key)
            .role("button")
            .label(caption)
            .checked(selected == choice)
            .focusable(true)
            .press_on_return()
            .h(slktr_ui::popover::POPOVER_SEGMENT_H)
            .on_press(move |state: &mut State| set_curve(state, choice))
            .grow(1.0)
            .tooltip(TooltipId::MixerCrossfaderCurve)
    });
    let percent = state.params.get(ParamId::CROSSFADER_CUT_IN_PCT);
    let cut_in = setting_line(
        p,
        TextKey::MixerCutInLag.text(locale),
        row()
            .items_center()
            .gap(4.0)
            .child(stepper(
                state.settings.locale,
                p,
                "settings-cut-in",
                "Cut-in lag",
                "Retardo de entrada",
                format!("{percent:.1}"),
                0.5,
                DeckMixerSettings::default().crossfader_cut_in_pct,
                |state| state.params.get(ParamId::CROSSFADER_CUT_IN_PCT),
                set_cut_in,
            ))
            .child(unit(p, "%")),
    );
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(label(
            TextKey::MixerCrossfaderCurve.text(locale),
            TYPE_BUTTON_SMALL,
            500.0,
            p.muted,
        ))
        .child(
            row()
                .w_full()
                .shrink_by(0.0)
                .gap(10.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .h(CURVE_H)
                        .justify_between()
                        .child(row().w_full().gap(2.0).children(pills))
                        .child(cut_in),
                )
                .child(curve_graph(state, p)),
        )
}

fn set_vinyl_start(state: &mut State, ms: f32, save: bool) {
    let ms = ms.round().clamp(0.0, 2_000.0);
    state.params.set(ParamId::VINYL_START_MS, ms);
    state.settings.deck_mixer.vinyl_start_ms = ms as u16;
    if save {
        persist(state);
    }
}

fn set_vinyl_brake(state: &mut State, ms: f32, save: bool) {
    let ms = ms.round().clamp(20.0, 2_000.0);
    state.params.set(ParamId::VINYL_BRAKE_MS, ms);
    state.settings.deck_mixer.vinyl_brake_ms = ms as u16;
    if save {
        persist(state);
    }
}

fn vinyl_row(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let defaults = DeckMixerSettings::default();
    let start = state.params.get(ParamId::VINYL_START_MS);
    let brake = state.params.get(ParamId::VINYL_BRAKE_MS);
    let fields = row()
        .items_center()
        .gap(4.0)
        .child(stepper(
            state.settings.locale,
            p,
            "settings-vinyl-start",
            "Vinyl start time",
            "Tiempo de arranque del vinilo",
            format!("{start:.0}"),
            10.0,
            f32::from(defaults.vinyl_start_ms),
            |state| state.params.get(ParamId::VINYL_START_MS),
            set_vinyl_start,
        ))
        .child(unit(p, "ms"))
        .child(stepper(
            state.settings.locale,
            p,
            "settings-vinyl-brake",
            "Vinyl brake time",
            "Tiempo de frenado del vinilo",
            format!("{brake:.0}"),
            10.0,
            f32::from(defaults.vinyl_brake_ms),
            |state| state.params.get(ParamId::VINYL_BRAKE_MS),
            set_vinyl_brake,
        ))
        .child(unit(p, "ms"));
    setting_line(p, TextKey::MixerVinylRamp.text(locale), fields)
}

/// Restores everything on this tab. Split-mono cueing belongs to the audio tab, so it stays.
fn reset_tab(state: &mut State) {
    let defaults = DeckMixerSettings {
        split_mono_cue: state.settings.deck_mixer.split_mono_cue,
        ..DeckMixerSettings::default()
    };
    state.take_over_crossfader_curve();
    state.params.set(
        ParamId::CROSSFADER_CURVE,
        defaults.crossfader_curve.to_choice() as f32,
    );
    state.params.set(
        ParamId::CROSSFADER_CUT_IN_PCT,
        defaults.crossfader_cut_in_pct,
    );
    state
        .params
        .set(ParamId::VINYL_START_MS, f32::from(defaults.vinyl_start_ms));
    state
        .params
        .set(ParamId::VINYL_BRAKE_MS, f32::from(defaults.vinyl_brake_ms));
    state.wide_pitch = [defaults.default_pitch_range == DefaultPitchRange::Pct12; 2];
    state.settings.deck_mixer = defaults;
    // Applies the mode's own splits and saves all of the settings.
    state.set_isolator_mode(AppSettings::default().isolator_mode);
}

pub(super) fn view(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let shows = |words| state.settings_shows(SettingsTab::Mixer, words);
    let mut sections = Vec::new();
    if shows(ISOLATOR_WORDS) {
        sections.push(isolator_card(state, p));
    }
    if shows(PITCH_WORDS) {
        sections.push(pitch_row(state, p));
    }
    if shows(CURVE_WORDS) {
        sections.push(curve_section(state, p));
    }
    if shows(VINYL_WORDS) {
        sections.push(vinyl_row(state, p));
    }
    let mut body = pane().gap(7.0);
    for (index, section) in sections.into_iter().enumerate() {
        if index > 0 {
            body = body.child(hairline(p));
        }
        body = body.child(section);
    }
    body.child(
        row().w_full().shrink_by(0.0).child(
            segment(
                p,
                "settings-mixer-reset",
                TextKey::LayoutReset.text(locale),
                false,
                reset_tab,
            )
            .text_tooltip(
                tr("Reset to default", "Restablecer"),
                Some(tr(
                    "Restore the deck and mixer settings on this tab.",
                    "Restaura los ajustes de platos y mezclador de esta pestaña.",
                )),
            ),
        ),
    )
}
