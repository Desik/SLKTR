//! Flat hardware scroll bar for virtualized lists.
//!
//! The bar follows the list's scroll position through `Live` bindings, so scrolling
//! never rebuilds the view.

use crate::theme::{HARDWARE_RADIUS, Palette};
use rune::{Cursor, Drag, El, Live, Phase, ScrollPos, Tx, col, el};

/// Track width, sized to fit inside a list's right inset.
pub const SCROLL_BAR_W: f32 = 8.0;
/// Width of the live thumb.
pub const SCROLL_THUMB_W: f32 = 4.0;
/// Minimum thumb height so the bar stays grabbable in long lists.
pub const SCROLL_THUMB_MIN_H: f32 = 24.0;

/// Where the list is scrolled to and the live thumb that follows it.
#[derive(Clone)]
pub struct ScrollBarState {
    /// `[offset, max offset, viewport height, unused]` in points.
    pub view: Live<[f32; 4]>,
    /// `[x, top, width, height]` of the thumb in points.
    pub thumb: Live<[f32; 4]>,
    /// 1 while the content overflows. At 0 the bar is neither drawn nor pressable.
    pub shown: Live<f32>,
}

impl ScrollBarState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Updates the tracked scroll offset, thumb geometry and overflow visibility from a
    /// viewport scroll report.
    pub fn sync(&self, at: ScrollPos) {
        let now = [at.offset[1], at.max[1], at.viewport[1], 0.0];
        self.view.set(now);
        let place = scroll_thumb(now, at.viewport[1]);
        self.shown.set(if place.is_some() { 1.0 } else { 0.0 });
        if let Some([top, height]) = place {
            let x = (SCROLL_BAR_W - SCROLL_THUMB_W) * 0.5;
            self.thumb.set([x, top, SCROLL_THUMB_W, height]);
        }
    }
}

impl Default for ScrollBarState {
    fn default() -> Self {
        Self {
            view: Live::new([0.0; 4]),
            thumb: Live::new([0.0; 4]),
            shown: Live::new(0.0),
        }
    }
}

/// The thumb's top and height on a track `track` points tall, or `None` when everything fits.
pub fn scroll_thumb([offset, max, viewport, _]: [f32; 4], track: f32) -> Option<[f32; 2]> {
    if max <= 0.0 || viewport <= 0.0 || track <= 0.0 {
        return None;
    }
    let height = (track * viewport / (viewport + max))
        .max(SCROLL_THUMB_MIN_H)
        .min(track);
    Some([(offset / max).clamp(0.0, 1.0) * (track - height), height])
}

/// The scroll offset that puts a thumb `height` points tall at `top`.
pub fn scroll_offset_at(top: f32, height: f32, max: f32, track: f32) -> f32 {
    let travel = track - height;
    if travel <= 0.0 {
        0.0
    } else {
        (top / travel).clamp(0.0, 1.0) * max
    }
}

/// How far down the thumb a press at `y` holds it. A press on the bare track holds its middle,
/// which makes the thumb jump to the pointer.
pub fn scroll_grab(y: f32, [top, height]: [f32; 2]) -> f32 {
    if (top..=top + height).contains(&y) {
        y - top
    } else {
        height * 0.5
    }
}

/// Puts the flat hardware scroll bar over the right edge of the track list.
///
/// `scroll_key` is the key of the scrollable viewport, used both to route wheel scrolling to the
/// bar and to drive it when dragged. The drag handler clones `scroll.view` and reads it directly
/// without touching the application state.
pub fn with_scroll_bar<S: 'static>(
    p: &Palette,
    scroll: &ScrollBarState,
    scroll_key: impl Into<String>,
    label: impl Into<String>,
    viewport: El,
) -> El {
    with_scroll_bar_keyed::<S>("library-table", p, scroll, scroll_key, label, viewport)
}

/// [`with_scroll_bar`] with its own element keys. Give each bar that can be on screen together
/// with another a unique `key_prefix`.
pub fn with_scroll_bar_keyed<S: 'static>(
    key_prefix: &str,
    p: &Palette,
    scroll: &ScrollBarState,
    scroll_key: impl Into<String>,
    label: impl Into<String>,
    viewport: El,
) -> El {
    let scroll_key = scroll_key.into();
    let synced = scroll.clone();
    let viewport = viewport.on_scroll_offset(move |at: ScrollPos| synced.sync(at));
    let drag_view = scroll.view.clone();
    let thumb = scroll.thumb.clone();
    let shown = scroll.shown.clone();
    let wheel_key = scroll_key.clone();
    let drag_key = scroll_key;
    let bar = el()
        .key(format!("{key_prefix}-scrollbar"))
        .role("scrollbar")
        .label(label)
        .pin(None, Some(0.0), Some(0.0), Some(0.0))
        .w(SCROLL_BAR_W)
        .fill(p.well)
        .cursor(Cursor::Pointer)
        .live_opacity(&shown)
        .wheel_scrolls(wheel_key)
        .on_drag(move |_: &mut S, drag: &mut Drag, tx: &mut Tx| {
            tx.live_only();
            let view = drag_view.get();
            let Some(thumb) = scroll_thumb(view, drag.h) else {
                return;
            };
            if drag.cancelled() {
                return;
            }
            if drag.phase == Phase::Down {
                drag.data = scroll_grab(drag.y, thumb);
            }
            let offset = scroll_offset_at(drag.y - drag.data, thumb[1], view[1], drag.h);
            tx.scroll_to_y(drag_key.clone(), offset);
        })
        .child(
            el().key(format!("{key_prefix}-scroll-thumb"))
                .absolute(0.0, 0.0)
                .size(SCROLL_THUMB_W, SCROLL_THUMB_MIN_H)
                .radius(HARDWARE_RADIUS)
                .fill(p.muted.alpha(0.65))
                .hover_fill(p.ink)
                .cursor(Cursor::Pointer)
                .live_rect(&thumb),
        );
    col()
        .key(format!("{key_prefix}-scroll-area"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .child(viewport)
        .child(bar)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_thumb_offset_and_grab_clamp() {
        {
            // Scroll thumb hides when content fits and clamps to the track.
            assert_eq!(scroll_thumb([0.0, 0.0, 100.0, 0.0], 100.0), None);
            assert_eq!(scroll_thumb([0.0, 50.0, 0.0, 0.0], 100.0), None);
            assert_eq!(scroll_thumb([0.0, 50.0, 100.0, 0.0], 0.0), None);

            assert_eq!(
                scroll_thumb([0.0, 100.0, 100.0, 0.0], 200.0),
                Some([0.0, 100.0])
            );
            assert_eq!(
                scroll_thumb([100.0, 100.0, 100.0, 0.0], 200.0),
                Some([100.0, 100.0])
            );
            // A tiny viewport keeps the minimum grabbable thumb height.
            assert_eq!(
                scroll_thumb([0.0, 1_000.0, 10.0, 0.0], 200.0),
                Some([0.0, SCROLL_THUMB_MIN_H])
            );
            // Out-of-range offsets clamp to the ends of the track.
            assert_eq!(
                scroll_thumb([-50.0, 100.0, 100.0, 0.0], 200.0),
                Some([0.0, 100.0])
            );
            assert_eq!(
                scroll_thumb([500.0, 100.0, 100.0, 0.0], 200.0),
                Some([100.0, 100.0])
            );
        }
        {
            // Scroll offset maps thumb top to scroll and clamps.
            assert_eq!(scroll_offset_at(0.0, 100.0, 500.0, 100.0), 0.0);
            assert_eq!(scroll_offset_at(50.0, 50.0, 300.0, 100.0), 300.0);
            assert_eq!(scroll_offset_at(25.0, 50.0, 300.0, 100.0), 150.0);
            assert_eq!(scroll_offset_at(-20.0, 50.0, 300.0, 100.0), 0.0);
            assert_eq!(scroll_offset_at(80.0, 50.0, 300.0, 100.0), 300.0);
        }
        {
            // Scroll grab holds the pressed point or centres on the track.
            let thumb = [40.0, 30.0];
            assert_eq!(scroll_grab(40.0, thumb), 0.0);
            assert_eq!(scroll_grab(55.0, thumb), 15.0);
            assert_eq!(scroll_grab(70.0, thumb), 30.0);
            assert_eq!(scroll_grab(10.0, thumb), 15.0);
            assert_eq!(scroll_grab(90.0, thumb), 15.0);
        }
    }
}
