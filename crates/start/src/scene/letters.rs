//! The letter picker of All apps.

use super::{Start, TEXT, TEXT_FAINT, View};
use crate::all_apps;
use crate::layout::{Hit, Rect};

impl Start {
    pub(super) fn first_letter(&self) -> Option<char> {
        all_apps::letters(&self.lines).into_iter().find_map(|(letter, enabled)| enabled.then_some(letter))
    }

    pub(super) fn letter_box(&self, letter: char) -> Option<Rect> {
        let i = all_apps::letters(&self.lines).iter().position(|&(c, enabled)| c == letter && enabled)?;
        Some(self.on_screen(all_apps::cell(i)))
    }

    pub(super) fn hit_letter(&self, x: f32, y: f32) -> Hit {
        let found = all_apps::letters(&self.lines).into_iter().enumerate()
            .find(|&(i, (_, enabled))| enabled && self.on_screen(all_apps::cell(i)).contains(x, y));
        found.map_or(Hit::None, |(_, (letter, _))| Hit::Letter(letter))
    }

    /// A letter was chosen: in All apps it opens the picker, in the picker it shows its apps.
    pub fn select_letter(&mut self, letter: char) {
        let Some((top, heading)) = all_apps::group(&self.lines, letter) else { return };
        if self.view == View::AllApps {
            self.list_scroll = self.scroll.target();
            self.view = View::Letters;
            self.scroll_at_once(0.0);
            self.focus = Hit::Letter(letter);
            self.reveal_letter(letter);
        } else {
            self.view = View::AllApps;
            self.scroll_at_once(top);
            self.focus = Hit::Row(heading + 1);
        }
        self.by_pointer = false;
        self.appear();
    }

    pub fn close_letters(&mut self) {
        self.view = View::AllApps;
        self.scroll_at_once(self.list_scroll);
        self.focus_search();
        self.appear();
    }

    pub(super) fn reveal_letter(&mut self, letter: char) {
        let letters = all_apps::letters(&self.lines);
        if self.view == View::Letters && let Some(i) = letters.iter().position(|&(c, _)| c == letter) {
            let cell = all_apps::cell(i);
            self.reveal(cell.y, cell.bottom());
        }
    }

    pub(super) fn letter_arrow(&mut self, dx: isize, dy: isize) {
        let letters = all_apps::letters(&self.lines);
        let Some(at) = letters.iter().position(|&(letter, _)| self.focus == Hit::Letter(letter)) else { return };
        let step = dx + dy * all_apps::PICKER_COLS as isize;
        let next = std::iter::successors(at.checked_add_signed(step), |i| i.checked_add_signed(step))
            .take_while(|&i| i < letters.len())
            .find(|&i| letters[i].1);
        if let Some(i) = next {
            self.focus = Hit::Letter(letters[i].0);
            self.by_pointer = false;
            self.reveal_letter(letters[i].0);
            self.dirty = true;
        }
    }

    pub(super) fn draw_letters(&self) {
        let current = self.current();
        for (i, (letter, enabled)) in all_apps::letters(&self.lines).into_iter().enumerate() {
            let cell = self.on_screen(all_apps::cell(i));
            self.paint.on_highlight(enabled && current == Hit::Letter(letter), || {
                let color = if enabled { TEXT } else { [1.0, 1.0, 1.0, TEXT_FAINT[3] / 2.0] };
                self.paint.write(&self.paint.fonts.pick, &letter.to_string(), cell.x, cell.right(), cell.middle() + 10.0, color);
            });
        }
    }
}
