//! The media keys waiting for the media thread (`win::media_keys`). A media session can stall
//! its async calls, so the queue is bounded: a few keys at most (the oldest go first) and none
//! older than about a second, which would act on whatever plays by the time it runs. Plain
//! logic, tested on any OS.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Keys kept while the media thread is busy.
pub const DEPTH: usize = 3;
/// A key older than this is dropped instead of sent.
pub const MAX_AGE: Duration = Duration::from_millis(1000);
/// How long the media thread waits for one async call before it drops it.
pub const CALL_LIMIT: Duration = Duration::from_millis(2000);

#[derive(Debug)]
pub struct Queue<T> {
    items: VecDeque<(Instant, T)>,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Queue<T> {
    pub const fn new() -> Self {
        Self { items: VecDeque::new() }
    }

    /// Adds a key pressed at `at`. Returns the oldest key, dropped when the queue was full.
    pub fn push(&mut self, at: Instant, item: T) -> Option<T> {
        let dropped = (self.items.len() >= DEPTH).then(|| self.items.pop_front()).flatten().map(|(_, item)| item);
        self.items.push_back((at, item));
        dropped
    }

    /// The next key still fresh at `now`, and how many expired keys were dropped before it.
    pub fn pop(&mut self, now: Instant) -> (Option<T>, usize) {
        let mut expired = 0;
        while let Some((at, item)) = self.items.pop_front() {
            if now.saturating_duration_since(at) <= MAX_AGE {
                return (Some(item), expired);
            }
            expired += 1;
        }
        (None, expired)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stalled_session_keeps_only_the_newest_keys() {
        let t0 = Instant::now();
        let mut q = Queue::new();
        for i in 0..DEPTH {
            assert_eq!(q.push(t0, i), None);
        }
        assert_eq!(q.push(t0, 99), Some(0), "the oldest key goes");
        assert_eq!(q.len(), DEPTH);
        assert_eq!(q.pop(t0), (Some(1), 0));
    }

    #[test]
    fn keys_older_than_a_second_are_dropped() {
        let t0 = Instant::now();
        let mut q = Queue::new();
        q.push(t0, "old");
        q.push(t0 + Duration::from_millis(100), "older");
        q.push(t0 + Duration::from_millis(900), "fresh");
        let now = t0 + Duration::from_millis(1500);
        assert_eq!(q.pop(now), (Some("fresh"), 2));
        assert_eq!(q.pop(now), (None, 0));
        q.push(t0, "stale");
        assert_eq!(q.pop(now), (None, 1));
        assert!(q.is_empty());
        q.push(now, "at the limit");
        assert_eq!(q.pop(now + MAX_AGE), (Some("at the limit"), 0));
    }
}
