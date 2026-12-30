//! The geometry of the window in DIPs: its own buttons along the top, the pages down the left on the
//! window's own ground, the miniature desktop, and under it the pane with the page's settings. Pure, so that every page is
//! checked in both languages at every size without a window.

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

/// The strip that moves the window, with its buttons at the right end.
pub const TITLE_H: f32 = 40.0;
/// Between the blocks, and around them.
pub const GAP: f32 = 12.0;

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
    let nav_w = if w < 900.0 { 200.0 } else { 228.0 };
    let x = GAP + nav_w + GAP;
    let column = (w - x - GAP).max(1.0);
    let (stage, pane) = stacked(Rect::new(x, TITLE_H, column, h - TITLE_H - GAP), content);
    Frame { nav: Rect::new(GAP, TITLE_H, nav_w, (h - TITLE_H - GAP).max(1.0)), stage, pane }
}

/// A picture over a pane that wants to be `content` tall, in `area`.
fn stacked(area: Rect, content: f32) -> (Rect, Rect) {
    let least = (area.h * 0.34).clamp(120.0, 250.0);
    let stage = Rect { h: (area.h - GAP - content).clamp(least, least.max(area.w * 0.66)), ..area };
    let top = stage.bottom() + GAP;
    (stage, Rect::new(area.x, top, area.w, (area.bottom() - top).max(1.0)))
}

/// The window's buttons (minimize, maximize, close): what they take of the corner. The plate of
/// one lies inside.
pub fn chrome(w: f32) -> [Rect; 3] {
    const W: f32 = 46.0;
    [3.0, 2.0, 1.0].map(|n| Rect::new(w - n * W, 0.0, W, TITLE_H))
}

/// A step of the welcome: a picture, and under it a pane with a few words and its buttons, which
/// stay where they are from one step to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Welcome {
    pub stage: Rect,
    pub card: Rect,
    pub title: Rect,
    pub lines: [Rect; 2],
    pub tiles: Rect,
    /// The dots, the buttons: from the right, `BUTTON_H` tall.
    pub foot: Rect,
}

pub const WELCOME_H: f32 = 178.0;
pub const WELCOME_TILES: f32 = TILE_PAD + SAMPLE_H + TILE_NAME + 10.0;

/// `card`: how tall the step's pane is.
pub fn welcome(w: f32, h: f32, card: f32) -> Welcome {
    let column = (w - 2.0 * GAP).min(900.0);
    let area = Rect::new((w - column) / 2.0, TITLE_H, column, h - TITLE_H - GAP);
    let stage = Rect { h: (area.h - GAP - card).max(1.0), ..area };
    let card = Rect::new(area.x, stage.bottom() + GAP, area.w, card);
    let (x, room) = (card.x + 24.0, card.w - 48.0);
    let line = |y: f32, h: f32| Rect::new(x, card.y + y, room, h);
    Welcome {
        stage,
        card,
        title: line(18.0, 32.0),
        lines: [line(54.0, 22.0), line(76.0, 22.0)],
        tiles: Rect::new(card.x + 18.0, card.y + 108.0, card.w - 36.0, WELCOME_TILES),
        foot: Rect::new(x, card.bottom() - 20.0 - BUTTON_H, room, BUTTON_H),
    }
}

/// The four keys of the way out in `area`, as wide as on a keyboard.
pub fn keys(area: Rect) -> [Rect; 4] {
    const WIDTHS: [f32; 4] = [1.3, 1.15, 1.7, 1.15];
    const SPACE: f32 = 0.14;
    let all = WIDTHS.iter().sum::<f32>() + 3.0 * SPACE;
    let unit = ((area.w - 48.0) / all).min(area.h * 0.62).min(120.0);
    let mut x = area.x + (area.w - all * unit) / 2.0;
    WIDTHS.map(|w| {
        let key = Rect::new(x, area.y + (area.h - unit) / 2.0, w * unit, unit);
        x += (w + SPACE) * unit;
        key
    })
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
/// The header of explorust's own page: its version, what is known of a newer one, and a bar.
pub const VERSION_H: f32 = 84.0;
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
    /// explorust's own page, with the taller header.
    pub version: bool,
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
    let header = if content.version { VERSION_H } else { HEADER_H };
    let mut out = Page { header: Rect::new(ROW_X + ROW_PAD, 0.0, inner - 2.0 * ROW_PAD, header), ..Default::default() };
    let mut y = header;
    if let Some(tint) = content.material {
        // The samples stand under the title, the light around the chosen one a little outside.
        out.tiles = tiles(ROW_X + ROW_PAD - TILE_PAD, y, inner - 2.0 * (ROW_PAD - TILE_PAD));
        y += out.tiles[0].h + 4.0;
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

/// The five materials in a line `w` DIPs wide.
pub fn tiles(x: f32, y: f32, w: f32) -> Vec<Rect> {
    let tile = (w - (TILES - 1) as f32 * TILE_GAP) / TILES as f32;
    (0..TILES).map(|i| Rect::new(x + i as f32 * (tile + TILE_GAP), y, tile, TILE_PAD + SAMPLE_H + TILE_NAME)).collect()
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
        Content { material: Some(1.0), version: false, rows }
    }

    #[test]
    fn the_blocks_share_the_window_without_touching() {
        for (w, h) in [(MIN_W - 16.0, MIN_H - 8.0), (START_W, START_H), (2560.0, 1400.0)] {
            let f = frame(w, h, 900.0);
            assert_eq!(f.nav.right() + GAP, f.stage.x);
            assert_eq!(f.stage.bottom() + GAP, f.pane.y);
            assert_eq!((f.pane.right(), f.pane.bottom()), (w - GAP, h - GAP));
            assert!(chrome(w).iter().all(|b| b.bottom() <= f.stage.y && b.right() <= w), "{w}x{h}: the buttons are over the miniature");
            assert!(f.pane.h >= 240.0, "{w}x{h}: the pane keeps {} DIPs", f.pane.h);
            let last = nav_item(f.nav, 5, 7);
            assert!(last.bottom() < nav_item(f.nav, 6, 7).y, "{w}x{h}: the pages run into explorust's");
        }
    }

    #[test]
    fn a_short_page_leaves_its_room_to_the_miniature() {
        let (long, short) = (frame(START_W, START_H, 900.0), frame(START_W, START_H, 240.0));
        assert_eq!(short.pane.h, 240.0);
        assert!(short.stage.h > 1.8 * long.stage.h);
        assert_eq!((short.stage.x, short.stage.w, short.pane.w), (long.stage.x, long.stage.w, long.pane.w));
        // It keeps the shape of a display in a tall window.
        let tall = frame(900.0, 2000.0, 240.0);
        assert!(tall.stage.h <= tall.stage.w * 0.67 && tall.pane.bottom() == 2000.0 - GAP);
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
        let row = page(500.0, &Content { rows: vec![Want { label: 200.0, hint: true, control: Control::Button(70.0) }], ..Default::default() }).rows.remove(0);
        assert!(row.hint.y >= row.label.bottom() && row.hint.bottom() < row.rect.bottom());
        assert!(row.hint.right() < row.control.x);
        assert_eq!(row.rect.y, HEADER_H);
    }

    #[test]
    fn a_welcome_step_fits_the_smallest_window_and_keeps_its_buttons_in_place() {
        for (w, h) in [(MIN_W - 16.0, MIN_H - 8.0), (START_W, START_H), (2560.0, 1400.0)] {
            let [look, keys_step] = [WELCOME_H + WELCOME_TILES, WELCOME_H].map(|card| welcome(w, h, card));
            assert_eq!(look.foot, keys_step.foot, "{w}x{h}");
            assert!(look.stage.h >= 110.0, "{w}x{h}: {} DIPs of desktop", look.stage.h);
            assert!(look.tiles.y >= look.lines[1].bottom() && look.tiles.bottom() <= look.foot.y, "{w}x{h}");
            assert!(keys_step.lines[1].bottom() < keys_step.foot.y);
            let keys = keys(keys_step.stage);
            assert!(keys.iter().all(|k| k.x > keys_step.stage.x && k.right() < keys_step.stage.right() && k.h >= 60.0));
            assert!(keys.windows(2).all(|k| k[0].right() < k[1].x));
        }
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
