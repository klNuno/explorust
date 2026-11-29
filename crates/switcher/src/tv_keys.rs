//! Keyboard focus and activation in Task View.

use crate::layout::{Layout, Rect};
use crate::tv_layout::Strip;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Window(usize),
    Desktop(usize),
    NewDesktop,
}

pub enum FocusTarget<W, D> {
    Window(W),
    Desktop(D),
    NewDesktop,
}

impl Focus {
    pub fn target<W, D>(
        self,
        window_at: impl FnOnce(usize) -> Option<W>,
        desktop_at: impl FnOnce(usize) -> Option<D>,
    ) -> Option<FocusTarget<W, D>> {
        match self {
            Self::Window(i) => window_at(i).map(FocusTarget::Window),
            Self::Desktop(i) => desktop_at(i).map(FocusTarget::Desktop),
            Self::NewDesktop => Some(FocusTarget::NewDesktop),
        }
    }
}

pub struct Navigation<'a> {
    pub windows: &'a Layout,
    pub strip: &'a Strip,
    pub current: usize,
    pub can_create: bool,
}

impl Navigation<'_> {
    pub fn after_rebuild<W: Eq, D: Eq>(
        &self,
        target: Option<FocusTarget<W, D>>,
        mut windows: impl Iterator<Item = W>,
        mut desktops: impl Iterator<Item = D>,
    ) -> Focus {
        let focus = match target {
            Some(FocusTarget::Window(id)) => windows.position(|h| h == id).map(Focus::Window),
            Some(FocusTarget::Desktop(id)) => desktops.position(|d| d == id).map(Focus::Desktop),
            Some(FocusTarget::NewDesktop) => Some(Focus::NewDesktop),
            None => None,
        };
        focus.filter(|&focus| self.valid(focus)).unwrap_or_else(|| self.initial())
    }

    pub fn initial(&self) -> Focus {
        if self.windows.tiles.is_empty() { self.current_desktop() } else { Focus::Window(0) }
    }

    pub fn tab(&self, current: Focus) -> Focus {
        match current {
            Focus::Window(_) => self.current_desktop(),
            _ => self.initial(),
        }
    }

    pub fn valid(&self, focus: Focus) -> bool {
        match focus {
            Focus::Window(i) => i < self.windows.tiles.len(),
            Focus::Desktop(i) => i < self.strip.desks.len(),
            Focus::NewDesktop => self.can_create,
        }
    }

    pub fn arrow(&self, focus: Focus, dx: isize, dy: isize) -> Focus {
        match focus {
            Focus::Window(i) => self.window_arrow(i, dx, dy),
            _ => self.desktop_arrow(focus, dx, dy),
        }.unwrap_or(focus)
    }

    fn current_desktop(&self) -> Focus {
        Focus::Desktop(self.current)
    }

    fn window_arrow(&self, i: usize, dx: isize, dy: isize) -> Option<Focus> {
        let cur = &self.windows.tiles.get(i)?.rect;
        if dx != 0 {
            let j = i.checked_add_signed(dx)?;
            let next = &self.windows.tiles.get(j)?.rect;
            return ((next.y - cur.y).abs() < 0.5).then_some(Focus::Window(j));
        }
        if let Some(next) = self.windows.vertical(i, dy > 0) {
            return Some(Focus::Window(next));
        }
        (dy > 0).then(|| {
            let desktops = self.strip.desks.iter().enumerate().map(|(i, d)| (Focus::Desktop(i), &d.rect));
            let new = self.can_create.then_some((Focus::NewDesktop, &self.strip.new_desk));
            desktops.chain(new).min_by(|a, b| distance(a.1, cur).total_cmp(&distance(b.1, cur)))
                .map_or(self.current_desktop(), |(focus, _)| focus)
        })
    }

    fn desktop_arrow(&self, focus: Focus, dx: isize, dy: isize) -> Option<Focus> {
        let count = self.strip.desks.len();
        let (i, rect) = match focus {
            Focus::Desktop(i) => (i, &self.strip.desks.get(i)?.rect),
            Focus::NewDesktop => (count, &self.strip.new_desk),
            Focus::Window(_) => return None,
        };
        if dx != 0 {
            let j = i.checked_add_signed(dx)?;
            return match j {
                j if j < count => Some(Focus::Desktop(j)),
                j if j == count && self.can_create => Some(Focus::NewDesktop),
                _ => None,
            };
        }
        if dy >= 0 {
            return None;
        }
        let last_y = self.windows.tiles.last()?.rect.y;
        self.windows.tiles.iter().enumerate().filter(|(_, t)| (t.rect.y - last_y).abs() < 0.5)
            .min_by(|(_, a), (_, b)| distance(&a.rect, rect).total_cmp(&distance(&b.rect, rect)))
            .map(|(i, _)| Focus::Window(i))
    }
}

fn distance(a: &Rect, b: &Rect) -> f32 {
    ((a.x + a.w / 2.0) - (b.x + b.w / 2.0)).abs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tv_layout::{strip, windows};

    #[test]
    fn tab_moves_between_windows_and_the_current_desktop() {
        let w = windows(&[1.6, 1.6], 1280.0, 800.0);
        let strip = strip(2, 1280.0, 800.0);
        let nav = Navigation { windows: &w, strip: &strip, current: 1, can_create: true };
        assert_eq!(nav.tab(Focus::Window(0)), Focus::Desktop(1));
        assert_eq!(nav.tab(Focus::Desktop(1)), Focus::Window(0));
        assert!(nav.valid(Focus::Window(1)));
        assert!(!nav.valid(Focus::Desktop(2)));
    }

    #[test]
    fn arrows_cross_rows_and_skip_unavailable_new_desktop() {
        let w = windows(&[1.6, 1.6], 1280.0, 800.0);
        let strip = strip(2, 1280.0, 800.0);
        let mut nav = Navigation { windows: &w, strip: &strip, current: 0, can_create: true };
        assert_eq!(nav.arrow(Focus::Window(0), 1, 0), Focus::Window(1));
        assert_eq!(nav.arrow(Focus::Window(0), 0, 1), Focus::Desktop(0));
        assert_eq!(nav.arrow(Focus::Desktop(0), 0, -1), Focus::Window(0));
        assert_eq!(nav.arrow(Focus::Desktop(1), 1, 0), Focus::NewDesktop);
        nav.can_create = false;
        assert_eq!(nav.arrow(Focus::Desktop(1), 1, 0), Focus::Desktop(1));
    }

    #[test]
    fn refresh_keeps_the_focused_window_and_desktop_by_identity() {
        let w = windows(&[1.6, 1.6], 1280.0, 800.0);
        let strip = strip(2, 1280.0, 800.0);
        let nav = Navigation { windows: &w, strip: &strip, current: 0, can_create: true };
        let old_windows = ['A', 'B', 'C'];
        let old_desktops = [0, 1, 2];
        let target = |focus: Focus| focus.target(
            |i| old_windows.get(i).copied(),
            |i| old_desktops.get(i).copied(),
        );
        assert_eq!(
            nav.after_rebuild(target(Focus::Window(1)), ['B', 'C'].into_iter(), 1..=2),
            Focus::Window(0),
        );
        assert_eq!(
            nav.after_rebuild(target(Focus::Desktop(1)), ['B', 'C'].into_iter(), 1..=2),
            Focus::Desktop(0),
        );
        assert_eq!(
            nav.after_rebuild(target(Focus::Window(0)), ['B', 'C'].into_iter(), 1..=2),
            nav.initial(),
        );
        assert_eq!(
            nav.after_rebuild(target(Focus::NewDesktop), ['B', 'C'].into_iter(), 1..=2),
            Focus::NewDesktop,
        );
    }
}
