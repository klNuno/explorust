//! The geometry of the window in DIPs: the pages down the left on the window's own ground, the
//! miniature desktop, and under it the pane with the page's settings. Pure, so that every page is
//! checked in both languages at every size without a window.

use render::kit::INSET;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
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
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    /// Smaller by `by` on every side.
    pub fn inset(self, by: f32) -> Self {
        Self::new(self.x + by, self.y + by, self.w - 2.0 * by, self.h - 2.0 * by)
    }
    pub fn shifted(self, dx: f32, dy: f32) -> Self {
        Self { x: self.x + dx, y: self.y + dy, ..self }
    }
}

pub const MIN_W: f32 = 780.0;
pub const MIN_H: f32 = 480.0;
pub const START_W: f32 = 1020.0;
pub const START_H: f32 = 790.0;

const NAV_ITEM: f32 = 40.0;
const NAV_STEP: f32 = 44.0;

/// The three blocks of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub nav: Rect,
    pub stage: Rect,
    pub pane: Rect,
}

/// The blocks of a client area `w` by `h` DIPs. The pane takes the `content` its page is tall, and
/// the miniature the rest: a page with little to set shows more of the desktop.
pub fn frame(w: f32, h: f32, content: f32) -> Frame {
    let nav_w = if w < 900.0 { 204.0 } else { 232.0 };
    let x = INSET + nav_w + INSET;
    let column = (w - x - INSET).max(1.0);
    let least = (h * 0.34).clamp(120.0, 250.0);
    let stage = Rect::new(x, 0.0, column, (h - 2.0 * INSET - content).clamp(least, least.max(column * 0.66)));
    let top = stage.bottom() + INSET;
    Frame {
        nav: Rect::new(INSET, 0.0, nav_w, (h - INSET).max(1.0)),
        stage,
        pane: Rect::new(x, top, column, (h - INSET - top).max(1.0)),
    }
}

/// The box of page `i` of `n`; the last one (explorust itself) sits at the bottom.
pub fn nav_item(nav: Rect, i: usize, n: usize) -> Rect {
    let y = if i + 1 == n { nav.bottom() - NAV_ITEM } else { nav.y + i as f32 * NAV_STEP };
    Rect::new(nav.x, y, nav.w, NAV_ITEM)
}

/// From the pane's edge to a row's box, and from the box to its text.
pub const ROW_X: f32 = 8.0;
pub const ROW_PAD: f32 = 14.0;
pub const HEADER_H: f32 = 60.0;
const ROW_H: f32 = 44.0;
const ROW_GAP: f32 = 2.0;
/// The second line of a row (a hint, or segments too wide to sit beside the label).
const HINT_H: f32 = 18.0;
const UNDER_H: f32 = 40.0;
/// Between the material and the options.
const GROUP_GAP: f32 = 14.0;

pub const SWITCH: (f32, f32) = (40.0, 20.0);
pub const SEGMENTS_H: f32 = 32.0;
/// Around a segment's text.
pub const SEGMENT_PAD: f32 = 14.0;
pub const BUTTON_H: f32 = 32.0;
pub const BUTTON_PAD: f32 = 16.0;

const TILES: usize = 5;
const TILE_GAP: f32 = 4.0;
/// Around the sample of a tile, and its name under it.
pub const TILE_PAD: f32 = 6.0;
const SAMPLE_H: f32 = 72.0;
pub const TILE_NAME: f32 = 30.0;
pub const TINT_H: f32 = 44.0;

/// What a page asks for, its texts measured.
#[derive(Clone, Debug, Default)]
pub struct Content {
    /// The five materials, then the tint slider: how much of its room it has, 0 to 1.
    pub material: Option<f32>,
    pub rows: Vec<Want>,
}

/// One row, with the measured widths of its texts.
#[derive(Clone, Debug)]
pub struct Want {
    pub label: f32,
    pub hint: bool,
    pub control: Control,
}

#[derive(Clone, Debug)]
pub enum Control {
    Switch,
    /// The width of each choice's text.
    Segments(Vec<f32>),
    /// The width of the button's text.
    Button(f32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub rect: Rect,
    pub label: Rect,
    pub hint: Rect,
    /// The switch, the whole segmented control, or the button.
    pub control: Rect,
    pub segments: Vec<Rect>,
}

/// A page laid out in the pane's coordinates, scrolled at 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub header: Rect,
    pub tiles: Vec<Rect>,
    pub tint: Rect,
    pub rows: Vec<Row>,
    pub height: f32,
}

/// Lays `content` out in a pane `w` DIPs wide.
pub fn page(w: f32, content: &Content) -> Page {
    let inner = w - 2.0 * ROW_X;
    let mut out = Page { header: Rect::new(ROW_X + ROW_PAD, 0.0, inner - 2.0 * ROW_PAD, HEADER_H), ..Default::default() };
    let mut y = HEADER_H;
    if let Some(tint) = content.material {
        let tile = (inner - (TILES - 1) as f32 * TILE_GAP) / TILES as f32;
        let h = TILE_PAD + SAMPLE_H + TILE_NAME;
        out.tiles = (0..TILES).map(|i| Rect::new(ROW_X + i as f32 * (tile + TILE_GAP), y, tile, h)).collect();
        y += h + 4.0;
        out.tint = Rect::new(ROW_X, y, inner, TINT_H);
        y += TINT_H * tint + GROUP_GAP;
    }
    for want in &content.rows {
        let row = row(Rect::new(ROW_X, y, inner, 0.0), want);
        y = row.rect.bottom() + ROW_GAP;
        out.rows.push(row);
    }
    out.height = y + 8.0;
    out
}

fn row(at: Rect, want: &Want) -> Row {
    let (x, room) = (at.x + ROW_PAD, at.w - 2.0 * ROW_PAD);
    let text_h = if want.hint { ROW_H + HINT_H } else { ROW_H };
    let (cw, ch) = match &want.control {
        Control::Switch => SWITCH,
        Control::Segments(texts) => (texts.iter().map(|t| segment(*t)).sum::<f32>(), SEGMENTS_H),
        Control::Button(text) => (text + 2.0 * BUTTON_PAD, BUTTON_H),
    };
    let under = matches!(want.control, Control::Segments(_)) && want.label + 16.0 + cw > room;
    let (h, control) = if under {
        (text_h + UNDER_H, Rect::new(x, at.y + text_h - 4.0, cw.min(room), ch))
    } else {
        (text_h, Rect::new(x + room - cw, at.y + (text_h - ch) / 2.0, cw, ch))
    };
    let label_w = if under { room } else { room - cw - 16.0 };
    let (label, hint) = if want.hint {
        (Rect::new(x, at.y + 11.0, label_w, 20.0), Rect::new(x, at.y + 31.0, label_w, HINT_H))
    } else {
        (Rect::new(x, at.y, label_w, ROW_H), Rect::default())
    };
    let mut segments = Vec::new();
    if let Control::Segments(texts) = &want.control {
        let mut left = control.x;
        for t in texts {
            segments.push(Rect::new(left, control.y, segment(*t), ch));
            left += segment(*t);
        }
    }
    Row { rect: Rect::new(at.x, at.y, at.w, h), label, hint, control, segments }
}

fn segment(text: f32) -> f32 {
    text.ceil() + 2.0 * SEGMENT_PAD
}

/// `scroll` kept inside a page `content` DIPs tall seen through `view` DIPs.
pub fn clamp_scroll(scroll: f32, content: f32, view: f32) -> f32 {
    scroll.min(content - view).max(0.0)
}

/// The thumb of the scroll bar in `view`, None when the whole page shows.
pub fn thumb(view: Rect, content: f32, scroll: f32) -> Option<Rect> {
    if content <= view.h + 0.5 {
        return None;
    }
    let track = view.h - 16.0;
    let h = (track * view.h / content).max(28.0);
    let y = view.y + 8.0 + (track - h) * (scroll / (content - view.h)).clamp(0.0, 1.0);
    Some(Rect::new(view.right() - 6.0, y, 3.0, h))
}

/// How a picture `w` by `h` pixels covers `area`, as Windows' "Fill": its scale and the place of
/// its top left corner. Its lower part stays in view, where the taskbar is.
pub fn cover((w, h): (u32, u32), area: Rect) -> (f32, f32, f32) {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let k = (area.w / w).max(area.h / h);
    (k, area.x + (area.w - w * k) / 2.0, area.bottom() - h * k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::{Kind, TASKBAR};

    /// A wide estimate of a text at 14 DIPs in Segoe UI Variable Text.
    fn measured(s: &str) -> f32 {
        s.chars().count() as f32 * 7.2
    }

    fn taskbar(fr: bool) -> Content {
        let rows = TASKBAR
            .iter()
            .map(|item| Want {
                label: measured(if fr { item.fr } else { item.en }),
                hint: false,
                control: match item.kind {
                    Kind::Toggle => Control::Switch,
                    Kind::Choices(list) => Control::Segments(list.iter().map(|c| measured(if fr { c.2 } else { c.1 })).collect()),
                },
            })
            .collect();
        Content { material: Some(1.0), rows }
    }

    #[test]
    fn the_blocks_share_the_window_without_touching() {
        for (w, h) in [(MIN_W - 16.0, MIN_H - 32.0), (START_W, START_H - 32.0), (2560.0, 1400.0)] {
            let f = frame(w, h, 900.0);
            assert_eq!(f.nav.right() + INSET, f.stage.x);
            assert_eq!(f.stage.bottom() + INSET, f.pane.y);
            assert_eq!((f.pane.right(), f.pane.bottom()), (w - INSET, h - INSET));
            assert!(f.pane.h >= 240.0, "{w}x{h}: the pane keeps {} DIPs", f.pane.h);
            let last = nav_item(f.nav, 5, 7);
            assert!(last.bottom() < nav_item(f.nav, 6, 7).y, "{w}x{h}: the pages run into explorust's");
        }
    }

    #[test]
    fn a_short_page_leaves_its_room_to_the_miniature() {
        let (long, short) = (frame(START_W, START_H - 32.0, 900.0), frame(START_W, START_H - 32.0, 240.0));
        assert_eq!(short.pane.h, 240.0);
        assert!(short.stage.h > 1.8 * long.stage.h);
        assert_eq!((short.stage.x, short.stage.w, short.pane.w), (long.stage.x, long.stage.w, long.pane.w));
        // It keeps the shape of a display in a tall window.
        let tall = frame(900.0, 2000.0, 240.0);
        assert!(tall.stage.h <= tall.stage.w * 0.67 && tall.pane.bottom() == 2000.0 - INSET);
    }

    #[test]
    fn every_row_fits_in_both_languages_at_the_minimum_width() {
        // Windows takes 8 on each side for the borders.
        for w in [MIN_W - 16.0, START_W - 16.0] {
            let pane = frame(w, 640.0, 900.0).pane;
            for fr in [false, true] {
                let content = taskbar(fr);
                let page = page(pane.w, &content);
                for (row, (want, item)) in page.rows.iter().zip(content.rows.iter().zip(&TASKBAR)) {
                    assert!(want.label <= row.label.w, "{w} '{}' clips", item.fr);
                    assert!(row.control.right() <= row.rect.right() - ROW_PAD + 0.5, "{w} '{}': the control leaves its row", item.fr);
                    assert!(row.control.bottom() <= row.rect.bottom() - 4.0);
                    let beside = row.control.y < row.label.bottom() - 8.0;
                    assert!(!beside || row.label.right() < row.control.x, "{w} '{}' runs under its control", item.fr);
                    if let Control::Segments(texts) = &want.control {
                        assert_eq!(row.segments.len(), texts.len());
                        assert!(row.segments.last().unwrap().right() <= row.rect.right() - ROW_PAD + 0.5, "{w} '{}': a choice is cut", item.fr);
                    }
                }
            }
        }
    }

    #[test]
    fn rows_follow_each_other_and_the_slider_makes_its_own_room() {
        let mut content = taskbar(true);
        let open = page(700.0, &content);
        content.material = Some(0.0);
        let closed = page(700.0, &content);
        assert_eq!(open.height - closed.height, TINT_H);
        for pair in open.rows.windows(2) {
            assert!(pair[1].rect.y > pair[0].rect.bottom());
        }
        assert!(open.tiles[4].right() <= 700.0 - ROW_X + 0.5);
        assert!(open.tint.y >= open.tiles[0].bottom());
        assert!(open.rows[0].rect.y >= open.tint.bottom());
    }

    #[test]
    fn a_hint_sits_under_its_label_beside_the_button() {
        let row = page(500.0, &Content { material: None, rows: vec![Want { label: 200.0, hint: true, control: Control::Button(70.0) }] }).rows.remove(0);
        assert!(row.hint.y >= row.label.bottom() && row.hint.bottom() < row.rect.bottom());
        assert!(row.hint.right() < row.control.x);
        assert_eq!(row.rect.y, HEADER_H);
    }

    #[test]
    fn the_scroll_stays_inside_the_page() {
        assert_eq!(clamp_scroll(900.0, 700.0, 400.0), 300.0);
        assert_eq!(clamp_scroll(900.0, 300.0, 400.0), 0.0);
        assert_eq!(clamp_scroll(-5.0, 700.0, 400.0), 0.0);
        let view = Rect::new(240.0, 250.0, 600.0, 400.0);
        assert_eq!(thumb(view, 400.0, 0.0), None);
        let (top, end) = (thumb(view, 800.0, 0.0).unwrap(), thumb(view, 800.0, 400.0).unwrap());
        assert_eq!(top.y, view.y + 8.0);
        assert!((end.bottom() - (view.bottom() - 8.0)).abs() < 0.01);
    }

    #[test]
    fn a_wallpaper_covers_the_miniature_and_shows_its_lower_part() {
        for (size, area) in [((1920, 1080), Rect::new(250.0, 0.0, 760.0, 240.0)), ((1080, 1920), Rect::new(0.0, 0.0, 300.0, 200.0)), ((3000, 500), Rect::new(10.0, 0.0, 300.0, 200.0))] {
            let (k, x, y) = cover(size, area);
            assert!(x <= area.x + 0.01 && x + size.0 as f32 * k >= area.right() - 0.01);
            assert!(y <= area.y + 0.01);
            assert!((y + size.1 as f32 * k - area.bottom()).abs() < 0.01);
        }
    }
}
