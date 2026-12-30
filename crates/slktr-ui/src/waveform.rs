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
//! - [`WaveformMode::StemSplit`]: four stacked micro-lanes with `line` dividers and side-by-side
//!   `[M]` / `[S]` badges plus a ghost-opacity readout on dimmed lanes.
//!
//! Every layer paints a crisp outer peak silhouette with a brighter RMS core on top. In the
//! multi-layer single-lane modes the outer peak silhouette takes the dominant layer's colour on
//! each column so overlapping peaks never turn muddy grey, while the RMS cores paint in layer
//! order with full contrast. Muted and solo-dimmed layers either disappear or ghost at
//! [`WaveformSpec::ghost_alpha`] (clamped by [`clamp_ghost_alpha`]), and columns to the left of
//! `playhead_fraction` are dimmed.
//!
//! Both styles are painted as batches of ready-made triangles whose shared interior edges are cut
//! hard by the renderer: the continuous style is one seamless ribbed silhouette through the
//! column centers (no per-column overlap seams and no double-blended translucent hairlines), and
//! the bars style is a batch of spaced flat-topped hardware bars.

use crate::theme::{AMBER, RED};
use rune::{Color, LineCap, Shape};

/// Default opacity of a muted layer when [`WaveformSpec::ghost_muted`] is true: a readable ghost
/// silhouette that still shows the track timing and where the layer would return on unmute.
pub const GHOST_MUTED_ALPHA: f32 = 0.25;
/// Highest accepted ghost opacity for [`WaveformSpec::ghost_alpha`].
pub const GHOST_ALPHA_MAX: f32 = 0.60;

/// Outer peak silhouette opacity for an active, unplayed layer. Only one layer's colour is
/// painted per column on the outer silhouette, so peaks stay clean and saturated without blending.
const PEAK_ALPHA: f32 = 0.62;
/// Inner RMS core opacity for an active, unplayed layer: fully opaque so each core reads at full
/// contrast against the recessed well.
const RMS_ALPHA: f32 = 1.0;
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
/// Horizontal padding before the `[M]` / `[S]` badges and before the right-aligned readout.
const STEM_BADGE_PADDING: f32 = 6.0;
/// Gap between the `[M]` and `[S]` badges on one lane.
const STEM_BADGE_GAP: f32 = 2.0;
/// Default boundary inset `[left, top, right, bottom]` in points so painted peaks, bars, dividers
/// and playheads stay strictly inside a 1 px well border.
pub const WAVEFORM_BOUNDARY_INSET: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// Linear-sRGB colour helper for the skin-independent waveform presets.
const fn lin(r: f32, g: f32, b: f32) -> Color {
    Color { r, g, b, a: 1.0 }
}

/// Skin-independent colour presets for [`WaveformMode::Freq3Band`], [`WaveformMode::StemComposite`]
/// and [`WaveformMode::StemSplit`].
///
/// Each preset returns `[Low / Drums, Mid / Bass, High / Vocals, Aux / Other]` in linear sRGB.
/// Every colour keeps at least 4.5:1 contrast against all four faceplate wells (`Matte`,
/// `Reggae`, `Preamp` and `Roots`), independent of the active skin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WaveformColorPreset {
    /// Classic DJ red, amber-gold and cyan-blue with a violet auxiliary layer.
    #[default]
    RgbClassic,
    /// Deep blue low, warm amber-orange mid and crisp ice-white high with a violet aux.
    Rekordbox3Band,
    /// Roots crimson low, gold amber mid and bright roots green high with a warm cream aux.
    DubSoundSystem,
    /// Indigo-cobalt low, teal-cyan mid and ice-sky high with a lavender aux.
    CoolSpectrum,
    /// Magenta-crimson low, hot coral-orange mid and electric gold-cream high with a cyan aux.
    InfraredPop,
}

impl WaveformColorPreset {
    /// Every preset in menu order.
    pub const ALL: [Self; 5] = [
        Self::RgbClassic,
        Self::Rekordbox3Band,
        Self::DubSoundSystem,
        Self::CoolSpectrum,
        Self::InfraredPop,
    ];

    /// Human-readable preset name.
    pub fn name(self) -> &'static str {
        match self {
            Self::RgbClassic => "RGB Classic",
            Self::Rekordbox3Band => "Rekordbox 3-Band",
            Self::DubSoundSystem => "Dub Sound System",
            Self::CoolSpectrum => "Cool Spectrum",
            Self::InfraredPop => "Infrared Pop",
        }
    }

    /// Layer colours `[Low / Drums, Mid / Bass, High / Vocals, Aux / Other]` in linear sRGB,
    /// each tuned for at least 4.5:1 contrast against every faceplate well.
    pub fn colors(self) -> [Color; 4] {
        match self {
            Self::RgbClassic => [
                // `#FF5548` — classic DJ red.
                lin(1.000_000, 0.090_842, 0.064_803),
                // `#FFB43C` — amber gold.
                lin(1.000_000, 0.456_411, 0.045_186),
                // `#45D6FF` — cyan blue.
                lin(0.059_511, 0.672_443, 1.000_000),
                // `#A593FF` — violet aux.
                lin(0.376_262, 0.291_771, 1.000_000),
            ],
            Self::Rekordbox3Band => [
                // `#447BFF` — deep blue low.
                lin(0.057_805, 0.198_069, 1.000_000),
                // `#FF9A3D` — warm amber orange mid.
                lin(1.000_000, 0.323_143, 0.046_665),
                // `#E6F4FF` — crisp ice-white high.
                lin(0.791_298, 0.904_661, 1.000_000),
                // `#9B8CFF` — violet aux.
                lin(0.327_778, 0.262_251, 1.000_000),
            ],
            Self::DubSoundSystem => [
                // `#F0423F` — roots crimson low.
                lin(0.871_367, 0.054_480, 0.049_707),
                // `#FFC13A` — gold amber mid.
                lin(1.000_000, 0.533_276, 0.042_311),
                // `#5FE86A` — bright roots green high.
                lin(0.114_435, 0.806_952, 0.144_128),
                // `#F2E3BE` — warm cream aux.
                lin(0.887_923, 0.768_151, 0.514_918),
            ],
            Self::CoolSpectrum => [
                // `#5A78FF` — indigo cobalt low.
                lin(0.102_242, 0.187_821, 1.000_000),
                // `#38D9D0` — teal cyan mid.
                lin(0.039_546, 0.693_872, 0.630_757),
                // `#D7F0FF` — ice-sky white high.
                lin(0.679_542, 0.871_367, 1.000_000),
                // `#C4A6FF` — lavender aux.
                lin(0.552_011, 0.381_326, 1.000_000),
            ],
            Self::InfraredPop => [
                // `#FF4F8A` — magenta crimson low.
                lin(1.000_000, 0.078_187, 0.254_152),
                // `#FF6E42` — hot coral orange mid.
                lin(1.000_000, 0.155_926, 0.054_480),
                // `#FFE66B` — electric gold-cream high.
                lin(1.000_000, 0.791_298, 0.147_027),
                // `#48D8FF` — cyan aux.
                lin(0.064_803, 0.686_685, 1.000_000),
            ],
        }
    }
}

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
    /// Per-lane solo flags used by [`WaveformMode::StemSplit`]. When any lane is soloed, every
    /// non-soloed lane is dimmed as if muted (ghosted when `ghost_muted` is true).
    pub soloed: [bool; 4],
    /// When true, muted (and solo-dimmed) layers render as a ghost silhouette at
    /// [`Self::ghost_alpha`] opacity so timing/unmute cues remain readable; when false they are
    /// hidden.
    pub ghost_muted: bool,
    /// Ghost opacity in `0.0..=0.60` (clamped by [`clamp_ghost_alpha`]); defaults to
    /// [`GHOST_MUTED_ALPHA`] (`0.25`).
    pub ghost_alpha: f32,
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

/// Clamps a requested ghost opacity to `0.0..=0.60`. Non-finite values fall back to
/// [`GHOST_MUTED_ALPHA`].
pub fn clamp_ghost_alpha(alpha: f32) -> f32 {
    if alpha.is_finite() {
        alpha.clamp(0.0, GHOST_ALPHA_MAX)
    } else {
        GHOST_MUTED_ALPHA
    }
}

/// Resolves one layer's paint opacity from its base opacity, mute state, ghost switch and
/// whether the column lies on the played side of the playhead.
///
/// - Muted layers are hidden (`0.0`) unless `ghost_muted` is true, in which case they return
///   `ghost_alpha` clamped by [`clamp_ghost_alpha`] (default [`GHOST_MUTED_ALPHA`]).
/// - Active layers keep `base_alpha` on the future side and dim to `base_alpha * PLAYED_DIM` on
///   the played side.
/// - Non-finite or non-positive base opacities return `0.0`.
pub fn layer_alpha(
    base_alpha: f32,
    muted: bool,
    ghost_muted: bool,
    played: bool,
    ghost_alpha: f32,
) -> f32 {
    if !base_alpha.is_finite() || base_alpha <= 0.0 {
        return 0.0;
    }
    if muted {
        return if ghost_muted {
            clamp_ghost_alpha(ghost_alpha)
        } else {
            0.0
        };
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

/// One resolved layer: its source slice, gain, mute/solo state and paint colour.
#[derive(Clone, Copy)]
struct Layer {
    source: LayerSource,
    gain: f32,
    /// Hard mute flag (shows the red `[M]` badge and mutes or ghosts the layer).
    muted: bool,
    /// Solo flag (shows the amber `[S]` badge).
    soloed: bool,
    /// True when the layer is muted or excluded by another lane's solo in `StemSplit`.
    dimmed: bool,
    color: Color,
}

/// Resolves the layers painted for `spec.mode`, in draw order, together with how many are used.
fn layers_for(spec: &WaveformSpec<'_>) -> ([Layer; 4], usize) {
    let empty = Layer {
        source: LayerSource::Mono,
        gain: 1.0,
        muted: false,
        soloed: false,
        dimmed: false,
        color: spec.accent,
    };
    let mut layers = [empty; 4];
    let solo_active = spec.mode == WaveformMode::StemSplit && spec.soloed.iter().any(|&solo| solo);
    let build = |source: LayerSource, index: usize, color: Color| Layer {
        source,
        gain: spec.gains[index],
        muted: spec.muted[index],
        soloed: spec.soloed[index],
        dimmed: spec.muted[index] || (solo_active && !spec.soloed[index]),
        color,
    };
    match spec.mode {
        WaveformMode::Mono => {
            layers[0] = build(LayerSource::Mono, 0, spec.accent);
            (layers, 1)
        }
        WaveformMode::Freq3Band => {
            for (band, slot) in layers.iter_mut().enumerate().take(3) {
                *slot = build(LayerSource::Band(band), band, spec.layers[band]);
            }
            (layers, 3)
        }
        WaveformMode::StemComposite | WaveformMode::StemSplit => {
            for (stem, slot) in layers.iter_mut().enumerate() {
                *slot = build(LayerSource::Stem(stem), stem, spec.layers[stem]);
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
    left: f32,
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
    ghost_alpha: f32,
}

impl LaneContext<'_> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        left: f32,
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
        ghost_alpha: f32,
    ) -> LaneContext<'_> {
        let bar_w = (col_w * BAR_WIDTH_FRACTION).max(MIN_BAR_WIDTH);
        LaneContext {
            left,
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
            ghost_alpha,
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
    let future_alpha = layer_alpha(
        base_alpha,
        layer.dimmed,
        ctx.ghost_muted,
        false,
        ctx.ghost_alpha,
    );
    let played_alpha = layer_alpha(
        base_alpha,
        layer.dimmed,
        ctx.ghost_muted,
        true,
        ctx.ghost_alpha,
    );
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
    let right_limit = ctx.left + ctx.width;
    match ctx.style {
        WaveformStyle::Continuous => {
            // Sample the silhouette at column centers and join consecutive samples with shared
            // trapezoid edges, so the renderer cuts every interior edge hard: one seamless
            // ribbon with no overlap seams and no double-blended translucent hairlines.
            let mut knots: Vec<(f32, f32)> = Vec::with_capacity(ctx.end + 2);
            let mut right_edge: Option<(f32, f32)> = None;
            for (index, column) in ctx.columns.iter().take(ctx.end).enumerate() {
                let x = ctx.left + column_x(index, ctx.col_w, ctx.subpixel);
                if x >= right_limit || x + ctx.col_w <= ctx.left {
                    continue;
                }
                let center_x = x + ctx.col_w * 0.5;
                let half = sample_half(column, layer, use_rms, ctx.max_half);
                if knots.is_empty() {
                    knots.push((ctx.left, half));
                }
                if center_x <= ctx.left {
                    // The column center sits just left of the lane: the left edge carries its
                    // sample instead, keeping the ribbon flat into the well's left border.
                    knots[0].1 = half;
                } else if center_x < right_limit {
                    knots.push((center_x, half));
                } else {
                    // Interpolate the right border between the last knot and this off-lane sample.
                    let (last_x, last_half) = *knots.last().unwrap_or(&(ctx.left, half));
                    let span = center_x - last_x;
                    let t = if span > 0.0 {
                        ((right_limit - last_x) / span).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    right_edge = Some((right_limit, last_half + (half - last_half) * t));
                    break;
                }
            }
            if let Some(edge) = right_edge {
                knots.push(edge);
            } else if let Some(&(last_x, last_half)) = knots.last()
                && last_x < right_limit
            {
                knots.push((right_limit, last_half));
            }
            for pair in knots.windows(2) {
                let ((x0, h0), (x1, h1)) = (pair[0], pair[1]);
                batch.push_quad(x0, x1, h0, h1, color_at((x0 + x1) * 0.5));
            }
        }
        WaveformStyle::Bars => {
            for (index, column) in ctx.columns.iter().take(ctx.end).enumerate() {
                let x = ctx.left + column_x(index, ctx.col_w, ctx.subpixel);
                if x >= right_limit || x + ctx.col_w <= ctx.left {
                    continue;
                }
                let half = sample_half(column, layer, use_rms, ctx.max_half);
                let left = (x + ctx.bar_inset).clamp(ctx.left, right_limit);
                let right = (x + ctx.bar_inset + ctx.bar_w).clamp(ctx.left, right_limit);
                batch.push_quad(left, right, half, half, color_at(x + ctx.col_w * 0.5));
            }
        }
    }
    shape = batch.paint(shape);
    shape
}

/// Resolves a layer's paint colour at `x`, applying that layer's mute/ghost/played opacity.
fn layer_color_at(ctx: &LaneContext<'_>, layer: Layer, base_alpha: f32, x: f32) -> Color {
    let alpha = layer_alpha(
        base_alpha,
        layer.dimmed,
        ctx.ghost_muted,
        ctx.is_played(x),
        ctx.ghost_alpha,
    );
    layer.color.alpha(alpha)
}

/// Paints one non-overlapping peak silhouette for a multi-layer lane.
///
/// On each column the tallest selected layer (active layers when `ghost` is false, muted or
/// solo-dimmed layers when `ghost` is true) supplies both the union peak height and its colour.
/// Because every column paints a single colour, overlapping peaks never blend into muddy grey.
/// Where adjacent columns switch dominant layer in the continuous style the trapezoid is split at
/// the column boundary so the colour change stays crisp without any jagged seam.
fn paint_composite_pass(
    shape: Shape,
    ctx: &LaneContext<'_>,
    layers: &[Layer],
    ghost: bool,
    base_alpha: f32,
) -> Shape {
    if ghost && (!ctx.ghost_muted || clamp_ghost_alpha(ctx.ghost_alpha) <= 0.0) {
        return shape;
    }
    if !layers.iter().any(|layer| layer.dimmed == ghost) {
        return shape;
    }
    let sample = |column: &WaveformColumn| -> (f32, usize) {
        let mut best_half = 0.0_f32;
        let mut best_index = layers
            .iter()
            .position(|layer| layer.dimmed == ghost)
            .unwrap_or(0);
        for (index, layer) in layers.iter().enumerate() {
            if layer.dimmed != ghost {
                continue;
            }
            let half = sample_half(column, *layer, false, ctx.max_half);
            if half > best_half {
                best_half = half;
                best_index = index;
            }
        }
        (best_half, best_index)
    };

    let mut batch = TriangleBatch::new(ctx.center_y, (ctx.end + 1) * 2);
    let right_limit = ctx.left + ctx.width;
    match ctx.style {
        WaveformStyle::Continuous => {
            let mut knots: Vec<(f32, f32, usize)> = Vec::with_capacity(ctx.end + 2);
            let mut right_edge: Option<(f32, f32, usize)> = None;
            for (index, column) in ctx.columns.iter().take(ctx.end).enumerate() {
                let x = ctx.left + column_x(index, ctx.col_w, ctx.subpixel);
                if x >= right_limit || x + ctx.col_w <= ctx.left {
                    continue;
                }
                let center_x = x + ctx.col_w * 0.5;
                let (half, layer_index) = sample(column);
                if knots.is_empty() {
                    knots.push((ctx.left, half, layer_index));
                }
                if center_x <= ctx.left {
                    knots[0] = (ctx.left, half, layer_index);
                } else if center_x < right_limit {
                    knots.push((center_x, half, layer_index));
                } else {
                    let (last_x, last_half, _) =
                        *knots.last().unwrap_or(&(ctx.left, half, layer_index));
                    let span = center_x - last_x;
                    let t = if span > 0.0 {
                        ((right_limit - last_x) / span).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    right_edge =
                        Some((right_limit, last_half + (half - last_half) * t, layer_index));
                    break;
                }
            }
            if let Some(edge) = right_edge {
                knots.push(edge);
            } else if let Some(&(last_x, last_half, last_index)) = knots.last()
                && last_x < right_limit
            {
                knots.push((right_limit, last_half, last_index));
            }
            for pair in knots.windows(2) {
                let (x0, h0, index0) = pair[0];
                let (x1, h1, index1) = pair[1];
                if x1 <= x0 {
                    continue;
                }
                if index0 == index1 {
                    let mid_x = (x0 + x1) * 0.5;
                    let color = layer_color_at(ctx, layers[index0], base_alpha, mid_x);
                    batch.push_quad(x0, x1, h0, h1, color);
                } else {
                    let split_x = (x0 + x1) * 0.5;
                    let split_h = (h0 + h1) * 0.5;
                    let left_color =
                        layer_color_at(ctx, layers[index0], base_alpha, (x0 + split_x) * 0.5);
                    let right_color =
                        layer_color_at(ctx, layers[index1], base_alpha, (split_x + x1) * 0.5);
                    batch.push_quad(x0, split_x, h0, split_h, left_color);
                    batch.push_quad(split_x, x1, split_h, h1, right_color);
                }
            }
        }
        WaveformStyle::Bars => {
            for (index, column) in ctx.columns.iter().take(ctx.end).enumerate() {
                let x = ctx.left + column_x(index, ctx.col_w, ctx.subpixel);
                if x >= right_limit || x + ctx.col_w <= ctx.left {
                    continue;
                }
                let (half, layer_index) = sample(column);
                if half <= 0.0 {
                    continue;
                }
                let left = (x + ctx.bar_inset).clamp(ctx.left, right_limit);
                let right = (x + ctx.bar_inset + ctx.bar_w).clamp(ctx.left, right_limit);
                let color =
                    layer_color_at(ctx, layers[layer_index], base_alpha, x + ctx.col_w * 0.5);
                batch.push_quad(left, right, half, half, color);
            }
        }
    }
    batch.paint(shape)
}

/// Paints every layer of one lane cleanly:
///
/// - Active layers: one dominant-colour outer peak silhouette (or a single layer's silhouette in
///   single-layer modes), then crisp RMS cores painted in layer order.
/// - Muted / solo-dimmed layers: one ghost silhouette at the configured `ghost_alpha` painted
///   after the active layers so the ghost stays readable over them. Ghost layers paint a single
///   silhouette pass so they never double-blend with themselves.
fn paint_lane(mut shape: Shape, ctx: &LaneContext<'_>, layers: &[Layer]) -> Shape {
    let active_count = layers.iter().filter(|layer| !layer.dimmed).count();
    let ghost_count = layers.len() - active_count;

    if active_count > 0 {
        if active_count > 1 {
            shape = paint_composite_pass(shape, ctx, layers, false, PEAK_ALPHA);
        } else {
            for layer in layers.iter().filter(|layer| !layer.dimmed) {
                shape = paint_pass(shape, ctx, *layer, PEAK_ALPHA, false);
            }
        }
        for layer in layers.iter().filter(|layer| !layer.dimmed) {
            shape = paint_pass(shape, ctx, *layer, RMS_ALPHA, true);
        }
    }

    if ghost_count > 0 && ctx.ghost_muted && clamp_ghost_alpha(ctx.ghost_alpha) > 0.0 {
        if ghost_count > 1 {
            shape = paint_composite_pass(shape, ctx, layers, true, PEAK_ALPHA);
        } else {
            for layer in layers.iter().filter(|layer| layer.dimmed) {
                shape = paint_pass(shape, ctx, *layer, PEAK_ALPHA, false);
            }
        }
    }
    shape
}

/// One crisp 1 px bordered badge tile: a border-coloured outer plate with a 1 px inset face so
/// the border stays visible around all four sides on every lane.
fn draw_stem_tile(
    mut shape: Shape,
    x0: f32,
    y0: f32,
    size: f32,
    fill: Color,
    border: Color,
) -> Shape {
    shape = shape.rounded_rect([x0, y0, size, size], 1.0, border);
    shape = shape.rounded_rect([x0 + 1.0, y0 + 1.0, size - 2.0, size - 2.0], 0.5, fill);
    shape
}

/// Stroke width and inner inset for the `[M]` / `[S]` badge glyphs at badge `size`.
fn stem_glyph_metrics(size: f32) -> (f32, f32) {
    let stroke = (size * 0.14).max(1.0);
    let pad = (size * 0.18).max(1.6);
    (stroke, pad + stroke * 0.5)
}

/// Draws the flat `M` glyph inside the badge tile at `(x0, y0)`.
fn draw_m_glyph(shape: Shape, x0: f32, y0: f32, size: f32, color: Color) -> Shape {
    let (stroke, inset) = stem_glyph_metrics(size);
    let left_x = x0 + inset;
    let right_x = x0 + size - inset;
    let top_y = y0 + inset;
    let bottom_y = y0 + size - inset;
    let trough_y = top_y + (bottom_y - top_y) * 0.68;
    let mid_x = x0 + size * 0.5;
    shape
        .line(
            [left_x, top_y],
            [left_x, bottom_y],
            stroke,
            LineCap::Butt,
            color,
        )
        .line(
            [right_x, top_y],
            [right_x, bottom_y],
            stroke,
            LineCap::Butt,
            color,
        )
        .line(
            [left_x, top_y],
            [mid_x, trough_y],
            stroke,
            LineCap::Butt,
            color,
        )
        .line(
            [right_x, top_y],
            [mid_x, trough_y],
            stroke,
            LineCap::Butt,
            color,
        )
}

/// Draws the flat five-stroke `S` glyph inside the badge tile at `(x0, y0)`.
fn draw_s_glyph(shape: Shape, x0: f32, y0: f32, size: f32, color: Color) -> Shape {
    let (stroke, inset) = stem_glyph_metrics(size);
    let left_x = x0 + inset;
    let right_x = x0 + size - inset;
    let top_y = y0 + inset;
    let bottom_y = y0 + size - inset;
    let mid_y = (top_y + bottom_y) * 0.5;
    shape
        .line(
            [right_x, top_y],
            [left_x, top_y],
            stroke,
            LineCap::Butt,
            color,
        )
        .line(
            [left_x, top_y],
            [left_x, mid_y],
            stroke,
            LineCap::Butt,
            color,
        )
        .line(
            [left_x, mid_y],
            [right_x, mid_y],
            stroke,
            LineCap::Butt,
            color,
        )
        .line(
            [right_x, mid_y],
            [right_x, bottom_y],
            stroke,
            LineCap::Butt,
            color,
        )
        .line(
            [right_x, bottom_y],
            [left_x, bottom_y],
            stroke,
            LineCap::Butt,
            color,
        )
}

/// 3x5 pixel glyph rows for digits `0..=9` (bit 2 is the left column).
const DIGIT_GLYPHS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// 3x5 pixel glyph rows for `%`.
const PERCENT_GLYPH: [u8; 5] = [0b101, 0b001, 0b010, 0b100, 0b101];

/// Draws a right-aligned crisp pixel readout of the active ghost opacity (for example `25%`) on
/// a muted or solo-dimmed `StemSplit` lane.
fn draw_stem_opacity(
    mut shape: Shape,
    left: f32,
    lane_top: f32,
    lane_h: f32,
    width: f32,
    color: Color,
    ghost_alpha: f32,
) -> Shape {
    if lane_h < 12.0 {
        return shape;
    }
    let scale = if lane_h >= 26.0 { 2.0 } else { 1.0 };
    let percent = (clamp_ghost_alpha(ghost_alpha) * 100.0)
        .round()
        .clamp(0.0, 999.0) as u32;
    let mut chars = [0_u8; 4];
    let mut count = 0;
    if percent >= 100 {
        chars[count] = b'0' + (percent / 100 % 10) as u8;
        count += 1;
    }
    if percent >= 10 {
        chars[count] = b'0' + (percent / 10 % 10) as u8;
        count += 1;
    }
    chars[count] = b'0' + (percent % 10) as u8;
    count += 1;
    chars[count] = b'%';
    count += 1;

    let cells_w = count * 4 - 1;
    let pixel_w = cells_w as f32 * scale;
    let start_x = left + (width - STEM_BADGE_PADDING - pixel_w).round();
    if start_x < left + STEM_BADGE_PADDING {
        return shape;
    }
    let top_y = (lane_top + (lane_h - 5.0 * scale) * 0.5).round();
    for (slot, &ch) in chars.iter().take(count).enumerate() {
        let rows = if ch == b'%' {
            PERCENT_GLYPH
        } else {
            DIGIT_GLYPHS[(ch - b'0') as usize]
        };
        let char_x = start_x + slot as f32 * 4.0 * scale;
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..3 {
                if bits & (1 << (2 - col)) != 0 {
                    shape = shape.rect(
                        [
                            char_x + col as f32 * scale,
                            top_y + row as f32 * scale,
                            scale,
                            scale,
                        ],
                        color,
                    );
                }
            }
        }
    }
    shape
}

/// Paints the side-by-side `[M]` and `[S]` badges on the left edge of one stem-split lane, plus a
/// right-aligned ghost-opacity percentage on dimmed or muted lanes.
///
/// `[M]` fills red when the lane is muted and `[S]` fills amber when it is soloed, both with a
/// knocked-out `well` glyph. Inactive badges stay as recessed `well` tiles with a crisp 1 px
/// border and layer-coloured glyph. Badges start at `STEM_BADGE_PADDING` (`6 pt`) and clear the
/// right readout so neither side clips on any lane.
#[allow(clippy::too_many_arguments)]
fn draw_stem_badge(
    mut shape: Shape,
    left: f32,
    lane_top: f32,
    lane_h: f32,
    width: f32,
    layer: Layer,
    ghost_alpha: f32,
    well: Color,
) -> Shape {
    if lane_h < 11.0 {
        return shape;
    }
    let size = (lane_h * 0.46).clamp(8.0, 13.0).min(lane_h - 3.0);
    if size < 7.0 {
        return shape;
    }
    let x0 = left + STEM_BADGE_PADDING;
    if width < STEM_BADGE_PADDING * 2.0 + size * 2.0 + STEM_BADGE_GAP {
        return shape;
    }
    let y0 = (lane_top + (lane_h - size) * 0.5).round();
    let (inactive_glyph, inactive_border) = if layer.dimmed {
        (layer.color.alpha(0.48), layer.color.alpha(0.32))
    } else {
        (layer.color.alpha(0.92), layer.color.alpha(0.62))
    };

    let mute_x = x0;
    if layer.muted {
        shape = draw_stem_tile(shape, mute_x, y0, size, RED, RED);
        shape = draw_m_glyph(shape, mute_x, y0, size, well);
    } else {
        shape = draw_stem_tile(shape, mute_x, y0, size, well, inactive_border);
        shape = draw_m_glyph(shape, mute_x, y0, size, inactive_glyph);
    }

    let solo_x = mute_x + size + STEM_BADGE_GAP;
    if layer.soloed {
        shape = draw_stem_tile(shape, solo_x, y0, size, AMBER, AMBER);
        shape = draw_s_glyph(shape, solo_x, y0, size, well);
    } else {
        shape = draw_stem_tile(shape, solo_x, y0, size, well, inactive_border);
        shape = draw_s_glyph(shape, solo_x, y0, size, inactive_glyph);
    }

    if layer.dimmed {
        shape = draw_stem_opacity(
            shape,
            left,
            lane_top,
            lane_h,
            width,
            layer.color.alpha(0.95),
            ghost_alpha,
        );
    }
    shape
}

/// Paints the crisp `ink` playhead rule at `playhead_x`, clamped inside the inset drawing rect.
fn draw_playhead(
    shape: Shape,
    left: f32,
    top: f32,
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
    let line_left = (x - line_w * 0.5).clamp(left, (left + width - line_w).max(left));
    shape.rect([line_left, top, line_w, height], ink.alpha(0.92))
}

/// Paints a complete waveform on top of `shape`, laid out in a `width` by `height` box inset by
/// [`WAVEFORM_BOUNDARY_INSET`] on every side.
///
/// Invalid sizes (`<= 0.0` or non-finite) and empty column slices return `shape` unchanged.
/// Column `index` is placed at [`column_x`] on the fixed `col_width = inner_width / visible_columns`
/// pitch, with no integer snapping. Columns completely outside `[-col_w, inner_width]` are skipped.
///
/// `Continuous` paints tight touching columns as one seamless ribbed silhouette through the
/// column centers; `Bars` paints centered `max(col_w * 0.68, 1.0)` hardware bars. Every layer
/// paints a crisp outer peak silhouette with a brighter RMS core on top; multi-layer single-lane
/// modes colour each column's outer silhouette from its dominant layer so peaks never muddy.
/// `StemSplit` stacks four equal micro-lanes with 1 px `line` dividers, side-by-side `[M]` / `[S]`
/// badges on the left and a ghost-opacity percentage readout on dimmed lanes. When
/// `playhead_fraction` is `Some`, columns left of the playhead dim and a crisp `ink` playhead rule
/// is painted last.
pub fn draw_waveform(shape: Shape, width: f32, height: f32, spec: &WaveformSpec<'_>) -> Shape {
    draw_waveform_inset(shape, width, height, WAVEFORM_BOUNDARY_INSET, spec)
}

/// Paints a complete waveform inset from the caller's box by `inset = [left, top, right, bottom]`
/// points, clamping every peak, bar, divider, badge and playhead inside the resulting rectangle so
/// geometry never touches or crosses the caller's edges (such as a 1 px well border).
///
/// Non-finite or negative inset edges count as zero; an inset that consumes the whole box returns
/// `shape` unchanged. See [`draw_waveform`] for the painting modes.
pub fn draw_waveform_inset(
    mut shape: Shape,
    width: f32,
    height: f32,
    inset: [f32; 4],
    spec: &WaveformSpec<'_>,
) -> Shape {
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || spec.columns.is_empty()
    {
        return shape;
    }
    let sanitize = |edge: f32| {
        if edge.is_finite() && edge > 0.0 {
            edge
        } else {
            0.0
        }
    };
    let [inset_left, inset_top, inset_right, inset_bottom] = inset.map(sanitize);
    let left = inset_left;
    let top = inset_top;
    let inner_w = width - inset_left - inset_right;
    let inner_h = height - inset_top - inset_bottom;
    if !inner_w.is_finite() || !inner_h.is_finite() || inner_w <= 0.0 || inner_h <= 0.0 {
        return shape;
    }
    let visible_columns = spec.visible_columns.max(1);
    let col_w = inner_w / visible_columns as f32;
    if !col_w.is_finite() || col_w <= 0.0 {
        return shape;
    }
    let subpixel = clamp_subpixel_offset(spec.subpixel_offset);
    let playhead_x = spec
        .playhead_fraction
        .filter(|fraction| fraction.is_finite())
        .map(|fraction| left + fraction.clamp(0.0, 1.0) * inner_w);
    // With `subpixel < 1.0`, column `visible_columns` is the only extra column that can still
    // peek in from the right edge; columns past it are always outside the inset box.
    let end = spec.columns.len().min(visible_columns.saturating_add(1));
    if end == 0 {
        return shape;
    }

    let (layers, layer_count) = layers_for(spec);
    let layers = &layers[..layer_count];

    if spec.mode == WaveformMode::StemSplit {
        let divider = if inner_h >= 12.0 { LANE_DIVIDER_H } else { 0.0 };
        let lane_h = ((inner_h - divider * (STEM_LANES as f32 - 1.0)) / STEM_LANES as f32).max(0.0);
        if lane_h > 0.0 {
            for (lane, layer) in layers.iter().enumerate() {
                let lane_top = top + lane as f32 * (lane_h + divider);
                let center_y = lane_top + lane_h * 0.5;
                let pad = (lane_h * 0.10).clamp(0.0, 2.0).min(lane_h * 0.25);
                let max_half = (lane_h * 0.5 - pad).max(0.0);
                if lane_h >= 4.0 {
                    shape = shape.rect([left, center_y - 0.5, inner_w, 1.0], spec.line);
                }
                let ctx = LaneContext::new(
                    left,
                    inner_w,
                    col_w,
                    subpixel,
                    end,
                    center_y,
                    max_half,
                    playhead_x,
                    spec.columns,
                    spec.style,
                    spec.ghost_muted,
                    spec.ghost_alpha,
                );
                shape = paint_lane(shape, &ctx, std::slice::from_ref(layer));
            }
            for boundary in 1..STEM_LANES {
                if divider > 0.0 {
                    let y = top + boundary as f32 * lane_h + (boundary as f32 - 1.0) * divider;
                    shape = shape.rect([left, y, inner_w, divider], spec.line);
                }
            }
            let ghost_alpha = clamp_ghost_alpha(spec.ghost_alpha);
            for (lane, layer) in layers.iter().enumerate() {
                let lane_top = top + lane as f32 * (lane_h + divider);
                shape = draw_stem_badge(
                    shape,
                    left,
                    lane_top,
                    lane_h,
                    inner_w,
                    *layer,
                    ghost_alpha,
                    spec.well,
                );
            }
        }
        return draw_playhead(shape, left, top, inner_w, inner_h, playhead_x, spec.ink);
    }

    let center_y = top + inner_h * 0.5;
    let pad = (inner_h * 0.06).clamp(0.0, 3.0);
    let max_half = (inner_h * 0.5 - pad).max(0.0);
    if inner_h >= 6.0 {
        shape = shape.rect([left, center_y - 0.5, inner_w, 1.0], spec.line);
    }
    let ctx = LaneContext::new(
        left,
        inner_w,
        col_w,
        subpixel,
        end,
        center_y,
        max_half,
        playhead_x,
        spec.columns,
        spec.style,
        spec.ghost_muted,
        spec.ghost_alpha,
    );
    shape = paint_lane(shape, &ctx, layers);
    draw_playhead(shape, left, top, inner_w, inner_h, playhead_x, spec.ink)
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
            soloed: [false; 4],
            ghost_muted: true,
            ghost_alpha: GHOST_MUTED_ALPHA,
            accent: p.green,
            layers: WaveformColorPreset::default().colors(),
            ink: p.ink,
            well: p.well,
            line: p.line,
        }
    }

    #[test]
    fn waveform_geometry_clamps_offsets_and_columns() {
        {
            // Clamp subpixel offset keeps offsets finite and below one.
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
        {
            // Column x translates the fixed grid without snapping.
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
    }

    #[test]
    fn amplitude_and_alpha_clamp_to_safe_ranges() {
        {
            // Scaled amplitude applies perceptual curve gain and clamping.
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
        {
            // Layer alpha combines mute ghost and played dimming.
            let base = 0.8;
            let ghost = GHOST_MUTED_ALPHA;
            assert!(close(layer_alpha(base, false, false, false, ghost), base));
            let played = layer_alpha(base, false, false, true, ghost);
            assert!(played > 0.0 && played < base);
            assert!(close(played, base * PLAYED_DIM));
            assert_eq!(
                layer_alpha(base, false, true, false, ghost),
                layer_alpha(base, false, false, false, ghost)
            );

            assert_eq!(layer_alpha(base, true, false, false, ghost), 0.0);
            assert_eq!(layer_alpha(base, true, false, true, ghost), 0.0);
            assert!(close(layer_alpha(base, true, true, false, ghost), ghost));
            assert!(close(layer_alpha(base, true, true, true, ghost), ghost));
            assert!(close(GHOST_MUTED_ALPHA, 0.25));

            // A caller-provided ghost alpha is clamped into 0.0..=0.60.
            assert!(close(layer_alpha(base, true, true, false, 0.45), 0.45));
            assert_eq!(layer_alpha(base, true, true, false, 2.0), GHOST_ALPHA_MAX);
            assert_eq!(layer_alpha(base, true, true, false, -1.0), 0.0);
            assert_eq!(
                layer_alpha(base, true, true, false, f32::NAN),
                GHOST_MUTED_ALPHA
            );

            assert_eq!(layer_alpha(f32::NAN, false, false, false, ghost), 0.0);
            assert_eq!(layer_alpha(-0.2, false, false, false, ghost), 0.0);
            assert_eq!(layer_alpha(0.0, true, true, false, ghost), 0.0);
            assert_eq!(layer_alpha(1.5, false, false, false, ghost), 1.0);
            assert_eq!(layer_alpha(1.5, false, false, true, ghost), PLAYED_DIM);
        }
        {
            // Ghost alpha clamps to supported range.
            assert_eq!(GHOST_ALPHA_MAX, 0.60);
            assert_eq!(clamp_ghost_alpha(0.25), 0.25);
            assert_eq!(clamp_ghost_alpha(0.0), 0.0);
            assert_eq!(clamp_ghost_alpha(-0.5), 0.0);
            assert_eq!(clamp_ghost_alpha(0.60), 0.60);
            assert_eq!(clamp_ghost_alpha(1.5), 0.60);
            assert_eq!(clamp_ghost_alpha(f32::NAN), GHOST_MUTED_ALPHA);
            assert_eq!(clamp_ghost_alpha(f32::INFINITY), GHOST_MUTED_ALPHA);
            assert_eq!(clamp_ghost_alpha(f32::NEG_INFINITY), GHOST_MUTED_ALPHA);

            // Custom ghost opacity changes the painted ghost while out-of-range values stay safe.
            let columns = sample_columns();
            let mut wave = spec(&columns, WaveformMode::StemComposite, WaveformStyle::Bars);
            wave.muted = [true, true, false, false];
            wave.ghost_muted = true;
            wave.ghost_alpha = 0.15;
            let faint = draw_waveform(Shape::new(), 320.0, 120.0, &wave);
            wave.ghost_alpha = 0.45;
            let strong = draw_waveform(Shape::new(), 320.0, 120.0, &wave);
            assert_ne!(faint, strong, "ghost_alpha must drive ghost opacity");
            for ghost_alpha in [-1.0, 0.0, 2.5, f32::NAN, f32::INFINITY] {
                wave.ghost_alpha = ghost_alpha;
                let _ = draw_waveform(Shape::new(), 320.0, 120.0, &wave);
            }
        }
    }

    #[test]
    fn layer_selection_follows_solo_and_band_data() {
        {
            // Stem split solo dims non soloed lanes only in stem split.
            let columns = sample_columns();
            let mut wave = spec(&columns, WaveformMode::StemSplit, WaveformStyle::Bars);
            wave.muted = [false, true, false, false];
            wave.soloed = [false, true, false, false];

            let (layers, count) = layers_for(&wave);
            assert_eq!(count, 4);
            assert!(layers[0].dimmed && !layers[0].muted && !layers[0].soloed);
            assert!(layers[1].dimmed && layers[1].muted && layers[1].soloed);
            assert!(layers[2].dimmed && !layers[2].muted && !layers[2].soloed);
            assert!(layers[3].dimmed && !layers[3].muted && !layers[3].soloed);

            // Without a solo, only hard mutes dim.
            wave.soloed = [false; 4];
            let (layers, _) = layers_for(&wave);
            assert!(!layers[0].dimmed);
            assert!(layers[1].dimmed);
            assert!(!layers[2].dimmed && !layers[3].dimmed);

            // Solo is ignored outside StemSplit.
            let mut composite = spec(&columns, WaveformMode::StemComposite, WaveformStyle::Bars);
            composite.soloed = [true, false, false, false];
            let (layers, _) = layers_for(&composite);
            assert!(layers.iter().all(|layer| !layer.dimmed));

            // Painting changes with a solo, and ghosting vs hiding changes dimmed lanes.
            wave.soloed = [false, true, false, false];
            wave.muted = [false; 4];
            wave.ghost_muted = true;
            let soloed = draw_waveform(Shape::new(), 320.0, 120.0, &wave);
            wave.soloed = [false; 4];
            let unsoloed = draw_waveform(Shape::new(), 320.0, 120.0, &wave);
            assert_ne!(soloed, unsoloed);

            wave.soloed = [false, true, false, false];
            wave.ghost_muted = false;
            let solo_hidden = draw_waveform(Shape::new(), 320.0, 120.0, &wave);
            assert_ne!(soloed, solo_hidden);
        }
        {
            // Freq3 band reads band slots and falls back to full band.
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
    }

    #[test]
    fn draw_waveform_guards_bad_sizes_and_column_budgets() {
        {
            // Draw waveform guards invalid dimensions and empty columns.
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
        {
            // Draw waveform rejects out of range column budget and tiny lanes.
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
    }

    #[test]
    fn draw_waveform_paints_every_mode_inside_bounds() {
        {
            // Draw waveform paints every mode and style.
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
        {
            // Draw waveform handles mutes ghosts and playhead states.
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
        {
            // Subpixel offset and playhead change the painted shape.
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
        {
            // Draw waveform keeps every painted point inside the inset bounds.
            use rune::shape::Op;

            let columns = sample_columns();
            let (width, height) = (240.0_f32, 96.0_f32);
            let insets = [WAVEFORM_BOUNDARY_INSET, [2.0, 1.5, 3.0, 2.5], [0.0; 4]];
            for mode in [
                WaveformMode::Mono,
                WaveformMode::Freq3Band,
                WaveformMode::StemComposite,
                WaveformMode::StemSplit,
            ] {
                for style in [WaveformStyle::Continuous, WaveformStyle::Bars] {
                    let mut wave = spec(&columns, mode, style);
                    wave.gains = [2.0; 4];
                    for inset in insets {
                        let shape = draw_waveform_inset(Shape::new(), width, height, inset, &wave);
                        let mut min = [f32::INFINITY; 2];
                        let mut max = [f32::NEG_INFINITY; 2];
                        let mut visit = |x: f32, y: f32| {
                            min[0] = min[0].min(x);
                            min[1] = min[1].min(y);
                            max[0] = max[0].max(x);
                            max[1] = max[1].max(y);
                        };
                        for op in &shape.ops {
                            match op {
                                Op::Rect { rect, .. } | Op::RectGradient { rect, .. } => {
                                    visit(rect[0], rect[1]);
                                    visit(rect[0] + rect[2], rect[1] + rect[3]);
                                }
                                Op::Fill { points, .. } | Op::FillGradient { points, .. } => {
                                    for &[x, y] in points {
                                        visit(x, y);
                                    }
                                }
                                Op::Tris { points, .. } => {
                                    for &[x, y] in points {
                                        visit(x, y);
                                    }
                                }
                                _ => {}
                            }
                        }
                        assert!(
                            min[0].is_finite(),
                            "{mode:?}/{style:?}: waveform must paint geometry"
                        );
                        let want = [inset[0], inset[1], width - inset[2], height - inset[3]];
                        let eps = 1.0e-3;
                        assert!(
                            min[0] >= want[0] - eps
                                && min[1] >= want[1] - eps
                                && max[0] <= want[2] + eps
                                && max[1] <= want[3] + eps,
                            "{mode:?}/{style:?} inset {inset:?}: painted bounds [{}, {}]..[{}, {}] escaped {want:?}",
                            min[0],
                            min[1],
                            max[0],
                            max[1]
                        );
                    }
                }
            }
        }
    }
}
