//! Deck parts: platter, sonar, pulse maths, transport faces, signal meter, pad faces and alerts.
//!
//! Every drawing function here returns a complete face from plain values, colours and live
//! handles. The app decides which state to show and adds presses, tooltips and MIDI Learn.

use crate::button::deck_button_colors;
use crate::theme::{
    CONTROL_H_SMALL, HARDWARE_RADIUS, ICON_SM, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META,
    label, mono,
};
use rune::{
    Color, Cursor, El, Icon, Live, LiveRev, Shape, TextStyle, canvas_with, canvas_with_live, el,
    icon, row, text,
};

// ── Platter geometry and drawing ─────────────────────────────────────────────────────────────

/// Flat matte-black vinyl disc interior (`#0C0E0E`).
pub const PLATTER_DISC: Color = Color {
    r: 0.003_677,
    g: 0.004_391,
    b: 0.004_391,
    a: 1.0,
};

/// Classic solid-accent platter opacity while stopped or empty.
pub const CLASSIC_PLATTER_IDLE_OPACITY: f32 = 0.52;

/// Platter geometry for one `width` by `height` box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlatterMetrics {
    pub size: f32,
    pub center: [f32; 2],
    pub outer: f32,
    pub inner: f32,
}

fn platter_circle_points(center: [f32; 2], radius: f32, segments: usize) -> Vec<[f32; 2]> {
    (0..=segments)
        .map(|index| {
            let (sin, cos) = (index as f32 / segments as f32 * std::f32::consts::TAU).sin_cos();
            [center[0] + cos * radius, center[1] + sin * radius]
        })
        .collect()
}

/// Platter geometry for a non-empty box, or `None` for invalid sizes.
pub fn platter_metrics(width: f32, height: f32) -> Option<PlatterMetrics> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let size = width.min(height);
    let outer = (size * 0.5 - 0.5).max(1.0);
    let ring_w = platter_ring_width(size);
    Some(PlatterMetrics {
        size,
        center: [width * 0.5, height * 0.5],
        outer,
        inner: (outer - ring_w).max(1.0),
    })
}

fn fill_platter_disc(shape: Shape, center: [f32; 2], radius: f32, color: Color) -> Shape {
    let radius = radius.max(0.5);
    shape.rounded_rect(
        [
            center[0] - radius,
            center[1] - radius,
            radius * 2.0,
            radius * 2.0,
        ],
        radius,
        color,
    )
}

/// Draws one radial cue tick starting at `inner` and ending at `outer` radius around `center`.
fn draw_radial_cue(
    shape: Shape,
    center: [f32; 2],
    angle: f32,
    inner: f32,
    outer: f32,
    width: f32,
    color: Color,
) -> Shape {
    let raw = if angle.is_finite() { angle } else { 0.0 };
    let (sin, cos) = (raw - std::f32::consts::FRAC_PI_2).sin_cos();
    shape.stroke(
        vec![
            [center[0] + cos * inner, center[1] + sin * inner],
            [center[0] + cos * outer, center[1] + sin * outer],
        ],
        width,
        color,
    )
}

/// Draws the DVS-off classic platter: solid deck-accent disc, thick black rotating radial cue
/// and a small black center spindle dot. Zero grooves.
pub fn draw_classic_platter_face(
    mut shape: Shape,
    width: f32,
    height: f32,
    angle: f32,
    accent: Color,
    dimmed: bool,
) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    let disc = accent.alpha(if dimmed {
        CLASSIC_PLATTER_IDLE_OPACITY
    } else {
        1.0
    });
    shape = fill_platter_disc(shape, metrics.center, metrics.outer, disc);
    let cue_width = (metrics.size * 0.09).clamp(1.8, 3.2);
    shape = draw_radial_cue(
        shape,
        metrics.center,
        angle,
        metrics.outer * 0.36,
        metrics.outer * 0.84,
        cue_width,
        PLATTER_DISC,
    );
    fill_platter_disc(
        shape,
        metrics.center,
        platter_spindle_radius(metrics.size),
        PLATTER_DISC,
    )
}

/// Draws the DVS-on matte-black platter interior: flat matte-black disc, single rotating
/// deck-accent radial cue and small deck-accent center spindle dot. Zero grooves and no letter.
pub fn draw_dvs_platter_face(
    mut shape: Shape,
    width: f32,
    height: f32,
    angle: f32,
    cue_color: Color,
    accent: Color,
) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    shape = fill_platter_disc(shape, metrics.center, metrics.inner, PLATTER_DISC);
    let cue_width = (metrics.size * 0.085).clamp(1.6, 2.8);
    shape = draw_radial_cue(
        shape,
        metrics.center,
        angle,
        metrics.inner * 0.38,
        metrics.inner * 0.88,
        cue_width,
        cue_color,
    );
    fill_platter_disc(
        shape,
        metrics.center,
        platter_spindle_radius(metrics.size),
        accent,
    )
}

/// Draws the solid outer hardware ring. Always a closed solid stroke, never dashed.
pub fn draw_platter_ring(
    shape: Shape,
    width: f32,
    height: f32,
    color: Color,
    ring_width: f32,
) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    let ring_w = ring_width.clamp(1.0, metrics.outer);
    let ring_radius = (metrics.outer - ring_w * 0.5).max(0.5);
    shape.stroke(
        platter_circle_points(metrics.center, ring_radius, 36),
        ring_w,
        color,
    )
}

/// Outer ring thickness: ~2.0 pt on the wide 52 pt platter, ~1.5 pt on the narrow 24 pt platter.
pub fn platter_ring_width(size: f32) -> f32 {
    (size * 0.04).clamp(1.5, 2.0)
}

/// Center spindle dot radius (~19% of the platter diameter: ~10 pt wide, ~4.6 pt narrow).
pub fn platter_spindle_radius(size: f32) -> f32 {
    ((size * 0.19).clamp(4.0, 10.0) * 0.5).max(0.75)
}

/// Sonar center dot radius: ~8 pt diameter on the wide platter, ~4 pt on the narrow platter.
fn sonar_dot_radius(size: f32) -> f32 {
    ((size * 0.155).clamp(4.0, 8.0) * 0.5).max(0.75)
}

fn sonar_ripple_width(size: f32) -> f32 {
    (size * 0.03).clamp(1.0, 1.6)
}

fn draw_sonar_disc(mut shape: Shape, width: f32, height: f32) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    shape = fill_platter_disc(shape, metrics.center, metrics.outer, PLATTER_DISC);
    shape
}

fn draw_sonar_ripple_ring(
    shape: Shape,
    width: f32,
    height: f32,
    radius_fraction: f32,
    color: Color,
) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    let fraction = if radius_fraction.is_finite() {
        radius_fraction.clamp(0.0, SONAR_RIPPLE_MAX_FRACTION)
    } else {
        0.0
    };
    if fraction <= 0.0 {
        return shape;
    }
    shape.stroke(
        platter_circle_points(metrics.center, fraction * metrics.inner, 32),
        sonar_ripple_width(metrics.size),
        color,
    )
}

fn draw_sonar_ripples(
    mut shape: Shape,
    width: f32,
    height: f32,
    color: Color,
    ripples: &[SonarRipple],
) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    let ripple_width = sonar_ripple_width(metrics.size);
    for ripple in ripples {
        let fraction = if ripple.radius_fraction.is_finite() {
            ripple.radius_fraction.clamp(0.0, SONAR_RIPPLE_MAX_FRACTION)
        } else {
            0.0
        };
        let alpha = if ripple.alpha.is_finite() {
            ripple.alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if fraction <= 0.0 || alpha <= 0.0 {
            continue;
        }
        shape = shape.stroke(
            platter_circle_points(metrics.center, fraction * metrics.inner, 32),
            ripple_width,
            color.alpha(alpha),
        );
    }
    shape
}

fn draw_sonar_core(mut shape: Shape, width: f32, height: f32, color: Color) -> Shape {
    let Some(metrics) = platter_metrics(width, height) else {
        return shape;
    };
    shape = fill_platter_disc(shape, metrics.center, sonar_dot_radius(metrics.size), color);
    draw_platter_ring(
        shape,
        width,
        height,
        color,
        platter_ring_width(metrics.size),
    )
}

/// Deterministic headless sonar snapshot: matte-black disc, two static ripples (phases 0.32
/// and 0.72), solid center dot and static outer ring.
fn draw_sonar_snapshot(mut shape: Shape, width: f32, height: f32, color: Color) -> Shape {
    let ripples = sonar_headless_ripples();
    shape = draw_sonar_disc(shape, width, height);
    shape = draw_sonar_ripples(shape, width, height, color, &ripples);
    draw_sonar_core(shape, width, height, color)
}

// ── Platter marker canvases ──────────────────────────────────────────────────────────────────

/// Classic solid-accent platter canvas bound to the live rotation angle.
pub fn classic_platter_face(
    key: String,
    rev: &LiveRev,
    angle: &Live<f32>,
    accent: Color,
    dimmed: bool,
) -> El {
    let angle = angle.clone();
    canvas_with_live(rev, move |[width, height], _scale, shape| {
        draw_classic_platter_face(shape, width, height, angle.get(), accent, dimmed)
    })
    .key(key)
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
    .inert()
}

/// Matte-black DVS platter canvas bound to the live rotation angle.
pub fn dvs_platter_face(
    key: String,
    rev: &LiveRev,
    angle: &Live<f32>,
    cue_color: Color,
    accent: Color,
) -> El {
    let angle = angle.clone();
    canvas_with_live(rev, move |[width, height], _scale, shape| {
        draw_dvs_platter_face(shape, width, height, angle.get(), cue_color, accent)
    })
    .key(key)
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
    .inert()
}

/// Solid platter ring canvas with its resolved visual state. Pulsing rings bind to the live
/// pulse handle; static rings use their base opacity.
pub fn platter_ring_face(
    key: String,
    visual: PlatterRingVisual,
    size: f32,
    pulse: &Live<f32>,
) -> El {
    let ring_width = platter_ring_width(size);
    let ring_color = visual.color;
    let ring_canvas = canvas_with(move |[width, height], _scale| {
        draw_platter_ring(Shape::new(), width, height, ring_color, ring_width)
    })
    .key(key)
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
    .inert();
    if visual.should_pulse {
        ring_canvas.live_opacity(pulse)
    } else {
        ring_canvas.opacity(visual.opacity)
    }
}

/// Stacked sonar marker canvases for a LIVE input or vinyl THRU platter. Headless renders use the
/// deterministic snapshot; live renders stack the disc, two pulsing ripples and the core.
pub fn sonar_face(prefix: &str, color: Color, pulse: &Live<f32>) -> Vec<El> {
    let mut children = Vec::with_capacity(4);
    if rune::is_headless() {
        children.push(
            canvas_with(move |[width, height], _scale| {
                draw_sonar_snapshot(Shape::new(), width, height, color)
            })
            .key(format!("{prefix}-record-sonar"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .inert(),
        );
    } else {
        children.push(
            canvas_with(move |[width, height], _scale| {
                draw_sonar_disc(Shape::new(), width, height)
            })
            .key(format!("{prefix}-record-sonar-disc"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .inert(),
        );
        for (index, (fraction, alpha)) in SONAR_LIVE_RINGS.iter().enumerate() {
            let fraction = *fraction;
            let ripple_color = color.alpha(*alpha);
            children.push(
                canvas_with(move |[width, height], _scale| {
                    draw_sonar_ripple_ring(Shape::new(), width, height, fraction, ripple_color)
                })
                .key(format!("{prefix}-record-sonar-ripple-{index}"))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .inert()
                .live_scale(pulse),
            );
        }
        children.push(
            canvas_with(move |[width, height], _scale| {
                draw_sonar_core(Shape::new(), width, height, color)
            })
            .key(format!("{prefix}-record-sonar-core"))
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .inert(),
        );
    }
    children
}

// ── Sonar maths and pulse maths ──────────────────────────────────────────────────────────────

/// Radius (as a fraction of the platter's inner disc radius) where a sonar ripple appears.
pub const SONAR_RIPPLE_MIN_FRACTION: f32 = 0.22;
/// Widest radius (as a fraction of the platter's inner disc radius) a sonar ripple can reach.
/// Stays strictly inside the inner disc so ripples never touch the outer ring.
pub const SONAR_RIPPLE_MAX_FRACTION: f32 = 0.60;
/// Number of staggered sonar ripple waves.
pub const SONAR_RIPPLE_WAVES: usize = 2;
/// Phase offset between consecutive sonar waves (half a cycle).
pub const SONAR_RIPPLE_STAGGER: f32 = 0.5;
/// Peak opacity of a freshly emitted sonar ripple.
pub const SONAR_RIPPLE_MAX_ALPHA: f32 = 0.85;
/// Fade exponent: opacity falls from [`SONAR_RIPPLE_MAX_ALPHA`] to zero as phase reaches `1.0`.
pub const SONAR_RIPPLE_FALLOFF: f32 = 1.3;
/// Deterministic phases of the two ripples in the static headless snapshot.
pub const SONAR_HEADLESS_PHASES: [f32; SONAR_RIPPLE_WAVES] = [0.32, 0.72];
/// Base radius fraction (at full `live_pulse` scale) and opacity of the two live sonar rings.
/// `live_pulse` scales both rings between `0.42x` and `1.0x`, so their drawn radii always stay
/// within [`SONAR_RIPPLE_MAX_FRACTION`] of the inner disc radius.
pub const SONAR_LIVE_RINGS: [(f32, f32); SONAR_RIPPLE_WAVES] = [(0.36, 0.55), (0.58, 0.28)];

/// Slowest and brightest points of the calm ~1 Hz PLAY pulse.
pub const PLAY_PULSE_MIN_OPACITY: f32 = 0.42;
pub const PLAY_PULSE_MAX_OPACITY: f32 = 1.0;
/// Pulse frequency in cycles per second.
pub const PLAY_PULSE_HZ: f32 = 1.0;
/// Clean, static opacity used for pulsing controls in headless runs.
pub const PLAY_PULSE_STATIC_OPACITY: f32 = 0.85;
/// Opacity of the static platter ring when stopped, idle, or in LIVE/THRU.
pub const PLATTER_RING_DIMMED_OPACITY: f32 = 0.38;
/// Dim level for deck controls that timecode hardware overrides in ABS, REL or THRU.
pub const DVS_OVERRIDE_OPACITY: f32 = 0.45;

/// One sonar ripple wave at a point in its cycle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SonarRipple {
    /// Normalised cycle position in `0.0..1.0`.
    pub phase: f32,
    /// Ripple radius as a fraction of the platter's inner disc radius.
    pub radius_fraction: f32,
    /// Stroke opacity in `0.0..=1.0`; fades to zero at the widest radius.
    pub alpha: f32,
}

fn normalize_sonar_phase(phase: f32) -> f32 {
    if !phase.is_finite() {
        return 0.0;
    }
    phase.rem_euclid(1.0)
}

/// Evaluates one sonar ripple wave at `phase`. Non-finite phases read as `0.0`.
pub fn sonar_ripple_at(phase: f32) -> SonarRipple {
    let phase = normalize_sonar_phase(phase);
    let radius_fraction =
        SONAR_RIPPLE_MIN_FRACTION + (SONAR_RIPPLE_MAX_FRACTION - SONAR_RIPPLE_MIN_FRACTION) * phase;
    let alpha = SONAR_RIPPLE_MAX_ALPHA * (1.0 - phase).powf(SONAR_RIPPLE_FALLOFF);
    SonarRipple {
        phase,
        radius_fraction,
        alpha,
    }
}

/// Evaluates the two staggered sonar waves for a continuous `phase` in cycles.
pub fn sonar_ripples(phase: f32) -> [SonarRipple; SONAR_RIPPLE_WAVES] {
    let phase = normalize_sonar_phase(phase);
    std::array::from_fn(|index| sonar_ripple_at(phase + index as f32 * SONAR_RIPPLE_STAGGER))
}

/// Deterministic static two-ripple snapshot for headless renders.
pub fn sonar_headless_ripples() -> [SonarRipple; SONAR_RIPPLE_WAVES] {
    SONAR_HEADLESS_PHASES.map(sonar_ripple_at)
}

/// Calm ~1 Hz sine pulse opacity, smoothly moving between
/// [`PLAY_PULSE_MIN_OPACITY`] and [`PLAY_PULSE_MAX_OPACITY`].
///
/// Non-finite times fall back to [`PLAY_PULSE_STATIC_OPACITY`]. The result is always finite and
/// clamped to the documented range.
pub fn play_pulse_opacity(elapsed_secs: f32) -> f32 {
    if !elapsed_secs.is_finite() {
        return PLAY_PULSE_STATIC_OPACITY;
    }
    let period = 1.0 / PLAY_PULSE_HZ;
    let phase = elapsed_secs.rem_euclid(period) * std::f32::consts::TAU * PLAY_PULSE_HZ;
    let mid = 0.5 * (PLAY_PULSE_MIN_OPACITY + PLAY_PULSE_MAX_OPACITY);
    let amp = 0.5 * (PLAY_PULSE_MAX_OPACITY - PLAY_PULSE_MIN_OPACITY);
    (mid + amp * phase.cos()).clamp(PLAY_PULSE_MIN_OPACITY, PLAY_PULSE_MAX_OPACITY)
}

/// [`play_pulse_opacity`] pinned to [`PLAY_PULSE_STATIC_OPACITY`] in headless runs so snapshots
/// do not depend on wall-clock phase.
pub fn play_pulse_opacity_for(elapsed_secs: f32, headless: bool) -> f32 {
    if headless {
        PLAY_PULSE_STATIC_OPACITY
    } else {
        play_pulse_opacity(elapsed_secs)
    }
}

/// Opacity for the pulsing solid red platter ring during `SIGNAL LOST`.
///
/// Shares the calm ~1 Hz envelope and headless static pin with the paused `PLAY` pulse.
pub fn platter_pulse_opacity_for(elapsed_secs: f32, headless: bool) -> f32 {
    play_pulse_opacity_for(elapsed_secs, headless)
}

// ── PLAY and platter ring looks ──────────────────────────────────────────────────────────────

/// Visual look chosen for the PLAY button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayLook {
    /// Playing: solid lit face in the given accent.
    Solid,
    /// Loaded and paused: tinted accent face that pulses calmly.
    Waiting,
    /// Empty, LIVE/THRU or timecode-owned: dimmed, disabled face.
    Disabled,
}

/// Resolved colors and behaviour for one PLAY button face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayButtonVisual {
    pub fill: Color,
    pub border: Color,
    pub hover_fill: Color,
    pub hover_border: Color,
    pub ink: Color,
    /// Static opacity for the button. Pulsing states multiply this by the pulse opacity.
    pub opacity: f32,
    pub should_pulse: bool,
    pub disabled: bool,
    /// Color to pulse when `should_pulse` is true.
    pub pulse_color: Option<Color>,
}

impl PlayButtonVisual {
    /// Final button opacity at `elapsed_secs`, pinned in headless runs.
    pub fn opacity_at(&self, elapsed_secs: f32, headless: bool) -> f32 {
        if self.should_pulse {
            self.opacity * play_pulse_opacity_for(elapsed_secs, headless)
        } else {
            self.opacity
        }
    }
}

/// Resolves the PLAY button's colors and pulse state for one look.
pub fn resolve_play_visual(p: &Palette, accent: Color, look: PlayLook) -> PlayButtonVisual {
    match look {
        PlayLook::Solid => PlayButtonVisual {
            fill: accent,
            border: accent,
            hover_fill: accent,
            hover_border: accent,
            ink: p.bg,
            opacity: 1.0,
            should_pulse: false,
            disabled: false,
            pulse_color: None,
        },
        PlayLook::Waiting => PlayButtonVisual {
            fill: accent.alpha(0.16),
            border: accent.alpha(0.80),
            hover_fill: accent.alpha(0.26),
            hover_border: accent,
            ink: accent,
            opacity: 1.0,
            should_pulse: true,
            disabled: false,
            pulse_color: Some(accent),
        },
        PlayLook::Disabled => PlayButtonVisual {
            fill: p.panel_hi,
            border: p.line,
            hover_fill: p.panel_hi,
            hover_border: p.line,
            ink: p.dim,
            opacity: DVS_OVERRIDE_OPACITY,
            should_pulse: false,
            disabled: true,
            pulse_color: None,
        },
    }
}

/// Visual look chosen for the solid platter ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatterRingLook {
    /// Locked and spinning, or a loaded FILE/INT deck playing: solid deck colour.
    Solid,
    /// Stopped at `0 RPM`, idle, or LIVE/THRU: dimmed static deck colour.
    Dimmed,
    /// `SIGNAL LOST` fault: pulsing solid red.
    PulsingRed,
    /// `FALLBACK INT` rescue active: static solid amber.
    StaticAmber,
}

/// Resolved colours and base opacity for one platter ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlatterRingVisual {
    pub color: Color,
    /// Base opacity. Pulsing states multiply this by the pulse opacity.
    pub opacity: f32,
    pub should_pulse: bool,
}

/// Resolves the solid ring's colour, base opacity and pulse flag for one look.
pub fn resolve_platter_ring_visual(
    p: &Palette,
    accent: Color,
    look: PlatterRingLook,
) -> PlatterRingVisual {
    match look {
        PlatterRingLook::Solid => PlatterRingVisual {
            color: accent,
            opacity: 1.0,
            should_pulse: false,
        },
        PlatterRingLook::Dimmed => PlatterRingVisual {
            color: accent,
            opacity: PLATTER_RING_DIMMED_OPACITY,
            should_pulse: false,
        },
        PlatterRingLook::PulsingRed => PlatterRingVisual {
            color: p.red,
            opacity: 1.0,
            should_pulse: true,
        },
        PlatterRingLook::StaticAmber => PlatterRingVisual {
            color: p.amber,
            opacity: 1.0,
            should_pulse: false,
        },
    }
}

// ── Transport faces ──────────────────────────────────────────────────────────────────────────

/// Complete PLAY button face: glyph plus caption, resolved colors and optional pulse binding.
pub struct PlayFaceSpec<'a> {
    pub key: String,
    pub caption: &'static str,
    pub glyph: &'static Icon,
    pub visual: PlayButtonVisual,
    /// Horizontal padding in points.
    pub button_px: f32,
    /// Live pulse handle used when the visual pulses.
    pub pulse: Option<&'a Live<f32>>,
}

/// PLAY button face with its icon and caption. The app adds the press handler, MIDI Learn and
/// tooltip.
pub fn play_face(spec: PlayFaceSpec<'_>) -> El {
    let visual = spec.visual;
    let play = el()
        .key(spec.key)
        .role("button")
        .label(spec.caption)
        .focusable(!visual.disabled)
        .radius(HARDWARE_RADIUS)
        .fill(visual.fill)
        .border(1.0, visual.border)
        .hover_fill(visual.hover_fill)
        .hover_border(visual.hover_border)
        .px(spec.button_px)
        .min_h(CONTROL_H_SMALL)
        .center()
        .disabled(visual.disabled)
        .cursor(if visual.disabled {
            Cursor::Default
        } else {
            Cursor::Pointer
        })
        .child(
            row()
                .items_center()
                .gap(4.0)
                .shrink_by(0.0)
                .child(icon(spec.glyph, ICON_SM).color(visual.ink).shrink_by(0.0))
                .child(label(spec.caption, TYPE_BUTTON, 750.0, visual.ink)),
        );
    if visual.should_pulse {
        if let Some(pulse) = spec.pulse {
            play.live_opacity(pulse)
        } else {
            play.opacity(visual.opacity)
        }
    } else {
        play.opacity(visual.opacity)
    }
}

/// Compact square rewind button width matching the 24 pt control row height.
const REWIND_COMPACT_W: f32 = 24.0;

/// Compact square rewind button face. The app adds the press handler, disabled state and
/// tooltip.
pub fn compact_rewind_face(
    p: &Palette,
    key: String,
    label_text: &'static str,
    glyph: &'static Icon,
) -> El {
    el().key(key)
        .role("button")
        .label(label_text)
        .focusable(true)
        .size(REWIND_COMPACT_W, CONTROL_H_SMALL)
        .px(0.0)
        .py(0.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, ICON_SM).color(p.muted))
}

/// Fixed width of the Auto-Loop centre button (`26 + 2 + 44 + 2 + 26 = 100` cluster).
const LOOP_CENTER_W: f32 = 44.0;

/// Auto-loop centre button: loop glyph and beat count on the shared three-state deck face.
pub struct LoopFaceSpec {
    pub key: String,
    pub accessible: String,
    pub caption: &'static str,
    pub glyph: &'static Icon,
    pub accent: Color,
    pub active: bool,
    pub disabled: bool,
}

/// Auto-loop centre button face. The app adds the press handler, MIDI Learn and tooltip.
pub fn loop_face(p: &Palette, spec: LoopFaceSpec) -> El {
    let colors = deck_button_colors(p, spec.accent, spec.active, spec.disabled);
    let button = el()
        .key(spec.key)
        .role("button")
        .label(spec.accessible)
        .focusable(true)
        .size(LOOP_CENTER_W, CONTROL_H_SMALL)
        .px(0.0)
        .py(0.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(colors.fill)
        .border(1.0, colors.border)
        .hover_fill(colors.hover_fill)
        .hover_border(colors.hover_border)
        .disabled(spec.disabled)
        .center()
        .child(
            row()
                .items_center()
                .gap(3.0)
                .child(icon(spec.glyph, ICON_SM).color(colors.ink).shrink_by(0.0))
                .child(label(spec.caption, TYPE_BUTTON_SMALL, 750.0, colors.ink)),
        );
    if spec.disabled {
        button
    } else {
        button.cursor(Cursor::Pointer)
    }
}

// ── Slot pad faces (hot cues and LIVE presets) ───────────────────────────────────────────────

const SLOT_PAD_H: f32 = 30.0;

/// FILE hot-cue pad face.
pub struct HotCuePadSpec {
    pub key: String,
    pub accessible: String,
    pub slot: usize,
    pub caption: String,
    pub color: Color,
    pub populated: bool,
    pub enabled: bool,
}

/// Hot-cue pad with a left slot badge and caption. The app adds presses, MIDI Learn and tooltip.
pub fn hot_cue_pad_face(p: &Palette, spec: HotCuePadSpec) -> El {
    slot_pad_face(
        p,
        SlotPad {
            key: spec.key,
            accessible: spec.accessible,
            slot: spec.slot,
            caption: spec.caption,
            color: spec.color,
            active: spec.populated,
            label_size: TYPE_META,
            label_inactive: p.dim,
            border_active: spec.color.alpha(0.85),
            border_inactive: spec.color.alpha(0.45),
            border_hover: spec.color,
            badge_border: None,
            badge_ink_active: p.bg,
            row_h: 28.0,
            disabled: !spec.enabled,
            opacity: if spec.enabled { 1.0 } else { 0.48 },
        },
    )
}

/// LIVE quick-setting preset pad face.
pub struct PresetPadSpec {
    pub key: String,
    pub accessible: String,
    pub slot: usize,
    pub caption: String,
    pub color: Color,
    pub active: bool,
    pub compact: bool,
}

/// LIVE preset pad with the shared slot-pad anatomy. The app adds the press handler and tooltip.
pub fn preset_pad_face(p: &Palette, spec: PresetPadSpec) -> El {
    let border_hover = if spec.active {
        spec.color
    } else {
        spec.color.alpha(0.75)
    };
    slot_pad_face(
        p,
        SlotPad {
            key: spec.key,
            accessible: spec.accessible,
            slot: spec.slot,
            caption: spec.caption,
            color: spec.color,
            active: spec.active,
            label_size: if spec.compact { 8.0 } else { TYPE_META },
            label_inactive: p.muted,
            border_active: spec.color,
            border_inactive: p.line,
            border_hover,
            badge_border: Some(spec.color),
            badge_ink_active: p.well,
            row_h: SLOT_PAD_H,
            disabled: false,
            opacity: 1.0,
        },
    )
}

struct SlotPad {
    key: String,
    accessible: String,
    slot: usize,
    caption: String,
    color: Color,
    active: bool,
    label_size: f32,
    label_inactive: Color,
    border_active: Color,
    border_inactive: Color,
    border_hover: Color,
    badge_border: Option<Color>,
    badge_ink_active: Color,
    row_h: f32,
    disabled: bool,
    opacity: f32,
}

fn slot_pad_face(p: &Palette, pad: SlotPad) -> El {
    let color = pad.color;
    let badge_fill = if pad.active { color } else { p.panel_hi };
    let badge_ink = if pad.active {
        pad.badge_ink_active
    } else {
        color
    };
    let mut badge = el()
        .w(17.0)
        .h(16.0)
        .shrink_by(0.0)
        .radius(2.0)
        .fill(badge_fill);
    if let Some(border) = pad.badge_border {
        badge = badge.border(1.0, border);
    }
    let badge = badge.center().child(label(
        &format!("{}", pad.slot + 1),
        TYPE_META,
        800.0,
        badge_ink,
    ));
    el().key(pad.key)
        .role("button")
        .label(pad.accessible)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h(SLOT_PAD_H)
        .px(4.0)
        .radius(HARDWARE_RADIUS)
        .fill(if pad.active {
            color.alpha(0.18)
        } else {
            p.well
        })
        .border(
            1.0,
            if pad.active {
                pad.border_active
            } else {
                pad.border_inactive
            },
        )
        .hover_fill(if pad.active {
            color.alpha(0.28)
        } else {
            p.control_hover
        })
        .hover_border(pad.border_hover)
        .cursor(Cursor::Pointer)
        .disabled(pad.disabled)
        .opacity(pad.opacity)
        .child(
            row()
                .w_full()
                .h(pad.row_h)
                .items_center()
                .gap(4.0)
                .child(badge)
                .child(
                    label(
                        &pad.caption,
                        pad.label_size,
                        700.0,
                        if pad.active {
                            p.ink
                        } else {
                            pad.label_inactive
                        },
                    )
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
                ),
        )
}

// ── Signal meter, beat pulse, countdown and mix badge ────────────────────────────────────────

/// Number of ascending bars in the Row 2 DVS signal quality meter.
pub const SIGNAL_METER_BAR_COUNT: usize = 5;
/// Recessed 5-bar DVS signal quality meter palette: dark well `#090B0C`, muted
/// full-perimeter `#22282C` border and `#1C2226` unlit bars.
const DVS_METER_UNLIT: Color = Color {
    r: 0.011_612,
    g: 0.015_996,
    b: 0.019_382,
    a: 1.0,
};
const DVS_METER_BAR_W: f32 = 3.0;
const DVS_METER_BAR_GAP: f32 = 2.0;
const DVS_METER_BAR_HEIGHTS: [f32; SIGNAL_METER_BAR_COUNT] = [4.0, 6.0, 8.0, 10.0, 12.0];
const DVS_METER_BAR_HEIGHT_MAX: f32 = 12.0;
const DVS_METER_W: f32 = DVS_METER_BAR_W * SIGNAL_METER_BAR_COUNT as f32
    + DVS_METER_BAR_GAP * (SIGNAL_METER_BAR_COUNT - 1) as f32;
/// Live-lit bar overlay span; the 3 px bar slot clips it so the bound quality crosses each
/// bar's threshold in the same left-to-right order as `signal_meter_lit_bars`.
const DVS_METER_LIVE_SPAN: f32 = 1000.0;

/// Five ascending vertical bars (`3 px` wide, `4/6/8/10/12 px` tall, `2 px` gaps) bottom-aligned
/// inside the recessed DVS signal well. Unlit bars stay `#1C2226`; when `lit`, each bar has a
/// live accent overlay bound to `quality` so bars light left to right.
pub fn signal_meter(key_prefix: &str, lit: bool, quality: &Live<f32>, accent: Color) -> El {
    let mut meter = row()
        .key(format!("{key_prefix}-dvs-meter"))
        .w(DVS_METER_W)
        .h(DVS_METER_BAR_HEIGHT_MAX)
        .shrink_by(0.0)
        .items_end()
        .gap(DVS_METER_BAR_GAP);
    for (index, height) in DVS_METER_BAR_HEIGHTS.iter().copied().enumerate() {
        let mut bar = el()
            .key(format!("{key_prefix}-dvs-bar-{index}"))
            .w(DVS_METER_BAR_W)
            .h(height)
            .shrink_by(0.0)
            .fill(DVS_METER_UNLIT)
            .clip_x();
        if lit {
            let threshold = index as f32 / SIGNAL_METER_BAR_COUNT as f32;
            bar = bar.child(
                el().key(format!("{key_prefix}-dvs-meter-lit-{index}"))
                    .absolute(-threshold * DVS_METER_LIVE_SPAN, 0.0)
                    .w(DVS_METER_LIVE_SPAN)
                    .h(height)
                    .shrink_by(0.0)
                    .fill(accent)
                    .origin(0.0, 0.5)
                    .live_w_frac(quality),
            );
        }
        meter = meter.child(bar);
    }
    meter
}

/// Slim beat-phase micro-meter track width.
const PULSE_TRACK_W: f32 = 24.0;

/// Flat beat pulse indicator: downbeat dot, beat-phase sweep track and lock lamp.
pub struct BeatPulseSpec<'a> {
    pub key: String,
    pub accessible: String,
    pub border: Color,
    pub dot_color: Color,
    pub bar_color: Color,
    pub lamp_color: Color,
    pub pulse: &'a Live<f32>,
    pub phase: &'a Live<f32>,
}

/// Beat pulse indicator face. The app decides when it is shown, its colors and its description.
pub fn beat_pulse_indicator(p: &Palette, spec: BeatPulseSpec<'_>) -> El {
    row()
        .key(spec.key)
        .role("img")
        .label(spec.accessible)
        .h(20.0)
        .min_h(20.0)
        .shrink_by(0.0)
        .px(2.0)
        .gap(2.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, spec.border)
        .child(
            el().size(3.5, 3.5)
                .shrink_by(0.0)
                .radius(1.75)
                .fill(spec.dot_color)
                .live_opacity(spec.pulse),
        )
        .child(
            el().w(PULSE_TRACK_W)
                .h(4.0)
                .shrink_by(0.0)
                .radius(1.0)
                .fill(p.line.alpha(0.6))
                .child(
                    el().w_full()
                        .h_full()
                        .radius(1.0)
                        .fill(spec.bar_color)
                        .origin(0.0, 0.5)
                        .live_w_frac(spec.phase),
                ),
        )
        .child(
            el().w(2.5)
                .h(8.0)
                .shrink_by(0.0)
                .radius(1.25)
                .fill(spec.lamp_color),
        )
}

/// Compact per-deck `4 · 3 · 2 · 1` final-bar countdown pill.
pub fn countdown_pill(p: &Palette, key: String, active_beat: u8) -> El {
    let mut pill = row()
        .key(key)
        .role("img")
        .label(format!("Handoff countdown: {active_beat}"))
        .h(20.0)
        .min_h(20.0)
        .items_center()
        .justify_center()
        .gap(1.5)
        .px(3.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.green.alpha(0.65));
    for (index, beat) in [4u8, 3, 2, 1].into_iter().enumerate() {
        if index > 0 {
            pill = pill.child(mono("·".to_owned(), 8.0, 800.0, p.dim).shrink_by(0.0));
        }
        let active = beat == active_beat;
        pill = pill.child(
            mono(
                beat.to_string(),
                if active { 8.5 } else { 8.0 },
                if active { 800.0 } else { 600.0 },
                if active { p.green } else { p.dim },
            )
            .shrink_by(0.0),
        );
    }
    pill
}

/// Compact no-flip shadow-deck transition badge: `Mixing to <title>` plus a slim progress track.
pub fn mix_badge(p: &Palette, key: String, title: &str, progress: f32) -> El {
    let progress = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    row()
        .key(key)
        .role("status")
        .label(format!("Mixing to {title}"))
        .h(20.0)
        .min_h(20.0)
        .items_center()
        .gap(5.0)
        .px(6.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.amber.alpha(0.14))
        .border(1.0, p.amber.alpha(0.65))
        .child(
            mono(format!("Mixing to {title}"), 8.5, 750.0, p.amber)
                .truncate()
                .max_w(136.0),
        )
        .child(
            el().w(44.0)
                .min_w(44.0)
                .h(5.0)
                .shrink_by(0.0)
                .radius(1.5)
                .fill(p.well)
                .border(1.0, p.amber.alpha(0.25))
                .clip_x()
                .child(el().h_full().w_frac(progress).fill(p.amber)),
        )
}

// ── Waveform alert, 0 RPM, badges and LIVE health ────────────────────────────────────────────

/// Flat borderless action chip face used inside the waveform alert strip.
pub fn alert_chip(
    color: Color,
    key: String,
    caption: &'static str,
    accessible: &'static str,
) -> El {
    el().key(key)
        .role("button")
        .label(accessible)
        .focusable(true)
        .press_on_return()
        .h(16.0)
        .min_h(16.0)
        .px(6.0)
        .shrink_by(0.0)
        .center()
        .radius(3.0)
        .fill(color.alpha(0.20))
        .hover_fill(color.alpha(0.36))
        .cursor(Cursor::Pointer)
        .child(label(caption, 8.5, 850.0, color).nowrap().shrink_by(0.0))
}

/// Static flat alert strip docked along the bottom edge of a DVS deck's waveform, with its
/// caption and any action chips. Never pulses.
pub fn wave_alert_strip(
    key: String,
    accessible: String,
    caption: &'static str,
    color: Color,
    chips: Vec<El>,
) -> El {
    let strip_fill = PLATTER_DISC.mix(color, 0.16).alpha(0.94);
    let mut strip = row()
        .h(20.0)
        .min_h(20.0)
        .items_center()
        .gap(8.0)
        .px(8.0)
        .shrink_by(0.0)
        .radius(3.0)
        .fill(strip_fill)
        .child(label(caption, 8.5, 850.0, color).nowrap().shrink_by(0.0));
    for chip in chips {
        strip = strip.child(chip);
    }
    row()
        .key(key)
        .role("status")
        .label(accessible)
        .pin(Some(60.0), None, Some(60.0), Some(4.0))
        .justify_center()
        .items_center()
        .child(strip)
}

/// Subtle muted monospace `0 RPM` readout docked at the bottom-center of a stopped DVS deck's
/// waveform.
pub fn zero_rpm_readout(p: &Palette, key: String, accessible: String) -> El {
    row()
        .key(key)
        .role("status")
        .label(accessible)
        .pin(Some(60.0), None, Some(60.0), Some(4.0))
        .justify_center()
        .items_center()
        .inert()
        .child(
            el().px(5.0)
                .py(1.5)
                .radius(3.0)
                .fill(p.bg.alpha(0.82))
                .child(
                    text("0 RPM")
                        .font(TextStyle::new(9.0, 650.0).mono().features("'tnum' 1"))
                        .color(p.muted)
                        .nowrap(),
                ),
        )
}

/// State shown by the clickable LIVE input health badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveHealthTone {
    /// The LIVE input power switch is off.
    Standby,
    /// No underruns or overruns.
    Healthy,
    /// At least one underrun or overrun.
    Drops,
}

/// One LIVE input health badge.
pub struct LiveHealthSpec {
    pub key: String,
    pub accessible: String,
    pub tone: LiveHealthTone,
}

/// LIVE input health badge: muted `STANDBY` pill while off, or a clickable `OK` / `DROPS`
/// button. The app adds the press handler and tooltip for the clickable states.
pub fn live_health_badge(p: &Palette, spec: LiveHealthSpec) -> El {
    if spec.tone == LiveHealthTone::Standby {
        return el()
            .key(spec.key)
            .role("status")
            .label(spec.accessible)
            .h(CONTROL_H_SMALL)
            .px(6.0)
            .shrink_by(0.0)
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, p.line)
            .center()
            .child(label("STANDBY", TYPE_META, 800.0, p.dim));
    }
    let healthy = spec.tone == LiveHealthTone::Healthy;
    let color = if healthy { p.green } else { p.red };
    let caption = if healthy { "OK" } else { "DROPS" };
    el().key(spec.key)
        .role("button")
        .label(spec.accessible)
        .focusable(true)
        .h(CONTROL_H_SMALL)
        .px(6.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(if healthy { p.well } else { p.red.alpha(0.16) })
        .border(1.0, color.alpha(if healthy { 0.6 } else { 0.95 }))
        .hover_fill(if healthy {
            p.control_hover
        } else {
            p.red.alpha(0.24)
        })
        .hover_border(color)
        .cursor(Cursor::Pointer)
        .center()
        .child(label(caption, TYPE_META, 800.0, color))
}

// ── LIVE knob dial ───────────────────────────────────────────────────────────────────────────

static LIVE_KNOB_SCALE: Icon = Icon {
    name: "slktr-live-knob-scale",
    view: 32.0,
    body: r#"<path d="M5.7 26.3 A14.6 14.6 0 1 1 26.3 26.3 M16 0.9V3.1" fill="none" stroke="currentColor" stroke-width="1.55" stroke-linecap="round"/>"#,
};
static LIVE_KNOB_FACE: Icon = Icon {
    name: "slktr-live-knob-face",
    view: 32.0,
    body: r#"<circle cx="16" cy="16" r="11.4" fill="currentColor"/>"#,
};
static LIVE_KNOB_POINTER: Icon = Icon {
    name: "slktr-live-knob-pointer",
    view: 32.0,
    body: r#"<path d="M16 7.5V15" fill="none" stroke="currentColor" stroke-width="3.3" stroke-linecap="round"/>"#,
};

/// Self-contained LIVE knob dial: its own scale, raised face and accent pointer icons, distinct
/// from the shared mixer knob's collar and rim.
pub fn live_knob_dial(p: &Palette, accent: Color, size: f32, fraction: f32) -> El {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let sweep = std::f32::consts::FRAC_PI_4 * 3.0;
    let angle = (fraction * 2.0 - 1.0) * sweep;
    el().size(size, size)
        .shrink_by(0.0)
        .child(
            icon(&LIVE_KNOB_SCALE, size)
                .color(p.muted.alpha(0.6))
                .absolute(0.0, 0.0),
        )
        .child(
            icon(&LIVE_KNOB_FACE, size)
                .color(p.panel_hi)
                .absolute(0.0, 0.0),
        )
        .child(
            icon(&LIVE_KNOB_POINTER, size)
                .color(accent)
                .absolute(0.0, 0.0)
                .origin(0.5, 0.5)
                .rotate(angle),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_pulse_opacity_is_smooth_finite_and_clamped() {
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        let mut previous = play_pulse_opacity(-2.0);
        let mut t = -2.0_f32;
        while t <= 2.0 {
            let value = play_pulse_opacity(t);
            assert!(value.is_finite(), "t={t}");
            assert!(
                (PLAY_PULSE_MIN_OPACITY..=PLAY_PULSE_MAX_OPACITY).contains(&value),
                "t={t} value={value}"
            );
            assert!(
                (value - previous).abs() < 0.05,
                "pulse jumped at t={t}: {previous} -> {value}"
            );
            min = min.min(value);
            max = max.max(value);
            previous = value;
            t += 0.01;
        }
        assert!((min - PLAY_PULSE_MIN_OPACITY).abs() < 0.01, "min={min}");
        assert!((max - PLAY_PULSE_MAX_OPACITY).abs() < 0.01, "max={max}");

        // One full cycle per second.
        for t in [0.0, 0.17, 0.5, 0.93] {
            assert!(
                (play_pulse_opacity(t) - play_pulse_opacity(t + 1.0)).abs() < 1e-5,
                "t={t}"
            );
        }

        // Non-finite input is safe and static.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let value = play_pulse_opacity(bad);
            assert_eq!(value, PLAY_PULSE_STATIC_OPACITY);
            assert!(value.is_finite());
        }

        // Headless runs pin a clean static opacity; normal runs keep the pulse.
        for t in [0.0, 0.25, 0.5, 1.3] {
            assert_eq!(play_pulse_opacity_for(t, true), PLAY_PULSE_STATIC_OPACITY);
            assert_eq!(play_pulse_opacity_for(t, false), play_pulse_opacity(t));
        }
    }

    #[test]
    fn sonar_ripples_are_staggered_bounded_and_deterministic() {
        let bound = 0.65_f32;
        let floor = 0.55_f32;
        let min_fraction = SONAR_RIPPLE_MIN_FRACTION;
        let max_fraction = SONAR_RIPPLE_MAX_FRACTION;
        let stagger = SONAR_RIPPLE_STAGGER;
        assert!(max_fraction <= bound);
        assert!(max_fraction >= floor);
        assert!(min_fraction < max_fraction);
        assert_eq!(SONAR_RIPPLE_WAVES, 2);
        assert!(stagger > 0.0 && stagger < 1.0);

        // Every phase is finite, bounded strictly inside 65% of the inner disc radius, and
        // fades monotonically from peak opacity toward zero.
        let mut previous_alpha = SONAR_RIPPLE_MAX_ALPHA + 1.0;
        let mut previous_radius = 0.0_f32;
        let steps = 200;
        for step in 0..steps {
            let phase = step as f32 / steps as f32;
            let wave = sonar_ripple_at(phase);
            assert!(wave.phase.is_finite() && (0.0..1.0).contains(&wave.phase));
            assert!(wave.radius_fraction.is_finite());
            assert!(
                wave.radius_fraction >= SONAR_RIPPLE_MIN_FRACTION && wave.radius_fraction <= bound
            );
            assert!(wave.radius_fraction > previous_radius);
            assert!(wave.alpha.is_finite() && (0.0..=SONAR_RIPPLE_MAX_ALPHA).contains(&wave.alpha));
            assert!(
                wave.alpha < previous_alpha,
                "alpha must fade monotonically at phase {phase}"
            );
            previous_radius = wave.radius_fraction;
            previous_alpha = wave.alpha;
        }
        assert!(sonar_ripple_at(0.999).alpha < 0.005);
        assert!((sonar_ripple_at(0.0).radius_fraction - SONAR_RIPPLE_MIN_FRACTION).abs() < 1e-6);
        assert!((sonar_ripple_at(0.0).alpha - SONAR_RIPPLE_MAX_ALPHA).abs() < 1e-6);

        // Non-finite phases read as a fresh wave and stay finite.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let wave = sonar_ripple_at(bad);
            assert_eq!(wave.phase, 0.0);
            assert_eq!(wave.radius_fraction, SONAR_RIPPLE_MIN_FRACTION);
            assert_eq!(wave.alpha, SONAR_RIPPLE_MAX_ALPHA);
        }

        // Exactly two staggered waves half a cycle apart.
        for step in 0..50 {
            let phase = step as f32 / 50.0;
            let waves = sonar_ripples(phase);
            assert_eq!(waves.len(), 2);
            let delta = (waves[1].phase - waves[0].phase).rem_euclid(1.0);
            assert!(
                (delta - SONAR_RIPPLE_STAGGER).abs() < 1e-5,
                "phase {phase} stagger {delta}"
            );
            assert!((waves[0].phase - phase).abs() < 1e-5, "phase {phase}");
            assert_ne!(waves[0].radius_fraction, waves[1].radius_fraction);
            assert_ne!(waves[0].alpha, waves[1].alpha);
            for wave in waves {
                assert!(wave.radius_fraction <= bound);
                assert!(wave.alpha >= 0.0 && wave.alpha <= SONAR_RIPPLE_MAX_ALPHA);
            }
        }

        // Headless snapshot: deterministic phases 0.32 and 0.72, outer ripple wider and fainter.
        let snapshot = sonar_headless_ripples();
        assert_eq!(snapshot.map(|ripple| ripple.phase), SONAR_HEADLESS_PHASES);
        assert_eq!(SONAR_HEADLESS_PHASES, [0.32, 0.72]);
        let inner = snapshot[0];
        let outer = snapshot[1];
        assert!(inner.radius_fraction < outer.radius_fraction);
        assert!(inner.alpha > outer.alpha && outer.alpha > 0.0);
        assert!(outer.radius_fraction <= bound);
        for ripple in snapshot {
            assert_eq!(ripple, sonar_ripple_at(ripple.phase));
        }
        for _ in 0..4 {
            assert_eq!(sonar_headless_ripples(), snapshot);
        }

        // Live rings also stay inside the 65% bound at full pulse scale (scale <= 1.0).
        for (radius_fraction, alpha) in SONAR_LIVE_RINGS {
            assert!(radius_fraction > 0.0 && radius_fraction <= bound);
            assert!(alpha > 0.0 && alpha <= 1.0);
        }
        assert!(SONAR_LIVE_RINGS[0].0 < SONAR_LIVE_RINGS[1].0);
        assert!(SONAR_LIVE_RINGS[0].1 > SONAR_LIVE_RINGS[1].1);
    }
}
