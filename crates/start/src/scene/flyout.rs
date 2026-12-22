//! The choices of a button or of an item, drawn over the page. While they show they have the
//! pointer and the keyboard, and the item they are for stays highlighted.

use super::{Start, TEXT, TEXT_SECOND, white};
use crate::layout::flyout::{self, At};
use crate::layout::{Hit, Rect};
use render::kit::{self, FLOATING, FLOATING_EDGE, PANE_RADIUS, ROW_RADIUS};
use render::motion::{Glide, SETTLE, Spring};

/// How far the panel moves as it appears.
const RISE: f32 = 10.0;

pub struct Choice {
    pub id: u32,
    pub glyph: &'static str,
    pub name: String,
    /// Set apart from the choices above it.
    pub apart: bool,
}

impl Choice {
    pub fn new(id: u32, glyph: &'static str, name: impl Into<String>) -> Self {
        Self { id, glyph, name: name.into(), apart: false }
    }
}

pub(super) struct Flyout {
    choices: Vec<Choice>,
    panel: Rect,
    rows: Vec<Rect>,
    current: Option<usize>,
    glide: Glide,
    /// 1 as it appears, 0 once in place.
    enter: Spring,
}

impl Flyout {
    pub(super) fn hit(&self, x: f32, y: f32) -> Hit {
        self.rows.iter().position(|r| r.contains(x, y)).map_or(Hit::None, Hit::Choice)
    }

    fn select(&mut self, choice: Option<usize>) -> bool {
        let changed = self.current != choice;
        self.current = choice;
        self.glide.to(choice.and_then(|i| self.rows.get(i)).map(Rect::frame));
        changed
    }

    pub(super) fn point(&mut self, pointer: Option<(f32, f32)>) -> bool {
        match pointer.map_or(Hit::None, |(x, y)| self.hit(x, y)) {
            Hit::Choice(i) => self.select(Some(i)),
            _ => self.select(None),
        }
    }

    pub(super) fn moving(&self) -> bool {
        self.glide.moving() || self.enter.moving()
    }

    pub(super) fn tick(&mut self, dt: f32) {
        self.enter.tick(dt, SETTLE);
        self.glide.tick(dt);
    }

    pub(super) fn settle(&mut self) {
        self.enter.jump(0.0);
        self.glide.settle();
    }
}

impl Start {
    /// Opens `choices`, the first one selected when the keyboard asked for them.
    pub fn open_flyout(&mut self, at: At, choices: Vec<Choice>, keyboard: bool) {
        self.hide_tip();
        let name = |c: &Choice| self.paint.width(&self.paint.fonts.row, &c.name);
        let w = flyout::width(choices.iter().map(name).fold(0.0, f32::max));
        let apart: Vec<bool> = choices.iter().map(|c| c.apart).collect();
        let (panel, rows) = flyout::place(at, w, &apart, self.geometry.height());
        let mut enter = Spring::at(1.0);
        enter.to(0.0);
        let mut open = Flyout { choices, panel, rows, current: None, glide: Glide::default(), enter };
        open.select(keyboard.then_some(0));
        self.flyout = Some(open);
        self.dirty = true;
    }

    /// True when choices were showing.
    pub fn close_flyout(&mut self) -> bool {
        let open = self.flyout.take().is_some();
        self.dirty |= open;
        open
    }

    pub fn flyout_open(&self) -> bool {
        self.flyout.is_some()
    }

    /// The choices cover this point.
    pub fn flyout_covers(&self, x: f32, y: f32) -> bool {
        self.flyout.as_ref().is_some_and(|f| f.panel.contains(x, y))
    }

    /// The selected choice, by its place.
    pub fn flyout_current(&self) -> Option<usize> {
        self.flyout.as_ref()?.current
    }

    /// The id of choice `i`.
    pub fn choice(&self, i: usize) -> Option<u32> {
        Some(self.flyout.as_ref()?.choices.get(i)?.id)
    }

    /// Selects the next choice, or the one before.
    pub fn flyout_step(&mut self, by: isize) {
        if let Some(f) = &mut self.flyout {
            self.dirty |= f.select(flyout::next(f.current, by, f.choices.len()));
        }
    }

    /// Selects the first or the last choice.
    pub fn flyout_edge(&mut self, last: bool) {
        if let Some(f) = &mut self.flyout {
            self.dirty |= f.select(flyout::next(None, if last { -1 } else { 1 }, f.choices.len()));
        }
    }

    pub(super) fn draw_flyout(&self) {
        let Some(f) = &self.flyout else { return };
        let enter = f.enter.value();
        self.paint.offset(RISE * enter);
        self.paint.faded(&f.panel, 0.0, 0.0, 1.0 - enter, || {
            self.paint.fill(&f.panel, PANE_RADIUS, FLOATING);
            self.paint.stroke(&f.panel, PANE_RADIUS, if self.paint.contrast() { TEXT } else { FLOATING_EDGE });
            if let Some(([x, y, w, h], opacity)) = f.glide.shown() {
                self.paint.highlight(&Rect::new(x, y, w, h), ROW_RADIUS, kit::highlight(self.accent), opacity);
            }
            for (i, (choice, row)) in f.choices.iter().zip(&f.rows).enumerate() {
                let lit = f.current == Some(i);
                self.paint.on_highlight(lit, || {
                    let ink = if lit { TEXT } else { TEXT_SECOND };
                    self.paint.glyph(&self.paint.fonts.glyph_small, choice.glyph, row.x + flyout::GLYPH_X, row.middle(), 16.0, ink);
                    self.paint.write(&self.paint.fonts.row, &choice.name, row.x + flyout::NAME_X, row.right() - 8.0, row.middle() + 5.0, white(1.0));
                });
            }
        });
        self.paint.offset(0.0);
    }
}
