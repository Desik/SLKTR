//! Horizontal crossfader geometry and pure visual track layers: recessed rail, optional
//! AutoDJ sweep tint, sparse calibration ticks with a taller centre detent, and the framed cap
//! at its live position.
//!
//! Dimensions match the v0.2.0 master crossfader exactly. App adapters keep the `ParamId`
//! binding, AutoDJ ownership state, side buttons, tooltip and live-control registry.

use crate::theme::{HARDWARE_RADIUS, Palette};
use rune::{Color, El, Live, el};

/// Height of the crossfader toolbar row.
pub const CROSSFADER_WIDGET_H: f32 = 38.0;
/// Square footprint of the flanking `A` / `B` AutoDJ buttons.
pub const CROSSFADER_BUTTON_SIZE: f32 = 26.0;
/// Gap between the side buttons and the slider centre column.
pub const CROSSFADER_GAP: f32 = 6.0;
/// Width of the whole crossfader toolbar: `dj_master::PANEL_WIDTH` (292) minus 16 pt inset.
pub const CROSSFADER_TOTAL_W: f32 = 276.0;
/// Height of the interactive slider hit area.
pub const CROSSFADER_SLIDER_H: f32 = 18.0;
/// Width of the sliding cap.
pub const CROSSFADER_HANDLE_W: f32 = 26.0;
/// Height of the sliding cap.
pub const CROSSFADER_HANDLE_H: f32 = 16.0;
/// Height of the recessed horizontal rail slot.
pub const CROSSFADER_TRACK_H: f32 = 6.0;

/// Horizontal travel of the slider between the two side buttons, in points (212).
pub fn crossfader_travel() -> f32 {
    CROSSFADER_TOTAL_W - 2.0 * (CROSSFADER_BUTTON_SIZE + CROSSFADER_GAP)
}

/// Geometry `[x, y, w, h]` of the crossfader cap inside a `travel`-wide slider at `fraction`
/// (`0` Deck A, `0.5` centre, `1` Deck B). Out-of-range fractions clamp to the ends;
/// non-finite fractions rest at centre.
pub fn crossfader_thumb_rect(fraction: f32) -> [f32; 4] {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let handle_left = fraction * (crossfader_travel() - CROSSFADER_HANDLE_W);
    let handle_y = (CROSSFADER_SLIDER_H - CROSSFADER_HANDLE_H) * 0.5;
    [
        handle_left,
        handle_y,
        CROSSFADER_HANDLE_W,
        CROSSFADER_HANDLE_H,
    ]
}

/// Maps a pointer `x` inside a slider laid out `width` points wide to the `-1..=1`
/// crossfader value (`-1` Deck A end, `0` centre, `1` Deck B end).
pub fn crossfader_position_at(x: f32, width: f32) -> f32 {
    if !width.is_finite() || width <= 0.0 || !x.is_finite() {
        0.0
    } else {
        (x / width).clamp(0.0, 1.0) * 2.0 - 1.0
    }
}

/// The paint layers inside the crossfader slider, in v0.2.0 order: recessed rail, optional
/// AutoDJ sweep tint, seven calibration ticks (centre taller and brighter) and the cap as the
/// last child so ticks never paint over it.
///
/// `fraction` is the current `0..=1` position used for the cap's static layout alongside the
/// live `thumb` rect. `auto_sweeping` paints the translucent green tint (v0.2.0
/// `auto_dir.is_some()`), while `auto_owned` switches the cap to its green AutoDJ treatment
/// (v0.2.0 `auto_owns_crossfader`).
pub fn crossfader_track_children<S: 'static>(
    p: &Palette,
    fraction: f32,
    auto_sweeping: bool,
    auto_owned: bool,
    thumb: &Live<[f32; 4]>,
) -> Vec<El> {
    let travel = crossfader_travel();
    let track_h = CROSSFADER_TRACK_H;
    let track_y = (CROSSFADER_SLIDER_H - track_h) * 0.5;
    let handle_w = CROSSFADER_HANDLE_W;
    let handle_h = CROSSFADER_HANDLE_H;
    let [handle_left, handle_y, _, _] = crossfader_thumb_rect(fraction);

    let mut children = Vec::with_capacity(10);
    let rail = el()
        .absolute(0.0, track_y)
        .size(travel, track_h)
        .radius(1.0)
        .fill(p.well)
        .border(1.0, p.line);
    children.push(rail);
    if auto_sweeping {
        children.push(
            el().absolute(1.0, track_y + 1.0)
                .size((travel - 2.0).max(0.0), (track_h - 2.0).max(0.0))
                .radius(1.0)
                .fill(p.green.alpha(0.28)),
        );
    }
    // Sparse calibration ticks sit just above the slot; the centre detent is twice as wide and
    // runs the full slot height so it stays readable as the cap travels away from centre.
    for step in 0..=6 {
        let x = handle_w * 0.5 + (travel - handle_w) * step as f32 / 6.0;
        let centre = step == 3;
        children.push(
            el().absolute(x - if centre { 1.0 } else { 0.5 }, track_y - 4.0)
                .size(
                    if centre { 2.0 } else { 1.0 },
                    if centre { 12.0 } else { 4.0 },
                )
                .fill(if centre { p.ink } else { p.muted }),
        );
    }
    // Thumb is the last child so ticks and the slot never paint over or obstruct it.
    let (thumb_fill, thumb_border, thumb_center): (Color, Color, Color) = if auto_owned {
        (p.green.alpha(0.26), p.green, p.ink)
    } else {
        (p.panel_hi, p.muted, p.ink)
    };
    children.push(
        el().absolute(handle_left, handle_y)
            .size(handle_w, handle_h)
            .center()
            .radius(HARDWARE_RADIUS)
            .fill(thumb_fill)
            .border(1.0, thumb_border)
            .live_rect(thumb)
            .child(el().size(2.0, 12.0).fill(thumb_center)),
    );
    children
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.0e-4
    }

    #[test]
    fn travel_matches_the_master_panel_geometry() {
        assert!(close(CROSSFADER_TOTAL_W, 276.0));
        assert!(close(crossfader_travel(), 212.0));
        assert!(close(
            crossfader_travel() + 2.0 * (CROSSFADER_BUTTON_SIZE + CROSSFADER_GAP),
            CROSSFADER_TOTAL_W
        ));
    }

    #[test]
    fn crossfader_thumb_rect_spans_deck_a_centre_and_deck_b() {
        assert_eq!(crossfader_thumb_rect(0.0), [0.0, 1.0, 26.0, 16.0]);
        assert_eq!(crossfader_thumb_rect(0.5), [93.0, 1.0, 26.0, 16.0]);
        assert_eq!(crossfader_thumb_rect(1.0), [186.0, 1.0, 26.0, 16.0]);
        // The cap stays inside the slider hit box at every position.
        for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let [x, y, w, h] = crossfader_thumb_rect(fraction);
            assert_eq!((w, h), (CROSSFADER_HANDLE_W, CROSSFADER_HANDLE_H));
            assert!(x >= 0.0 && x + w <= crossfader_travel());
            assert!(y >= 0.0 && y + h <= CROSSFADER_SLIDER_H);
        }
    }

    #[test]
    fn crossfader_thumb_rect_clamps_out_of_range_and_non_finite_inputs() {
        assert_eq!(crossfader_thumb_rect(-0.5), crossfader_thumb_rect(0.0));
        assert_eq!(crossfader_thumb_rect(1.5), crossfader_thumb_rect(1.0));
        assert_eq!(crossfader_thumb_rect(f32::NAN), crossfader_thumb_rect(0.5));
        assert_eq!(
            crossfader_thumb_rect(f32::INFINITY),
            crossfader_thumb_rect(0.5)
        );
        assert_eq!(
            crossfader_thumb_rect(f32::NEG_INFINITY),
            crossfader_thumb_rect(0.5)
        );
    }

    #[test]
    fn crossfader_position_maps_pointer_x_to_minus_one_to_one() {
        let width = crossfader_travel();
        assert_eq!(crossfader_position_at(0.0, width), -1.0);
        assert!(close(crossfader_position_at(width * 0.5, width), 0.0));
        assert_eq!(crossfader_position_at(width, width), 1.0);
        assert_eq!(crossfader_position_at(-30.0, width), -1.0);
        assert_eq!(crossfader_position_at(width + 30.0, width), 1.0);
        assert_eq!(crossfader_position_at(10.0, 0.0), 0.0);
        assert_eq!(crossfader_position_at(10.0, f32::NAN), 0.0);
        assert_eq!(crossfader_position_at(f32::NAN, width), 0.0);
    }
}
