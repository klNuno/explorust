//! Results a frame's background resolver hands back to its window: owned by the frame (dropped
//! with it or when it closes), announced by a payload-free wake, so neither a window that never
//! dispatches the wake nor a wake dispatched while the frame is busy loses or leaks a result.

use std::collections::VecDeque;
use std::sync::Mutex;

pub(crate) struct Completions<T>(Mutex<State<T>>);

struct State<T> {
    queued: VecDeque<T>,
    closed: bool,
}

impl<T> Default for Completions<T> {
    fn default() -> Self {
        Self(Mutex::new(State { queued: VecDeque::new(), closed: false }))
    }
}

impl<T> Completions<T> {
    /// Queues `value` if `wake` (posting the payload-free wake) succeeds, both under the lock so
    /// the window's drain sees the value. A closed frame or a failed wake drops `value` here.
    pub fn push(&self, value: T, wake: impl FnOnce() -> bool) -> bool {
        let mut state = self.0.lock().unwrap();
        if state.closed || !wake() {
            return false;
        }
        state.queued.push_back(value);
        true
    }

    /// The oldest queued result, taken once the frame is free to use it.
    pub fn take(&self) -> Option<T> {
        self.0.lock().unwrap().queued.pop_front()
    }

    /// The frame closed: drops what is queued and refuses later results.
    pub fn close(&self) {
        let queued = {
            let mut state = self.0.lock().unwrap();
            state.closed = true;
            std::mem::take(&mut state.queued)
        };
        drop(queued);
    }
}

#[cfg(test)]
mod tests {
    use super::Completions;
    use std::cell::Cell;
    use std::rc::Rc;

    /// A result that counts its drops, as a PIDL frees itself.
    struct Owned(Rc<Cell<usize>>, u8);

    impl Drop for Owned {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn a_result_waits_for_a_busy_frame_and_never_outlives_a_closed_one() {
        let drops = Rc::new(Cell::new(0));
        let owned = |n| Owned(drops.clone(), n);
        let queue = Completions::default();
        let wakes = Cell::new(0);
        let wake = || {
            wakes.set(wakes.get() + 1);
            true
        };
        // The wake arrives while a toolbar menu holds the frame: nothing is consumed, the
        // result stays queued for the retried wake after the borrow ends.
        assert!(queue.push(owned(1), wake));
        assert_eq!(wakes.get(), 1);
        assert_eq!(drops.get(), 0, "a deferred wake consumed its result");
        let first = queue.take().expect("the retried drain finds the result");
        assert_eq!(first.1, 1);
        drop(first);
        assert_eq!(queue.take().map(|o| o.1), None);
        // A wake that cannot be posted (the window is gone) drops its result on the spot.
        assert!(!queue.push(owned(2), || false));
        assert_eq!(drops.get(), 2, "a result without a wake leaked");
        assert_eq!(queue.take().map(|o| o.1), None);
        // Posted, then the window closes before it dispatches the wake.
        assert!(queue.push(owned(3), wake));
        queue.close();
        assert_eq!(drops.get(), 3, "closing kept a posted result alive");
        assert_eq!(queue.take().map(|o| o.1), None);
        // A resolver finishing after the close neither wakes the window nor keeps its result.
        assert!(!queue.push(owned(4), wake));
        assert_eq!(wakes.get(), 2, "a closed frame was woken");
        assert_eq!(drops.get(), 4);
        // Dropping the frame's queue drops whatever is still in it.
        let queue = Completions::default();
        assert!(queue.push(owned(5), || true));
        drop(queue);
        assert_eq!(drops.get(), 5);
    }
}
