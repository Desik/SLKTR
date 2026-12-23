//! Thin status footer.

use super::theme::{FOOTER_H, HARDWARE_RADIUS, TYPE_FOOTER, TYPE_META, label, mono, palette};
use crate::audio::engine::RECORD_MAX_SECONDS;
use crate::{RecordingUi, State};
use rune::{El, TextStyle, el, row, text};

pub(crate) fn footer(state: &State, short: bool) -> El {
    let p = palette(state.settings.theme);
    let height = if short { 12. } else { FOOTER_H };
    let mut bar = row()
        .key("status-footer")
        .shrink_by(0.)
        .w_full()
        .h(height)
        .items_center()
        .justify_between()
        .gap(10.0);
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
                .h(height)
                .center()
                .fill(colour.alpha(0.12))
                .child(label(&progress, TYPE_META, 700.0, colour)),
        );
    }
    let autodj_status = state.autodj.footer_status(state);
    let duplicate_status = autodj_status.as_ref().is_some_and(|(autodj_text, _)| {
        autodj_text.trim().eq_ignore_ascii_case(state.status.trim())
    });
    if let Some((autodj_text, blocked)) = autodj_status {
        let colour = if blocked { p.amber } else { p.green };
        bar = bar.child(
            el().key("autodj-footer-status")
                .px(7.0)
                .h(height)
                .shrink_by(0.0)
                .center()
                .radius(HARDWARE_RADIUS)
                .fill(colour.alpha(0.14))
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
                .h(height)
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
    let status_text = if duplicate_status {
        ""
    } else {
        state.status.as_str()
    };
    bar.child(
        text(status_text)
            .key("status")
            .font(TextStyle::new(TYPE_FOOTER, 500.0))
            .color(p.muted)
            .truncate()
            .grow(1.0)
            .min_w(0.0),
    )
    .child(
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
                label(&state.output_status, TYPE_META, 500.0, p.dim)
                    .truncate()
                    .max_w(430.0),
            ),
    )
}
