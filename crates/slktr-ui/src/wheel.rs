//! Mouse-wheel editing for knobs, faders and other rotary or linear controls.

use rune::{El, WheelEvent};

/// Control travel per wheel notch: 50 notches cover the full range.
pub const WHEEL_STEP: f32 = 0.02;
/// Shift makes each notch this much smaller.
pub const WHEEL_FINE: f32 = 0.1;
/// Touchpad scroll distance that counts as one wheel notch.
const WHEEL_NOTCH_POINTS: f32 = 100.0;

/// Notches the wheel turned, positive for up, already scaled for Shift.
pub fn wheel_notches(event: &WheelEvent) -> f32 {
    // Windows turns Shift + wheel sideways; `ticks` and `unrouted_dy` keep the vertical turn.
    let notches = event
        .ticks
        .unwrap_or_else(|| event.unrouted_dy.unwrap_or(event.dy) / WHEEL_NOTCH_POINTS);
    if !notches.is_finite() {
        0.0
    } else if event.mods.shift {
        notches * WHEEL_FINE
    } else {
        notches
    }
}

/// Moves `value` by `delta` inside `min..=max`. The result sits on a fine decimal grid, so
/// stepping away from a centre or unity mark and back lands on it exactly.
pub fn wheel_moved(value: f32, delta: f32, min: f32, max: f32) -> f32 {
    const GRID: f32 = 1.0e5;
    // Adding zero turns a rounded -0.0 into 0.0, which would otherwise read "-0.00".
    (((value + delta) * GRID).round() / GRID + 0.0).clamp(min, max)
}

/// Mouse-wheel editing for a control. The control takes every wheel over it, so a scrolling
/// panel around it stays still even when the edit is blocked or the value is at its limit.
///
/// `is_blocked` reports whether edits are currently suppressed (for example behind a modal);
/// `on_dismiss` runs before each wheel event to clear transient UI such as a tooltip; and `edit`
/// receives the wheel notches, positive for up and already scaled for Shift.
pub fn wheel_edit<S: 'static>(
    el: El,
    is_blocked: impl Fn(&S) -> bool + 'static,
    on_dismiss: impl Fn(&mut S) + 'static,
    edit: impl Fn(&mut S, f32) + 'static,
) -> El {
    el.on_wheel(move |state: &mut S, event: WheelEvent, tx| {
        if event.touch {
            return false;
        }
        // Returning `true` stops the chain before any outer wheel handler.
        on_dismiss(state);
        // Coasting after the fingers lift must not keep turning a control.
        let notches = if event.momentum || is_blocked(state) {
            0.0
        } else {
            wheel_notches(&event)
        };
        if notches == 0.0 {
            tx.live_only();
        } else {
            edit(state, notches);
        }
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Mods, WheelEvent};

    fn notch(up: f32, shift: bool) -> WheelEvent {
        let mods = Mods {
            shift,
            ..Default::default()
        };
        let points = up * 100.0;
        if shift {
            WheelEvent::new(points, 0.0).unrouted_dy(Some(points))
        } else {
            WheelEvent::new(0.0, points)
        }
        .ticks(Some(up))
        .notch(true)
        .mods(mods)
    }

    #[test]
    fn wheel_input_scales_clamps_and_lands_on_the_grid() {
        {
            // Wheel notches scale with shift and ignore sideways or bad deltas.
            assert_eq!(wheel_notches(&notch(1.0, false)), 1.0);
            assert_eq!(wheel_notches(&notch(-2.0, false)), -2.0);
            assert_eq!(wheel_notches(&notch(1.0, true)), WHEEL_FINE);
            assert_eq!(wheel_notches(&notch(-1.0, true)), -WHEEL_FINE);
            // A touchpad reports points only, and a sideways tilt is not a vertical turn.
            let touchpad = WheelEvent::new(0.0, 50.0).precise(true);
            assert_eq!(wheel_notches(&touchpad), 0.5);
            assert_eq!(wheel_notches(&WheelEvent::new(100.0, 0.0)), 0.0);
            assert_eq!(wheel_notches(&WheelEvent::new(0.0, f32::NAN)), 0.0);
            assert_eq!(wheel_notches(&WheelEvent::new(0.0, 0.0)), 0.0);
        }
        {
            // Wheel moved steps clamps and lands exactly on the grid.
            assert_eq!(wheel_moved(0.5, 0.0, 0.0, 1.0), 0.5);
            assert_eq!(wheel_moved(0.5, -WHEEL_STEP, 0.0, 1.0), 0.48);
            assert_eq!(wheel_moved(0.99, 0.02, 0.0, 1.0), 1.0);
            assert_eq!(wheel_moved(0.01, -0.02, 0.0, 1.0), 0.0);
            // Away from a round mark and back lands on it exactly, not near it.
            let mut position = 0.5;
            for _ in 0..7 {
                position = wheel_moved(position, WHEEL_STEP, 0.0, 1.0);
            }
            for _ in 0..7 {
                position = wheel_moved(position, -WHEEL_STEP, 0.0, 1.0);
            }
            assert_eq!(position, 0.5);
            assert!(wheel_moved(0.1, -0.1, -8.0, 8.0).is_sign_positive());
        }
    }
}
