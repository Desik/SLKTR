//! Three-zone segmented LED ballistics shared by the master, GR, isolator and return
//! ladders, plus the vertical (fill-up and top-down GR), horizontal and flexible horizontal
//! meter widgets.

use crate::theme::{HARDWARE_RADIUS, Palette};
use rune::{Color, El, Live, col, el, row};

/// Three-zone segmented LED ballistics shared by the master, GR, isolator and return ladders.
///
/// Each value is a normalized 0..1 fill for one palette zone (normal, warning, hot). Publishing
/// through `Live<f32>` keeps the segmented ladders animating at 30 Hz without rebuilding the view.
#[derive(Clone)]
pub struct SegmentMeter {
    pub low: Live<f32>,
    pub mid: Live<f32>,
    pub hot: Live<f32>,
    pub peak: Live<f32>,
}

impl SegmentMeter {
    pub fn new() -> Self {
        Self {
            low: Live::new(0.0),
            mid: Live::new(0.0),
            hot: Live::new(0.0),
            peak: Live::new(0.0),
        }
    }

    /// `level` and `peak` are normalized to the full meter height.
    pub fn update(&self, level: f32, peak: f32) {
        let level = level.clamp(0.0, 1.0);
        self.low.set((level / 0.50).clamp(0.0, 1.0));
        self.mid.set(((level - 0.50) / 0.28).clamp(0.0, 1.0));
        self.hot.set(((level - 0.78) / 0.22).clamp(0.0, 1.0));
        self.peak.set(peak.clamp(0.0, 1.0));
    }
}

impl Default for SegmentMeter {
    fn default() -> Self {
        Self::new()
    }
}

/// The three ballistics zones in normal / warning / hot order: the first half is the normal
/// zone, the middle 28% is warning, and the last 22% is hot. Fill-up ladders stack them from the
/// bottom; top-down GR ladders stack the same fractions from the top.
const SEGMENT_ZONES: [f32; 3] = [0.50, 0.28, 0.22];
/// One dark seam per LED cell inside each zone. Counts follow the zone height so the pitch stays
/// close to the hardware ladder's discrete segments without needing a live per-cell value.
const SEGMENT_CELLS: [usize; 3] = [9, 5, 4];
/// Opacity of the unlit cell backing over the recessed `p.well` track. Staying well below opaque
/// keeps unlit cells as subtle recessed segments instead of competing with lit LEDs.
const UNLIT_ALPHA: f32 = 0.55;

fn unlit_fill(p: &Palette) -> Color {
    p.panel_hi.alpha(UNLIT_ALPHA)
}

fn segment_accent(p: &Palette, zone: usize) -> Color {
    match zone {
        0 => p.green,
        1 => p.amber,
        _ => p.red,
    }
}

/// Which zone indices a vertical ladder paints, in paint order. Fill-up ladders paint hot first
/// so every block grows upward from its own bottom edge; top-down ladders paint normal first so
/// green sits at the top and bars grow downward.
fn vertical_zone_order(top_down: bool) -> [usize; 3] {
    if top_down { [0, 1, 2] } else { [2, 1, 0] }
}

fn zone_block<F>(
    p: &Palette,
    weight: f32,
    accent: Color,
    cells: usize,
    top_down: bool,
    live: F,
) -> El
where
    F: FnOnce(El) -> El,
{
    let origin_y = if top_down { 0.0 } else { 1.0 };
    let fill = live(el().w_full().h_full().fill(accent).origin(0.5, origin_y));
    let seams = col()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .children((0..cells).map(|_| {
            el().w_full()
                .grow(1.0)
                .min_h(0.0)
                .border_sides([0.0, 0.0, 1.0, 0.0], p.well)
        }));
    let block = col().w_full().grow(weight).min_h(0.0).fill(unlit_fill(p));
    let block = if top_down {
        block.justify_start()
    } else {
        block.justify_end()
    };
    block.child(fill).child(seams)
}

fn vertical_ladder(
    p: &Palette,
    meter: &SegmentMeter,
    width: f32,
    height: f32,
    top_down: bool,
) -> El {
    let mut segments = col().w_full().h_full().padding(1.0).gap(1.0);
    for zone in vertical_zone_order(top_down) {
        let accent = segment_accent(p, zone);
        let live = match zone {
            0 => &meter.low,
            1 => &meter.mid,
            _ => &meter.hot,
        };
        segments = segments.child(zone_block(
            p,
            SEGMENT_ZONES[zone],
            accent,
            SEGMENT_CELLS[zone],
            top_down,
            |fill| fill.live_h_frac(live),
        ));
    }
    let peak_align = if top_down {
        col().justify_start()
    } else {
        col().justify_end()
    };
    let (origin_y, cap_sides) = if top_down {
        (0.0, [0.0, 0.0, 2.0, 0.0])
    } else {
        (1.0, [2.0, 0.0, 0.0, 0.0])
    };
    el().w(width)
        .h(height)
        .fill(p.well)
        .border(1.0, p.line)
        .radius(HARDWARE_RADIUS)
        .clip_y()
        .child(segments)
        .child(
            // The childless bordered box is itself live-scaled, so its leading hairline is the
            // cap: top edge for fill-up ladders, bottom edge for top-down GR ladders.
            peak_align
                .pin(Some(1.0), Some(1.0), Some(1.0), Some(1.0))
                .child(
                    el().w_full()
                        .h_full()
                        .origin(0.5, origin_y)
                        .live_h_frac(&meter.peak)
                        .border_sides(cap_sides, p.ink),
                ),
        )
}

/// One vertical three-zone segmented LED ladder in a recessed well: green low, amber mid and red
/// hot blocks separated by crisp 1 px gaps, with a bright peak-hold cap bound straight to the
/// live peak. `height` may be overridden by the caller (`h_full`) when the ladder stretches.
pub fn segmented_vertical(p: &Palette, meter: &SegmentMeter, width: f32, height: f32) -> El {
    vertical_ladder(p, meter, width, height, false)
}

/// Top-down GR twin of [`segmented_vertical`]: 0 dB sits at the top and gain reduction pulls
/// downward, so green (`low`) is the top 50%, amber (`mid`) the middle 28% and red (`hot`) the
/// bottom 22%. The peak-hold cap is the bottom hairline of a downward-growing box.
pub fn segmented_vertical_top_down(
    p: &Palette,
    meter: &SegmentMeter,
    width: f32,
    height: f32,
) -> El {
    vertical_ladder(p, meter, width, height, true)
}

fn zone_row<F>(p: &Palette, weight: f32, accent: Color, cells: usize, live: F) -> El
where
    F: FnOnce(El) -> El,
{
    let fill = live(el().h_full().w_full().fill(accent).origin(0.0, 0.5));
    let seams = row()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .children((0..cells).map(|_| {
            el().h_full()
                .grow(1.0)
                .min_w(0.0)
                .border_sides([0.0, 1.0, 0.0, 0.0], p.well)
        }));
    row()
        .h_full()
        .grow(weight)
        .min_w(0.0)
        .justify_start()
        .fill(unlit_fill(p))
        .child(fill)
        .child(seams)
}

/// The horizontal twin of [`segmented_vertical`], for the compact GR ladder and inline returns.
/// Bar-sized ladders (under 14 pt) drop the recessed frame so all three zones still read.
pub fn segmented_horizontal(p: &Palette, meter: &SegmentMeter, width: f32, height: f32) -> El {
    let framed = height >= 14.0;
    let pad = if framed { 1.0 } else { 0.0 };
    let mut segments = row().w_full().h_full().gap(1.0);
    if framed {
        segments = segments.padding(1.0);
    }
    for (zone, &weight) in SEGMENT_ZONES.iter().enumerate() {
        let accent = segment_accent(p, zone);
        let live = match zone {
            0 => &meter.low,
            1 => &meter.mid,
            _ => &meter.hot,
        };
        segments = segments.child(zone_row(p, weight, accent, SEGMENT_CELLS[zone], |fill| {
            fill.live_w_frac(live)
        }));
    }
    let mut well = el()
        .w(width)
        .h(height)
        .fill(p.well)
        .clip_x()
        .child(segments)
        .child(
            // Left-anchored childless box: its own right hairline is the live peak cap.
            row()
                .pin(Some(pad), Some(pad), Some(pad), Some(pad))
                .justify_start()
                .child(
                    el().h_full()
                        .w_full()
                        .origin(0.0, 0.5)
                        .live_w_frac(&meter.peak)
                        .border_sides([0.0, 2.0, 0.0, 0.0], p.ink),
                ),
        );
    if framed {
        well = well.border(1.0, p.line).radius(HARDWARE_RADIUS);
    }
    well
}

/// Flexible-width horizontal twin of [`segmented_horizontal`] for the LIVE deck's bottom docked
/// stereo meters. Uses the same green/amber/red ballistics, dim unlit backing, 1 px seams and
/// peak-hold cap, but with finer LED cells and a softened nominal green so the meters stay
/// subordinate to the scrolling waveform and match the Master/FX ladder feel.
pub fn segmented_horizontal_flex(p: &Palette, meter: &SegmentMeter, height: f32) -> El {
    /// Finer cells than the large vertical ladders, tuned to stay ~7-10 px wide on deck widths.
    const LIVE_SEGMENT_CELLS: [usize; 3] = [24, 14, 11];
    let mut segments = row().w_full().h_full().gap(1.0).padding(1.0);
    for (zone, &weight) in SEGMENT_ZONES.iter().enumerate() {
        let accent = match zone {
            0 => p.green.alpha(0.66),
            1 => p.amber,
            _ => p.red,
        };
        let live = match zone {
            0 => &meter.low,
            1 => &meter.mid,
            _ => &meter.hot,
        };
        let fill = el()
            .h_full()
            .w_full()
            .fill(accent)
            .origin(0.0, 0.5)
            .live_w_frac(live);
        let seams = row()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .children((0..LIVE_SEGMENT_CELLS[zone]).map(|_| {
                el().h_full()
                    .grow(1.0)
                    .min_w(0.0)
                    .border_sides([0.0, 1.0, 0.0, 0.0], p.well)
            }));
        segments = segments.child(
            row()
                .h_full()
                .grow(weight)
                .min_w(0.0)
                .justify_start()
                .fill(unlit_fill(p))
                .child(fill)
                .child(seams),
        );
    }
    el().w_full()
        .h(height)
        .grow(1.0)
        .min_w(0.0)
        .fill(p.well)
        .clip_x()
        .child(segments)
        .child(
            // Left-anchored childless box: its own right hairline is the live peak cap.
            row()
                .pin(Some(1.0), Some(0.0), Some(1.0), Some(0.0))
                .justify_start()
                .child(
                    el().h_full()
                        .w_full()
                        .origin(0.0, 0.5)
                        .live_w_frac(&meter.peak)
                        .border_sides([0.0, 2.0, 0.0, 0.0], p.ink),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeId, palette};

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.0e-5
    }

    #[test]
    fn top_down_vertical_orders_green_amber_red_from_the_top() {
        assert_eq!(vertical_zone_order(false), [2, 1, 0]);
        assert_eq!(vertical_zone_order(true), [0, 1, 2]);

        let p = palette(ThemeId::Matte);
        assert_eq!(segment_accent(p, 0), p.green);
        assert_eq!(segment_accent(p, 1), p.amber);
        assert_eq!(segment_accent(p, 2), p.red);
        assert_eq!(SEGMENT_ZONES, [0.50, 0.28, 0.22]);
    }

    #[test]
    fn both_vertical_ladders_construct_with_live_values() {
        let p = palette(ThemeId::Matte);
        let meter = SegmentMeter::new();
        meter.update(0.64, 0.8);
        let fill_up = segmented_vertical(p, &meter, 18.0, 196.0);
        let top_down = segmented_vertical_top_down(p, &meter, 18.0, 196.0);
        assert_eq!(fill_up.key_ref(), None);
        assert_eq!(top_down.key_ref(), None);
    }

    #[test]
    fn update_splits_level_into_three_zones_and_clamps() {
        let meter = SegmentMeter::new();
        meter.update(0.25, 1.4);
        assert!(close(meter.low.get(), 0.5));
        assert!(close(meter.mid.get(), 0.0));
        assert!(close(meter.hot.get(), 0.0));
        assert!(close(meter.peak.get(), 1.0));

        meter.update(0.64, 0.25);
        assert!(close(meter.low.get(), 1.0));
        assert!(close(meter.mid.get(), 0.5));
        assert!(close(meter.hot.get(), 0.0));
        assert!(close(meter.peak.get(), 0.25));

        meter.update(0.89, -0.2);
        assert!(close(meter.low.get(), 1.0));
        assert!(close(meter.mid.get(), 1.0));
        assert!(close(meter.hot.get(), 0.5));
        assert!(close(meter.peak.get(), 0.0));

        meter.update(-0.5, 0.0);
        assert!(close(meter.low.get(), 0.0));
        assert!(close(meter.mid.get(), 0.0));
        assert!(close(meter.hot.get(), 0.0));
        assert!(close(meter.peak.get(), 0.0));
    }
}
