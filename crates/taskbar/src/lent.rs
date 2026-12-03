//! The bar thread's state is lent to one message at a time. A message can arrive while it is
//! lent: Windows dispatches incoming sent messages inside the holder's own sent-message waits
//! (window icon and title lookups) and COM modal loops. Such a message must not be lost:
//! - tray and AppBar calls (`Shell_NotifyIcon`, `SHAppBarMessage`) are answered at once from the
//!   tray and AppBar state's own cell (`answer`, `win::proto`), which no popup, status or audio
//!   operation holds across a wait, and the bar work they ask for waits in `Later`;
//! - posted messages that carry only values wait in `Kept` and are replayed once the holder returns;
//! - what can be neither answered nor kept is counted for the log (`Dropped`).

use std::cell::{Cell, RefCell, RefMut};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// Why a call could not reach the state.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Refused {
    /// Already lent to a call further up this thread's stack.
    Busy,
    /// Not made yet, or torn down.
    Empty,
}

/// A thread's state, lent to one call at a time.
pub struct Lent<T>(RefCell<Option<T>>);

impl<T> Default for Lent<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Lent<T> {
    pub const fn new() -> Self {
        Self(RefCell::new(None))
    }

    /// Puts the state in (or takes it out with None) and returns the old one. Only from the top
    /// of the thread's stack: panics while lent.
    pub fn set(&self, v: Option<T>) -> Option<T> {
        std::mem::replace(&mut *self.0.borrow_mut(), v)
    }

    pub fn busy(&self) -> bool {
        self.0.try_borrow_mut().is_err()
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> Result<R, Refused> {
        let mut g = self.0.try_borrow_mut().map_err(|_| Refused::Busy)?;
        let v = g.as_mut().ok_or(Refused::Empty)?;
        Ok(f(v))
    }

    pub fn read<R>(&self, f: impl FnOnce(&T) -> R) -> Result<R, Refused> {
        let g = self.0.try_borrow().map_err(|_| Refused::Busy)?;
        let v = g.as_ref().ok_or(Refused::Empty)?;
        Ok(f(v))
    }
}

/// State the bar holds and a nested call reaches without the bar: one statement at a time.
pub struct Shared<T>(Rc<RefCell<T>>);

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> Shared<T> {
    pub fn new(v: T) -> Self {
        Self(Rc::new(RefCell::new(v)))
    }

    /// The state for one statement. Panics when a guard is still alive: never keep one across
    /// a call that can wait on another thread.
    pub fn get(&self) -> RefMut<'_, T> {
        self.0.borrow_mut()
    }

    pub fn try_get(&self) -> Result<RefMut<'_, T>, Refused> {
        self.0.try_borrow_mut().map_err(|_| Refused::Busy)
    }
}

/// Work two answered calls ask for, folded into one.
pub trait Merge {
    fn merge(&mut self, later: Self);
}

/// Bar work asked for by calls answered without the bar, done once in a later message.
pub struct Later<A>(RefCell<Option<A>>);

impl<A: Merge> Default for Later<A> {
    fn default() -> Self {
        Self::new()
    }
}

impl<A: Merge> Later<A> {
    pub const fn new() -> Self {
        Self(RefCell::new(None))
    }

    /// Adds `a`; true when nothing was waiting, so the caller posts the one message that does it.
    pub fn add(&self, a: A) -> bool {
        let mut g = self.0.borrow_mut();
        match g.as_mut() {
            Some(w) => {
                w.merge(a);
                false
            }
            None => {
                *g = Some(a);
                true
            }
        }
    }

    pub fn take(&self) -> Option<A> {
        self.0.borrow_mut().take()
    }
}

/// Answers a tray or AppBar call from the protocol cell, whether or not the bar or side is lent:
/// `(result, post)`, `post` true when the caller must post the message that does the bar work.
/// Busy only when that cell itself is held (logged by the caller).
pub fn answer<S, A: Merge, R>(side: &Shared<S>, later: &Later<A>, f: impl FnOnce(&mut S) -> (R, A)) -> Result<(R, bool), Refused> {
    let (r, asks) = {
        let mut s = side.try_get()?;
        f(&mut s)
    };
    Ok((r, later.add(asks)))
}

/// Refreshes side state from a source whose read can wait (status and audio COM calls, which
/// dispatch incoming sent messages): the read runs with the side free, so a tray call nested in
/// it is answered, then `store` takes the value in one statement. `store`'s result is returned.
pub fn refresh<S, V, R>(side: &Shared<S>, read: impl FnOnce() -> V, store: impl FnOnce(&mut S, V) -> R) -> R {
    let v = read();
    store(&mut side.get(), v)
}

/// Posted messages kept while the bar was lent, replayed in order once it is free.
pub struct Kept<M>(RefCell<VecDeque<M>>, Cell<bool>);

impl<M> Default for Kept<M> {
    fn default() -> Self {
        Self::new()
    }
}

/// Ends a drain, also when its handler unwinds.
struct Draining<'a>(&'a Cell<bool>);

impl Drop for Draining<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl<M> Kept<M> {
    pub const fn new() -> Self {
        Self(RefCell::new(VecDeque::new()), Cell::new(false))
    }

    /// Hands the kept messages to `handle` in order while `free()`: one active drainer per
    /// thread. A handler that drains again (the bar's own `with_bar` does after each message)
    /// returns at once, and the outer loop takes what it kept, so a backlog costs no stack.
    pub fn drain(&self, free: impl Fn() -> bool, mut handle: impl FnMut(M)) {
        if self.1.replace(true) {
            return;
        }
        let _end = Draining(&self.1);
        while free()
            && let Some(m) = self.next()
        {
            handle(m);
        }
    }

    pub fn keep(&self, m: M) {
        self.0.borrow_mut().push_back(m);
    }

    /// The oldest kept message. The borrow ends before it is handled, so handling it may keep more.
    pub fn next(&self) -> Option<M> {
        self.0.borrow_mut().pop_front()
    }

    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }
}

/// Messages lost while the bar was lent, per message id.
#[derive(Default)]
pub struct Dropped(RefCell<HashMap<u32, u32>>);

impl Dropped {
    /// Counts one loss of `msg`; the count to log on the 1st, 2nd, 4th, 8th loss, None between.
    pub fn count(&self, msg: u32) -> Option<u32> {
        let mut g = self.0.borrow_mut();
        let n = g.entry(msg).or_default();
        *n += 1;
        n.is_power_of_two().then_some(*n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default, Debug, PartialEq)]
    struct Asks {
        redraw: bool,
        work_area: bool,
    }

    impl Merge for Asks {
        fn merge(&mut self, later: Self) {
            self.redraw |= later.redraw;
            self.work_area |= later.work_area;
        }
    }

    #[derive(Default)]
    struct Side {
        icons: Vec<u32>,
    }

    /// The bar holds its side, as `win::bar::Bar` does.
    struct Bar {
        side: Shared<Side>,
        lookups: u32,
    }

    fn thread() -> (Lent<Bar>, Shared<Side>) {
        let side = Shared::new(Side::default());
        let bar = Lent::new();
        bar.set(Some(Bar { side: side.clone(), lookups: 0 }));
        (bar, side)
    }

    fn add(side: &Shared<Side>, later: &Later<Asks>, uid: u32) -> Result<(isize, bool), Refused> {
        answer(side, later, |s| {
            s.icons.push(uid);
            (1, Asks { redraw: true, ..Default::default() })
        })
    }

    #[test]
    fn a_tray_call_nested_in_a_bar_call_is_answered_true_and_its_redraw_waits() {
        let (bar, side) = thread();
        let later = Later::new();
        let answers = bar
            .with(|b| {
                b.lookups += 1;
                // Inside the bar's sent-message wait: the bar itself refuses, as it always did.
                assert_eq!(bar.with(|_| ()), Err(Refused::Busy));
                let first = add(&side, &later, 100);
                let second = add(&side, &later, 101);
                (first, second)
            })
            .unwrap();
        assert_eq!(answers, (Ok((1, true)), Ok((1, false))), "both calls answered TRUE, one post");
        assert_eq!(bar.with(|b| b.side.get().icons.clone()), Ok(vec![100, 101]));
        assert_eq!(later.take(), Some(Asks { redraw: true, work_area: false }));
        assert_eq!(later.take(), None);
    }

    #[test]
    fn a_tray_call_is_refused_only_while_the_side_itself_is_lent() {
        let (bar, side) = thread();
        let later = Later::new();
        let r = bar.with(|b| {
            let _held = b.side.get();
            add(&side, &later, 100)
        });
        assert_eq!(r, Ok(Err(Refused::Busy)));
        assert_eq!(later.take(), None);
        assert_eq!(add(&side, &later, 100), Ok((1, true)), "answered once the side is free");
    }

    #[test]
    fn asks_of_several_calls_fold_into_one_post_until_taken() {
        let later = Later::new();
        assert!(later.add(Asks { redraw: true, ..Default::default() }));
        assert!(!later.add(Asks { work_area: true, ..Default::default() }));
        assert_eq!(later.take(), Some(Asks { redraw: true, work_area: true }));
        assert!(later.add(Asks::default()), "a new post after the take");
    }

    #[test]
    fn messages_kept_while_lent_are_replayed_in_order_with_the_ones_their_replay_keeps() {
        let (bar, _) = thread();
        let kept = Kept::new();
        bar.with(|_| {
            for m in [1, 2, 3] {
                if bar.busy() {
                    kept.keep(m);
                }
            }
        })
        .unwrap();
        assert_eq!(kept.len(), 3);
        let mut seen = Vec::new();
        while let Some(m) = kept.next() {
            seen.push(m);
            if m == 2 {
                kept.keep(4);
            }
        }
        assert_eq!(seen, [1, 2, 3, 4]);
        assert!(kept.is_empty());
    }

    #[test]
    fn a_tray_add_nested_in_a_status_read_is_answered() {
        // WM_APP_STATUS: the bar is lent, the status read waits on COM, which dispatches a NIM_ADD.
        let (bar, side) = thread();
        let later = Later::new();
        let (nested, changed) = bar
            .with(|b| {
                let mut nested = None;
                let changed = refresh(&b.side, || {
                    nested = Some(add(&side, &later, 100));
                    7u32
                }, |s, v| {
                    let changed = s.icons.len() as u32 != v;
                    s.icons.push(v);
                    changed
                });
                (nested, changed)
            })
            .unwrap();
        assert_eq!(nested, Some(Ok((1, true))), "the nested NIM_ADD is answered TRUE");
        assert!(changed);
        assert_eq!(side.get().icons, [100, 7]);
    }

    /// The protocol cell (`win::proto::Proto`): icons, and the flyout cells GetRect answers from.
    #[derive(Default)]
    struct Tray {
        icons: Vec<u32>,
        flyout: Option<Vec<u32>>,
    }

    /// The side as `win::side::Side` holds it: popup state, and the protocol cell beside it.
    struct PopupSide {
        tray: Shared<Tray>,
        flyout: Option<Vec<u32>>,
    }

    /// The cell `win::bar::tray_call` answers from (`PROTO`).
    fn tray_cell(side: &Shared<PopupSide>) -> Shared<Tray> {
        side.get().tray.clone()
    }

    /// GetRect: the flyout cell of `uid`, 1-based, from the published cells; else 0.
    fn get_rect(tray: &Shared<Tray>, later: &Later<Asks>, uid: u32) -> Result<(isize, bool), Refused> {
        answer(tray, later, |t| {
            let cell = t.flyout.as_ref().and_then(|f| f.iter().position(|&i| i == uid)).map_or(0, |c| c as isize + 1);
            (cell, Asks::default())
        })
    }

    /// `win::side::Side::open_flyout`: the cells are read in one statement, the window is made
    /// with the side held (`create`, which dispatches sent messages), then the cells are published.
    fn open_flyout(side: &Shared<PopupSide>, create: impl FnOnce()) {
        let mut s = side.get();
        let cells = s.tray.get().icons.clone();
        create();
        s.flyout = Some(cells.clone());
        s.tray.get().flyout = Some(cells);
    }

    #[test]
    fn a_tray_add_and_a_getrect_nested_in_a_popup_operation_are_answered() {
        // Opening the flyout, a tooltip or a drag preview holds the side across window creation or a
        // draw, which dispatches incoming sent messages: here a NIM_ADD, then a GetRect.
        let side = Shared::new(PopupSide { tray: Shared::new(Tray { icons: vec![1, 2], flyout: Some(vec![1, 2]) }), flyout: None });
        let cell = tray_cell(&side);
        let later = Later::new();
        let mut nested = None;
        open_flyout(&side, || nested = Some((add_to(&cell, &later, 3), get_rect(&cell, &later, 2))));
        let (added, rect) = nested.unwrap();
        assert_eq!(added, Ok((1, true)), "the nested NIM_ADD is answered TRUE, its redraw posted once");
        assert_eq!(rect, Ok((2, false)), "the nested GetRect answers the survivor's cell");
        assert_eq!(cell.get().icons, [1, 2, 3]);
        assert_eq!(later.take(), Some(Asks { redraw: true, work_area: false }));
        assert_eq!(get_rect(&cell, &later, 2), Ok((2, true)), "the published cells answer after the open");
    }

    fn add_to(tray: &Shared<Tray>, later: &Later<Asks>, uid: u32) -> Result<(isize, bool), Refused> {
        answer(tray, later, |t| {
            t.icons.push(uid);
            (1, Asks { redraw: true, ..Default::default() })
        })
    }

    /// The bar's replay: each kept message runs through `with_bar`, which drains again after it.
    fn replay(kept: &Kept<u32>, depth: &Cell<u32>, max: &Cell<u32>, seen: &RefCell<Vec<u32>>) {
        kept.drain(|| true, |m| {
            depth.set(depth.get() + 1);
            max.set(max.get().max(depth.get()));
            seen.borrow_mut().push(m);
            if m == 3 {
                kept.keep(100_000);
            }
            replay(kept, depth, max, seen);
            depth.set(depth.get() - 1);
        });
    }

    #[test]
    fn a_large_backlog_is_replayed_by_one_drainer_without_recursion() {
        let kept = Kept::new();
        for m in 0..50_000 {
            kept.keep(m);
        }
        let (depth, max, seen) = (Cell::new(0), Cell::new(0), RefCell::new(Vec::new()));
        replay(&kept, &depth, &max, &seen);
        assert_eq!(max.get(), 1, "one handler on the stack at a time");
        let seen = seen.into_inner();
        assert_eq!(seen.len(), 50_001);
        assert_eq!(seen[..4], [0, 1, 2, 3]);
        assert_eq!(*seen.last().unwrap(), 100_000, "kept during the replay, replayed last");
        assert!(kept.is_empty());
    }

    #[test]
    fn an_empty_cell_refuses_as_empty_not_busy() {
        let bar: Lent<Bar> = Lent::new();
        assert_eq!(bar.with(|_| ()), Err(Refused::Empty));
        assert_eq!(bar.read(|_| ()), Err(Refused::Empty));
    }

    #[test]
    fn drops_are_logged_on_powers_of_two() {
        let d = Dropped::default();
        let logged: Vec<_> = (0..9).map(|_| d.count(0x4a)).collect();
        assert_eq!(logged, [Some(1), Some(2), None, Some(4), None, None, None, Some(8), None]);
        assert_eq!(d.count(0x200), Some(1));
    }
}
