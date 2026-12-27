//! Vertical channel fader geometry and pure visual track layers: recessed slot, accent fill
//! stripe, framed cap with centre index line, calibrated scale ticks with an emphasized unity
//! tick and `0dB` silkscreen label.
//!
//! Dimensions and layout footprints match the v0.2.0 band fader exactly; app adapters keep the
//! `ParamId` binding, live-control registry, tooltip and segmented meter column outside this
//! module.

use crate::theme::{Palette, TYPE_VALUE};
use rune::{Color, El, Live, TextStyle, col, el, text};

/// Fallback drag sensitivity for a band fader. The live meter is published on a 0..200 point
/// scale, so the LED ladder is bottom-anchored in its well.
pub const BAND_FADER_TRAVEL: f32 = 200.0;
/// Minimum laid-out height of a vertical band fader.
pub const BAND_FADER_MIN_H: f32 = 48.0;
/// Width of one band fader strip, including the meter column to its right.
pub const BAND_FADER_W: f32 = 64.0;

/// Left edge of the moving accent fill stripe inside the slot.
pub const BAND_FILL_X: f32 = 15.0;
/// Width of the moving accent fill stripe.
pub const BAND_FILL_W: f32 = 8.0;
/// Left edge of the fader cap.
pub const BAND_THUMB_X: f32 = 6.0;
/// Width of the fader cap.
pub const BAND_THUMB_W: f32 = 28.0;
/// Height of the fader cap.
pub const BAND_THUMB_H: f32 = 10.0;
/// Smallest fill fraction kept visible at the bottom of the slot.
pub const BAND_FILL_FLOOR: f32 = 0.004;

/// Unity (0 dB) position on the shared gain fader law, in 0..1. Kept as a local hardware
/// constant so the UI crate stays free of app dependencies.
pub const UNITY_FADER_FRACTION: f32 = 0.72;

/// Left edge of the optional segmented meter column beside the fader.
pub const BAND_METER_X: f32 = 54.0;
/// Width of the optional segmented meter column.
pub const BAND_METER_W: f32 = 6.0;
/// Base height of the optional segmented meter column.
pub const BAND_METER_H: f32 = 48.0;

/// Geometry `[x, y, w, h]` of the fader cap inside a track `height` points tall at `fraction`
/// (`0` bottom, `1` top). Out-of-range fractions clamp to the ends; non-finite fractions and
/// heights fall back safely. The bottom stop keeps [`BAND_FILL_FLOOR`] visible.
pub fn fader_thumb_rect(height: f32, fraction: f32) -> [f32; 4] {
    let height = if height.is_finite() {
        height.max(0.0)
    } else {
        BAND_FADER_MIN_H
    };
    let fill = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0).max(BAND_FILL_FLOOR)
    } else {
        BAND_FILL_FLOOR
    };
    [
        BAND_THUMB_X,
        height * (1.0 - fill) - BAND_THUMB_H * 0.5,
        BAND_THUMB_W,
        BAND_THUMB_H,
    ]
}

/// The recessed 10 pt slot with a crisp hairline lip and a flat well moat around it, centred in
/// the band strip.
pub fn vertical_fader_slot(p: &Palette) -> El {
    el().absolute(14.0, 0.0)
        .w(10.0)
        .h_full()
        .radius(1.0)
        .fill(p.well)
        .border(1.0, p.line)
        .outline(1.0, 0.0, p.well)
}

/// The accent fill stripe anchored to the bottom of the slot, driven by a live 0..1 height
/// fraction.
pub fn vertical_fader_fill(accent: Color, fill: &Live<f32>) -> El {
    el().absolute(BAND_FILL_X, 0.0)
        .w(BAND_FILL_W)
        .h_full()
        .origin(0.5, 1.0)
        .live_h_frac(fill)
        .fill(accent.alpha(0.72))
}

/// Width of the crisp horizontal centre index line across the fader cap.
const FADER_CAP_INDEX_W: f32 = 18.0;
/// Height of the cap's centre index line.
const FADER_CAP_INDEX_H: f32 = 2.0;

/// The raised fader cap with an accent outline, a crisp horizontal centre index line and flat
/// hover feedback, moved by a live `[x, y, w, h]` rect.
pub fn vertical_fader_thumb(p: &Palette, accent: Color, thumb: &Live<[f32; 4]>) -> El {
    el().absolute(BAND_THUMB_X, 0.0)
        .size(BAND_THUMB_W, BAND_THUMB_H)
        .center()
        .fill(p.panel_hi)
        .border(1.0, accent)
        .hover_fill(p.control_hover)
        .hover_border(accent)
        .live_rect(thumb)
        .child(el().w(FADER_CAP_INDEX_W).h(FADER_CAP_INDEX_H).fill(p.ink))
}

/// Left edge of the scale tick column inside the unity-mark overlay, one point right of the slot.
const FADER_TICK_COL_X: f32 = 24.0;
/// Width of the tick column; the `0dB` label starts at x = 34.
const FADER_TICK_COL_W: f32 = 8.0;
/// Inset of the ticks from the column's left edge, clearing the slot's well moat.
const FADER_TICK_INSET: f32 = 1.0;
/// Width of a minor calibration tick.
const FADER_TICK_MINOR_W: f32 = 4.0;
/// Width of the emphasized unity (`0dB`) tick; ends two points left of the label column.
const FADER_TICK_UNITY_W: f32 = 7.0;
/// Thickness of a minor calibration tick.
const FADER_TICK_THICK: f32 = 1.0;
/// Thickness of the emphasized unity (`0dB`) tick.
const FADER_UNITY_TICK_THICK: f32 = 2.0;
/// Minor calibration positions (bottom to top), excluding the top and bottom edge stops.
const FADER_MINOR_KEYS: [f32; 3] = [0.25, 0.5, 0.75];
/// Smallest separation between the unity tick and a minor tick before the minor tick is dropped.
const FADER_UNITY_MINOR_GAP: f32 = 0.06;

/// Minor calibration positions kept for a given unity fraction, bottom to top. A minor key close
/// to the unity line is dropped so the emphasized `0dB` tick never collides with it at short heights.
fn fader_scale_minor_keys(unity: f32) -> Vec<f32> {
    let unity = if unity.is_finite() {
        unity.clamp(0.0, 1.0)
    } else {
        UNITY_FADER_FRACTION
    };
    FADER_MINOR_KEYS
        .into_iter()
        .filter(|key| (key - unity).abs() >= FADER_UNITY_MINOR_GAP)
        .collect()
}

/// One flat horizontal scale tick at `fraction` (`0` bottom, `1` top) of the fader travel.
fn fader_scale_tick(fraction: f32, width: f32, thickness: f32, color: Color) -> El {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bar = el().w(width).h(thickness).ml(FADER_TICK_INSET).fill(color);
    let overlay = || col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    if fraction >= 1.0 {
        overlay().justify_start().child(bar)
    } else if fraction <= 0.0 {
        overlay().justify_end().child(bar)
    } else {
        overlay().justify_end().child(
            col()
                .w_full()
                .h_frac(fraction)
                .justify_start()
                .child(bar.mt(-thickness * 0.5)),
        )
    }
}

/// The calibrated scale ticks and the unity `0dB` mark at `unity` (0..1) of the strip height:
/// minor edge and midpoint ticks, an emphasized unity tick centered on the unity line, and its
/// `0dB` silkscreen label. Returns `[ticks, label]` so callers preserve the v0.2.0 paint order.
pub fn vertical_fader_unity_marks(p: &Palette, unity: f32) -> [El; 2] {
    let unity = if unity.is_finite() {
        unity.clamp(0.0, 1.0)
    } else {
        UNITY_FADER_FRACTION
    };
    let minor_color = p.muted.alpha(0.6);
    let mut ticks = el()
        .absolute(FADER_TICK_COL_X, 0.0)
        .w(FADER_TICK_COL_W)
        .h_full()
        .child(fader_scale_tick(
            1.0,
            FADER_TICK_MINOR_W,
            FADER_TICK_THICK,
            minor_color,
        ))
        .child(fader_scale_tick(
            0.0,
            FADER_TICK_MINOR_W,
            FADER_TICK_THICK,
            minor_color,
        ));
    for key in fader_scale_minor_keys(unity) {
        ticks = ticks.child(fader_scale_tick(
            key,
            FADER_TICK_MINOR_W,
            FADER_TICK_THICK,
            minor_color,
        ));
    }
    ticks = ticks.child(fader_scale_tick(
        unity,
        FADER_TICK_UNITY_W,
        FADER_UNITY_TICK_THICK,
        p.ink.alpha(0.9),
    ));
    let label = col()
        .absolute(34.0, 0.0)
        .w(20.0)
        .h_full()
        .justify_end()
        .child(
            col().w_full().h_frac(unity).justify_start().child(
                text("0dB")
                    .font(TextStyle::new(TYPE_VALUE, 650.0))
                    .color(p.muted)
                    .truncate(),
            ),
        );
    [ticks, label]
}

/// Complete visual track for one vertical fader: recessed slot, live accent fill, framed cap,
/// calibrated scale ticks, unity `0dB` tick and label. The returned element fills its parent
/// (`w_full`/`h_full`); place it in a sized, interactive fader root alongside an optional meter
/// column at [`BAND_METER_X`].
pub fn vertical_fader_track<S: 'static>(
    p: &Palette,
    accent: Color,
    fill: &Live<f32>,
    thumb: &Live<[f32; 4]>,
    unity: f32,
) -> El {
    let [mark, label] = vertical_fader_unity_marks(p, unity);
    col()
        .w_full()
        .h_full()
        .child(vertical_fader_slot(p))
        .child(vertical_fader_fill(accent, fill))
        .child(vertical_fader_thumb(p, accent, thumb))
        .child(mark)
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.0e-4
    }

    fn assert_rect(actual: [f32; 4], expected: [f32; 4]) {
        for (a, e) in actual.into_iter().zip(expected) {
            assert!(close(a, e), "expected {expected:?}, got {actual:?}");
        }
    }

    #[test]
    fn fader_thumb_rect_spans_bottom_centre_and_top() {
        // 0.0 sits at the bottom stop with the tiny visible fill floor.
        assert_rect(
            fader_thumb_rect(200.0, 0.0),
            [
                BAND_THUMB_X,
                200.0 * (1.0 - BAND_FILL_FLOOR) - BAND_THUMB_H * 0.5,
                BAND_THUMB_W,
                BAND_THUMB_H,
            ],
        );
        assert_rect(fader_thumb_rect(200.0, 0.5), [6.0, 95.0, 28.0, 10.0]);
        assert_rect(fader_thumb_rect(200.0, 1.0), [6.0, -5.0, 28.0, 10.0]);
    }

    #[test]
    fn fader_thumb_rect_clamps_out_of_range_and_non_finite_inputs() {
        // Below zero clamps to the bottom stop; above one clamps to the top stop.
        assert_rect(fader_thumb_rect(200.0, -0.4), fader_thumb_rect(200.0, 0.0));
        assert_rect(fader_thumb_rect(200.0, 1.4), fader_thumb_rect(200.0, 1.0));
        assert_rect(
            fader_thumb_rect(200.0, f32::NAN),
            fader_thumb_rect(200.0, 0.0),
        );
        assert_rect(
            fader_thumb_rect(200.0, f32::INFINITY),
            fader_thumb_rect(200.0, 0.0),
        );
        // Non-finite and negative heights fall back to the minimum / zero height.
        assert_rect(fader_thumb_rect(f32::NAN, 0.5), [6.0, 19.0, 28.0, 10.0]);
        assert_rect(fader_thumb_rect(-40.0, 0.5), [6.0, -5.0, 28.0, 10.0]);
        // The cap stays inside the strip width at every position.
        for fraction in [-1.0, 0.0, 0.25, 0.5, 0.75, 1.0, 2.0] {
            let [x, y, w, h] = fader_thumb_rect(160.0, fraction);
            assert_eq!((x, w, h), (BAND_THUMB_X, BAND_THUMB_W, BAND_THUMB_H));
            assert!(x >= 0.0 && x + w <= BAND_FADER_W);
            assert!(y.is_finite());
        }
    }

    #[test]
    fn unity_marks_use_the_gain_fader_unity_fraction() {
        assert!(close(UNITY_FADER_FRACTION, 0.72));
        // The optional meter column starts right after the 0dB label and stays inside the strip.
        const {
            assert!(BAND_METER_X >= 34.0 + 20.0);
            assert!(BAND_METER_X + BAND_METER_W <= BAND_FADER_W);
        }
    }

    #[test]
    fn scale_minor_ticks_drop_the_key_next_to_unity() {
        assert_eq!(
            fader_scale_minor_keys(UNITY_FADER_FRACTION),
            vec![0.25, 0.5]
        );
        assert_eq!(fader_scale_minor_keys(0.5), vec![0.25, 0.75]);
        assert_eq!(fader_scale_minor_keys(0.9), vec![0.25, 0.5, 0.75]);
        assert_eq!(fader_scale_minor_keys(f32::NAN), vec![0.25, 0.5]);
        for unity in [-1.0_f32, 0.0, 0.2, 0.72, 0.75, 1.0, 2.0] {
            let clamped = unity.clamp(0.0, 1.0);
            for key in fader_scale_minor_keys(unity) {
                assert!((0.0..=1.0).contains(&key));
                assert!((key - clamped).abs() >= FADER_UNITY_MINOR_GAP - 1.0e-6);
            }
        }
    }

    #[test]
    fn scale_ticks_and_cap_index_fit_their_budgets() {
        // Ticks stay inside the 8 pt column between the slot (x = 14..24) and the 0dB label (x = 34).
        const {
            assert!(FADER_TICK_COL_X + FADER_TICK_INSET > 24.0);
            assert!(FADER_TICK_COL_X + FADER_TICK_INSET + FADER_TICK_UNITY_W < 34.0);
            assert!(FADER_TICK_COL_X + FADER_TICK_COL_W <= BAND_METER_X);
            // The cap's centre index line stays inside the framed cap at every position.
            assert!(FADER_CAP_INDEX_W > 0.0 && FADER_CAP_INDEX_W <= BAND_THUMB_W - 2.0);
            assert!(FADER_CAP_INDEX_H > 0.0 && FADER_CAP_INDEX_H <= BAND_THUMB_H - 2.0);
        }
    }
}
