//! The choices that open beside a rail button or at the pointer, inside Start's window.

use super::{Rect, W};

const ROW_H: f32 = 40.0;
/// From the edge to the rows.
const PAD: f32 = 6.0;
/// Above a choice set apart from the ones before it.
const GROUP_GAP: f32 = 10.0;
/// Kept clear along the window's edges.
const MARGIN: f32 = 8.0;
const MIN_W: f32 = 188.0;
/// A choice's glyph centre and its name, from the row's left edge.
pub(crate) const GLYPH_X: f32 = 22.0;
pub(crate) const NAME_X: f32 = 46.0;
const NAME_RIGHT: f32 = 16.0;

/// Where it opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum At {
    /// To the right of a button, up from its bottom.
    Beside(Rect),
    /// Down and to the right of a point, or up from it near the bottom.
    Point(f32, f32),
}

/// The width that fits the widest name.
pub(crate) fn width(name: f32) -> f32 {
    (NAME_X + name.ceil() + NAME_RIGHT + 2.0 * PAD).clamp(MIN_W, W - 2.0 * MARGIN)
}

/// The panel, and the row of every choice; `apart` tells which are set apart from the ones before.
pub(crate) fn place(at: At, w: f32, apart: &[bool], window_h: f32) -> (Rect, Vec<Rect>) {
    let mut tops = Vec::with_capacity(apart.len());
    let mut h = PAD;
    for (i, &apart) in apart.iter().enumerate() {
        h += if apart && i > 0 { GROUP_GAP } else { 0.0 };
        tops.push(h);
        h += ROW_H;
    }
    h += PAD;
    let (x, y) = match at {
        At::Beside(b) => (b.right() + 8.0, b.bottom() - h),
        At::Point(x, y) if y + h + MARGIN > window_h => (x, y - h),
        At::Point(x, y) => (x, y),
    };
    let x = x.min(W - MARGIN - w).max(MARGIN);
    let y = y.min(window_h - MARGIN - h).max(MARGIN);
    let rows = tops.into_iter().map(|top| Rect::new(x + PAD, y + top, w - 2.0 * PAD, ROW_H)).collect();
    (Rect::new(x, y, w, h), rows)
}

/// The choice after `from` in the direction `by`, round the ends.
pub(crate) fn next(from: Option<usize>, by: isize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match from {
        None if by < 0 => last,
        None => 0,
        Some(i) => (i as isize + by).rem_euclid(count as isize) as usize,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{Geometry, Hit};
    use super::*;

    fn inside(inner: Rect, outer: Rect) -> bool {
        inner.x >= outer.x && inner.y >= outer.y && inner.right() <= outer.right() && inner.bottom() <= outer.bottom()
    }

    #[test]
    fn beside_a_rail_button_it_ends_level_with_it() {
        let g = Geometry { rows: 3 };
        let power = g.rail(Hit::Power).unwrap();
        let (panel, rows) = place(At::Beside(power), 200.0, &[false; 3], g.height());
        assert_eq!(panel.x, power.right() + 8.0);
        assert_eq!(panel.bottom(), power.bottom());
        assert_eq!(rows.len(), 3);
        assert!(rows.windows(2).all(|r| r[0].bottom() == r[1].y));
        assert!(rows.iter().all(|&r| inside(r, panel)));
    }

    #[test]
    fn at_a_point_it_stays_in_the_window() {
        let h = Geometry { rows: 2 }.height();
        let window = Rect::new(0.0, 0.0, W, h);
        for (x, y) in [(100.0, 90.0), (W - 2.0, 90.0), (300.0, h - 2.0), (W - 2.0, h - 2.0), (0.0, 0.0)] {
            let (panel, _) = place(At::Point(x, y), 240.0, &[false, false, true, false], h);
            assert!(inside(panel, window), "{panel:?} at {x},{y}");
        }
        let (down, _) = place(At::Point(300.0, 90.0), 240.0, &[false; 2], h);
        assert_eq!((down.x, down.y), (300.0, 90.0));
        let (up, _) = place(At::Point(300.0, h - 20.0), 240.0, &[false; 2], h);
        assert_eq!(up.bottom(), h - 20.0);
    }

    #[test]
    fn a_group_is_set_apart_by_space() {
        let (_, rows) = place(At::Point(100.0, 90.0), 240.0, &[true, false, true], 600.0);
        assert_eq!(rows[1].y - rows[0].bottom(), 0.0);
        assert_eq!(rows[2].y - rows[1].bottom(), GROUP_GAP);
    }

    #[test]
    fn the_arrows_go_round() {
        assert_eq!(next(None, 1, 3), Some(0));
        assert_eq!(next(None, -1, 3), Some(2));
        assert_eq!(next(Some(2), 1, 3), Some(0));
        assert_eq!(next(Some(0), -1, 3), Some(2));
        assert_eq!(next(None, 1, 0), None);
    }
}
