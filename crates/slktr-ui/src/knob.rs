//! Matte rotary knobs: the shared scale ring, raised face and accent pointer, plus opt-in
//! unipolar/bipolar/range arc highlights and a 12 o'clock center-detent marker.
//!
//! [`KnobArc::None`] with `center_detent: false` is the default and renders exactly the v0.2.0
//! dial: scale ring, face and pointer only. Arcs and detents are extra pure-`rune` shape
//! layers drawn only when asked for.

use crate::theme::{Palette, TYPE_KNOB, TYPE_VALUE, label, mono};
use rune::{Color, El, Icon, Shape, col, el, icon, row};

/// Scale-ring glyph: a 270 degree sweep centred on twelve o'clock with a top hairline tick.
pub static KNOB_SCALE: Icon = Icon {
    name: "slktr-knob-scale",
    view: 32.0,
    body: r#"<path d="M5.7 26.3 A14.6 14.6 0 1 1 26.3 26.3 M16 0.9V3.1" fill="none" stroke="currentColor" stroke-width="1.55" stroke-linecap="round"/>"#,
};

/// Raised matte knob face.
pub static KNOB_FACE: Icon = Icon {
    name: "slktr-knob-face",
    view: 32.0,
    body: r#"<circle cx="16" cy="16" r="11.4" fill="currentColor"/>"#,
};

/// Accent indicator line on the face.
pub static KNOB_POINTER: Icon = Icon {
    name: "slktr-knob-pointer",
    view: 32.0,
    body: r#"<path d="M16 7.5V15" fill="none" stroke="currentColor" stroke-width="3.3" stroke-linecap="round"/>"#,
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
/// Radius of the 12 o'clock center-detent dot on the ring, in view-box units.
const KNOB_DETENT_RADIUS: f32 = 1.4;
/// Radius of a zero-width arc cap dot, in view-box units (half the ring stroke plus a hair).
const KNOB_ARC_DOT_RADIUS: f32 = 0.9;

/// Opt-in accent arc drawn on the scale ring. [`KnobArc::None`] is the v0.2.0 default dial.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum KnobArc {
    /// No arc; the plain v0.2.0 matte dial.
    #[default]
    None,
    /// Fills clockwise from the minimum (7:30) to the current value.
    Unipolar,
    /// Fills from twelve o'clock (0.5) to the current value.
    Bipolar,
    /// Highlights a fixed fraction range, unconnected to the current value.
    Range { start: f32, end: f32 },
}

/// Visual description of one knob dial. Build the default v0.2.0 dial with
/// [`KnobSpec::new`] and set the opt-in fields directly, e.g.
/// `KnobSpec { arc: KnobArc::Bipolar, center_detent: true, ..KnobSpec::new(0.5, accent, 44.0) }`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KnobSpec {
    /// Current position, `0.0..=1.0`; out-of-range and non-finite values clamp safely.
    pub fraction: f32,
    /// Accent colour for the pointer (replaced by `p.learn` while `learning` is set).
    pub accent: Color,
    /// Dial diameter in points.
    pub size: f32,
    /// Optional arc highlight.
    pub arc: KnobArc,
    /// When set, paints a small accent dot on the ring at twelve o'clock.
    pub center_detent: bool,
    /// MIDI-learn ring: lights the scale ring and pointer with `p.learn`.
    pub learning: bool,
}

impl KnobSpec {
    /// The default v0.2.0 dial: no arc, no center detent and no learn ring.
    pub fn new(fraction: f32, accent: Color, size: f32) -> Self {
        Self {
            fraction,
            accent,
            size,
            arc: KnobArc::None,
            center_detent: false,
            learning: false,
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
    (0..16)
        .map(|i| {
            let turn = i as f32 / 16.0 * std::f32::consts::TAU;
            [cx + radius * turn.cos(), cy + radius * turn.sin()]
        })
        .collect()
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
    let stroke = (KNOB_RING_STROKE * size / KNOB_VIEW).max(1.0);
    if let Some((lo, hi)) = arc {
        if hi - lo > 1.0e-4 {
            shape = shape.stroke(arc_points(lo, hi), stroke, color);
        } else {
            shape = shape.fill(ring_dot((lo + hi) * 0.5, KNOB_ARC_DOT_RADIUS), color);
        }
    }
    if center_detent {
        shape = shape.fill(ring_dot(0.0, KNOB_DETENT_RADIUS), color);
    }
    shape
}

/// The shared matte rotary dial face: scale ring, raised face, accent pointer and, when the
/// spec opts in, an accent arc and/or 12 o'clock center-detent dot. Learn mode lights the ring
/// and uses `p.learn` for the pointer and any arc.
///
/// With `KnobArc::None` and `center_detent: false` the element tree and paint match v0.2.0
/// exactly.
pub fn knob_dial<S: 'static>(p: &Palette, spec: KnobSpec) -> El {
    let size = spec.size;
    let accent = if spec.learning { p.learn } else { spec.accent };
    let ring = if accent == p.learn {
        p.learn
    } else {
        p.muted.alpha(0.6)
    };
    let angle = knob_angle(spec.fraction);
    let mut dial = el()
        .size(size, size)
        .shrink_by(0.0)
        .child(icon(&KNOB_SCALE, size).color(ring).absolute(0.0, 0.0));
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
            label(caption, TYPE_KNOB - 2.0, 700.0, p.muted)
                .truncate()
                .max_w(slot_width),
        )
        .child(mono(value_text, 9.0, 600.0, p.dim))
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
        KnobLayout::Stacked(width) => col()
            .w(width)
            .items_center()
            .gap(KNOB_LABEL_GAP)
            .child(dial)
            .child(caption_el.truncate().max_w(width))
            .child(value_el),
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
        assert!(!spec.learning);
        assert_eq!(spec.size, 44.0);
        assert_eq!(knob_arc_angles(spec.fraction, spec.arc), None);
    }
}
