//! Ctrl+wheel over the items: the views it goes through, notch by notch.
//!
//! Measured on Windows 11 26300's own File Explorer: Content, Tiles, Details, List, then the icons
//! from 16 px up, 7.4 % larger at each notch.

use crate::view_mode::Mode;

const ICON: i32 = 1;
const SMALL_ICON: i32 = 2;
const LIST: i32 = 3;
const DETAILS: i32 = 4;
const TILE: i32 = 6;
const CONTENT: i32 = 8;

/// The largest icons are 256 px. `ICON` starts past 32 px, `SMALL_ICON` ends there.
const LARGEST: i32 = 256;
const SMALLEST: i32 = 16;
const STEP: f64 = 1.074;
/// One notch of the wheel (`WHEEL_DELTA`).
const NOTCH: i32 = 120;

fn icons(size: i32) -> Mode {
    Mode { view: if size > 32 { ICON } else { SMALL_ICON }, icon_size: size }
}

/// The view one notch away: `larger` is the wheel turned away from the user.
pub fn step(now: Mode, larger: bool) -> Mode {
    let at = |view, icon_size| Mode { view, icon_size };
    match (now.view, larger) {
        (CONTENT, false) | (TILE, false) => at(CONTENT, 32),
        (CONTENT, true) | (DETAILS, false) => at(TILE, 48),
        (TILE, true) | (LIST, false) => at(DETAILS, 16),
        (DETAILS, true) => at(LIST, 16),
        (LIST, true) => icons(SMALLEST),
        (_, true) => {
            let size = now.icon_size;
            icons(if size < 23 { (size + 2).min(23) } else { (f64::from(size) * STEP).round() as i32 }.clamp(SMALLEST, LARGEST))
        }
        (_, false) if now.icon_size <= SMALLEST => at(LIST, 16),
        (_, false) => {
            let size = now.icon_size;
            icons(if size == 23 { 22 } else { (f64::from(size) / STEP).round() as i32 }.clamp(SMALLEST, LARGEST))
        }
    }
}

/// Whole notches in the wheel's movement; what is left waits for the next one (touchpads and
/// smooth wheels send less than a notch at a time).
pub fn notches(rest: &mut i32, delta: i32) -> i32 {
    if rest.signum() * delta.signum() < 0 {
        *rest = 0;
    }
    *rest += delta;
    let whole = *rest / NOTCH;
    *rest -= whole * NOTCH;
    whole
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(mut now: Mode, larger: bool, count: usize) -> Vec<(i32, i32)> {
        (0..count).map(|_| { now = step(now, larger); (now.view, now.icon_size) }).collect()
    }

    /// The sequences read from Explorer's own view after each notch.
    #[test]
    fn notches_go_through_the_views_explorer_goes_through() {
        assert_eq!(walk(Mode { view: 4, icon_size: 16 }, false, 3), [(6, 48), (8, 32), (8, 32)]);
        let up = [
            (6, 48), (4, 16), (3, 16), (2, 16), (2, 18), (2, 20), (2, 22), (2, 23), (2, 25), (2, 27), (2, 29), (2, 31), (1, 33),
            (1, 35), (1, 38), (1, 41), (1, 44), (1, 47), (1, 50), (1, 54), (1, 58), (1, 62), (1, 67), (1, 72), (1, 77), (1, 83),
        ];
        assert_eq!(walk(Mode { view: 8, icon_size: 32 }, true, up.len()), up);
        let down = [
            (1, 77), (1, 72), (1, 67), (1, 62), (1, 58), (1, 54), (1, 50), (1, 47), (1, 44), (1, 41), (1, 38), (1, 35), (1, 33),
            (2, 31), (2, 29), (2, 27), (2, 25), (2, 23), (2, 22), (2, 20), (2, 19), (2, 18), (2, 17), (2, 16), (3, 16), (4, 16),
        ];
        assert_eq!(walk(Mode { view: 1, icon_size: 83 }, false, down.len()), down);
    }

    #[test]
    fn icons_stop_growing_at_the_largest_size() {
        assert_eq!(walk(Mode { view: 1, icon_size: 240 }, true, 3), [(1, 256), (1, 256), (1, 256)]);
        assert_eq!(step(Mode { view: 5, icon_size: 96 }, true), Mode { view: 1, icon_size: 103 });
    }

    #[test]
    fn small_wheel_movements_add_up_to_a_notch() {
        let mut rest = 0;
        assert_eq!([40, 40, 40, 40].map(|d| notches(&mut rest, d)), [0, 0, 1, 0]);
        assert_eq!(notches(&mut rest, -120), -1, "a change of direction starts again");
        assert_eq!(notches(&mut rest, 360), 3);
    }
}
