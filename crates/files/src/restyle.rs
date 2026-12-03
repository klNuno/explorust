//! A style or theme change for one Files window. Each window gets its own change from the style
//! binding; a window busy further up its stack (a nested menu or COM loop holds its frame)
//! keeps the change and applies it once the borrow ends, so no window keeps its old look.

use std::cell::Cell;

/// One window's pending restyle, kept outside the window's borrowed state.
#[derive(Default)]
pub struct Restyle {
    waiting: Cell<bool>,
}

impl Restyle {
    /// A change arrived: true to apply it now, false when the window is busy.
    pub fn request(&self, busy: bool) -> bool {
        if busy {
            self.waiting.set(true);
        }
        !busy
    }

    /// The window's borrow ended: true once when a change waits for it.
    pub fn borrow_ended(&self) -> bool {
        self.waiting.replace(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_window_applies_the_change_after_its_borrow_and_the_other_window_at_once() {
        let (busy, free) = (Restyle::default(), Restyle::default());
        assert!(!busy.request(true));
        assert!(free.request(false));
        assert!(!free.borrow_ended(), "nothing waits for the window that applied it");
        assert!(busy.borrow_ended(), "the busy window retries after its borrow");
        assert!(!busy.borrow_ended(), "once");
    }

    #[test]
    fn two_changes_while_busy_retry_once() {
        let window = Restyle::default();
        assert!(!window.request(true));
        assert!(!window.request(true));
        assert!(window.borrow_ended());
        assert!(!window.borrow_ended());
    }
}
