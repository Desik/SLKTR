//! Vertical channel fader geometry and pure visual track layers: recessed slot, accent fill
//! stripe, framed cap, unity hairline and `0dB` silkscreen label.
//!
//! Dimensions and colours match the v0.2.0 band fader exactly; app adapters keep the `ParamId`
//! binding, live-control registry, tooltip and segmented meter column outside this module.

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

/// The recessed 10 pt slot with a 1 pt hairline, centred in the band strip.
pub fn vertical_fader_slot(p: &Palette) -> El {
    el().absolute(14.0, 0.0)
        .w(10.0)
        .h_full()
        .fill(p.well)
        .border(1.0, p.line)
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

/// The raised fader cap with an accent outline, moved by a live `[x, y, w, h]` rect.
pub fn vertical_fader_thumb(p: &Palette, accent: Color, thumb: &Live<[f32; 4]>) -> El {
    el().absolute(BAND_THUMB_X, 0.0)
        .size(BAND_THUMB_W, BAND_THUMB_H)
        .fill(p.panel_hi)
        .border(1.0, accent)
        .live_rect(thumb)
}

/// The unity hairline and its `0dB` silkscreen label at `unity` (0..1) of the strip height.
/// Returns `[hairline, label]` so callers preserve the v0.2.0 paint order.
pub fn vertical_fader_unity_marks(p: &Palette, unity: f32) -> [El; 2] {
    let unity = if unity.is_finite() {
        unity.clamp(0.0, 1.0)
    } else {
        UNITY_FADER_FRACTION
    };
    let mark = col()
        .absolute(24.0, 0.0)
        .w(8.0)
        .h_full()
        .justify_end()
        .child(
            col()
                .w_full()
                .h_frac(unity)
                .justify_start()
                .child(el().w_full().h(1.0).fill(p.ink.alpha(0.42))),
        );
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
    [mark, label]
}

/// Complete visual track for one vertical fader: recessed slot, live accent fill, framed cap,
/// unity hairline and `0dB` label. The returned element fills its parent (`w_full`/`h_full`);
/// place it in a sized, interactive fader root alongside an optional meter column at
/// [`BAND_METER_X`].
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
        // The optional meter column starts right of the 0dB label.
        // The optional meter column starts right after the 0dB label and stays inside the strip.
        const {
            assert!(BAND_METER_X >= 34.0 + 20.0);
            assert!(BAND_METER_X + BAND_METER_W <= BAND_FADER_W);
        }
    }
}
