//! Horizontal crossfader geometry and pure visual track layers: recessed rail, optional
//! AutoDJ sweep tint, sparse calibration ticks with a taller centre detent, and the framed cap
//! at its live position.
//!
//! Dimensions match the v0.2.0 master crossfader exactly. App adapters keep the `ParamId`
//! binding, AutoDJ ownership state, side buttons, tooltip and live-control registry.

use crate::theme::{HARDWARE_RADIUS, Palette};
use rune::{Color, Cursor, El, Live, TextStyle, el, text};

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

/// Number of calibration steps across the travel: seven ticks at steps `0..=6`.
const CROSSFADER_TICK_STEPS: usize = 6;
/// Height of the center detent tick, centered on the rail inside the 18 pt slider.
const CROSSFADER_CENTRE_TICK_H: f32 = 14.0;
/// Height of each end-stop tick, centered on the rail.
const CROSSFADER_END_TICK_H: f32 = 10.0;
/// Height of the intermediate cut-in guide ticks.
const CROSSFADER_GUIDE_TICK_H: f32 = 4.0;
/// Gap between the intermediate guide ticks and the top of the rail.
const CROSSFADER_GUIDE_TICK_GAP: f32 = 4.0;

/// Geometry `[x, y, w, h]` inside the slider of the calibration tick at `step` (`0..=6`,
/// clamped): end stops straddle the rail, intermediate guide ticks sit just above it, and the
/// centre detent is the tallest mark.
fn crossfader_tick_rect(step: usize) -> [f32; 4] {
    let step = step.min(CROSSFADER_TICK_STEPS);
    let travel = crossfader_travel();
    let track_y = (CROSSFADER_SLIDER_H - CROSSFADER_TRACK_H) * 0.5;
    let centre_x = CROSSFADER_HANDLE_W * 0.5
        + (travel - CROSSFADER_HANDLE_W) * step as f32 / CROSSFADER_TICK_STEPS as f32;
    match step {
        0 | 6 => [
            centre_x - 1.0,
            track_y - (CROSSFADER_END_TICK_H - CROSSFADER_TRACK_H) * 0.5,
            2.0,
            CROSSFADER_END_TICK_H,
        ],
        3 => [
            centre_x - 1.0,
            (CROSSFADER_SLIDER_H - CROSSFADER_CENTRE_TICK_H) * 0.5,
            2.0,
            CROSSFADER_CENTRE_TICK_H,
        ],
        _ => [
            centre_x - 0.5,
            track_y - CROSSFADER_GUIDE_TICK_GAP,
            1.0,
            CROSSFADER_GUIDE_TICK_H,
        ],
    }
}

/// Colour of the calibration tick at `step`: the centre detent is full ink, the end stops are a
/// lighter ink and the intermediate guides are muted.
fn crossfader_tick_color(p: &Palette, step: usize) -> Color {
    match step {
        3 => p.ink,
        0 | CROSSFADER_TICK_STEPS => p.ink.alpha(0.7),
        _ => p.muted.alpha(0.8),
    }
}

/// The paint layers inside the crossfader slider, in v0.2.0 order: recessed rail, optional
/// AutoDJ sweep tint, seven calibration ticks (end stops at Deck A / Deck B, cut-in guides and a
/// taller ink centre detent) and the cap as the last child so ticks never paint over it.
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
        .border(1.0, p.line)
        .outline(1.0, 0.0, p.well);
    children.push(rail);
    if auto_sweeping {
        children.push(
            el().absolute(1.0, track_y + 1.0)
                .size((travel - 2.0).max(0.0), (track_h - 2.0).max(0.0))
                .radius(1.0)
                .fill(p.green.alpha(0.28)),
        );
    }
    // Sparse calibration ticks sit alongside the rail; the centre detent is the tallest and
    // brightest so it stays unmistakable as the cap travels away from centre.
    for step in 0..=CROSSFADER_TICK_STEPS {
        let [x, y, w, h] = crossfader_tick_rect(step);
        children.push(
            el().absolute(x, y)
                .size(w, h)
                .fill(crossfader_tick_color(p, step)),
        );
    }
    // Thumb is the last child so ticks and the slot never paint over or obstruct it.
    let (thumb_fill, thumb_hover_fill, thumb_border, thumb_hover_border): (
        Color,
        Color,
        Color,
        Color,
    ) = if auto_owned {
        (p.green.alpha(0.26), p.green.alpha(0.4), p.green, p.green)
    } else {
        (p.panel_hi, p.control_hover, p.control_hover_line, p.muted)
    };
    children.push(
        el().absolute(handle_left, handle_y)
            .size(handle_w, handle_h)
            .center()
            .radius(HARDWARE_RADIUS)
            .fill(thumb_fill)
            .border(1.0, thumb_border)
            .hover_fill(thumb_hover_fill)
            .hover_border(thumb_hover_border)
            .live_rect(thumb)
            .child(el().size(2.0, 12.0).fill(p.ink)),
    );
    children
}

/// Small static amber dot on a crossfader end button while that deck's hidden channel fader is
/// below 0 dB. It sits on top of the button face and never takes pointer events.
pub fn hidden_fader_mark(p: &Palette) -> El {
    el().pin(None, Some(1.0), Some(1.0), None)
        .size(7.0, 7.0)
        .radius(3.5)
        .fill(p.amber)
        .border(1.0, p.bg)
        .inert()
}

/// Crossfader end button face (`A` / `B` Auto-crossfade toggle). `hidden_fader` adds the amber
/// perimeter and marker dot shown while that deck's channel fader is off screen and below 0 dB.
/// The caller adds the tooltip note and press handler.
pub fn crossfader_side_button_face(
    p: &Palette,
    key: impl Into<String>,
    letter: &'static str,
    label: &'static str,
    active: bool,
    accent: Color,
    hidden_fader: bool,
) -> El {
    let border = if hidden_fader {
        p.amber
    } else if active {
        accent
    } else {
        p.line
    };
    let button = el()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .w(CROSSFADER_BUTTON_SIZE)
        .h(CROSSFADER_BUTTON_SIZE)
        .min_w(CROSSFADER_BUTTON_SIZE)
        .min_h(CROSSFADER_BUTTON_SIZE)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { accent } else { p.panel_hi })
        .border(1.0, border)
        .hover_fill(if active { accent } else { p.control_hover })
        .hover_border(if active { accent } else { p.control_hover_line })
        .cursor(Cursor::Pointer)
        .child(
            text(letter)
                .font(TextStyle::new(12.0, 800.0))
                .color(if active { p.bg } else { accent }),
        );
    if hidden_fader {
        button.child(hidden_fader_mark(p))
    } else {
        button
    }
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

    #[test]
    fn ticks_stay_inside_the_slider_and_align_with_the_cap_centres() {
        let travel = crossfader_travel();
        let mut centres = Vec::new();
        for step in 0..=CROSSFADER_TICK_STEPS {
            let [x, y, w, h] = crossfader_tick_rect(step);
            assert!(x >= 0.0 && x + w <= travel, "step {step} leaves travel");
            assert!(
                y >= 0.0 && y + h <= CROSSFADER_SLIDER_H,
                "step {step} leaves slider"
            );
            let centre = x + w * 0.5;
            let expected = crossfader_thumb_rect(step as f32 / 6.0)[0] + CROSSFADER_HANDLE_W * 0.5;
            assert!(
                close(centre, expected),
                "step {step} centre drifts from cap centre"
            );
            centres.push(centre);
        }
        // Seven evenly spaced ticks, symmetric around the rail centre.
        for pair in centres.windows(2) {
            assert!(close(
                pair[1] - pair[0],
                (travel - CROSSFADER_HANDLE_W) / 6.0
            ));
        }
        assert!(close(centres[0] + centres[6], travel));
        // Step 3 is the unmistakable centre detent: widest, tallest and full ink.
        let [cx, cy, cw, ch] = crossfader_tick_rect(3);
        let [gx, _, gw, gh] = crossfader_tick_rect(2);
        let [ex, ey, ew, eh] = crossfader_tick_rect(0);
        assert!(ex < gx);
        assert!(cw > gw && ch > gh);
        assert!(ew > gw && eh > gh);
        assert!(close(cx + cw * 0.5, travel * 0.5));
        assert!(close(cy + ch * 0.5, CROSSFADER_SLIDER_H * 0.5));
        assert!(close(ey + eh * 0.5, CROSSFADER_SLIDER_H * 0.5));
        // Step indices past the calibration range clamp to the Deck B end stop.
        assert_eq!(crossfader_tick_rect(99), crossfader_tick_rect(6));
        // Colours: centre full ink, end stops lighter ink, guides muted.
        let p = &crate::theme::MATTE;
        assert_eq!(crossfader_tick_color(p, 3), p.ink);
        assert_eq!(crossfader_tick_color(p, 0), p.ink.alpha(0.7));
        assert_eq!(crossfader_tick_color(p, 6), p.ink.alpha(0.7));
        assert_eq!(crossfader_tick_color(p, 1), p.muted.alpha(0.8));
    }
}
