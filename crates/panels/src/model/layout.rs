//! Where everything goes.

use super::{Cell, History, Model, Page, What};
use crate::clip::{self, Body};
use crate::table::{self, Group};
use render::kit::INSET;
use render::motion::Frame;

pub const W: f32 = 420.0;
pub const H: f32 = 460.0;
const RAIL: f32 = 60.0;
pub const PANE: Frame = [RAIL, INSET, W - RAIL - INSET, H - 2.0 * INSET];
/// The search field, over the pane's whole width.
pub const HEADER: f32 = 56.0;
/// The groups, at the bottom of the emoji page.
pub const STRIP: f32 = 44.0;
const PAD: f32 = 10.0;
const INNER: f32 = PANE[2] - 2.0 * PAD;
const COLUMNS: usize = 8;
/// The side of an emoji's cell.
pub const COLUMN: f32 = INNER / COLUMNS as f32;
const HEADING: f32 = 30.0;
/// The box an image of the history fits in.
pub const IMAGE: (u32, u32) = (280, 110);
pub const CLEAR: Frame = [8.0, H - 8.0 - 44.0, 44.0, 44.0];
pub const ENABLE: Frame = [PANE[0] + PANE[2] / 2.0 - 60.0, 236.0, 120.0, 40.0];

/// A button of the rail, from the top.
pub fn rail_frame(i: usize) -> Frame {
    [8.0, 12.0 + 48.0 * i as f32, 44.0, 44.0]
}

/// A group of the strip.
pub fn group_frame(i: usize) -> Frame {
    let w = INNER / Group::ALL.len() as f32;
    [PANE[0] + PAD + w * i as f32, PANE[1] + PANE[3] - STRIP + 6.0, w, 32.0]
}

/// The part of the pane that scrolls.
pub fn view(page: Page) -> Frame {
    let strip = if page == Page::Emoji { STRIP } else { 4.0 };
    [PANE[0], PANE[1] + HEADER, PANE[2], PANE[3] - HEADER - strip]
}

/// The box of `n` tones for the emoji at `cell`: over it, or under it at the top of the page.
pub fn tone_choice(cell: Frame, n: usize) -> Frame {
    let (w, h) = (COLUMN * n as f32 + 8.0, COLUMN + 8.0);
    let x = (cell[0] - 4.0).min(PANE[0] + PANE[2] - PAD - w).max(PANE[0] + PAD);
    let above = cell[1] - h - 4.0;
    [x, if above >= PANE[1] + 4.0 { above } else { cell[1] + cell[3] + 4.0 }, w, h]
}

pub fn tone_frame(choice: Frame, i: usize) -> Frame {
    [choice[0] + 4.0 + COLUMN * i as f32, choice[1] + 4.0, COLUMN, COLUMN]
}

/// The height of an entry of the history.
fn row(body: &Body) -> f32 {
    match body {
        Body::Text { preview, .. } => match preview.chars().count() {
            0..=38 => 44.0,
            39..=76 => 62.0,
            _ => 80.0,
        },
        image => (Model::image_size(image).1 + 20.0).max(44.0),
    }
}

impl Model {
    /// Lays the page out from its data and its filter.
    pub(super) fn layout(&mut self) {
        self.cells.clear();
        self.headings.clear();
        let top = view(self.page)[1];
        let bottom = match self.page {
            Page::Clipboard => self.layout_clipboard(top),
            Page::Emoji => self.layout_emoji(top),
        };
        self.height = bottom - top;
    }

    fn layout_clipboard(&mut self, mut y: f32) -> f32 {
        if self.history != History::On {
            return y;
        }
        for i in clip::filter(&self.entries, &self.query) {
            let h = row(&self.entries[i].body);
            self.cells.push(Cell { frame: [PANE[0] + PAD, y, INNER, h], what: What::Clip(i) });
            y += h + 4.0;
        }
        y + PAD
    }

    fn layout_emoji(&mut self, mut y: f32) -> f32 {
        if !self.query.trim().is_empty() {
            let found = table::search(&self.table, &self.query);
            let (wide, small): (Vec<_>, Vec<_>) = found.into_iter().partition(|&i| self.table[i].group == Group::Kaomoji);
            y = self.grid(y, small.into_iter().map(What::Emoji), COLUMNS);
            return self.grid(y, wide.into_iter().map(What::Emoji), 2) + PAD;
        }
        self.shown_recents = self.recents.clone();
        if !self.shown_recents.is_empty() {
            self.headings.push((Group::Recent, y));
            y = self.recent_rows(y + HEADING);
        }
        let mut from = 0;
        while from < self.table.len() {
            let group = self.table[from].group;
            let n = self.table[from..].iter().take_while(|e| e.group == group).count();
            self.headings.push((group, y));
            y = self.grid(y + HEADING, (from..from + n).map(What::Emoji), if group == Group::Kaomoji { 2 } else { COLUMNS });
            from += n;
        }
        y + PAD
    }

    /// Recent picks: the kaomojis are too wide for the grid and go under it.
    fn recent_rows(&mut self, y: f32) -> f32 {
        let wide = |t: &String| t.chars().count() > 2 && t.chars().all(|c| c < '\u{1F000}' && c != '\u{200D}' && c != '\u{FE0F}');
        let (wide, small): (Vec<_>, Vec<_>) = (0..self.shown_recents.len()).partition(|&i| wide(&self.shown_recents[i]));
        let y = self.grid(y, small.into_iter().map(What::Recent), COLUMNS);
        self.grid(y, wide.into_iter().map(What::Recent), 2)
    }

    /// Fills rows of `columns` cells from `y`; returns the bottom of the last one.
    fn grid(&mut self, y: f32, items: impl Iterator<Item = What>, columns: usize) -> f32 {
        let w = INNER / columns as f32;
        let mut n = 0;
        for what in items {
            let (column, line) = (n % columns, n / columns);
            self.cells.push(Cell { frame: [PANE[0] + PAD + w * column as f32, y + COLUMN * line as f32, w, COLUMN], what });
            n += 1;
        }
        y + COLUMN * n.div_ceil(columns) as f32
    }
}
