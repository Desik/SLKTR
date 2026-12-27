//! Matte rotary knobs: the shared calibrated scale ring, recessed well collar, flat face rim,
//! raised face and accent pointer, plus opt-in unipolar/bipolar/range arc highlights and a
//! 12 o'clock center-detent notch.
//!
//! [`KnobArc::None`] with `center_detent: false` is the default dial: calibrated scale ring,
//! collar, face and pointer only. Arcs and detents are extra pure-`rune` shape layers drawn only
//! when asked for.

use crate::theme::{HARDWARE_RADIUS, Palette, TYPE_KNOB, TYPE_VALUE, label, mono};
use rune::{Color, El, Icon, LineCap, Shape, col, el, icon, row};

/// Scale-ring glyph: a 270 degree sweep centred on twelve o'clock with a single crisp 12 o'clock
/// center calibration tick crossing the ring. The sweep ends stay tick-free so compact dials stay
/// clean at 28-30 pt.
pub static KNOB_SCALE: Icon = Icon {
    name: "slktr-knob-scale",
    view: 32.0,
    body: r#"<path d="M5.7 26.3 A14.6 14.6 0 1 1 26.3 26.3" fill="none" stroke="currentColor" stroke-width="1.55" stroke-linecap="round"/><path d="M16 0.85V3.45" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="butt"/>"#,
};

/// Raised matte knob face. The flat rim and recessed collar around it are painted as a palette
/// shape layer by [`knob_dial`].
pub static KNOB_FACE: Icon = Icon {
    name: "slktr-knob-face",
    view: 32.0,
    body: r#"<circle cx="16" cy="16" r="10.25" fill="currentColor"/>"#,
};

/// Accent indicator line on the face: a crisp flat bar from the rim inward.
pub static KNOB_POINTER: Icon = Icon {
    name: "slktr-knob-pointer",
    view: 32.0,
    body: r#"<path d="M16 5.9V12.2" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="butt"/>"#,
};

/// The rotary sweep shared by every knob: 270 degrees centred on twelve o'clock.
pub const KNOB_SWEEP: f32 = std::f32::consts::FRAC_PI_4 * 3.0;

/// The one vertical gap every stacked knob uses between its ring, silkscreen caption and value
/// readout. Keeping this in one place makes every knob size share the same rhythm.
pub const KNOB_LABEL_GAP: f32 = 3.0;

/// The dial's drawing grid: SVG icons use a 32 pt view box with the ring centred at (16, 16).
const KNOB_VIEW: f32 = 32.0;
const KNOB_CENTER: f32 = 16.0;
const KNOB_RING_RADIUS: f32 = 14.6;
const KNOB_RING_STROKE: f32 = 1.55;
/// Radius of the recessed well collar behind the raised face, in view-box units.
const KNOB_COLLAR_RADIUS: f32 = 12.3;
/// Centre radius of the crisp flat rim stroke around the face, in view-box units.
const KNOB_RIM_RADIUS: f32 = 10.85;
/// Width of the face rim stroke, in view-box units.
const KNOB_RIM_STROKE: f32 = 1.4;
/// Accent arc width relative to the scale ring.
const KNOB_ARC_WIDTH_SCALE: f32 = 1.15;
/// Minimum and maximum accent arc stroke width in points, so arcs stay crisp at compact sizes
/// and never overpower full-size dials.
const KNOB_ARC_STROKE_MIN: f32 = 1.2;
const KNOB_ARC_STROKE_MAX: f32 = 3.8;
/// Radius of a zero-width arc cap dot, in view-box units (half the ring stroke plus a hair).
const KNOB_ARC_DOT_RADIUS: f32 = 0.9;
/// Centre-detent notch geometry at twelve o'clock, in view-box units: a flat accent bar that
/// spans the 12 o'clock calibration tick and crosses the ring without touching the view-box edge.
const KNOB_DETENT_INNER: f32 = 12.4;
const KNOB_DETENT_OUTER: f32 = 15.5;
const KNOB_DETENT_HALF_WIDTH: f32 = 1.2;

/// Opt-in accent arc drawn on the scale ring. [`KnobArc::None`] is the default dial.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum KnobArc {
    /// No arc; the plain matte dial with its calibrated scale ring.
    #[default]
    None,
    /// Fills clockwise from the minimum (7:30) to the current value.
    Unipolar,
    /// Fills from twelve o'clock (0.5) to the current value.
    Bipolar,
    /// Highlights a fixed fraction range, unconnected to the current value.
    Range { start: f32, end: f32 },
}

/// Visual description of one knob dial. Build the default dial with [`KnobSpec::new`] and set
/// the opt-in fields directly, e.g.
/// `KnobSpec { arc: KnobArc::Bipolar, center_detent: true, ..KnobSpec::new(0.5, accent, 44.0) }`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KnobSpec {
    /// Current position, `0.0..=1.0`; out-of-range and non-finite values clamp safely.
    pub fraction: f32,
    /// Accent colour for the pointer and any arc or center detent.
    pub accent: Color,
    /// Dial diameter in points.
    pub size: f32,
    /// Optional arc highlight.
    pub arc: KnobArc,
    /// When set, paints a flat accent notch on the ring at twelve o'clock.
    pub center_detent: bool,
}

impl KnobSpec {
    /// The default dial: no arc and no center detent.
    pub fn new(fraction: f32, accent: Color, size: f32) -> Self {
        Self {
            fraction,
            accent,
            size,
            arc: KnobArc::None,
            center_detent: false,
        }
    }
}

/// How the knob's dial and readout are laid out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KnobLayout {
    /// Dial above a truncated caption and value readout, in a column `width` points wide.
    Stacked(f32),
    /// Compact stacked dial for dense toolbars: tighter caption and 9 pt value readout.
    /// The pair is `(slot_width, slot_height)`.
    StackedCompact(f32, f32),
    /// Dial beside caption and value, with the dial on either end of a full-width row.
    SideLabel { dial_slot: f32, dial_on_right: bool },
}

fn clamp_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.5
    }
}

/// Pointer angle in radians for a `0..=1` fraction: `-135 deg` at 0, `0` at 0.5 and `+135 deg`
/// at 1. Out-of-range values clamp to the sweep ends; non-finite values sit at twelve o'clock.
pub fn knob_angle(fraction: f32) -> f32 {
    (clamp_fraction(fraction) * 2.0 - 1.0) * KNOB_SWEEP
}

/// Angular bounds `(lo, hi)` in radians of the arc to highlight for `arc` at `fraction`, or
/// `None` for [`KnobArc::None`]. `lo <= hi` and both lie in `-KNOB_SWEEP..=KNOB_SWEEP`.
///
/// * [`KnobArc::Unipolar`]: minimum sweep edge to the current angle.
/// * [`KnobArc::Bipolar`]: twelve o'clock to the current angle, ordered by angle.
/// * [`KnobArc::Range`]: the clamped start and end fractions, ordered by angle.
pub fn knob_arc_angles(fraction: f32, arc: KnobArc) -> Option<(f32, f32)> {
    match arc {
        KnobArc::None => None,
        KnobArc::Unipolar => Some((-KNOB_SWEEP, knob_angle(fraction))),
        KnobArc::Bipolar => {
            let end = knob_angle(fraction);
            Some((end.min(0.0), end.max(0.0)))
        }
        KnobArc::Range { start, end } => {
            let a = knob_angle(start);
            let b = knob_angle(end);
            Some((a.min(b), a.max(b)))
        }
    }
}

/// A point on the scale ring at `angle` radians clockwise from twelve o'clock, in view-box
/// units (32 x 32 grid, centre (16, 16)).
fn ring_point(angle: f32) -> [f32; 2] {
    [
        KNOB_CENTER + KNOB_RING_RADIUS * angle.sin(),
        KNOB_CENTER - KNOB_RING_RADIUS * angle.cos(),
    ]
}

/// Polylines a circle centred on `center` in the dial's view-box units.
fn circle_points(center: [f32; 2], radius: f32, segments: usize) -> Vec<[f32; 2]> {
    let segments = segments.max(3);
    (0..segments)
        .map(|i| {
            let turn = i as f32 / segments as f32 * std::f32::consts::TAU;
            [
                center[0] + radius * turn.cos(),
                center[1] + radius * turn.sin(),
            ]
        })
        .collect()
}

/// Polyline along the scale ring between `from` and `to` (radians, sweep order).
fn arc_points(from: f32, to: f32) -> Vec<[f32; 2]> {
    let span = (to - from).abs();
    // About 7.5 degrees per segment keeps the polyline visually identical to the SVG arc.
    let step = std::f32::consts::FRAC_PI_2 / 12.0;
    let segments = ((span / step).ceil() as usize).max(2);
    (0..=segments)
        .map(|i| {
            let t = i as f32 / segments as f32;
            ring_point(from + (to - from) * t)
        })
        .collect()
}

/// Filled dot on the scale ring centred on `angle`, in view-box units.
fn ring_dot(angle: f32, radius: f32) -> Vec<[f32; 2]> {
    let [cx, cy] = ring_point(angle);
    circle_points([cx, cy], radius, 16)
}

/// Converts a stroke width measured in view-box units to points for a dial of `size` points,
/// never thinner than one hairline point.
fn knob_view_stroke(view_units: f32, size: f32) -> f32 {
    let size = if size.is_finite() && size > 0.0 {
        size
    } else {
        KNOB_VIEW
    };
    (view_units * size / KNOB_VIEW).max(1.0)
}

/// Accent arc stroke width in points for a dial of `size` points.
fn knob_arc_stroke(size: f32) -> f32 {
    knob_view_stroke(KNOB_RING_STROKE * KNOB_ARC_WIDTH_SCALE, size)
        .clamp(KNOB_ARC_STROKE_MIN, KNOB_ARC_STROKE_MAX)
}

/// Four corners of a flat radial bar at `angle` radians clockwise from twelve o'clock, spanning
/// `inner..outer` radius and `2 * half_width` tangentially, in view-box units.
fn radial_bar_points(angle: f32, inner: f32, outer: f32, half_width: f32) -> Vec<[f32; 2]> {
    let (sin, cos) = angle.sin_cos();
    let corner = |radius: f32, tangent: f32| {
        [
            KNOB_CENTER + sin * radius + cos * tangent,
            KNOB_CENTER - cos * radius + sin * tangent,
        ]
    };
    vec![
        corner(inner, -half_width),
        corner(outer, -half_width),
        corner(outer, half_width),
        corner(inner, half_width),
    ]
}

/// Recessed collar and flat rim around the face, drawn on the dial grid with palette tokens so
/// the raised cap separates cleanly from `p.panel` on every faceplate.
fn knob_collar_shape(size: f32, p: &Palette) -> Shape {
    let center = [KNOB_CENTER, KNOB_CENTER];
    let collar = circle_points(center, KNOB_COLLAR_RADIUS, 48);
    let rim = circle_points(center, KNOB_RIM_RADIUS, 48);
    Shape::new().fill(collar, p.well).stroke_with(
        rim,
        true,
        knob_view_stroke(KNOB_RIM_STROKE, size),
        LineCap::Round,
        p.line,
    )
}

/// Extra arc and/or center-detent paint layer for a dial of `size` points. Coordinates stay
/// in the 32-unit dial grid and the shape is stretched with `view_box`; stroke widths are in
/// points so the arc reads like the adjacent SVG ring.
fn knob_overlay_shape(
    size: f32,
    arc: Option<(f32, f32)>,
    center_detent: bool,
    color: Color,
) -> Shape {
    let mut shape = Shape::new();
    if let Some((lo, hi)) = arc {
        if hi - lo > 1.0e-4 {
            shape = shape.stroke(arc_points(lo, hi), knob_arc_stroke(size), color);
        } else {
            shape = shape.fill(ring_dot((lo + hi) * 0.5, KNOB_ARC_DOT_RADIUS), color);
        }
    }
    if center_detent {
        shape = shape.fill(
            radial_bar_points(
                0.0,
                KNOB_DETENT_INNER,
                KNOB_DETENT_OUTER,
                KNOB_DETENT_HALF_WIDTH,
            ),
            color,
        );
    }
    shape
}

/// The shared matte rotary dial face: scale ring with its 12 o'clock center tick, recessed collar
/// and flat rim, raised face, accent pointer and, when the spec opts in, an accent arc and/or a
/// 12 o'clock center-detent notch. MIDI Learn is not drawn on the dial; wrap the control with
/// [`crate::learn::learn_overlay`] instead. The dial keeps its exact `size x size` footprint;
/// hover and keyboard focus show a flat hairline ring inside that box.
pub fn knob_dial<S: 'static>(p: &Palette, spec: KnobSpec) -> El {
    let size = spec.size;
    let accent = spec.accent;
    let ring = p.muted.alpha(0.6);
    let angle = knob_angle(spec.fraction);
    let mut dial = el()
        .size(size, size)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .border(1.0, Color::TRANSPARENT)
        .hover_border(p.control_hover_line)
        .focus_border(accent.alpha(0.85))
        .child(icon(&KNOB_SCALE, size).color(ring).absolute(0.0, 0.0))
        .child(
            el().absolute(0.0, 0.0)
                .size(size, size)
                .shape(knob_collar_shape(size, p).view_box(KNOB_VIEW, KNOB_VIEW)),
        );
    let arc = knob_arc_angles(spec.fraction, spec.arc);
    if arc.is_some() || spec.center_detent {
        let shape = knob_overlay_shape(size, arc, spec.center_detent, accent);
        if !shape.is_empty() {
            dial = dial.child(
                el().absolute(0.0, 0.0)
                    .size(size, size)
                    .shape(shape.view_box(KNOB_VIEW, KNOB_VIEW)),
            );
        }
    }
    dial.child(icon(&KNOB_FACE, size).color(p.panel_hi).absolute(0.0, 0.0))
        .child(
            icon(&KNOB_POINTER, size)
                .color(accent)
                .absolute(0.0, 0.0)
                .origin(0.5, 0.5)
                .rotate(angle),
        )
}

/// The vertical rhythm shared by the compact stacked knobs: dial, tight caption and 9 pt
/// monospaced value readout.
pub fn stacked_compact_stack<S: 'static>(
    p: &Palette,
    dial: El,
    caption: &'static str,
    value_text: String,
    slot_width: f32,
) -> El {
    col()
        .w(slot_width)
        .shrink_by(0.0)
        .items_center()
        .gap(1.0)
        .child(dial)
        .child(
            col()
                .items_center()
                .gap(0.0)
                .child(
                    label(caption, TYPE_KNOB - 2.0, 700.0, p.muted)
                        .truncate()
                        .max_w(slot_width),
                )
                .child(mono(value_text, 9.0, 600.0, p.dim)),
        )
}

/// Pure visual assembly of a complete knob: dial plus caption and value readout in the chosen
/// [`KnobLayout`]. App adapters wrap the result with drag, wheel and learn bindings.
pub fn knob_layout_view<S: 'static>(
    p: &Palette,
    spec: KnobSpec,
    caption: &'static str,
    value_text: impl Into<String>,
    layout: KnobLayout,
) -> El {
    let size = spec.size;
    let value_text = value_text.into();
    let dial = knob_dial::<S>(p, spec);
    let caption_el = label(caption, TYPE_KNOB, 700.0, p.muted);
    let value_size = if matches!(layout, KnobLayout::SideLabel { .. }) {
        9.0
    } else {
        TYPE_VALUE
    };
    let value_color = if value_size < TYPE_VALUE {
        p.muted
    } else {
        p.dim
    };
    let value_el = mono(value_text.clone(), value_size, 600.0, value_color);
    match layout {
        KnobLayout::Stacked(width) => col().w(width).items_center().gap(2.0).child(dial).child(
            col()
                .items_center()
                .gap(0.0)
                .child(caption_el.truncate().max_w(width))
                .child(value_el),
        ),
        KnobLayout::StackedCompact(width, slot_height) => {
            let dial = if slot_height > size {
                el().w_full().h(slot_height).center().child(dial)
            } else {
                dial
            };
            stacked_compact_stack::<S>(p, dial, caption, value_text, width)
        }
        KnobLayout::SideLabel {
            dial_slot,
            dial_on_right,
        } => {
            let labels = col().grow(1.0).min_w(0.0).child(caption_el).child(value_el);
            let dial = el()
                .size(dial_slot, size)
                .shrink_by(0.0)
                .center()
                .child(dial);
            let content = if dial_on_right {
                [labels.items_end(), dial]
            } else {
                [dial, labels.items_start()]
            };
            row().w_full().items_center().gap(3.0).children(content)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.0e-5
    }

    #[test]
    fn knob_angle_spans_the_full_270_degree_sweep() {
        assert!(close(knob_angle(0.0), -3.0 * PI / 4.0));
        assert!(close(knob_angle(0.25), -3.0 * PI / 8.0));
        assert!(close(knob_angle(0.5), 0.0));
        assert!(close(knob_angle(0.75), 3.0 * PI / 8.0));
        assert!(close(knob_angle(1.0), 3.0 * PI / 4.0));
        assert_eq!(knob_angle(0.5), 0.0);
    }

    #[test]
    fn knob_angle_clamps_out_of_range_and_non_finite_fractions() {
        assert!(close(knob_angle(-0.75), -KNOB_SWEEP));
        assert!(close(knob_angle(2.5), KNOB_SWEEP));
        assert_eq!(knob_angle(f32::NAN), 0.0);
        assert_eq!(knob_angle(f32::INFINITY), 0.0);
        assert_eq!(knob_angle(f32::NEG_INFINITY), 0.0);
        // The clamped ends never leave the sweep.
        for fraction in [-100.0, -1.0, 0.0, 0.5, 1.0, 2.0, 100.0] {
            let angle = knob_angle(fraction);
            assert!((-KNOB_SWEEP..=KNOB_SWEEP).contains(&angle));
        }
    }

    #[test]
    fn knob_arc_angles_covers_every_variant() {
        assert_eq!(knob_arc_angles(0.5, KnobArc::None), None);
        assert_eq!(knob_arc_angles(0.25, KnobArc::None), None);
        assert_eq!(knob_arc_angles(f32::NAN, KnobArc::None), None);
    }

    #[test]
    fn unipolar_arc_runs_from_the_minimum_to_the_value() {
        let (lo, hi) = knob_arc_angles(0.25, KnobArc::Unipolar).unwrap();
        assert!(close(lo, -KNOB_SWEEP));
        assert!(close(hi, -0.5 * KNOB_SWEEP));
        let (lo, hi) = knob_arc_angles(0.5, KnobArc::Unipolar).unwrap();
        assert!(close(lo, -KNOB_SWEEP));
        assert!(close(hi, 0.0));
        let (lo, hi) = knob_arc_angles(1.0, KnobArc::Unipolar).unwrap();
        assert!(close(lo, -KNOB_SWEEP));
        assert!(close(hi, KNOB_SWEEP));
        // At the minimum the arc has zero width at the sweep start.
        let (lo, hi) = knob_arc_angles(0.0, KnobArc::Unipolar).unwrap();
        assert!(close(lo, -KNOB_SWEEP));
        assert!(close(hi, -KNOB_SWEEP));
        // Out-of-range fractions clamp to the same endpoints.
        assert_eq!(
            knob_arc_angles(-2.0, KnobArc::Unipolar),
            knob_arc_angles(0.0, KnobArc::Unipolar)
        );
        assert_eq!(
            knob_arc_angles(3.0, KnobArc::Unipolar),
            knob_arc_angles(1.0, KnobArc::Unipolar)
        );
    }

    #[test]
    fn bipolar_arc_runs_from_twelve_oclock_to_the_value() {
        let (lo, hi) = knob_arc_angles(0.0, KnobArc::Bipolar).unwrap();
        assert!(close(lo, -KNOB_SWEEP));
        assert!(close(hi, 0.0));
        let (lo, hi) = knob_arc_angles(0.25, KnobArc::Bipolar).unwrap();
        assert!(close(lo, -0.5 * KNOB_SWEEP));
        assert!(close(hi, 0.0));
        let (lo, hi) = knob_arc_angles(0.5, KnobArc::Bipolar).unwrap();
        assert!(close(lo, 0.0));
        assert!(close(hi, 0.0));
        let (lo, hi) = knob_arc_angles(0.75, KnobArc::Bipolar).unwrap();
        assert!(close(lo, 0.0));
        assert!(close(hi, 0.5 * KNOB_SWEEP));
        let (lo, hi) = knob_arc_angles(1.0, KnobArc::Bipolar).unwrap();
        assert!(close(lo, 0.0));
        assert!(close(hi, KNOB_SWEEP));
        // Always ordered, even on the low side of the centre detent.
        for fraction in [-1.0, 0.0, 0.1, 0.5, 0.9, 1.0, 4.0] {
            let (lo, hi) = knob_arc_angles(fraction, KnobArc::Bipolar).unwrap();
            assert!(lo <= hi);
            assert!((-KNOB_SWEEP..=KNOB_SWEEP).contains(&lo));
            assert!((-KNOB_SWEEP..=KNOB_SWEEP).contains(&hi));
        }
        assert_eq!(
            knob_arc_angles(-1.0, KnobArc::Bipolar),
            knob_arc_angles(0.0, KnobArc::Bipolar)
        );
        assert_eq!(
            knob_arc_angles(2.0, KnobArc::Bipolar),
            knob_arc_angles(1.0, KnobArc::Bipolar)
        );
    }

    #[test]
    fn range_arc_highlights_the_clamped_ordered_fraction_window() {
        let (lo, hi) = knob_arc_angles(
            0.0,
            KnobArc::Range {
                start: 0.25,
                end: 0.75,
            },
        )
        .unwrap();
        assert!(close(lo, -0.5 * KNOB_SWEEP));
        assert!(close(hi, 0.5 * KNOB_SWEEP));
        // The window is independent of the current fraction.
        assert_eq!(
            knob_arc_angles(
                0.9,
                KnobArc::Range {
                    start: 0.25,
                    end: 0.75,
                }
            ),
            Some((lo, hi))
        );
        // Reversed bounds still return an ordered pair.
        let reversed = knob_arc_angles(
            0.5,
            KnobArc::Range {
                start: 0.75,
                end: 0.25,
            },
        )
        .unwrap();
        assert!(close(reversed.0, lo));
        assert!(close(reversed.1, hi));
        // Out-of-range bounds clamp to the sweep ends.
        let full = knob_arc_angles(
            0.5,
            KnobArc::Range {
                start: -1.0,
                end: 2.0,
            },
        )
        .unwrap();
        assert!(close(full.0, -KNOB_SWEEP));
        assert!(close(full.1, KNOB_SWEEP));
        // Non-finite bounds fall back to twelve o'clock / centre.
        let nan = knob_arc_angles(
            0.5,
            KnobArc::Range {
                start: f32::NAN,
                end: 0.75,
            },
        )
        .unwrap();
        assert!(close(nan.0, 0.0));
        assert!(close(nan.1, 0.5 * KNOB_SWEEP));
        // Equal bounds produce a zero-width highlight.
        let empty = knob_arc_angles(
            0.5,
            KnobArc::Range {
                start: 0.5,
                end: 0.5,
            },
        )
        .unwrap();
        assert!(close(empty.0, 0.0));
        assert!(close(empty.1, 0.0));
    }

    #[test]
    fn knob_spec_new_is_the_v020_default_dial() {
        let spec = KnobSpec::new(0.6, Color::WHITE, 44.0);
        assert_eq!(spec.arc, KnobArc::None);
        assert!(!spec.center_detent);
        assert_eq!(spec.size, 44.0);
        assert_eq!(knob_arc_angles(spec.fraction, spec.arc), None);
    }

    #[test]
    fn knob_scale_keeps_only_the_twelve_oclock_center_tick() {
        assert!(KNOB_SCALE.body.contains("M16 0.85V3.45"));
        assert!(KNOB_SCALE.body.contains("A14.6 14.6 0 1 1 26.3 26.3"));
        assert!(!KNOB_SCALE.body.contains("M7.13 24.87"));
        assert!(!KNOB_SCALE.body.contains("4.62 27.38"));
        assert!(!KNOB_SCALE.body.contains("M24.87 24.87"));
        assert!(!KNOB_SCALE.body.contains("27.38 27.38"));
    }

    #[test]
    fn arc_stroke_scales_with_dial_size_within_crisp_bounds() {
        let compact = knob_arc_stroke(30.0);
        let medium = knob_arc_stroke(44.0);
        let large = knob_arc_stroke(56.0);
        assert!(compact < medium && medium < large);
        assert!(compact >= KNOB_ARC_STROKE_MIN);
        assert!(large <= KNOB_ARC_STROKE_MAX);
        // Arc stroke stays slightly wider than the ring stroke at every supported size.
        for size in [30.0, 44.0, 56.0] {
            let ring = knob_view_stroke(KNOB_RING_STROKE, size);
            assert!(knob_arc_stroke(size) > ring);
        }
        // Non-finite sizes fall back to the view-box scale instead of panicking.
        assert_eq!(knob_arc_stroke(f32::NAN), knob_arc_stroke(KNOB_VIEW));
        assert_eq!(knob_arc_stroke(0.0), knob_arc_stroke(KNOB_VIEW));
    }

    #[test]
    fn center_detent_notch_sits_inside_the_view_box_at_twelve_oclock() {
        let points = radial_bar_points(
            0.0,
            KNOB_DETENT_INNER,
            KNOB_DETENT_OUTER,
            KNOB_DETENT_HALF_WIDTH,
        );
        assert_eq!(points.len(), 4);
        for [x, y] in &points {
            assert!(*x >= 0.0 && *x <= KNOB_VIEW, "x {x} outside view box");
            assert!(*y >= 0.0 && *y <= KNOB_VIEW, "y {y} outside view box");
        }
        let xs: Vec<f32> = points.iter().map(|p| p[0]).collect();
        let ys: Vec<f32> = points.iter().map(|p| p[1]).collect();
        let min_x = xs.iter().copied().fold(f32::INFINITY, f32::min);
        let max_x = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let min_y = ys.iter().copied().fold(f32::INFINITY, f32::min);
        let max_y = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(close(min_x, KNOB_CENTER - KNOB_DETENT_HALF_WIDTH));
        assert!(close(max_x, KNOB_CENTER + KNOB_DETENT_HALF_WIDTH));
        assert!(close(min_y, KNOB_CENTER - KNOB_DETENT_OUTER));
        assert!(close(max_y, KNOB_CENTER - KNOB_DETENT_INNER));
        // The notch begins below the view-box edge and crosses the ring at twelve o'clock.
        assert!(min_y > 0.0);
        assert!(min_y < KNOB_CENTER - KNOB_RING_RADIUS);
    }
}
