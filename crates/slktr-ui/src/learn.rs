//! Corner-bracket MIDI Learn overlay shared by app controls and the UI gallery.
//!
//! The overlay is a flat, shine-free highlight: a semi-transparent tint on the control plus four
//! corner brackets built from inert bars, so the control keeps its exact layout and hit box.

use rune::{Color, El, el};

/// `(left, top, right, bottom, width, height)` for one corner bracket bar.
type CornerBar = (Option<f32>, Option<f32>, Option<f32>, Option<f32>, f32, f32);

/// The eight bracket bars as `(left, top, right, bottom, width, height)`: each corner has one
/// 8x2 pt horizontal bar and one 2x8 pt vertical bar, all pinned flush at offset `0.0`.
fn corner_bars() -> [CornerBar; 8] {
    const OFFSET: f32 = 0.0;
    let mut bars = [(None, None, None, None, 0.0, 0.0); 8];
    let mut index = 0;
    for (left, right) in [(Some(OFFSET), None), (None, Some(OFFSET))] {
        for (top, bottom) in [(Some(OFFSET), None), (None, Some(OFFSET))] {
            for (w, h) in [(8.0, 2.0), (2.0, 8.0)] {
                bars[index] = (left, top, right, bottom, w, h);
                index += 1;
            }
        }
    }
    bars
}

// Absolute, inert marks keep the control's hit box and layout identical in and out of Learn.
fn corners(mut face: El, color: Color) -> El {
    for (left, top, right, bottom, w, h) in corner_bars() {
        face = face.child(
            el().pin(left, top, right, bottom)
                .size(w, h)
                .fill(color)
                .inert(),
        );
    }
    face
}

/// Wraps `face` with the flat semi-transparent MIDI Learn tint (`color` at 11% opacity) and four
/// inert corner brackets filled with `color`, matching the app's learn-area treatment.
pub fn learn_overlay(face: El, color: Color) -> El {
    corners(face.fill(color.alpha(0.11)), color)
}

/// Applies [`learn_overlay`] when `color` is present, otherwise returns `face` unchanged.
pub fn learn_overlay_opt(face: El, color: Option<Color>) -> El {
    match color {
        Some(color) => learn_overlay(face, color),
        None => face,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_brackets_pair_an_eight_by_two_and_two_by_eight_bar_per_corner() {
        let bars = corner_bars();
        assert_eq!(bars.len(), 8);
        for (index, (left, top, right, bottom, w, h)) in bars.into_iter().enumerate() {
            assert_eq!(
                left.is_some() as u8 + right.is_some() as u8,
                1,
                "bar {index}"
            );
            assert_eq!(
                top.is_some() as u8 + bottom.is_some() as u8,
                1,
                "bar {index}"
            );
            assert!(
                (w, h) == (8.0, 2.0) || (w, h) == (2.0, 8.0),
                "bar {index} has unexpected size {w}x{h}"
            );
            for offset in [left, top, right, bottom].into_iter().flatten() {
                assert_eq!(offset, 0.0, "bar {index} must pin flush at offset 0");
            }
        }
        // Every bar's size differs from its pair inside the same corner.
        for corner in bars.chunks(2) {
            assert_ne!((corner[0].4, corner[0].5), (corner[1].4, corner[1].5));
            assert_eq!(
                (corner[0].0, corner[0].1, corner[0].2, corner[0].3),
                (corner[1].0, corner[1].1, corner[1].2, corner[1].3)
            );
        }
    }

    #[test]
    fn learn_overlay_keeps_the_control_key_and_opt_matches() {
        let face = el().key("gallery-knob-4").size(102.0, 82.0);
        let overlay = learn_overlay(face.clone(), Color::WHITE);
        assert_eq!(overlay.key_ref(), Some("gallery-knob-4"));

        let skipped = learn_overlay_opt(face.clone(), None);
        assert_eq!(skipped.key_ref(), Some("gallery-knob-4"));
        let applied = learn_overlay_opt(face, Some(Color::WHITE));
        assert_eq!(applied.key_ref(), Some("gallery-knob-4"));
    }
}
