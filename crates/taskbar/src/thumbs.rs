//! Taskbar chooser layout in DIPs. Show side-by-side previews when they fit and a scrollable
//! column of window titles otherwise.

use crate::model::Action;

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
    /// The thumbnail toolbar row under the thumbnail and its shown button count.
    pub bar: Option<(R, usize)>,
}

impl Card {
    fn new(title: R, thumb: Option<R>) -> Self {
        let close = R { x: title.x + title.w - CLOSE_W - GAP, y: title.y + GAP, w: CLOSE_W, h: title.h - 2.0 * GAP };
        Self { card: title, title, close, thumb, bar: None }
    }

    /// The rects of the toolbar buttons.
    pub fn buttons(&self) -> Vec<R> {
        self.bar.map(|(row, n)| crate::thumbbar::slots(row, n)).unwrap_or_default()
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
    layout_with(sources, &[], available)
}

/// Cards with `buttons[i]` thumbnail toolbar buttons under source `i`'s thumbnail, like Windows:
/// the row sits under the thumbnail and widens the card when it needs to.
pub fn layout_with(sources: &[(f32, f32)], buttons: &[usize], available: (f32, f32)) -> Layout {
    use crate::thumbbar as tb;
    let mut cards = Vec::with_capacity(sources.len());
    let mut x = GAP;
    for (i, &(sw, sh)) in sources.iter().enumerate() {
        let (tw, th) = fit(sw, sh);
        let n = buttons.get(i).copied().unwrap_or(0).min(tb::MAX_BUTTONS);
        let cw = (tw + 2.0 * PAD).max(CARD_MIN_W).max(tb::row_w(n) + 2.0 * PAD);
        let title = R { x, y: GAP, w: cw, h: TITLE_H };
        let thumb = R { x: x + (cw - tw) / 2.0, y: GAP + TITLE_H, w: tw, h: th };
        cards.push(Card::new(title, Some(thumb)));
        cards.last_mut().unwrap().bar = (n > 0).then_some((R { x, y: 0.0, w: cw, h: tb::ROW_H }, n));
        x += cw + GAP;
    }
    let thumb_h = cards.iter().filter_map(|c| c.thumb).map(|r| r.h).fold(0.0, f32::max);
    let row_h = if cards.iter().any(|c| c.bar.is_some()) { tb::ROW_H } else { 0.0 };
    let h = TITLE_H + thumb_h + row_h + PAD + 2.0 * GAP;
    if x > available.0 || h > available.1 {
        return title_list(sources.len(), available);
    }
    // Cards of one flyout share the tallest height; toolbar rows line up under the tallest thumbnail.
    for c in &mut cards {
        c.card.h = h - 2.0 * GAP;
        if let Some((row, _)) = &mut c.bar {
            row.y = GAP + TITLE_H + thumb_h;
        }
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

/// A toolbar button under the pointer: where it is (card, shown button), the window it belongs to
/// and its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonPress {
    pub at: (usize, usize),
    pub window: isize,
    pub id: u32,
}

/// The click a left button release sends: `pressed` is the button recorded at the press, `under`
/// the button under the pointer now with whether it is still clickable. Only the same window's
/// same button id clicks: a toolbar update between down and up can show another button in the
/// pressed slot, which the press never meant.
pub fn button_release(pressed: Option<ButtonPress>, under: Option<(ButtonPress, bool)>) -> Option<ButtonPress> {
    let (pressed, (now, clickable)) = (pressed?, under?);
    (pressed.window == now.window && pressed.id == now.id && clickable).then_some(now)
}

/// The toolbar button under a point: (card, index among its shown buttons).
pub fn button_at(l: &Layout, x: f32, y: f32) -> Option<(usize, usize)> {
    l.cards.iter().enumerate().find_map(|(i, c)| {
        let b = c.buttons().iter().position(|r| r.contains(x, y))?;
        Some((l.first + i, b))
    })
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

/// The mouse part of the hover rule, one per bar: a held button and a click that acted keep the
/// flyout away, so a click never makes it vanish and come back.
#[derive(Debug, Default)]
pub struct HoverGate {
    /// A mouse button is down over the bar (a press, a tray press, a drag).
    held: bool,
    /// The button whose click acted, until the pointer leaves it.
    quiet: Option<usize>,
}

impl HoverGate {
    /// The buttons held as a mouse message's wParam gives them (`MK_*`).
    pub fn buttons(&mut self, wparam: usize) {
        const LEFT_RIGHT_MIDDLE: usize = 0x1 | 0x2 | 0x10;
        self.held = wparam & LEFT_RIGHT_MIDDLE != 0;
    }

    /// A click on `slot` did `action` (None: nothing). The chooser is a flyout asked for.
    pub fn clicked(&mut self, slot: usize, action: Option<Action>) {
        self.quiet = action.filter(|a| *a != Action::ChooseWindow).map(|_| slot);
    }

    /// `slot`'s menu opened: its flyout does not come back once the menu closes over it.
    pub fn menu(&mut self, slot: usize) {
        self.quiet = Some(slot);
    }

    /// `hover_step` for the pointer over `over`, whose button has windows to show or not.
    pub fn step(&mut self, open: Option<usize>, want: Option<usize>, over: Option<usize>, windows: bool, menu_up: bool) -> HoverStep {
        if over != self.quiet {
            self.quiet = None;
        }
        let slot = over.filter(|_| windows && (self.quiet.is_none() || open == over));
        hover_step(open, want, slot, menu_up || self.held)
    }

    /// The button whose flyout opens when the hover delay of `want` ends.
    pub fn due(&self, want: Option<usize>, hover: Option<usize>, menu_up: bool) -> Option<usize> {
        want.filter(|_| want == hover && want != self.quiet && !menu_up && !self.held)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Release {
    Activate(usize),
    Close(usize),
}

#[derive(Default)]
pub struct Presses {
    left: Option<LeftPress>,
    middle: Option<usize>,
}

#[derive(PartialEq, Eq)]
enum LeftPress {
    Row { index: usize, close: bool },
    Scroll(isize),
}

impl Presses {
    pub fn cancel(&mut self) {
        *self = Self::default();
    }

    pub fn down(&mut self, hit: Option<(usize, bool)>, middle: bool, hover: Option<(usize, bool)>) {
        if middle {
            self.middle = hit.map(|(i, _)| i);
        } else {
            self.left = hit.map(|(index, close)| LeftPress::Row {
                index,
                close: close && hover.is_some_and(|(row, _)| row == index),
            });
        }
    }

    pub fn down_scroll(&mut self, step: isize) {
        self.left = Some(LeftPress::Scroll(step));
    }

    pub fn release_scroll(&mut self, step: isize) -> bool {
        self.left.take() == Some(LeftPress::Scroll(step))
    }

    pub fn release(&mut self, hit: Option<(usize, bool)>, middle: bool) -> Option<Release> {
        if middle {
            let pressed = self.middle.take();
            let (index, _) = hit?;
            return (pressed == Some(index)).then_some(Release::Close(index));
        }
        let pressed = self.left.take();
        let (index, close) = hit?;
        match pressed {
            Some(LeftPress::Row { index: row, close: true }) if row == index && close => Some(Release::Close(index)),
            Some(LeftPress::Row { index: row, close: false }) if row == index => Some(Release::Activate(index)),
            _ => None,
        }
    }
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

    const LEFT: usize = 0x1;
    const RIGHT: usize = 0x2;
    const MIDDLE: usize = 0x10;

    /// The press closed the flyout; the move that follows with the button still down must not
    /// arm it again before the release.
    #[test]
    fn a_held_button_never_arms_nor_opens_a_flyout() {
        for held in [LEFT, RIGHT, MIDDLE] {
            let mut gate = HoverGate::default();
            assert_eq!(gate.step(None, None, Some(3), true, false), HoverStep::Arm(3));
            gate.buttons(held);
            assert_eq!(gate.due(Some(3), Some(3), false), None, "the delay ends under the press");
            assert_eq!(gate.step(None, None, Some(3), true, false), HoverStep::Disarm);
            assert_eq!(gate.step(None, Some(4), Some(4), true, false), HoverStep::Disarm);
            assert_eq!(gate.step(Some(3), None, Some(4), true, false), HoverStep::Close, "a drag past an open flyout");
            gate.buttons(0);
            assert_eq!(gate.step(None, None, Some(3), true, false), HoverStep::Arm(3), "nothing was clicked");
            assert_eq!(gate.due(Some(3), Some(3), false), Some(3));
        }
    }

    #[test]
    fn a_click_that_acted_keeps_its_button_quiet_until_the_pointer_leaves() {
        for action in [Action::Activate(1), Action::Minimize(1), Action::Launch] {
            let mut gate = HoverGate::default();
            gate.buttons(LEFT);
            gate.buttons(0);
            gate.clicked(3, Some(action));
            assert_eq!(gate.step(None, None, Some(3), true, false), HoverStep::Disarm);
            assert_eq!(gate.due(Some(3), Some(3), false), None);
            assert_eq!(gate.step(None, None, Some(4), true, false), HoverStep::Arm(4), "another button at once");
            assert_eq!(gate.step(None, Some(4), Some(3), true, false), HoverStep::Arm(3), "back on it");

            gate.clicked(3, Some(action));
            assert_eq!(gate.step(None, None, None, false, false), HoverStep::Disarm);
            assert_eq!(gate.step(None, None, Some(3), true, false), HoverStep::Arm(3), "left the bar");
        }
    }

    /// A launched pin gets its first window with the pointer still on it.
    #[test]
    fn a_launched_pin_stays_quiet_once_its_window_comes() {
        let mut gate = HoverGate::default();
        gate.clicked(2, Some(Action::Launch));
        assert_eq!(gate.step(None, None, Some(2), false, false), HoverStep::Disarm);
        assert_eq!(gate.step(None, None, Some(2), true, false), HoverStep::Disarm);
    }

    #[test]
    fn a_click_that_opens_the_chooser_keeps_its_flyout() {
        let mut gate = HoverGate::default();
        gate.clicked(3, Some(Action::Activate(1)));
        gate.buttons(LEFT);
        gate.buttons(0);
        gate.clicked(3, Some(Action::ChooseWindow));
        assert_eq!(gate.step(Some(3), None, Some(3), true, false), HoverStep::Stay);
        assert_eq!(gate.step(Some(3), None, Some(4), true, false), HoverStep::Switch(4));
        gate.menu(4);
        assert_eq!(gate.step(None, None, Some(4), true, false), HoverStep::Disarm, "its menu closed over it");
        gate.clicked(4, None);
        assert_eq!(gate.step(None, None, Some(4), true, false), HoverStep::Arm(4), "a click that did nothing");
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
        let mut presses = Presses::default();
        for close in [false, true] {
            let hit = Some((1, close));
            presses.down(hit, true, None);
            assert_eq!(presses.release(hit, true), Some(Release::Close(1)));
        }
        presses.down(Some((1, false)), true, None);
        assert_eq!(presses.release(None, true), None);
    }

    #[test]
    fn middle_release_requires_a_press_on_the_same_card() {
        let mut presses = Presses::default();
        assert_eq!(presses.release(Some((0, false)), true), None);
        presses.down(Some((1, false)), true, None);
        assert_eq!(presses.release(Some((0, true)), true), None);
    }

    #[test]
    fn left_click_on_hidden_close_target_selects_the_window_after_scrolling() {
        let mut l = layout(&[(1920.0, 1080.0); 40], (1256.0, 130.0));
        let target = l.cards[0].close;
        let hit_close = |l: &Layout| hit(l, target.x + 1.0, target.y + 1.0);
        let mut presses = Presses::default();
        presses.down(hit_close(&l), false, Some((0, true)));
        assert!(l.scroll(1));
        presses.cancel();
        let next = hit_close(&l);
        assert_eq!(next, Some((1, true)));
        assert_eq!(presses.release(next, false), None);
        presses.down(next, false, None);
        assert_eq!(presses.release(next, false), Some(Release::Activate(1)));
    }

    #[test]
    fn left_close_requires_press_on_visible_close_and_release_on_same_close() {
        let mut presses = Presses::default();
        let close = Some((2, true));
        let title = Some((2, false));
        presses.down(close, false, title);
        assert_eq!(presses.release(close, false), Some(Release::Close(2)));
        presses.down(close, false, title);
        assert_eq!(presses.release(Some((3, true)), false), None);
        presses.down(close, false, title);
        assert_eq!(presses.release(title, false), None);
        presses.down(title, false, title);
        assert_eq!(presses.release(title, false), Some(Release::Activate(2)));
        presses.down(title, false, title);
        assert_eq!(presses.release(Some((3, false)), false), None);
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

        let mut presses = Presses::default();
        assert!(!presses.release_scroll(1));
        presses.down_scroll(1);
        assert!(presses.release_scroll(1));
        presses.down_scroll(1);
        assert!(!presses.release_scroll(-1));
    }

    #[test]
    fn toolbar_row_sits_under_the_thumbnail_and_widens_the_card() {
        let plain = layout(&[(1280.0, 800.0)], (1280.0, 720.0));
        let l = layout_with(&[(1280.0, 800.0), (400.0, 800.0)], &[3, 7], (1280.0, 720.0));
        assert_eq!(l.h, plain.h + crate::thumbbar::ROW_H);
        let (row, n) = l.cards[0].bar.unwrap();
        assert_eq!(n, 3);
        let thumb = l.cards[0].thumb.unwrap();
        assert_eq!(row.y, thumb.y + thumb.h);
        assert!(row.y + row.h <= l.cards[0].card.y + l.cards[0].card.h);
        assert_eq!(l.cards[1].card.w, crate::thumbbar::row_w(7) + 2.0 * PAD);
        let buttons = l.cards[1].buttons();
        assert_eq!(buttons.len(), 7);
        let b = buttons[4];
        assert_eq!(button_at(&l, b.x + 1.0, b.y + 1.0), Some((1, 4)));
        assert_eq!(button_at(&l, thumb.x + 1.0, thumb.y + 1.0), None);
        // The card still answers under its buttons, so a press there is not taken as a card click
        // only because the caller checks buttons first.
        assert_eq!(hit(&l, b.x + 1.0, b.y + 1.0), Some((1, false)));
    }

    #[test]
    fn a_release_clicks_only_the_pressed_button() {
        let press = |at, window, id| ButtonPress { at, window, id };
        let pressed = Some(press((0, 0), 7, 21));
        // An update between down and up hid button 21 and showed 22 in the same slot.
        assert_eq!(button_release(pressed, Some((press((0, 0), 7, 22), true))), None, "replacement button");
        assert_eq!(button_release(pressed, Some((press((0, 0), 8, 21), true))), None, "another window");
        assert_eq!(button_release(pressed, Some((press((0, 0), 7, 21), false))), None, "disabled meanwhile");
        assert_eq!(button_release(pressed, Some((press((0, 1), 7, 21), true))), Some(press((0, 1), 7, 21)), "moved slot");
        assert_eq!(button_release(pressed, Some((press((0, 0), 7, 21), true))), pressed);
        assert_eq!(button_release(None, Some((press((0, 0), 7, 21), true))), None);
        assert_eq!(button_release(pressed, None), None);
    }

    #[test]
    fn no_buttons_no_row() {
        let l = layout_with(&[(1280.0, 800.0)], &[0], (1280.0, 720.0));
        assert_eq!(l, layout(&[(1280.0, 800.0)], (1280.0, 720.0)));
    }

    #[test]
    fn placement_clamps() {
        assert_eq!(place_x(640.0, 200.0, 0.0, 1280.0), 540.0);
        assert_eq!(place_x(20.0, 200.0, 12.0, 1268.0), 12.0);
        assert_eq!(place_x(1270.0, 200.0, 12.0, 1268.0), 1068.0);
    }
}
