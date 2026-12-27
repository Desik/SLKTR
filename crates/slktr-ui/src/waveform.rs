//! Pure waveform drawing primitive for the shared hardware UI kit.
//!
//! A waveform is a fixed grid of track-time [`WaveformColumn`]s painted as flat `rune::Shape`
//! geometry. Scrolling is a continuous sub-pixel translation of that fixed grid (`column_x`),
//! never a re-bucketing of the samples, so scrolling stays smooth without shimmer. Each mode
//! paints the same single-lane or micro-lane hardware well:
//!
//! - [`WaveformMode::Mono`]: one mirrored full-band envelope in `spec.accent`.
//! - [`WaveformMode::Freq3Band`]: Low / Mid / High layers in the same lane using `spec.layers[0..3]`.
//! - [`WaveformMode::StemComposite`]: four stem layers overlaid in the same lane.
//! - [`WaveformMode::StemSplit`]: four stacked micro-lanes with `line` dividers and a flat `M`
//!   badge on each lane.
//!
//! Every layer paints a translucent outer peak silhouette with a brighter RMS core on top.
//! Muted layers either disappear or ghost at [`GHOST_MUTED_ALPHA`], and columns to the left of
//! `playhead_fraction` are dimmed.
//!
//! Both styles are painted as batches of ready-made triangles whose shared interior edges are cut
//! hard by the renderer: the continuous style is one seamless ribbed silhouette through the
//! column centers (no per-column overlap seams and no double-blended translucent hairlines), and
//! the bars style is a batch of spaced flat-topped hardware bars.

use rune::{Color, LineCap, Shape};

/// Opacity of a muted layer when [`WaveformSpec::ghost_muted`] is true: a readable ghost
/// silhouette that still shows the track timing and where the layer would return on unmute.
pub const GHOST_MUTED_ALPHA: f32 = 0.15;

/// Outer peak silhouette opacity for an active, unplayed layer.
const PEAK_ALPHA: f32 = 0.42;
/// Inner RMS core opacity for an active, unplayed layer; higher than the peak so the core reads
/// brighter and higher-contrast against the recessed well.
const RMS_ALPHA: f32 = 0.95;
/// Opacity multiplier applied to the played side of the playhead.
const PLAYED_DIM: f32 = 0.45;
/// Spaced bar width as a fraction of the column pitch in the bars style.
const BAR_WIDTH_FRACTION: f32 = 0.68;
/// Minimum drawn width of one spaced bar.
const MIN_BAR_WIDTH: f32 = 1.0;
/// Height of the 1 px divider rules between stem-split micro-lanes.
const LANE_DIVIDER_H: f32 = 1.0;
/// Number of stem lanes in [`WaveformMode::StemSplit`].
const STEM_LANES: usize = 4;
/// Highest per-layer gain accepted by [`scaled_amplitude`].
const MAX_GAIN: f32 = 2.0;

/// Which waveform layout to paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WaveformMode {
    /// One mirrored full-band waveform reading `peaks[0]` / `rms[0]`.
    #[default]
    Mono,
    /// Three overlaid bands: Low, Mid and High reading indices `1`, `2` and `3`.
    Freq3Band,
    /// Four overlaid stems reading indices `0..4`.
    StemComposite,
    /// Four stacked stem lanes reading indices `0..4`, with `line` dividers and `M` badges.
    StemSplit,
}

/// How columns are shaped inside a lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WaveformStyle {
    /// Tight touching columns painted as one seamless ribbed silhouette: consecutive samples
    /// share hard interior edges, so there are no hairline seams and no overlap double-blending.
    #[default]
    Continuous,
    /// Classic spaced vertical hardware bars centered on each column pitch.
    Bars,
}

/// One fixed track-time grid column.
///
/// - `Mono` reads `peaks[0]` and `rms[0]` (full-band).
/// - `Freq3Band` reads indices `1` (Low), `2` (Mid) and `3` (High) for peak and RMS, falling back
///   to index `0` when every band slot in the column is zero.
/// - `StemComposite` / `StemSplit` read indices `0..4` for the four stem layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WaveformColumn {
    pub peaks: [u8; 4],
    pub rms: [u8; 4],
}

/// Everything one waveform paint needs: fixed columns, viewport mapping, per-layer state and
/// palette tokens. All fields are plain data so the same spec drives app decks and the gallery.
#[derive(Debug, Clone, Copy)]
pub struct WaveformSpec<'a> {
    /// Fixed track-time columns; column `0` sits at `x = -subpixel_offset * col_width`.
    pub columns: &'a [WaveformColumn],
    /// Fractional column offset in `[0.0, 1.0)` (clamped if out of range / non-finite) for
    /// smooth sub-pixel scrolling without integer snapping or re-bucketing shimmer.
    pub subpixel_offset: f32,
    /// Number of visible columns across the viewport width (e.g., `columns.len() - 1` when
    /// `columns` carries 1 extra trailing column for sub-pixel overhang, or `columns.len()`).
    pub visible_columns: usize,
    /// Fractional playhead x-position in `[0.0, 1.0]` (`0.5` for playhead-centered scrolling,
    /// or `None` to skip played/future dimming and the playhead rule).
    pub playhead_fraction: Option<f32>,
    pub mode: WaveformMode,
    pub style: WaveformStyle,
    /// Per-layer linear gain scaling (`0.0..=2.0`, default `[1.0; 4]`).
    pub gains: [f32; 4],
    /// Per-layer mute flags. In `Freq3Band`, indices `0..3` correspond to Low/Mid/High
    /// (matching `columns[i].peaks[1..4]`), or `muted[0..4]` for 4-stem modes.
    pub muted: [bool; 4],
    /// When true, muted layers render as a ~15% opacity ghost silhouette so timing/unmute cues
    /// remain readable; when false, muted layers are hidden.
    pub ghost_muted: bool,
    pub accent: Color,
    pub layers: [Color; 4],
    pub ink: Color,
    pub well: Color,
    pub line: Color,
}

/// Clamps a scrolling offset to the finite half-open range `[0.0, 1.0)`.
///
/// Non-finite values and values at or below zero become `0.0`; values at or above one saturate
/// to the largest `f32` below `1.0`, so a column offset never reaches a whole column step.
pub fn clamp_subpixel_offset(offset: f32) -> f32 {
    if !offset.is_finite() || offset <= 0.0 {
        0.0
    } else if offset >= 1.0 {
        1.0 - f32::EPSILON
    } else {
        offset
    }
}

/// Maps a raw `u8` peak/RMS sample (`0..=255`) through a square-root perceptual curve and a
/// per-layer linear gain, returning a clamped `0.0..=1.0` amplitude.
///
/// `0` always maps to `0.0`; a full-scale `255` at gain `1.0` maps to `1.0`. Non-finite gains and
/// gains at or below zero silence the sample, and gains above `2.0` are capped at `2.0`.
pub fn scaled_amplitude(raw: u8, gain: f32) -> f32 {
    if raw == 0 {
        return 0.0;
    }
    let gain = if gain.is_finite() {
        gain.clamp(0.0, MAX_GAIN)
    } else {
        0.0
    };
    if gain <= 0.0 {
        return 0.0;
    }
    let perceptual = (raw as f32 / 255.0).sqrt();
    (perceptual * gain).clamp(0.0, 1.0)
}

/// Resolves one layer's paint opacity from its base opacity, mute state, ghost switch and
/// whether the column lies on the played side of the playhead.
///
/// - Muted layers are hidden (`0.0`) unless `ghost_muted` is true, in which case they return
///   [`GHOST_MUTED_ALPHA`].
/// - Active layers keep `base_alpha` on the future side and dim to `base_alpha * PLAYED_DIM` on
///   the played side.
/// - Non-finite or non-positive base opacities return `0.0`.
pub fn layer_alpha(base_alpha: f32, muted: bool, ghost_muted: bool, played: bool) -> f32 {
    if !base_alpha.is_finite() || base_alpha <= 0.0 {
        return 0.0;
    }
    if muted {
        return if ghost_muted { GHOST_MUTED_ALPHA } else { 0.0 };
    }
    let base = base_alpha.clamp(0.0, 1.0);
    if played {
        (base * PLAYED_DIM).clamp(0.0, 1.0)
    } else {
        base
    }
}

/// Left x-position of column `index` on a fixed `col_width` pitch translated left by
/// `subpixel_offset` columns. The offset is clamped with [`clamp_subpixel_offset`]; non-finite
/// or non-positive column widths collapse to `0.0`.
pub fn column_x(index: usize, col_width: f32, subpixel_offset: f32) -> f32 {
    if !col_width.is_finite() || col_width <= 0.0 {
        return 0.0;
    }
    (index as f32 - clamp_subpixel_offset(subpixel_offset)) * col_width
}

/// Which slice of a [`WaveformColumn`] one layer reads.
#[derive(Clone, Copy)]
enum LayerSource {
    Mono,
    /// Band `0..3` = Low / Mid / High, read from slots `1..4` with a full-band fallback.
    Band(usize),
    Stem(usize),
}

impl LayerSource {
    fn sample_index(self, column: &WaveformColumn) -> usize {
        match self {
            Self::Mono => 0,
            Self::Stem(index) => index.min(3),
            Self::Band(band) => {
                if bands_are_zero(column) {
                    0
                } else {
                    band.min(2) + 1
                }
            }
        }
    }
}

/// Whether every frequency-band slot (indices `1..4`) in `column` is zero, meaning the column
/// carries only full-band data at index `0` and the three-band mode should fall back to it.
fn bands_are_zero(column: &WaveformColumn) -> bool {
    column.peaks[1..4].iter().all(|&peak| peak == 0) && column.rms[1..4].iter().all(|&rms| rms == 0)
}

/// One resolved layer: its source slice, gain, mute flag and paint colour.
#[derive(Clone, Copy)]
struct Layer {
    source: LayerSource,
    gain: f32,
    muted: bool,
    color: Color,
}

/// Resolves the layers painted for `spec.mode`, in draw order, together with how many are used.
fn layers_for(spec: &WaveformSpec<'_>) -> ([Layer; 4], usize) {
    let empty = Layer {
        source: LayerSource::Mono,
        gain: 1.0,
        muted: false,
        color: spec.accent,
    };
    let mut layers = [empty; 4];
    match spec.mode {
        WaveformMode::Mono => {
            layers[0] = Layer {
                source: LayerSource::Mono,
                gain: spec.gains[0],
                muted: spec.muted[0],
                color: spec.accent,
            };
            (layers, 1)
        }
        WaveformMode::Freq3Band => {
            for (band, slot) in layers.iter_mut().enumerate().take(3) {
                *slot = Layer {
                    source: LayerSource::Band(band),
                    gain: spec.gains[band],
                    muted: spec.muted[band],
                    color: spec.layers[band],
                };
            }
            (layers, 3)
        }
        WaveformMode::StemComposite | WaveformMode::StemSplit => {
            for (stem, slot) in layers.iter_mut().enumerate() {
                *slot = Layer {
                    source: LayerSource::Stem(stem),
                    gain: spec.gains[stem],
                    muted: spec.muted[stem],
                    color: spec.layers[stem],
                };
            }
            (layers, STEM_LANES)
        }
    }
}

/// Scaled peak and RMS amplitudes (`rms <= peak`) for one layer reading `column`.
fn layer_amplitudes(column: &WaveformColumn, layer: Layer) -> (f32, f32) {
    let index = layer.source.sample_index(column);
    let rms = scaled_amplitude(column.rms[index], layer.gain);
    // Real peaks are always at least RMS; guard against inconsistent callers so the bright core
    // can never poke outside the outer silhouette.
    let peak = scaled_amplitude(column.peaks[index], layer.gain).max(rms);
    (peak, rms)
}

/// Shared coordinate and sample context for painting one lane inside a waveform shape.
#[derive(Clone, Copy)]
struct LaneContext<'a> {
    width: f32,
    col_w: f32,
    subpixel: f32,
    style: WaveformStyle,
    bar_w: f32,
    bar_inset: f32,
    end: usize,
    center_y: f32,
    max_half: f32,
    playhead_x: Option<f32>,
    columns: &'a [WaveformColumn],
    ghost_muted: bool,
}

impl LaneContext<'_> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        width: f32,
        col_w: f32,
        subpixel: f32,
        end: usize,
        center_y: f32,
        max_half: f32,
        playhead_x: Option<f32>,
        columns: &[WaveformColumn],
        style: WaveformStyle,
        ghost_muted: bool,
    ) -> LaneContext<'_> {
        let bar_w = (col_w * BAR_WIDTH_FRACTION).max(MIN_BAR_WIDTH);
        LaneContext {
            width,
            col_w,
            subpixel,
            style,
            bar_w,
            bar_inset: (col_w - bar_w) * 0.5,
            end,
            center_y,
            max_half,
            playhead_x,
            columns,
            ghost_muted,
        }
    }

    /// Whether the point at `x` lies on the played side of the playhead.
    fn is_played(&self, x: f32) -> bool {
        self.playhead_x.is_some_and(|playhead| x < playhead)
    }
}

/// Mirrored half-height of one column's peak or RMS sample, or `0.0` when it draws nothing.
fn sample_half(column: &WaveformColumn, layer: Layer, use_rms: bool, max_half: f32) -> f32 {
    if max_half <= 0.0 {
        return 0.0;
    }
    let (peak, rms) = layer_amplitudes(column, layer);
    let amplitude = if use_rms { rms } else { peak };
    if amplitude <= 0.0 {
        return 0.0;
    }
    let half = amplitude * max_half;
    if half.is_finite() && half > 0.0 {
        half
    } else {
        0.0
    }
}

/// Ready-made triangle batch for one waveform lane pass. Emitting all columns of a pass as one
/// `Shape::triangles` op lets the renderer cut shared interior edges hard and antialias only the
/// outer silhouette, without triangulating a polygon at paint time.
struct TriangleBatch {
    points: Vec<[f32; 2]>,
    colors: Vec<Color>,
    center_y: f32,
}

impl TriangleBatch {
    fn new(center_y: f32, capacity: usize) -> Self {
        Self {
            points: Vec::with_capacity(capacity * 6),
            colors: Vec::with_capacity(capacity * 2),
            center_y,
        }
    }

    /// Appends the two triangles of one vertical trapezoid / bar spanning `x0..x1` with mirrored
    /// half-heights `h0` at the left edge and `h1` at the right edge, both in `color`.
    fn push_quad(&mut self, x0: f32, x1: f32, h0: f32, h1: f32, color: Color) {
        if x1 <= x0 || (h0 <= 0.0 && h1 <= 0.0) {
            return;
        }
        let top_left = [x0, self.center_y - h0];
        let top_right = [x1, self.center_y - h1];
        let bottom_right = [x1, self.center_y + h1];
        let bottom_left = [x0, self.center_y + h0];
        self.points.extend_from_slice(&[
            top_left,
            top_right,
            bottom_right,
            top_left,
            bottom_right,
            bottom_left,
        ]);
        self.colors.push(color);
        self.colors.push(color);
    }

    fn paint(self, shape: Shape) -> Shape {
        if self.points.is_empty() {
            shape
        } else {
            shape.triangles(self.points, self.colors)
        }
    }
}

/// Paints one peak or RMS pass of `layer` across the lane.
fn paint_pass(
    mut shape: Shape,
    ctx: &LaneContext<'_>,
    layer: Layer,
    base_alpha: f32,
    use_rms: bool,
) -> Shape {
    let future_alpha = layer_alpha(base_alpha, layer.muted, ctx.ghost_muted, false);
    let played_alpha = layer_alpha(base_alpha, layer.muted, ctx.ghost_muted, true);
    if future_alpha <= 0.0 && played_alpha <= 0.0 {
        return shape;
    }
    let future_color = layer.color.alpha(future_alpha);
    let played_color = layer.color.alpha(played_alpha);
    let splits_playhead = (future_alpha - played_alpha).abs() > 1.0e-6 && ctx.playhead_x.is_some();
    let color_at = |x: f32| {
        if splits_playhead && ctx.is_played(x) {
            played_color
        } else {
            future_color
        }
    };

    let mut batch = TriangleBatch::new(ctx.center_y, ctx.end + 1);
    match ctx.style {
        WaveformStyle::Continuous => {
            // Sample the silhouette at column centers and join consecutive samples with shared
            // trapezoid edges, so the renderer cuts every interior edge hard: one seamless
            // ribbon with no overlap seams and no double-blended translucent hairlines.
            let mut knots: Vec<(f32, f32)> = Vec::with_capacity(ctx.end + 2);
            let mut right_edge: Option<(f32, f32)> = None;
            for (index, column) in ctx.columns.iter().take(ctx.end).enumerate() {
                let x = column_x(index, ctx.col_w, ctx.subpixel);
                if x >= ctx.width || x + ctx.col_w <= 0.0 {
                    continue;
                }
                let center_x = x + ctx.col_w * 0.5;
                let half = sample_half(column, layer, use_rms, ctx.max_half);
                if knots.is_empty() {
                    knots.push((0.0, half));
                }
                if center_x <= 0.0 {
                    // The column center sits just left of the lane: the left edge carries its
                    // sample instead, keeping the ribbon flat into the well's left border.
                    knots[0].1 = half;
                } else if center_x < ctx.width {
                    knots.push((center_x, half));
                } else {
                    // Interpolate the right border between the last knot and this off-lane sample.
                    let (last_x, last_half) = *knots.last().unwrap_or(&(0.0, half));
                    let span = center_x - last_x;
                    let t = if span > 0.0 {
                        ((ctx.width - last_x) / span).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    right_edge = Some((ctx.width, last_half + (half - last_half) * t));
                    break;
                }
            }
            if let Some(edge) = right_edge {
                knots.push(edge);
            } else if let Some(&(last_x, last_half)) = knots.last()
                && last_x < ctx.width
            {
                knots.push((ctx.width, last_half));
            }
            for pair in knots.windows(2) {
                let ((x0, h0), (x1, h1)) = (pair[0], pair[1]);
                batch.push_quad(x0, x1, h0, h1, color_at((x0 + x1) * 0.5));
            }
        }
        WaveformStyle::Bars => {
            for (index, column) in ctx.columns.iter().take(ctx.end).enumerate() {
                let x = column_x(index, ctx.col_w, ctx.subpixel);
                if x >= ctx.width || x + ctx.col_w <= 0.0 {
                    continue;
                }
                let half = sample_half(column, layer, use_rms, ctx.max_half);
                let left = x + ctx.bar_inset;
                let right = left + ctx.bar_w;
                batch.push_quad(left, right, half, half, color_at(x + ctx.col_w * 0.5));
            }
        }
    }
    shape = batch.paint(shape);
    shape
}

/// Paints every layer of one lane: active layers first (all peak silhouettes, then the brighter
/// RMS cores on top), followed by any muted ghost layers so a ghosted band stays readable over
/// the active ones instead of hiding underneath them.
fn paint_lane(mut shape: Shape, ctx: &LaneContext<'_>, layers: &[Layer]) -> Shape {
    for pass_ghost in [false, true] {
        for layer in layers {
            if layer.muted == pass_ghost {
                shape = paint_pass(shape, ctx, *layer, PEAK_ALPHA, false);
            }
        }
        for layer in layers {
            if layer.muted == pass_ghost {
                shape = paint_pass(shape, ctx, *layer, RMS_ALPHA, true);
            }
        }
    }
    shape
}

/// Paints the flat `M` mute badge on the left edge of one stem-split lane.
///
/// Active lanes show a recessed `well` plate with a hairline `line` rim and a layer-colored `M`.
/// Muted lanes invert to a solid layer-colored plate with a knocked-out `well` `M`, so the
/// muted channel stays readable even when the waveform itself is hidden.
fn draw_stem_badge(
    mut shape: Shape,
    lane_top: f32,
    lane_h: f32,
    layer: Layer,
    well: Color,
    line: Color,
) -> Shape {
    if lane_h < 11.0 {
        return shape;
    }
    let size = (lane_h * 0.46).clamp(8.0, 13.0).min(lane_h - 3.0);
    if size < 7.0 {
        return shape;
    }
    let x0 = 4.0;
    let y0 = lane_top + (lane_h - size) * 0.5;
    let radius = 1.0;
    let (plate, glyph) = if layer.muted {
        (layer.color.alpha(0.96), well)
    } else {
        shape = shape.rounded_rect([x0, y0, size, size], radius, line);
        (well, layer.color.alpha(0.88))
    };
    shape = shape.rounded_rect([x0, y0, size, size], radius, plate);
    if !layer.muted {
        shape = shape.rounded_rect([x0 + 1.0, y0 + 1.0, size - 2.0, size - 2.0], radius, plate);
    }

    let stroke = (size * 0.14).max(1.0);
    let pad = (size * 0.24).max(2.0);
    let left_x = x0 + pad + stroke * 0.5;
    let right_x = x0 + size - pad - stroke * 0.5;
    let top_y = y0 + pad;
    let bottom_y = y0 + size - pad;
    let trough_y = top_y + (bottom_y - top_y) * 0.72;
    let mid_x = x0 + size * 0.5;
    shape
        .line(
            [left_x, top_y],
            [left_x, bottom_y],
            stroke,
            LineCap::Butt,
            glyph,
        )
        .line(
            [right_x, top_y],
            [right_x, bottom_y],
            stroke,
            LineCap::Butt,
            glyph,
        )
        .line(
            [left_x, top_y],
            [mid_x, trough_y],
            stroke,
            LineCap::Butt,
            glyph,
        )
        .line(
            [right_x, top_y],
            [mid_x, trough_y],
            stroke,
            LineCap::Butt,
            glyph,
        )
}

/// Paints the crisp `ink` playhead rule at `playhead_x`.
fn draw_playhead(
    shape: Shape,
    width: f32,
    height: f32,
    playhead_x: Option<f32>,
    ink: Color,
) -> Shape {
    let Some(x) = playhead_x else {
        return shape;
    };
    let line_w = 2.0_f32.min(width);
    if line_w <= 0.0 {
        return shape;
    }
    let left = (x - line_w * 0.5).clamp(0.0, (width - line_w).max(0.0));
    shape.rect([left, 0.0, line_w, height], ink.alpha(0.92))
}

/// Paints a complete waveform on top of `shape`, laid out in a `width` by `height` box.
///
/// Invalid sizes (`<= 0.0` or non-finite) and empty column slices return `shape` unchanged.
/// Column `index` is placed at [`column_x`] on the fixed `col_width = width / visible_columns`
/// pitch, with no integer snapping. Columns completely outside `[-col_w, width]` are skipped.
///
/// `Continuous` paints tight touching columns as one seamless ribbed silhouette through the
/// column centers; `Bars` paints centered `max(col_w * 0.68, 1.0)` hardware bars. Every layer
/// paints a translucent peak silhouette with a brighter RMS core on top. `StemSplit` stacks four
/// equal micro-lanes with 1 px `line` dividers and an `M` badge at the left edge of each lane.
/// When `playhead_fraction` is `Some`, columns left of the playhead dim and a crisp `ink`
/// playhead rule is painted last.
pub fn draw_waveform(mut shape: Shape, width: f32, height: f32, spec: &WaveformSpec<'_>) -> Shape {
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || spec.columns.is_empty()
    {
        return shape;
    }
    let visible_columns = spec.visible_columns.max(1);
    let col_w = width / visible_columns as f32;
    if !col_w.is_finite() || col_w <= 0.0 {
        return shape;
    }
    let subpixel = clamp_subpixel_offset(spec.subpixel_offset);
    let playhead_x = spec
        .playhead_fraction
        .filter(|fraction| fraction.is_finite())
        .map(|fraction| fraction.clamp(0.0, 1.0) * width);
    // With `subpixel < 1.0`, column `visible_columns` is the only extra column that can still
    // peek in from the right edge; columns past it are always outside `[0, width]`.
    let end = spec.columns.len().min(visible_columns.saturating_add(1));
    if end == 0 {
        return shape;
    }

    let (layers, layer_count) = layers_for(spec);
    let layers = &layers[..layer_count];

    if spec.mode == WaveformMode::StemSplit {
        let divider = if height >= 12.0 { LANE_DIVIDER_H } else { 0.0 };
        let lane_h = ((height - divider * (STEM_LANES as f32 - 1.0)) / STEM_LANES as f32).max(0.0);
        if lane_h > 0.0 {
            for (lane, layer) in layers.iter().enumerate() {
                let lane_top = lane as f32 * (lane_h + divider);
                let center_y = lane_top + lane_h * 0.5;
                let pad = (lane_h * 0.10).clamp(0.0, 2.0).min(lane_h * 0.25);
                let max_half = (lane_h * 0.5 - pad).max(0.0);
                if lane_h >= 4.0 {
                    shape = shape.rect([0.0, center_y - 0.5, width, 1.0], spec.line);
                }
                let ctx = LaneContext::new(
                    width,
                    col_w,
                    subpixel,
                    end,
                    center_y,
                    max_half,
                    playhead_x,
                    spec.columns,
                    spec.style,
                    spec.ghost_muted,
                );
                shape = paint_lane(shape, &ctx, std::slice::from_ref(layer));
            }
            for boundary in 1..STEM_LANES {
                if divider > 0.0 {
                    let y = boundary as f32 * lane_h + (boundary as f32 - 1.0) * divider;
                    shape = shape.rect([0.0, y, width, divider], spec.line);
                }
            }
            if width >= 18.0 {
                for (lane, layer) in layers.iter().enumerate() {
                    let lane_top = lane as f32 * (lane_h + divider);
                    shape = draw_stem_badge(shape, lane_top, lane_h, *layer, spec.well, spec.line);
                }
            }
        }
        return draw_playhead(shape, width, height, playhead_x, spec.ink);
    }

    let center_y = height * 0.5;
    let pad = (height * 0.06).clamp(0.0, 3.0);
    let max_half = (height * 0.5 - pad).max(0.0);
    if height >= 6.0 {
        shape = shape.rect([0.0, center_y - 0.5, width, 1.0], spec.line);
    }
    let ctx = LaneContext::new(
        width,
        col_w,
        subpixel,
        end,
        center_y,
        max_half,
        playhead_x,
        spec.columns,
        spec.style,
        spec.ghost_muted,
    );
    shape = paint_lane(shape, &ctx, layers);
    draw_playhead(shape, width, height, playhead_x, spec.ink)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeId, palette};

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.0e-4
    }

    fn sample_columns() -> Vec<WaveformColumn> {
        (0..24)
            .map(|index| {
                let phase = index as f32 * 0.55;
                let full = 170.0 + 70.0 * (phase * 0.5).sin();
                let low = 150.0 + 92.0 * (phase * 0.75 + 0.8).sin().abs();
                let mid = 96.0 + 88.0 * (phase * 0.4 + 2.0).sin().abs();
                let high = if index % 3 == 0 {
                    140.0 + 90.0 * (phase * 2.0).cos().abs()
                } else {
                    26.0 + 24.0 * (phase * 1.5).cos().abs()
                };
                let floor = |value: f32| value.clamp(0.0, 255.0) as u8;
                let peaks = [floor(full), floor(low), floor(mid), floor(high)];
                let rms = peaks.map(|peak| floor(peak as f32 * 0.62));
                WaveformColumn { peaks, rms }
            })
            .collect()
    }

    fn spec<'a>(
        columns: &'a [WaveformColumn],
        mode: WaveformMode,
        style: WaveformStyle,
    ) -> WaveformSpec<'a> {
        let p = palette(ThemeId::Matte);
        WaveformSpec {
            columns,
            subpixel_offset: 0.35,
            visible_columns: 16,
            playhead_fraction: Some(0.5),
            mode,
            style,
            gains: [1.0; 4],
            muted: [false; 4],
            ghost_muted: true,
            accent: p.green,
            layers: p.layers,
            ink: p.ink,
            well: p.well,
            line: p.line,
        }
    }

    #[test]
    fn clamp_subpixel_offset_keeps_offsets_finite_and_below_one() {
        assert_eq!(clamp_subpixel_offset(f32::NAN), 0.0);
        assert_eq!(clamp_subpixel_offset(f32::INFINITY), 0.0);
        assert_eq!(clamp_subpixel_offset(f32::NEG_INFINITY), 0.0);
        assert_eq!(clamp_subpixel_offset(-0.5), 0.0);
        assert_eq!(clamp_subpixel_offset(0.0), 0.0);
        assert_eq!(clamp_subpixel_offset(0.25), 0.25);
        assert_eq!(clamp_subpixel_offset(0.999), 0.999);
        for overflow in [1.0, 1.25, 100.0, f32::MAX] {
            let clamped = clamp_subpixel_offset(overflow);
            assert!(clamped.is_finite(), "clamped {overflow} must stay finite");
            assert!(
                (0.0..1.0).contains(&clamped),
                "clamped {overflow} out of [0, 1)"
            );
            assert!(close(clamped, 1.0 - f32::EPSILON));
        }
    }

    #[test]
    fn column_x_translates_the_fixed_grid_without_snapping() {
        let col_w = 4.0;
        for subpixel in [0.0, 0.2, 0.5, 0.75, 0.999] {
            let mut previous = column_x(0, col_w, subpixel);
            for index in 1..32 {
                let x = column_x(index, col_w, subpixel);
                assert!(x > previous, "column_x must increase with index");
                assert!(close(x - previous, col_w), "column pitch must stay fixed");
                previous = x;
            }
        }
        for index in 0..16 {
            let base = column_x(index, 6.0, 0.0);
            let shifted = column_x(index, 6.0, 0.25);
            assert!(
                close(shifted, base - 0.25 * 6.0),
                "sub-pixel shift must be exact"
            );
            assert!(close(
                column_x(index, 6.0, 1.0),
                column_x(index, 6.0, 1.0 - f32::EPSILON)
            ));
        }
        assert!(close(column_x(0, 5.0, 0.5), -2.5));
        assert_eq!(column_x(3, 0.0, 0.5), 0.0);
        assert_eq!(column_x(3, -2.0, 0.5), 0.0);
        assert_eq!(column_x(3, f32::NAN, 0.5), 0.0);
    }

    #[test]
    fn scaled_amplitude_applies_perceptual_curve_gain_and_clamping() {
        assert_eq!(scaled_amplitude(0, 1.0), 0.0);
        assert_eq!(scaled_amplitude(0, 2.0), 0.0);
        assert!(close(scaled_amplitude(255, 1.0), 1.0));
        // Perceptual curve lifts quiet samples above the raw linear fraction.
        let mid = scaled_amplitude(64, 1.0);
        assert!(mid > 64.0 / 255.0);
        assert!(close(mid, (64.0_f32 / 255.0).sqrt()));

        let mut previous = 0.0;
        for raw in 0..=255u8 {
            let value = scaled_amplitude(raw, 1.0);
            assert!((0.0..=1.0).contains(&value));
            assert!(
                value >= previous,
                "amplitude must rise monotonically with raw"
            );
            previous = value;
        }

        let base = scaled_amplitude(80, 1.0);
        assert!(close(scaled_amplitude(80, 0.5), base * 0.5));
        assert!(close(scaled_amplitude(80, 2.0), (base * 2.0).min(1.0)));
        assert_eq!(scaled_amplitude(255, 2.0), 1.0);
        assert_eq!(scaled_amplitude(255, 0.0), 0.0);
        assert_eq!(scaled_amplitude(255, -1.0), 0.0);
        assert_eq!(scaled_amplitude(255, f32::NAN), 0.0);
        assert_eq!(scaled_amplitude(255, f32::INFINITY), 0.0);
        // Gain above the documented 2.0 ceiling is capped rather than pushing mid samples up.
        assert!(close(scaled_amplitude(64, 4.0), scaled_amplitude(64, 2.0)));
    }

    #[test]
    fn layer_alpha_combines_mute_ghost_and_played_dimming() {
        let base = 0.8;
        assert!(close(layer_alpha(base, false, false, false), base));
        let played = layer_alpha(base, false, false, true);
        assert!(played > 0.0 && played < base);
        assert!(close(played, base * PLAYED_DIM));
        assert_eq!(
            layer_alpha(base, false, true, false),
            layer_alpha(base, false, false, false)
        );

        assert_eq!(layer_alpha(base, true, false, false), 0.0);
        assert_eq!(layer_alpha(base, true, false, true), 0.0);
        assert!(close(
            layer_alpha(base, true, true, false),
            GHOST_MUTED_ALPHA
        ));
        assert!(close(
            layer_alpha(base, true, true, true),
            GHOST_MUTED_ALPHA
        ));
        assert!(close(GHOST_MUTED_ALPHA, 0.15));

        assert_eq!(layer_alpha(f32::NAN, false, false, false), 0.0);
        assert_eq!(layer_alpha(-0.2, false, false, false), 0.0);
        assert_eq!(layer_alpha(0.0, true, true, false), 0.0);
        assert_eq!(layer_alpha(1.5, false, false, false), 1.0);
        assert_eq!(layer_alpha(1.5, false, false, true), PLAYED_DIM);
    }

    #[test]
    fn freq3_band_reads_band_slots_and_falls_back_to_full_band() {
        let banded = WaveformColumn {
            peaks: [250, 200, 150, 100],
            rms: [200, 160, 110, 60],
        };
        assert!(!bands_are_zero(&banded));
        for (band, expected) in [(0, 1), (1, 2), (2, 3)] {
            assert_eq!(LayerSource::Band(band).sample_index(&banded), expected);
        }
        // A column with only the full-band slot populated falls back to index 0 for every band.
        let mono_only = WaveformColumn {
            peaks: [220, 0, 0, 0],
            rms: [140, 0, 0, 0],
        };
        assert!(bands_are_zero(&mono_only));
        for band in 0..3 {
            assert_eq!(LayerSource::Band(band).sample_index(&mono_only), 0);
        }
        // RMS-only band data still counts as banded data.
        let rms_banded = WaveformColumn {
            peaks: [220, 0, 0, 0],
            rms: [140, 0, 0, 10],
        };
        assert!(!bands_are_zero(&rms_banded));
        assert_eq!(LayerSource::Band(2).sample_index(&rms_banded), 3);
    }

    #[test]
    fn draw_waveform_guards_invalid_dimensions_and_empty_columns() {
        let columns = sample_columns();
        let base = spec(&columns, WaveformMode::Mono, WaveformStyle::Continuous);
        for mode in [
            WaveformMode::Mono,
            WaveformMode::Freq3Band,
            WaveformMode::StemComposite,
            WaveformMode::StemSplit,
        ] {
            for style in [WaveformStyle::Continuous, WaveformStyle::Bars] {
                let mut guarded = base;
                guarded.mode = mode;
                guarded.style = style;
                for (width, height) in [
                    (0.0, 100.0),
                    (200.0, 0.0),
                    (-10.0, 100.0),
                    (200.0, -5.0),
                    (f32::NAN, 100.0),
                    (200.0, f32::INFINITY),
                    (f32::INFINITY, 100.0),
                    (200.0, f32::NEG_INFINITY),
                ] {
                    let shape = draw_waveform(Shape::new(), width, height, &guarded);
                    assert!(shape.is_empty(), "{mode:?}/{style:?} at {width}x{height}");
                }
                let mut no_columns = guarded;
                no_columns.columns = &[];
                let shape = draw_waveform(Shape::new(), 200.0, 100.0, &no_columns);
                assert!(shape.is_empty(), "{mode:?}/{style:?} with no columns");
            }
        }
    }

    #[test]
    fn draw_waveform_paints_every_mode_and_style() {
        let columns = sample_columns();
        for mode in [
            WaveformMode::Mono,
            WaveformMode::Freq3Band,
            WaveformMode::StemComposite,
            WaveformMode::StemSplit,
        ] {
            for style in [WaveformStyle::Continuous, WaveformStyle::Bars] {
                let wave = spec(&columns, mode, style);
                let shape = draw_waveform(Shape::new(), 320.0, 120.0, &wave);
                assert!(!shape.is_empty(), "{mode:?}/{style:?} must paint");
            }
        }
    }

    #[test]
    fn draw_waveform_handles_mutes_ghosts_and_playhead_states() {
        let columns = sample_columns();
        for mode in [
            WaveformMode::Mono,
            WaveformMode::Freq3Band,
            WaveformMode::StemComposite,
            WaveformMode::StemSplit,
        ] {
            let mut wave = spec(&columns, mode, WaveformStyle::Continuous);
            wave.playhead_fraction = None;
            let plain = draw_waveform(Shape::new(), 300.0, 96.0, &wave);

            // Every layer muted: hidden when ghosting is off, present as a ghost when on.
            wave.muted = [true; 4];
            wave.ghost_muted = false;
            let hidden = draw_waveform(Shape::new(), 300.0, 96.0, &wave);
            wave.ghost_muted = true;
            let ghosted = draw_waveform(Shape::new(), 300.0, 96.0, &wave);
            assert_ne!(
                hidden, ghosted,
                "{mode:?}: ghost toggle must change the paint"
            );
            assert_ne!(
                plain, ghosted,
                "{mode:?}: muted ghost must differ from unmuted"
            );
            assert_ne!(
                plain, hidden,
                "{mode:?}: hidden mutes must differ from unmuted"
            );

            // Partial mutes, gains and extreme sub-pixel offsets stay safe.
            wave.muted = [true, false, true, false];
            wave.gains = [0.0, 1.5, 2.0, 0.25];
            for offset in [-2.0, f32::NAN, 0.0, 0.5, 1.0, 9.0] {
                wave.subpixel_offset = offset;
                let _ = draw_waveform(Shape::new(), 300.0, 96.0, &wave);
            }

            // Playhead states: None, finite fraction, and non-finite fallbacks never panic.
            wave.subpixel_offset = 0.25;
            for playhead in [
                None,
                Some(0.0),
                Some(0.5),
                Some(1.0),
                Some(-1.0),
                Some(2.0),
                Some(f32::NAN),
            ] {
                wave.playhead_fraction = playhead;
                let _ = draw_waveform(Shape::new(), 300.0, 96.0, &wave);
            }
        }
    }

    #[test]
    fn draw_waveform_rejects_out_of_range_column_budget_and_tiny_lanes() {
        let columns = sample_columns();
        for mode in [
            WaveformMode::Mono,
            WaveformMode::Freq3Band,
            WaveformMode::StemComposite,
            WaveformMode::StemSplit,
        ] {
            let mut wave = spec(&columns, mode, WaveformStyle::Bars);
            wave.visible_columns = 0;
            let shape = draw_waveform(Shape::new(), 200.0, 60.0, &wave);
            assert!(
                !shape.is_empty(),
                "{mode:?}: zero visible columns falls back to one"
            );

            wave.visible_columns = 1_000_000;
            wave.playhead_fraction = None;
            let _ = draw_waveform(Shape::new(), 200.0, 60.0, &wave);

            for (width, height) in [(1.0, 1.0), (24.0, 4.0), (10.0, 9.0), (64.0, 11.0)] {
                let shape = draw_waveform(Shape::new(), width, height, &wave);
                let _ = shape;
            }
        }
    }

    #[test]
    fn subpixel_offset_and_playhead_change_the_painted_shape() {
        let columns = sample_columns();
        for mode in [
            WaveformMode::Mono,
            WaveformMode::Freq3Band,
            WaveformMode::StemComposite,
            WaveformMode::StemSplit,
        ] {
            for style in [WaveformStyle::Continuous, WaveformStyle::Bars] {
                let mut rest = spec(&columns, mode, style);
                rest.subpixel_offset = 0.0;
                rest.playhead_fraction = None;
                let rest_shape = draw_waveform(Shape::new(), 256.0, 80.0, &rest);

                let mut shifted = rest;
                shifted.subpixel_offset = 0.5;
                let shifted_shape = draw_waveform(Shape::new(), 256.0, 80.0, &shifted);
                assert_ne!(
                    rest_shape, shifted_shape,
                    "{mode:?}/{style:?}: sub-pixel scroll must move geometry"
                );

                let mut with_playhead = rest;
                with_playhead.playhead_fraction = Some(0.5);
                let playhead_shape = draw_waveform(Shape::new(), 256.0, 80.0, &with_playhead);
                assert_ne!(
                    rest_shape, playhead_shape,
                    "{mode:?}/{style:?}: playhead must change paint"
                );
            }
        }
    }
}
