//! Where the pointer and the keyboard are in Start, and everything that moves to follow them: the
//! highlight, the scroll and the pages.

use super::{Start, View};
use crate::layout::{self as L, FOOT, Hit, RAIL, Rect};
use crate::paging::{self, Step};
use crate::{all_apps, model::Line};
use render::motion::{FOLLOW, SETTLE};

/// Over this distance from an edge of a scrolled list, its fade is full.
const FADE_IN: f32 = 24.0;

fn in_rail(hit: Hit) -> bool {
    RAIL.contains(&hit)
}

impl Start {
    /// The highlighted item: the selected result unless a button of the rail is, else the focus.
    pub fn current(&self) -> Hit {
        match self.focus {
            Hit::Search | Hit::PageDot(_) if self.view != View::Search => Hit::None,
            Hit::Tile(i) if i >= self.tiles_on_page() => Hit::None,
            focus if self.view != View::Search || in_rail(focus) => focus,
            _ => self.found.sel.map_or(Hit::None, Hit::Row),
        }
    }

    /// The keyboard is in the search field. Resting the pointer on an item does not take it away.
    pub fn typing(&self) -> bool {
        self.by_pointer || matches!(self.focus, Hit::None | Hit::Search)
    }

    pub fn focus_search(&mut self) {
        self.keyboard(Hit::Search);
    }

    fn keyboard(&mut self, focus: Hit) {
        self.focus = focus;
        self.by_pointer = false;
        self.dirty = true;
    }

    fn tiles_on_page(&self) -> usize {
        paging::tiles_on_page(self.pinned().len(), self.geometry.per_page(), self.page)
    }

    /// What is at a point of the window.
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        if let Some(choices) = &self.flyout {
            return choices.hit(x, y);
        }
        let list = self.geometry.list();
        if x < L::RAIL_W {
            self.geometry.hit_rail(x, y)
        } else if L::SEARCH.contains(x, y) {
            Hit::Search
        } else if self.view == View::Main {
            self.geometry.hit_pins(x, y, self.tiles_on_page(), self.pages())
        } else if !list.contains(x, y) {
            Hit::None
        } else {
            match self.view {
                View::AllApps => all_apps::hit(&self.lines, x - list.x, y - list.y + self.scroll.value()),
                View::Letters => self.hit_letter(x, y),
                _ => self.hit_results(x, y),
            }
        }
    }

    /// The box of an item where it is drawn now, for the highlight, tips and menus.
    pub fn box_of(&self, hit: Hit) -> Option<Rect> {
        match hit {
            Hit::None | Hit::Search | Hit::PageDot(_) | Hit::Choice(_) => None,
            Hit::Tile(i) => Some(self.geometry.card(i)),
            Hit::Row(i) if self.view == View::Search => self.result_box(i),
            Hit::Row(i) => Some(self.on_screen(*all_apps::boxes(&self.lines).get(i)?)),
            Hit::Letter(letter) if self.view == View::Letters => self.letter_box(letter),
            Hit::Letter(letter) => {
                let (_, i) = all_apps::group(&self.lines, letter)?;
                Some(self.on_screen(*all_apps::boxes(&self.lines).get(i)?))
            }
            Hit::Action(i) => {
                let row = self.result_box(self.found.sel?)?;
                Some(L::action(row, i.checked_sub(1)?, self.actions().len() - 1))
            }
            button => self.geometry.rail(button),
        }
    }

    /// A box of the scrolled content, in the window.
    pub(super) fn on_screen(&self, b: Rect) -> Rect {
        let list = self.geometry.list();
        Rect::new(list.x + b.x, list.y + b.y - self.scroll.value(), b.w, b.h)
    }

    /// The pointer is at `pointer`, None when it left the window. The item under it is
    /// highlighted; under nothing, a result stays selected.
    pub fn point(&mut self, pointer: Option<(f32, f32)>) {
        self.pointer = pointer;
        if let Some(choices) = &mut self.flyout {
            self.dirty |= choices.point(pointer);
            return;
        }
        if pointer.is_none() && !self.by_pointer {
            return;
        }
        let before = (self.focus, self.found.sel);
        self.by_pointer = true;
        self.focus = Hit::None;
        if let Some((x, y)) = pointer {
            self.focus = self.hit(x, y);
            if let (View::Search, Hit::Row(i)) = (self.view, self.focus) {
                // Its buttons appear with the selection, maybe under the pointer.
                self.found.sel = Some(i);
                self.focus = Some(self.hit(x, y)).filter(|hit| matches!(hit, Hit::Action(_))).unwrap_or(Hit::None);
            }
        }
        self.dirty |= before != (self.focus, self.found.sel);
    }

    /// The app of the highlighted pin or row, to find it again once the pins or the apps changed.
    pub fn highlighted_app(&self) -> Option<String> {
        let app = match (self.view, self.focus) {
            (View::Main, Hit::Tile(slot)) => self.tile_app(slot),
            (View::AllApps, Hit::Row(row)) => self.row_app(row),
            _ => None,
        }?;
        Some(self.apps.get(app)?.aumid.clone())
    }

    /// The pins or the apps changed. The keyboard's highlight goes with its `app`; the pointer's
    /// is on what lies under it now.
    pub fn highlight_again(&mut self, app: Option<String>) {
        let per_page = self.geometry.per_page();
        let was = self.page * per_page;
        self.set_page(self.page);
        if !matches!(self.focus, Hit::Row(_) | Hit::Tile(_) | Hit::Action(_)) {
            return;
        }
        let app = app.and_then(|app| self.apps.iter().position(|a| a.aumid.eq_ignore_ascii_case(&app)));
        match (self.view, self.focus) {
            (View::Main | View::AllApps, _) if self.by_pointer => self.point_again(),
            (View::Main, Hit::Tile(slot)) => {
                let pinned = self.pinned();
                let now = app.and_then(|app| pinned.iter().position(|&pin| pin == app));
                self.focus = Hit::None;
                if let Some((page, slot)) = paging::follow(pinned.len(), per_page, was + slot, now) {
                    self.set_page(page);
                    self.reach(Hit::Tile(slot));
                }
            }
            (View::AllApps, _) => {
                let row = app.and_then(|app| self.lines.iter().position(|line| *line == Line::App(app)));
                self.focus = row.map_or(Hit::None, Hit::Row);
            }
            _ => self.focus = Hit::None,
        }
    }

    /// What is under the pointer changed, not its place.
    pub fn point_again(&mut self) {
        if self.by_pointer && self.flyout.is_none() {
            self.point(self.pointer);
        }
    }

    /// Tab: the field, the first item of the page (or the selected result's buttons), the rail.
    pub fn tab(&mut self, back: bool) {
        let mut stops = vec![Hit::Search];
        match self.view {
            View::Search => stops.extend((1..self.actions().len()).map(Hit::Action)),
            _ => stops.extend(Some(self.first_item()).filter(|&hit| hit != Hit::None)),
        }
        stops.extend(RAIL);
        let same = std::mem::discriminant(&self.focus);
        let at = stops.iter().position(|&stop| stop == self.focus)
            .or_else(|| stops.iter().position(|stop| std::mem::discriminant(stop) == same))
            .unwrap_or(0);
        let step = if back { stops.len() - 1 } else { 1 };
        self.reach(stops[(at + step) % stops.len()]);
    }

    /// Highlights `hit` from the keyboard, in view.
    fn reach(&mut self, hit: Hit) {
        self.keyboard(hit);
        match hit {
            Hit::Row(i) if self.view == View::AllApps => {
                if let Some(b) = all_apps::boxes(&self.lines).get(i) {
                    self.reveal(b.y, b.bottom());
                }
            }
            Hit::Letter(letter) => self.reveal_letter(letter),
            _ => {}
        }
    }

    /// Where the keyboard enters the page: its first item in view.
    fn first_item(&self) -> Hit {
        match self.view {
            View::Main if self.tiles_on_page() > 0 => Hit::Tile(0),
            View::AllApps => {
                let top = self.scroll.target();
                let boxes = all_apps::boxes(&self.lines);
                let app = |i: &usize| matches!(self.lines[*i], Line::App(_)) && boxes[*i].y >= top;
                (0..boxes.len()).find(app).map_or(Hit::None, Hit::Row)
            }
            View::Letters => self.first_letter().map_or(Hit::None, Hit::Letter),
            _ => Hit::None,
        }
    }

    /// The rail's button of the page shown.
    fn page_button(&self) -> Hit {
        if self.view == View::Main { Hit::Pinned } else { Hit::AllApps }
    }

    /// Arrow keys: `dx` and `dy` in -1..1.
    pub fn arrow(&mut self, dx: isize, dy: isize) {
        if let Some(i) = RAIL.iter().position(|&b| b == self.focus) {
            let to = i.saturating_add_signed(dy).min(RAIL.len() - 1);
            self.reach(match dx {
                1 if self.view == View::Search => Hit::Search,
                1 => Some(self.first_item()).filter(|&hit| hit != Hit::None).unwrap_or(Hit::Search),
                _ => RAIL[to],
            });
            return;
        }
        let per_page = self.geometry.per_page();
        let step = match (self.view, self.focus) {
            (View::Search, _) => return self.result_arrow(dx, dy),
            (View::Letters, Hit::Letter(_)) => return self.letter_arrow(dx, dy),
            (View::Main, Hit::Tile(i)) => paging::pin_step(self.page * per_page + i, dx, dy, L::COLS, self.pinned().len()),
            (View::AllApps, Hit::Row(i)) => all_apps::step(&self.lines, i, dx, dy),
            _ if dx < 0 => Step::Rail,
            _ if dy < 0 => Step::Stay,
            _ => return self.reach(self.first_item()),
        };
        match step {
            Step::To(i) if self.view == View::Main => {
                self.set_page(i / per_page);
                self.reach(Hit::Tile(i % per_page));
            }
            Step::To(i) => self.reach(Hit::Row(i)),
            Step::Field => self.focus_search(),
            Step::Rail => self.reach(self.page_button()),
            Step::Stay => {}
        }
    }

    /// Arrows in the results: up and down through them, right to the selected one's buttons and
    /// left back to the field.
    fn result_arrow(&mut self, dx: isize, dy: isize) {
        let at = match self.focus {
            Hit::Action(i) => i,
            _ => 0,
        };
        if dy != 0 {
            self.move_selection(dy);
        } else if let to = at.saturating_add_signed(dx)
            && to < self.actions().len()
        {
            self.keyboard(if to == 0 { Hit::Search } else { Hit::Action(to) });
        }
    }

    /// Page Up and Page Down.
    pub fn page_key(&mut self, dir: isize) {
        let rows = (self.geometry.list().h / L::ROW_H) as usize - 1;
        match self.view {
            View::Main => {
                self.set_page(self.page.saturating_add_signed(dir));
                if let Hit::Tile(i) = self.focus {
                    self.focus = Hit::Tile(i.min(self.tiles_on_page().saturating_sub(1)));
                }
            }
            View::Search => (0..rows).for_each(|_| self.move_selection(dir)),
            View::AllApps if matches!(self.focus, Hit::Row(_)) => {
                for _ in 0..rows {
                    let Hit::Row(i) = self.focus else { return };
                    if let Step::To(i) = all_apps::step(&self.lines, i, 0, dir) {
                        self.reach(Hit::Row(i));
                    }
                }
            }
            View::AllApps => self.scroll_by(dir as f32 * rows as f32 * L::ROW_H),
            View::Letters => {}
        }
    }

    /// Home and End on the items of a page.
    pub fn edge(&mut self, end: bool) {
        match self.focus {
            Hit::Tile(_) => {
                let last = self.pinned().len().saturating_sub(1);
                let (page, slot) = if end { (last / self.geometry.per_page(), last % self.geometry.per_page()) } else { (0, 0) };
                self.set_page(page);
                self.reach(Hit::Tile(slot));
            }
            Hit::Row(_) => {
                let first = all_apps::first_app(&self.lines);
                if let Some(i) = if end { self.lines.len().checked_sub(1) } else { first } {
                    self.reach(Hit::Row(i));
                }
            }
            _ => {}
        }
    }

    /// Slides to a page of pins.
    pub fn set_page(&mut self, page: usize) {
        self.page = page.min(self.pages() - 1);
        self.page_y.to(self.page as f32 * self.geometry.page_step());
        self.dirty = true;
    }

    /// Opens the pinned apps or all apps from the rail.
    pub fn go(&mut self, view: View) {
        if self.view == view {
            self.set_page(0);
            self.scroll.to(0.0);
            return;
        }
        let focus = (self.focus, self.by_pointer);
        self.clear_query();
        (self.focus, self.by_pointer) = focus;
        (self.view, self.home) = (view, view);
        self.page = 0;
        self.page_y.jump(0.0);
        self.scroll.jump(0.0);
        self.appear();
    }

    /// Plays the entrance of the page that replaced another.
    pub(super) fn appear(&mut self) {
        self.enter.jump(1.0);
        self.enter.to(0.0);
        self.dirty = true;
    }

    /// Height of what scrolls in the page shown.
    fn content_height(&self) -> f32 {
        match self.view {
            View::Main => 0.0,
            View::AllApps => all_apps::list_height(&self.lines),
            View::Letters => all_apps::picker_height(all_apps::letters(&self.lines).len()),
            View::Search => self.results_height(),
        }
    }

    fn max_scroll(&self) -> f32 {
        (self.content_height() + FOOT - self.geometry.list().h).max(0.0)
    }

    /// A scroll position in bounds and on a whole pixel, so the text at rest stays sharp.
    fn scroll_stop(&self, y: f32) -> f32 {
        (y.clamp(0.0, self.max_scroll()) * self.scale).round() / self.scale
    }

    pub(super) fn scroll_to(&mut self, y: f32) {
        self.scroll.to(self.scroll_stop(y));
        self.dirty = true;
    }

    pub(super) fn scroll_at_once(&mut self, y: f32) {
        self.scroll.jump(self.scroll_stop(y));
        self.dirty = true;
    }

    pub fn scroll_by(&mut self, by: f32) {
        self.scroll_to(self.scroll.target() + by);
    }

    /// Scrolls just enough to show the content from `top` to `bottom`.
    pub(super) fn reveal(&mut self, top: f32, bottom: f32) {
        let (y, h) = (self.scroll.target(), self.geometry.list().h);
        if top < y {
            self.scroll_to(top);
        } else if bottom + FOOT > y + h {
            self.scroll_to(bottom + FOOT - h);
        }
    }

    /// The content or the window's size changed: no position is left past the end.
    pub(super) fn keep_in_bounds(&mut self) {
        self.page_y.to(self.page as f32 * self.geometry.page_step());
        self.scroll_to(self.scroll.target());
    }

    /// The wheel or a touchpad, in notches (up is positive).
    pub fn wheel(&mut self, notches: f32) {
        if self.flyout.is_some() {
            return;
        }
        if self.view == View::Main {
            let pages = paging::wheel_pages(&mut self.wheel_rest, notches);
            if pages != 0 {
                self.set_page(self.page.saturating_add_signed(pages));
            }
        } else {
            self.scroll_by(-notches * 2.5 * L::ROW_H);
        }
        self.point(self.pointer);
    }

    /// How much goes on past the top and the bottom of the page, 0 to 1 over a short distance.
    pub(super) fn hidden(&self) -> (f32, f32) {
        if self.view == View::Main {
            let slide = (self.page_y.value() - self.page_y.target()).abs();
            return ((slide / FADE_IN).min(1.0), (slide / FADE_IN).min(1.0));
        }
        let y = self.scroll.value();
        ((y / FADE_IN).clamp(0.0, 1.0), ((self.max_scroll() - y) / FADE_IN).clamp(0.0, 1.0))
    }

    /// Sends the highlight to the current item.
    pub fn aim(&mut self) {
        self.glide.to(self.box_of(self.current()).map(|b| b.frame()));
    }

    pub fn moving(&self) -> bool {
        self.shown && self.animate
            && (self.flyout.as_ref().is_some_and(|f| f.moving()) || self.glide.moving() || self.scroll.moving() || self.page_y.moving() || self.enter.moving())
    }

    /// One frame of `dt` seconds of every movement.
    pub fn tick(&mut self, dt: f32) {
        let before = self.scroll.value();
        self.scroll.tick(dt, FOLLOW);
        self.scrolled(before - self.scroll.value());
        self.page_y.tick(dt, FOLLOW);
        self.enter.tick(dt, SETTLE);
        self.aim();
        self.glide.tick(dt);
        if let Some(choices) = &mut self.flyout {
            choices.tick(dt);
        }
    }

    /// The list went `dy` down: the highlight goes with its row, or to the one now under the
    /// pointer.
    fn scrolled(&mut self, dy: f32) {
        if dy == 0.0 {
            return;
        }
        if matches!(self.current(), Hit::Row(_) | Hit::Letter(_)) {
            self.glide.shift(0.0, dy);
        }
        self.point_again();
    }

    /// Ends every movement at once: Windows' animations are off.
    pub fn settle(&mut self) {
        for spring in [&mut self.scroll, &mut self.page_y, &mut self.enter] {
            spring.jump(spring.target());
        }
        self.point_again();
        self.aim();
        self.glide.settle();
        if let Some(choices) = &mut self.flyout {
            choices.settle();
        }
    }

    /// The highlighted button, or a row whose name is cut, gets its name: at once from the keyboard or from a named neighbour,
    /// after a rest of the pointer otherwise. True when that rest begins.
    pub(super) fn follow_tip(&mut self) -> bool {
        let button = Some(self.focus).filter(|&hit| match hit {
            Hit::Action(_) => true,
            Hit::Row(i) => self.is_cut(i),
            other => in_rail(other),
        });
        if button == self.tip_for {
            return false;
        }
        let at_once = self.tip.is_some() || !self.by_pointer;
        self.tip_for = button;
        self.tip = button.filter(|_| at_once);
        button.is_some() && !at_once
    }

    pub fn show_tip(&mut self) {
        if self.flyout.is_some() {
            return;
        }
        self.dirty |= self.tip != self.tip_for;
        self.tip = self.tip_for;
    }

    /// Pressing a button hides its name until the pointer comes back to it.
    pub fn hide_tip(&mut self) {
        self.dirty |= self.tip.take().is_some();
    }
}
