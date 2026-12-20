//! Thin status footer.

use super::controls::{labeled_icon_button, tiny_button, tiny_button_tx};
use super::icons::RESCAN;
use super::learn;
use super::theme::{FOOTER_H, HARDWARE_RADIUS, TYPE_FOOTER, TYPE_META, label, mono, palette};
use crate::audio::engine::RECORD_MAX_SECONDS;
use crate::{RecordingUi, State, preset};
use rune::{El, Icon, TextStyle, el, icon, row, text};

static SAMPLER_ARROW: Icon = Icon {
    name: "slktr-sampler-arrow",
    view: 10.0,
    body: r#"<path d="M0 2.5H10L5 7.5Z" fill="currentColor"/>"#,
};

pub(crate) fn footer(state: &State, show_sampler: bool, short: bool) -> El {
    let p = palette(state.settings.theme);
    let toggle = tiny_button_tx(
        p,
        "sampler-toggle",
        if show_sampler {
            "HIDE SAMPLER"
        } else {
            "SHOW SAMPLER"
        },
        false,
        p.deck_a,
        move |state, _| {
            if short {
                state.sampler_drawer = !show_sampler;
                return;
            }
            state.settings.sampler_hidden = state.sampler_visible();
            if let Err(error) = preset::save_settings(&state.settings) {
                state.status = format!("Could not save sampler preference: {error}");
            }
        },
    )
    .size(116.0, 24.0)
    .pl(18.0)
    .child(
        icon(&SAMPLER_ARROW, 10.0)
            .color(p.deck_a)
            .rotate(if show_sampler {
                0.0
            } else {
                std::f32::consts::PI
            })
            .absolute(8.0, 7.0)
            .inert(),
    )
    .center();
    let mut bar = row()
        .w_full()
        .h(if short { 24.0 } else { FOOTER_H })
        .items_center()
        .justify_between()
        .gap(10.0)
        .child(toggle);
    let library_toggle = tiny_button(
        p,
        "dj-library-toggle",
        "LIBRARY",
        state.library_visible,
        p.amber,
        State::toggle_dj_library,
    )
    .size(72.0, 24.0)
    .center();
    bar = bar.child(library_toggle);
    if let RecordingUi::Capturing(seconds) = state.recording {
        let remaining = RECORD_MAX_SECONDS.saturating_sub(seconds);
        let colour = if remaining <= 15 { p.amber } else { p.red };
        let mut progress = format!(
            "REC   {:02}:{:02} / {:02}:{:02}",
            seconds / 60,
            seconds % 60,
            RECORD_MAX_SECONDS / 60,
            RECORD_MAX_SECONDS % 60
        );
        if remaining <= 15 {
            progress.push_str(&format!("   ·   {remaining}s LEFT"));
        }
        bar = bar.child(
            el().key("record-progress")
                .px(7.0)
                .h(24.0)
                .center()
                .fill(colour.alpha(0.12))
                .border(1.0, colour.alpha(0.4))
                .child(label(&progress, TYPE_META, 700.0, colour)),
        );
    }
    if let Some((autodj_text, blocked)) = state.autodj.footer_status(state) {
        let colour = if blocked { p.amber } else { p.green };
        bar = bar.child(
            el().key("autodj-footer-status")
                .px(7.0)
                .h(24.0)
                .shrink_by(0.0)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(colour.alpha(0.14))
                .border(1.0, colour.alpha(0.45))
                .child(
                    mono(autodj_text, TYPE_META, 750.0, colour)
                        .max_w(220.0)
                        .truncate(),
                ),
        );
    }
    let analysis = state.analysis_progress();
    if analysis.active {
        let fraction = if analysis.total > 0 {
            (analysis.done as f32 / analysis.total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        bar = bar.child(
            row()
                .key("analysis-progress")
                .h(24.0)
                .gap(6.0)
                .items_center()
                .child(
                    el().w(48.0)
                        .min_w(48.0)
                        .h(6.0)
                        .radius(HARDWARE_RADIUS)
                        .fill(p.well)
                        .border(1.0, p.line)
                        .clip_x()
                        .child(el().h_full().w_frac(fraction).fill(p.amber)),
                )
                .child(
                    mono(
                        format!("ANALYZING {}/{}", analysis.done, analysis.total),
                        TYPE_META,
                        700.0,
                        p.amber,
                    )
                    .shrink_by(0.0),
                ),
        );
    }
    bar.child(learn::feedback(state, short).unwrap_or_else(|| {
        text(state.status.as_str())
            .key("status")
            .font(TextStyle::new(TYPE_FOOTER, 500.0))
            .color(p.muted)
            .truncate()
            .grow(1.0)
            .min_w(0.0)
    }))
    .child(if state.learn.active() {
        learn::learn_bar(state)
    } else {
        row()
            .gap(7.0)
            .items_center()
            .child(
                text(state.midi.status())
                    .font(TextStyle::new(TYPE_META, 500.0))
                    .color(p.dim)
                    .truncate()
                    .max_w(230.0),
            )
            .child(
                labeled_icon_button(p, "midi-rescan", "RESCAN", &RESCAN, false, p.blue)
                    .on_press(|state: &mut State| state.rescan_midi()),
            )
            .child(
                label(&state.output_status, TYPE_META, 500.0, p.dim)
                    .truncate()
                    .max_w(430.0),
            )
    })
}
