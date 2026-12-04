use super::{HOVER, Start, TERTIARY, View, WHITE};
use crate::all_apps;
use crate::layout::{self as L, Hit, Rect};

impl Start {
    pub(super) fn enabled_letters(&self) -> impl Iterator<Item = char> + use<> {
        all_apps::letters(&self.lines).into_iter().filter_map(|(letter, enabled)| enabled.then_some(letter))
    }

    pub(super) fn letter_box(&self, letter: char) -> Option<Rect> {
        let i = all_apps::letters(&self.lines).iter().position(|&(c, enabled)| c == letter && enabled)?;
        let mut cell = all_apps::cell(i);
        cell.y += self.geometry.list().y - self.scroll;
        Some(cell)
    }

    pub(super) fn hit_letter(&self, x: f32, y: f32) -> Hit {
        let y = y - self.geometry.list().y + self.scroll;
        all_apps::letters(&self.lines).iter().enumerate().find_map(|(i, &(letter, enabled))| {
            (enabled && all_apps::cell(i).contains(x, y)).then_some(Hit::Letter(letter))
        }).unwrap_or(Hit::None)
    }

    pub fn select_letter(&mut self, letter: char) {
        let Some((top, heading)) = all_apps::group(&self.lines, letter) else { return };
        match self.view {
            View::AllApps => {
                self.list_scroll = self.scroll;
                self.view = View::Letters;
                self.scroll = 0.0;
                self.focus = Hit::Letter(letter);
                self.scroll_to_letter(letter);
            }
            View::Letters => {
                self.view = View::AllApps;
                self.scroll = top.min(self.max_scroll());
                self.focus = Hit::Row(heading + 1);
            }
            _ => return,
        }
        self.search_focus = false;
        self.hover = Hit::None;
        self.dirty = true;
    }

    pub fn close_letters(&mut self) {
        self.view = View::AllApps;
        self.scroll = self.list_scroll.min(self.max_scroll());
        self.focus = Hit::Back;
        self.search_focus = false;
        self.hover = Hit::None;
        self.dirty = true;
    }

    pub(super) fn scroll_to_letter(&mut self, letter: char) {
        if let Some(cell) = self.letter_box(letter) {
            let delta = if cell.y < self.geometry.list().y {
                cell.y - self.geometry.list().y
            } else {
                (cell.bottom() - self.geometry.list().bottom()).max(0.0)
            };
            self.scroll = (self.scroll + delta).clamp(0.0, self.max_scroll());
        }
    }

    pub(super) fn letter_arrow(&mut self, dx: isize, dy: isize) {
        let letters = all_apps::letters(&self.lines);
        let current = letters.iter().position(|&(letter, _)| self.focus == Hit::Letter(letter));
        let next = if let Some(i) = current {
            let step = dx + dy * all_apps::COLS as isize;
            std::iter::successors(i.checked_add_signed(step), |i| i.checked_add_signed(step))
                .take_while(|&i| i < letters.len())
                .find(|&i| letters[i].1)
        } else {
            letters.iter().position(|&(_, enabled)| enabled)
        };
        if let Some(i) = next {
            let letter = letters[i].0;
            self.focus = Hit::Letter(letter);
            self.search_focus = false;
            self.scroll_to_letter(letter);
            self.dirty = true;
        }
    }

    pub(super) fn draw_letters(&self) {
        self.txt(&self.header, self.s.all_apps, L::HEADER_X, 400.0, self.geometry.pinned_baseline(), WHITE);
        self.header_button(self.geometry.pinned_baseline(), self.buttons.back, self.s.back, true, self.hot(Hit::Back));
        self.list_clip(|| {
            for (i, (letter, enabled)) in all_apps::letters(&self.lines).into_iter().enumerate() {
                let mut cell = all_apps::cell(i);
                cell.y += self.geometry.list().y - self.scroll;
                if cell.bottom() < self.geometry.list().y || cell.y >= self.geometry.list().bottom() {
                    continue;
                }
                if enabled && self.hot(Hit::Letter(letter)) {
                    self.fill(&cell, 6.0, HOVER);
                }
                let color = if enabled { WHITE } else { TERTIARY };
                self.txt(&self.title, &letter.to_string(), cell.x, cell.right(), cell.y + 31.0, color);
            }
        });
    }
}
