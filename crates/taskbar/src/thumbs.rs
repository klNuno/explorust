//! Taskbar chooser layout in DIPs. Show side-by-side previews when they fit and a scrollable
//! column of window titles otherwise.

/// Largest thumbnail box.
pub const THUMB_MAX_W: f32 = 200.0;
pub const THUMB_MAX_H: f32 = 120.0;
/// Narrowest card, for tall windows.
pub const CARD_MIN_W: f32 = 136.0;
pub const PAD: f32 = 8.0;
pub const TITLE_H: f32 = 32.0;
pub const CLOSE_W: f32 = 32.0;
pub const GAP: f32 = 4.0;
/// Gap between the flyout and the bar.
pub const ABOVE_BAR: f32 = 12.0;
pub const RADIUS: f32 = 4.0;
pub const ICON: f32 = 16.0;
const LIST_W: f32 = 280.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub card: R,
    pub title: R,
    pub close: R,
    pub thumb: Option<R>,
}

impl Card {
    fn new(title: R, thumb: Option<R>) -> Self {
        let close = R { x: title.x + title.w - CLOSE_W - GAP, y: title.y + GAP, w: CLOSE_W, h: title.h - 2.0 * GAP };
        Self { card: title, title, close, thumb }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub w: f32,
    pub h: f32,
    pub cards: Vec<Card>,
    pub first: usize,
    total: usize,
    pub scroll_buttons: Option<[R; 2]>,
}

impl Layout {
    pub fn can_scroll(&self, step: isize) -> bool {
        if step < 0 { self.first > 0 } else { self.first + self.cards.len() < self.total }
    }

    pub fn scroll(&mut self, step: isize) -> bool {
        let next = self.first.saturating_add_signed(step).min(self.total - self.cards.len());
        std::mem::replace(&mut self.first, next) != next
    }

    pub fn scroll_at(&self, x: f32, y: f32) -> Option<isize> {
        let [up, down] = self.scroll_buttons?;
        if up.contains(x, y) { Some(-1) } else if down.contains(x, y) { Some(1) } else { None }
    }
}

/// The thumbnail size of a `w` x `h` source inside the max box, aspect kept.
pub fn fit(w: f32, h: f32) -> (f32, f32) {
    if w <= 0.0 || h <= 0.0 {
        return (THUMB_MAX_W, THUMB_MAX_H);
    }
    let k = (THUMB_MAX_W / w).min(THUMB_MAX_H / h);
    ((w * k).round(), (h * k).round())
}

/// Cards for sources of the given sizes (px or DIPs, only the ratio counts).
pub fn layout(sources: &[(f32, f32)], available: (f32, f32)) -> Layout {
    let mut cards = Vec::with_capacity(sources.len());
    let mut x = GAP;
    for &(sw, sh) in sources {
        let (tw, th) = fit(sw, sh);
        let cw = (tw + 2.0 * PAD).max(CARD_MIN_W);
        let title = R { x, y: GAP, w: cw, h: TITLE_H };
        let thumb = R { x: x + (cw - tw) / 2.0, y: GAP + TITLE_H, w: tw, h: th };
        cards.push(Card::new(title, Some(thumb)));
        x += cw + GAP;
    }
    let thumb_h = cards.iter().filter_map(|c| c.thumb).map(|r| r.h).fold(0.0, f32::max);
    let h = TITLE_H + thumb_h + PAD + 2.0 * GAP;
    if x > available.0 || h > available.1 {
        return title_list(sources.len(), available);
    }
    // Cards of one flyout share the tallest height.
    for c in &mut cards {
        c.card.h = h - 2.0 * GAP;
    }
    Layout { w: x, h, cards, first: 0, total: sources.len(), scroll_buttons: None }
}

fn title_list(total: usize, (max_w, max_h): (f32, f32)) -> Layout {
    let w = LIST_W.min(max_w);
    let inner_w = w - 2.0 * GAP;
    let inner_h = max_h - 2.0 * GAP;
    let scrolling = total as f32 * TITLE_H > inner_h;
    // Leave room for a title and the scroll buttons even on a short work area.
    let button_h = if scrolling { TITLE_H.min(inner_h / 2.0) } else { 0.0 };
    let row_h = TITLE_H.min(inner_h - button_h);
    let visible = total.min(((inner_h - button_h) / row_h).floor() as usize);
    let cards = (0..visible)
        .map(|i| Card::new(R { x: GAP, y: GAP + i as f32 * row_h, w: inner_w, h: row_h }, None))
        .collect();
    let footer_y = GAP + visible as f32 * row_h;
    let scroll_buttons = scrolling.then(|| {
        let half = inner_w / 2.0;
        [R { x: GAP, y: footer_y, w: half, h: button_h }, R { x: GAP + half, y: footer_y, w: half, h: button_h }]
    });
    Layout { w, h: footer_y + button_h + GAP, cards, first: 0, total, scroll_buttons }
}

/// What a point hits: (card, on its close button).
pub fn hit(l: &Layout, x: f32, y: f32) -> Option<(usize, bool)> {
    let i = l.cards.iter().position(|c| c.card.contains(x, y))?;
    Some((l.first + i, l.cards[i].close.contains(x, y)))
}

/// Left edge of the flyout centered on `anchor`, kept inside `min..max`.
pub fn place_x(anchor: f32, w: f32, min: f32, max: f32) -> f32 {
    (anchor - w / 2.0).clamp(min, (max - w).max(min))
}

/// What the flyout does when the pointer is over `slot` (None: elsewhere).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverStep {
    /// Nothing changes (the flyout or the delay already matches).
    Keep,
    /// The open flyout stays: cancel its close grace.
    Stay,
    /// Another button's flyout is open: show this one at once.
    Switch(usize),
    /// Start the close grace.
    CloseSoon,
    /// Start the hover delay for this button.
    Arm(usize),
    /// Cancel the hover delay.
    Disarm,
    /// Close the flyout now and cancel any delay.
    Close,
}

/// `open`: the button whose flyout shows; `want`: the button whose delay runs; `menu_up`: a
/// menu of the bar is open, which the flyout must never cover.
pub fn hover_step(open: Option<usize>, want: Option<usize>, slot: Option<usize>, menu_up: bool) -> HoverStep {
    match (open, slot) {
        (Some(_), _) if menu_up => HoverStep::Close,
        (None, _) if menu_up => HoverStep::Disarm,
        (Some(o), Some(i)) if o == i => HoverStep::Stay,
        (Some(_), Some(i)) => HoverStep::Switch(i),
        (Some(_), None) => HoverStep::CloseSoon,
        (None, Some(i)) if want == Some(i) => HoverStep::Keep,
        (None, Some(i)) => HoverStep::Arm(i),
        (None, None) => HoverStep::Disarm,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Release {
    Activate(usize),
    Close(usize),
}

pub fn release(hit: Option<(usize, bool)>, middle: bool, middle_press: Option<usize>) -> Option<Release> {
    let (index, close) = hit?;
    if middle && middle_press != Some(index) {
        return None;
    }
    Some(if middle || close { Release::Close(index) } else { Release::Activate(index) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_without_menu() {
        assert_eq!(hover_step(None, None, Some(3), false), HoverStep::Arm(3));
        assert_eq!(hover_step(None, Some(3), Some(3), false), HoverStep::Keep);
        assert_eq!(hover_step(Some(3), None, Some(3), false), HoverStep::Stay);
        assert_eq!(hover_step(Some(3), None, Some(4), false), HoverStep::Switch(4));
        assert_eq!(hover_step(Some(3), None, None, false), HoverStep::CloseSoon);
        assert_eq!(hover_step(None, Some(3), None, false), HoverStep::Disarm);
    }

    /// A right click opens the jump list over the button the pointer rests on: the flyout must
    /// not come back on top of the menu.
    #[test]
    fn menu_keeps_flyout_away() {
        assert_eq!(hover_step(None, None, Some(8), true), HoverStep::Disarm);
        assert_eq!(hover_step(None, Some(8), Some(8), true), HoverStep::Disarm);
        assert_eq!(hover_step(Some(8), None, Some(8), true), HoverStep::Close);
        assert_eq!(hover_step(Some(8), None, Some(7), true), HoverStep::Close);
    }

    #[test]
    fn fit_keeps_ratio() {
        assert_eq!(fit(1280.0, 800.0), (192.0, 120.0));
        assert_eq!(fit(1600.0, 400.0), (200.0, 50.0));
        assert_eq!(fit(400.0, 800.0), (60.0, 120.0));
        assert_eq!(fit(0.0, 10.0), (200.0, 120.0));
    }

    #[test]
    fn cards_side_by_side() {
        let l = layout(&[(1280.0, 800.0), (400.0, 800.0)], (1280.0, 720.0));
        assert_eq!(l.cards.len(), 2);
        assert_eq!(l.cards[0].card.x, GAP);
        assert_eq!(l.cards[0].card.w, 208.0);
        assert_eq!(l.cards[1].card.x, GAP + 208.0 + GAP);
        assert_eq!(l.cards[1].card.w, CARD_MIN_W);
        assert_eq!(l.w, GAP + 208.0 + GAP + CARD_MIN_W + GAP);
        assert_eq!(l.h, TITLE_H + 120.0 + PAD + 2.0 * GAP);
        let thumb = l.cards[1].thumb.unwrap();
        assert_eq!(thumb.w, 60.0);
        assert_eq!(thumb.x, l.cards[1].card.x + (CARD_MIN_W - 60.0) / 2.0);
    }

    #[test]
    fn hits_card_and_close() {
        let l = layout(&[(1280.0, 800.0)], (1280.0, 720.0));
        let c = l.cards[0];
        let thumb = c.thumb.unwrap();
        assert_eq!(hit(&l, thumb.x + 5.0, thumb.y + 5.0), Some((0, false)));
        assert_eq!(hit(&l, c.close.x + 2.0, c.close.y + 2.0), Some((0, true)));
        assert_eq!(hit(&l, 0.5, 0.5), None);
    }

    #[test]
    fn middle_click_closes_the_hovered_thumbnail() {
        assert_eq!(release(Some((1, false)), true, Some(1)), Some(Release::Close(1)));
        assert_eq!(release(Some((1, true)), true, Some(1)), Some(Release::Close(1)));
        assert_eq!(release(None, true, Some(1)), None);
        assert_eq!(release(Some((2, false)), false, None), Some(Release::Activate(2)));
        assert_eq!(release(Some((2, true)), false, None), Some(Release::Close(2)));
    }

    #[test]
    fn middle_release_requires_a_press_on_the_same_card() {
        assert_eq!(release(Some((0, false)), true, None), None);
        assert_eq!(release(Some((0, true)), true, Some(1)), None);
    }

    #[test]
    fn wide_group_falls_back_to_reachable_titles() {
        let available = (1256.0, 650.0);
        let l = layout(&[(1920.0, 1080.0); 7], available);
        assert!(l.w <= available.0, "chooser is {} DIPs wide", l.w);
        assert!(l.h <= available.1);
        assert_eq!(l.cards.len(), 7);
        for (i, c) in l.cards.iter().enumerate() {
            assert_eq!(c.card.x, l.cards[0].card.x);
            assert_eq!(c.card, c.title);
            assert_eq!(c.thumb, None);
            assert_eq!(hit(&l, c.title.x + 1.0, c.title.y + 1.0), Some((i, false)));
            assert_eq!(hit(&l, c.close.x + 1.0, c.close.y + 1.0), Some((i, true)));
        }
    }

    #[test]
    fn title_list_scrolls_to_windows_beyond_the_visible_rows() {
        let mut l = layout(&[(1920.0, 1080.0); 40], (1256.0, 130.0));
        let [up, down] = l.scroll_buttons.unwrap();
        assert!(l.h <= 130.0);
        assert!(!l.can_scroll(-1));
        assert!(l.can_scroll(1));
        assert_eq!(l.scroll_at(down.x + 1.0, down.y + 1.0), Some(1));
        assert!(l.scroll(1));
        let first = l.cards[0].title;
        assert_eq!(hit(&l, first.x + 1.0, first.y + 1.0), Some((1, false)));
        assert!(l.scroll(40));
        let last = l.cards.last().unwrap().title;
        assert_eq!(hit(&l, last.x + 1.0, last.y + 1.0), Some((39, false)));
        assert!(!l.can_scroll(1));
        assert!(!l.scroll(1));
        assert_eq!(l.scroll_at(up.x + 1.0, up.y + 1.0), Some(-1));
        assert!(l.scroll(-1));
    }

    #[test]
    fn placement_clamps() {
        assert_eq!(place_x(640.0, 200.0, 0.0, 1280.0), 540.0);
        assert_eq!(place_x(20.0, 200.0, 12.0, 1268.0), 12.0);
        assert_eq!(place_x(1270.0, 200.0, 12.0, 1268.0), 1068.0);
    }
}
