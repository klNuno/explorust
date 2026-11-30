//! Keyboard selection of a snap layout, then one of its zones.

use crate::snap_layout::{Flyout, PER_ROW};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Layouts,
    Layout(usize),
    Zone(usize, usize),
}

impl Focus {
    pub fn number(&mut self, flyout: &Flyout, n: usize) -> Option<(usize, usize)> {
        match *self {
            Self::Zone(layout, _) => flyout.zones[layout].get(n).map(|_| (layout, n)),
            _ => {
                if flyout.zones.get(n).is_some_and(|zones| !zones.is_empty()) {
                    *self = Self::Zone(n, 0);
                }
                None
            }
        }
    }

    pub fn enter(&mut self, flyout: &Flyout) -> Option<(usize, usize)> {
        match *self {
            Self::Zone(layout, zone) => Some((layout, zone)),
            Self::Layout(layout) => self.number(flyout, layout),
            Self::Layouts => self.number(flyout, 0),
        }
    }

    pub fn tab(&mut self, flyout: &Flyout, back: bool) {
        let step = |index, len| crate::model::step(index, len, back);
        *self = match *self {
            Self::Layouts => Self::Layout(if back { flyout.zones.len().saturating_sub(1) } else { 0 }),
            Self::Layout(i) => Self::Layout(step(i, flyout.zones.len())),
            Self::Zone(i, j) => Self::Zone(i, step(j, flyout.zones[i].len())),
        };
    }

    pub fn arrow(&mut self, flyout: &Flyout, dx: isize, dy: isize) {
        match *self {
            Self::Layouts => *self = Self::Layout(0),
            Self::Layout(i) => {
                let row = i / PER_ROW;
                let col = i % PER_ROW;
                let Some(row) = row.checked_add_signed(dy) else { return };
                let Some(col) = col.checked_add_signed(dx).filter(|&col| col < PER_ROW) else { return };
                let next = row * PER_ROW + col;
                if next < flyout.zones.len() {
                    *self = Self::Layout(next);
                }
            }
            Self::Zone(i, j) => {
                let zones = &flyout.zones[i];
                let center = |r: &crate::layout::Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
                let (x, y) = center(&zones[j]);
                let next = zones.iter().enumerate().filter_map(|(z, r)| {
                    let (cx, cy) = center(r);
                    let (ax, ay) = (cx - x, cy - y);
                    let ahead = ax * dx as f32 + ay * dy as f32;
                    (ahead > 0.0).then_some((z, ax * ax + ay * ay))
                }).min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((z, _)) = next {
                    *self = Self::Zone(i, z);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snap_layout::{flyout, layouts};

    #[test]
    fn number_selects_layout_then_zone() {
        let flyout = flyout(&layouts(1280.0));
        let mut focus = Focus::default();
        assert_eq!(focus.number(&flyout, 1), None);
        assert_eq!(focus, Focus::Zone(1, 0));
        assert_eq!(focus.number(&flyout, 3), None);
        assert_eq!(focus, Focus::Zone(1, 0));
        assert_eq!(focus.number(&flyout, 1), Some((1, 1)));
    }

    #[test]
    fn arrows_and_tab_move_focus_before_enter_applies_it() {
        let flyout = flyout(&layouts(1280.0));
        let mut focus = Focus::default();
        focus.tab(&flyout, false);
        focus.arrow(&flyout, 1, 0);
        assert_eq!(focus, Focus::Layout(1));
        assert_eq!(focus.enter(&flyout), None);
        focus.arrow(&flyout, 1, 0);
        assert_eq!(focus.enter(&flyout), Some((1, 1)));
    }
}
