//! Bar work deferred past a borrow of the bar (`lent`) that must still act on what it was about:
//! - a flyout close names the popup generation that lost activation, so a replacement survives;
//! - a capture lost while the bar was lent cancels the drag that held that capture, not a later one;
//! - setting changes wait in order with their copied area name, so a live Settings change applies.
//! Pure logic, tested on any OS.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

/// Popup generations: each opened flyout takes the next one.
#[derive(Default)]
pub struct Generations(Cell<u32>);

impl Generations {
    pub fn next(&self) -> u32 {
        let g = self.0.get().wrapping_add(1).max(1);
        self.0.set(g);
        g
    }
}

/// Whether a deferred close asked for generation `asked` closes the flyout open now (`current`).
pub fn closes(current: Option<u32>, asked: u32) -> bool {
    current == Some(asked)
}

/// The bar's mouse captures, and one lost while the bar was lent.
#[derive(Default)]
pub struct Captures {
    held: Cell<u64>,
    lost: Cell<Option<u64>>,
}

impl Captures {
    /// The bar took the capture (a drag began).
    pub fn taken(&self) {
        self.held.set(self.held.get() + 1);
    }

    /// WM_CAPTURECHANGED or WM_CANCELMODE arrived while the bar was lent.
    pub fn lost_while_busy(&self) {
        self.lost.set(Some(self.held.get()));
    }

    /// True once when the capture lost while lent is still the current one: cancel its drag.
    pub fn take_cancel(&self) -> bool {
        self.lost.take().is_some_and(|g| g == self.held.get())
    }
}

/// `WM_SETTINGCHANGE`s that arrived while the bar was lent: (wParam, area name), in order.
#[derive(Default)]
pub struct SettingChanges(RefCell<VecDeque<(usize, String)>>);

impl SettingChanges {
    /// Keeps one; true when it is the first waiting, so the caller keeps the replay marker.
    pub fn keep(&self, action: usize, area: String) -> bool {
        let mut q = self.0.borrow_mut();
        q.push_back((action, area));
        q.len() == 1
    }

    pub fn next(&self) -> Option<(usize, String)> {
        self.0.borrow_mut().pop_front()
    }

    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deferred_close_spares_a_flyout_that_replaced_the_one_that_lost_activation() {
        let g = Generations::default();
        let first = g.next();
        // The close is queued for `first`; before it runs, the flyout is closed and opened again.
        let second = g.next();
        assert_ne!(first, second);
        assert!(!closes(Some(second), first), "the replacement stays open");
        assert!(!closes(None, first), "nothing to close once destroyed");
        assert!(closes(Some(second), second));
    }

    #[test]
    fn a_capture_lost_while_lent_cancels_its_own_drag_once() {
        let c = Captures::default();
        c.taken();
        c.lost_while_busy();
        assert!(c.take_cancel(), "the drag that held the capture is cancelled");
        assert!(!c.take_cancel(), "once");
        // A loss of an older capture does not cancel a drag begun since.
        c.lost_while_busy();
        c.taken();
        assert!(!c.take_cancel());
    }

    #[test]
    fn setting_changes_while_lent_wait_in_order() {
        let s = SettingChanges::default();
        assert!(s.keep(0, "TraySettings".into()), "first: keep the marker");
        assert!(!s.keep(0x2f, String::new()));
        assert_eq!(s.next(), Some((0, "TraySettings".into())));
        assert_eq!(s.next(), Some((0x2f, String::new())));
        assert_eq!(s.next(), None);
    }
}
