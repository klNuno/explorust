//! Where the panel opens. Screen pixels.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// The top left corner of a `size` panel for a caret (or the pointer, as an empty rectangle):
/// under it, above it when there is no room below, always inside the work area.
pub fn place(anchor: Rect, work: Rect, size: (i32, i32), gap: i32) -> (i32, i32) {
    let (w, h) = size;
    let below = anchor.bottom + gap;
    let above = anchor.top - gap - h;
    let y = if below + h <= work.bottom || above < work.top { below } else { above };
    let inside = |v: i32, from: i32, to: i32| v.min(to).max(from);
    (inside(anchor.left, work.left, work.right - w), inside(y, work.top, work.bottom - h))
}

/// The panel's size at `scale`, cut to the work area of a small screen.
pub fn size(width: f32, height: f32, scale: f32, work: Rect) -> (i32, i32) {
    let side = |v: f32, max: i32| ((v * scale).round() as i32).min(max).max(1);
    (side(width, work.right - work.left), side(height, work.bottom - work.top))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1032 };
    const SIZE: (i32, i32) = (420, 460);

    fn caret(x: i32, y: i32) -> Rect {
        Rect { left: x, top: y, right: x + 1, bottom: y + 20 }
    }

    #[test]
    fn under_the_caret_or_above_it_near_the_bottom() {
        assert_eq!(place(caret(300, 200), WORK, SIZE, 8), (300, 228));
        assert_eq!(place(caret(300, 900), WORK, SIZE, 8), (300, 432));
    }

    #[test]
    fn always_inside_the_work_area_of_its_monitor() {
        let left = Rect { left: -1080, top: -300, right: 0, bottom: 1572 };
        for work in [WORK, left] {
            for x in (work.left - 50..work.right + 50).step_by(97) {
                for y in (work.top - 50..work.bottom + 50).step_by(89) {
                    let (px, py) = place(caret(x, y), work, SIZE, 8);
                    assert!(px >= work.left && py >= work.top && px + 420 <= work.right && py + 460 <= work.bottom, "{x},{y}");
                }
            }
        }
    }

    #[test]
    fn a_screen_smaller_than_the_panel_cuts_it() {
        let small = Rect { left: 0, top: 0, right: 800, bottom: 560 };
        assert_eq!(size(420.0, 460.0, 2.0, small), (800, 560));
        assert_eq!(place(caret(10, 10), small, (800, 560), 8), (0, 0));
        assert_eq!(size(420.0, 460.0, 1.5, WORK), (630, 690));
    }
}
