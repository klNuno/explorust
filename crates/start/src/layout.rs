//! Start's geometry in DIPs (scaled by the monitor's DPI when drawn): a rail of buttons on the
//! window's own ground, and one raised pane with the search field above the current page. Every
//! page has the same height, set by the rows of pins ([`Geometry`]).

#[cfg(any(windows, test))]
pub(crate) mod flyout;
#[cfg(any(windows, test))]
mod place;
#[cfg(windows)]
pub(crate) use place::{Placement, bar_height, fit_work_area, rows_for, start_bottom};

use render::{kit::INSET, motion::Frame};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    /// Its centre's height.
    pub fn middle(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn down(self, by: f32) -> Self {
        Self { y: self.y + by, ..self }
    }
    pub fn frame(&self) -> Frame {
        [self.x, self.y, self.w, self.h]
    }
}

pub const W: f32 = 720.0;
/// Windows' gap between Start and the taskbar.
pub const GAP: f32 = 12.0;
/// The slide-up distance and duration of the open animation.
pub const SLIDE: f32 = 120.0;
pub const OPEN_MS: f32 = 250.0;

/// The rail on the left of the pane: the pages on top, then files, settings, the user and power
/// from the bottom up.
pub const RAIL_W: f32 = 64.0;
const RAIL_BUTTON: f32 = 44.0;
const RAIL_STEP: f32 = 48.0;
const RAIL_PAD: f32 = 14.0;
pub const RAIL: [Hit; 6] = [Hit::Pinned, Hit::AllApps, Hit::Files, Hit::Settings, Hit::User, Hit::Power];
/// How many of `RAIL` are pages, on top.
const RAIL_PAGES: usize = 2;
pub const AVATAR: f32 = 28.0;

/// The column every page and the search field fill, inside the pane.
pub const CONTENT_X: f32 = 82.0;
pub const CONTENT_W: f32 = 612.0;
pub const CONTENT_Y: f32 = 68.0;
/// Space left under the last row of a page.
pub const FOOT: f32 = 14.0;

pub const SEARCH: Rect = Rect::new(CONTENT_X, 12.0, CONTENT_W, 48.0);

pub const COLS: usize = 5;
pub const CARD_W: f32 = 116.0;
pub const CARD_H: f32 = 112.0;
pub const CARD_GAP: f32 = 8.0;
const CARD_STEP: f32 = CARD_H + CARD_GAP;
/// Icons are loaded at this size, and drawn at it wherever they stand still.
pub const TILE_ICON: f32 = 48.0;
/// The icon of the card under the highlight.
pub const TILE_ICON_LIT: f32 = 54.0;
/// The icon's centre and the label's baseline, from the card's top.
pub const TILE_ICON_MID: f32 = 43.0;
pub const TILE_LABEL: f32 = 90.0;

/// Rows of All apps and of the results.
pub const ROW_H: f32 = 44.0;
pub const LIST_ICON: f32 = 28.0;
/// From a row's left edge to its icon, and from the icon to the text.
pub const ROW_PAD: f32 = 12.0;
pub const ROW_TEXT: f32 = 14.0;
/// The best match, a group's heading, and the buttons at the right end of the selected result.
pub const HERO_H: f32 = 88.0;
pub const HEADING_H: f32 = 36.0;
pub const ACTION: f32 = 40.0;

/// Start's size: `rows` of pins on a page. The rail, the pane and the lists follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub rows: usize,
}

impl Geometry {
    pub fn height(self) -> f32 {
        CONTENT_Y + self.page_step() - CARD_GAP + FOOT + INSET
    }

    pub fn pane(self) -> Rect {
        Rect::new(RAIL_W, INSET, W - INSET - RAIL_W, self.height() - 2.0 * INSET)
    }

    /// Where a page is drawn: from under the search field to the pane's edge.
    pub fn list(self) -> Rect {
        Rect::new(CONTENT_X, CONTENT_Y, CONTENT_W, self.pane().bottom() - CONTENT_Y)
    }

    /// The card at slot `i` of a page.
    pub fn card(self, i: usize) -> Rect {
        let (c, r) = (i % COLS, i / COLS);
        Rect::new(CONTENT_X + c as f32 * (CARD_W + CARD_GAP), CONTENT_Y + r as f32 * CARD_STEP, CARD_W, CARD_H)
    }

    pub fn per_page(self) -> usize {
        COLS * self.rows
    }

    /// From a row of cards to the same row of the next page, drawn right below this one.
    pub fn page_step(self) -> f32 {
        self.rows as f32 * CARD_STEP
    }

    /// Centre of page dot `p` of `pages`, between the cards and the pane's right edge.
    pub fn page_dot(self, p: usize, pages: usize) -> (f32, f32) {
        let mid = CONTENT_Y + (self.page_step() - CARD_GAP) / 2.0;
        (W - INSET - 9.0, mid + (p as f32 - (pages as f32 - 1.0) / 2.0) * 14.0)
    }

    /// The box of a rail button.
    pub fn rail(self, button: Hit) -> Option<Rect> {
        let i = RAIL.iter().position(|&b| b == button)?;
        let y = if i < RAIL_PAGES {
            RAIL_PAD + i as f32 * RAIL_STEP
        } else {
            self.height() - RAIL_PAD - RAIL_BUTTON - (RAIL.len() - 1 - i) as f32 * RAIL_STEP
        };
        Some(Rect::new((RAIL_W - RAIL_BUTTON) / 2.0, y, RAIL_BUTTON, RAIL_BUTTON))
    }

    /// The rail button at a point; the 4 DIPs between two buttons are nobody's.
    pub fn hit_rail(self, x: f32, y: f32) -> Hit {
        RAIL.into_iter().find(|&b| self.rail(b).is_some_and(|r| r.contains(x, y))).unwrap_or(Hit::None)
    }

    /// The card or page dot at a point, with `cards` pins on the page.
    pub fn hit_pins(self, x: f32, y: f32, cards: usize, pages: usize) -> Hit {
        if let Some(i) = (0..cards).find(|&i| self.card(i).contains(x, y)) {
            return Hit::Tile(i);
        }
        let dot = |&p: &usize| {
            let (cx, cy) = self.page_dot(p, pages);
            (x - cx).abs() <= 9.0 && (y - cy).abs() <= 7.0
        };
        if pages > 1 { (0..pages).find(dot).map_or(Hit::None, Hit::PageDot) } else { Hit::None }
    }
}

/// Button `i` of `n` at the right end of the result row `row`, left to right.
pub fn action(row: Rect, i: usize, n: usize) -> Rect {
    let edge = row.right() - (row.h - ACTION) / 2.0;
    // On the tall best match, the buttons stay as far from the edge as its icon is.
    let edge = edge.max(row.right() - 16.0);
    Rect::new(edge - (n - i) as f32 * ACTION, row.middle() - ACTION / 2.0, ACTION, ACTION)
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn scale_for_dpi(dpi: u32, current: f32) -> f32 {
    if dpi == 0 { current } else { dpi as f32 / 96.0 }
}

/// What the pointer or the keyboard is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    None,
    Search,
    /// The rail: the two pages, then the four buttons.
    Pinned,
    AllApps,
    Files,
    Settings,
    User,
    Power,
    /// A card of the pinned page, by its slot on the page shown.
    Tile(usize),
    PageDot(usize),
    /// A row of All apps or of the results.
    Row(usize),
    Letter(char),
    /// An action of the selected result; 0 is what opening it does.
    Action(usize),
    /// One of the choices open over the page.
    Choice(usize),
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [Geometry; 4] = [Geometry { rows: 2 }, Geometry { rows: 3 }, Geometry { rows: 4 }, Geometry { rows: 5 }];

    #[test]
    fn cards_fill_the_content_column_and_stay_in_the_pane() {
        for g in SIZES {
            let last = g.card(g.per_page() - 1);
            assert_eq!(last.right(), CONTENT_X + CONTENT_W);
            assert_eq!(last.bottom() + FOOT, g.pane().bottom());
            // The column has the same margin on both sides of the pane.
            assert_eq!(CONTENT_X - g.pane().x, g.pane().right() - (CONTENT_X + CONTENT_W));
            assert_eq!(g.card(g.per_page()).y, g.card(0).y + g.page_step(), "the next page follows with no jump");
        }
    }

    #[test]
    fn rail_buttons_never_overlap_and_line_up_with_the_field() {
        for g in SIZES {
            let boxes: Vec<Rect> = RAIL.iter().map(|&b| g.rail(b).unwrap()).collect();
            assert!(boxes.windows(2).all(|w| w[0].bottom() <= w[1].y), "{boxes:?}");
            assert_eq!(boxes[0].middle(), SEARCH.middle());
            assert_eq!(boxes[5].bottom() + boxes[0].y, g.height());
            assert!(boxes.iter().all(|b| b.x >= 0.0 && b.right() <= g.pane().x));
        }
        assert_eq!(SIZES[0].rail(Hit::Search), None);
    }

    #[test]
    fn hits() {
        let g = Geometry { rows: 3 };
        let c = g.card(7);
        assert_eq!(g.hit_pins(c.x + 10.0, c.y + 10.0, 15, 1), Hit::Tile(7));
        assert_eq!(g.hit_pins(c.x + 10.0, c.y + 10.0, 7, 1), Hit::None, "an empty slot");
        let (x, y) = g.page_dot(1, 2);
        assert_eq!(g.hit_pins(x, y, 15, 2), Hit::PageDot(1));
        assert_eq!(g.hit_pins(x, y, 15, 1), Hit::None, "one page has no dots");
        for b in RAIL {
            let r = g.rail(b).unwrap();
            assert_eq!(g.hit_rail(r.x + 1.0, r.y + 1.0), b);
        }
        assert_eq!(g.hit_rail(RAIL_W + 5.0, 30.0), Hit::None);
    }

    #[test]
    fn page_dots_are_centred_on_the_cards_and_stay_out_of_them() {
        let g = Geometry { rows: 4 };
        let (x, low) = g.page_dot(0, 3);
        let (_, high) = g.page_dot(2, 3);
        assert_eq!((low + high) / 2.0, (g.card(0).y + g.card(g.per_page() - 1).bottom()) / 2.0);
        assert!(x - 3.0 > CONTENT_X + CONTENT_W && x + 3.0 < g.pane().right());
    }

    #[test]
    fn action_buttons_sit_inside_their_row() {
        let list = Geometry { rows: 3 }.list();
        for h in [ROW_H, HERO_H] {
            let row = Rect::new(CONTENT_X, list.y, CONTENT_W, h);
            let boxes: Vec<Rect> = (0..3).map(|i| action(row, i, 3)).collect();
            assert!(boxes.windows(2).all(|w| w[0].right() == w[1].x));
            assert!(boxes.iter().all(|b| b.y >= row.y && b.bottom() <= row.bottom() && b.right() < row.right()));
        }
    }
}
