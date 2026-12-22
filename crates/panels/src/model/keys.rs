//! The keyboard: arrows move in the zone the highlight is in, Tab goes to the next zone (the
//! items, the groups, the rail).

use super::{Effect, History, Model, Page, Target};
use crate::table::Group;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Tab,
    BackTab,
    Enter,
    Escape,
    Delete,
    Backspace,
    /// Ctrl+Backspace.
    BackWord,
    /// The menu key or Shift+F10.
    Menu,
}

impl Model {
    pub fn key(&mut self, key: Key) -> Effect {
        self.pointer = None;
        match key {
            Key::Enter => return self.activate(),
            Key::Delete => return self.delete(),
            Key::Escape => {
                if !self.close_tones() {
                    return Effect::Close;
                }
            }
            Key::Menu => {
                self.choose_tone();
            }
            Key::Backspace | Key::BackWord => self.erase(key == Key::BackWord),
            Key::Tab | Key::BackTab => {
                self.close_tones();
                self.next_zone(key == Key::BackTab);
            }
            _ => self.arrow(key),
        }
        Effect::None
    }

    fn erase(&mut self, word: bool) {
        if self.query.is_empty() {
            return;
        }
        if word {
            let kept = self.query.trim_end().rfind(' ').map_or(0, |i| i + 1);
            self.query.truncate(kept);
        } else {
            self.query.pop();
        }
        self.refill();
    }

    fn next_zone(&mut self, back: bool) {
        let groups = (self.page == Page::Emoji).then(|| {
            let current = self.current_group();
            Target::Group(Group::ALL.iter().position(|g| Some(*g) == current).unwrap_or(0))
        });
        let zones: Vec<Target> = self.first().into_iter().chain(groups).chain([Target::Page(self.page)]).collect();
        let at = zones.iter().position(|z| {
            let same = |t: Target| std::mem::discriminant(z) == std::mem::discriminant(&t);
            self.selected.is_some_and(|t| same(t) || (t == Target::Clear && matches!(z, Target::Page(_))))
        });
        let n = zones.len();
        let next = match at {
            None => 0,
            Some(i) if back => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
        };
        self.go(zones[next]);
    }

    fn arrow(&mut self, key: Key) {
        let step = |i: usize, n: usize| match key {
            Key::Left | Key::Up => i.saturating_sub(1),
            Key::Right | Key::Down => (i + 1).min(n - 1),
            Key::Home | Key::PageUp => 0,
            _ => n - 1,
        };
        let target = match self.selected {
            Some(Target::Item(i)) if i < self.cells.len() => Target::Item(self.item_after(i, key)),
            Some(Target::Tone(i)) => Target::Tone(step(i, self.tones.as_ref().map_or(1, |t| t.options.len()))),
            Some(Target::Group(i)) => Target::Group(step(i, Group::ALL.len())),
            Some(Target::Page(_) | Target::Clear) => {
                let mut rail = vec![Target::Page(Page::Clipboard), Target::Page(Page::Emoji)];
                rail.extend(self.can_clear().then_some(Target::Clear));
                let at = rail.iter().position(|t| Some(*t) == self.selected).unwrap_or(0);
                rail[step(at, rail.len())]
            }
            _ => match self.first() {
                Some(t) => t,
                None if self.history == History::On || self.page == Page::Emoji => return,
                None => Target::Page(self.page),
            },
        };
        self.go(target);
    }

    /// The item a key goes to from item `i`.
    fn item_after(&self, i: usize, key: Key) -> usize {
        let last = self.cells.len() - 1;
        let from = self.cells[i].frame;
        let middle = from[0] + from[2] / 2.0;
        // The item nearest to this one's column in the row whose top is `y`.
        let in_row = |y: f32| {
            let off = |j: usize| (self.cells[j].frame[0] + self.cells[j].frame[2] / 2.0 - middle).abs();
            (0..=last).filter(|&j| self.cells[j].frame[1] == y).min_by(|&a, &b| off(a).total_cmp(&off(b))).unwrap_or(i)
        };
        let tops = || self.cells.iter().map(|c| c.frame[1]);
        let page = self.view()[3] - from[3];
        match key {
            Key::Left => i.saturating_sub(1),
            Key::Right => (i + 1).min(last),
            Key::Home => 0,
            Key::End => last,
            Key::Up => tops().filter(|y| *y < from[1]).reduce(f32::max).map_or(i, in_row),
            Key::Down => tops().filter(|y| *y > from[1]).reduce(f32::min).map_or(i, in_row),
            Key::PageUp => tops().filter(|y| *y >= from[1] - page).reduce(f32::min).map_or(i, in_row),
            Key::PageDown => tops().filter(|y| *y <= from[1] + page).reduce(f32::max).map_or(i, in_row),
            _ => i,
        }
    }

    /// Highlights `target` and scrolls it into view.
    fn go(&mut self, target: Target) {
        if let Target::Item(i) = target
            && let Some(cell) = self.cells.get(i)
        {
            let (view, y, h) = (self.view(), cell.frame[1], cell.frame[3]);
            // The first row takes its heading with it.
            let top = if y - view[1] < h { 0.0 } else { y - view[1] };
            let bottom = y + h - view[1] - view[3] + 4.0;
            let to = self.scroll.target().min(top).max(bottom).clamp(0.0, self.max_scroll());
            self.scroll.to(to);
        }
        self.select(Some(target));
    }
}
