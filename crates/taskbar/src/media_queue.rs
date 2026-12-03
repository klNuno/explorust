//! The media keys waiting for the media thread (`win::media_keys`). A media session can stall
//! its async calls, so the queue is bounded: a few keys at most (the oldest go first) and none
//! older than about a second, which would act on whatever plays by the time it runs. A key keeps
//! its press time after it leaves the queue, so the media thread checks it again right before
//! the call. Drops are counted here and reported to the media thread, which logs them outside
//! the lock: the bar's thread only pushes. Plain logic, tested on any OS.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Keys kept while the media thread is busy.
pub const DEPTH: usize = 3;
/// A key older than this is dropped instead of sent.
pub const MAX_AGE: Duration = Duration::from_millis(1000);
/// How long the media thread waits for one async call before it drops it.
pub const CALL_LIMIT: Duration = Duration::from_millis(2000);

/// A key taken off the queue, with its press time.
#[derive(Debug, PartialEq, Eq)]
pub struct Pending<T> {
    pub item: T,
    at: Instant,
}

impl<T> Pending<T> {
    /// Still young enough to send at `now`.
    pub fn fresh(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.at) <= MAX_AGE
    }
}

/// What the media thread takes off the queue: the next fresh key, and the keys dropped since the
/// last take (too old, or pushed out of a full queue).
#[derive(Debug, PartialEq, Eq)]
pub struct Popped<T> {
    pub key: Option<Pending<T>>,
    pub expired: usize,
    pub overflowed: usize,
}

#[derive(Debug)]
pub struct Queue<T> {
    items: VecDeque<(Instant, T)>,
    overflowed: usize,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Queue<T> {
    pub const fn new() -> Self {
        Self { items: VecDeque::new(), overflowed: 0 }
    }

    /// Adds a key pressed at `at`; a full queue drops its oldest key and counts it.
    pub fn push(&mut self, at: Instant, item: T) {
        if self.items.len() >= DEPTH {
            self.items.pop_front();
            self.overflowed += 1;
        }
        self.items.push_back((at, item));
    }

    /// The next key still fresh at `now`, dropping older ones.
    pub fn pop(&mut self, now: Instant) -> Popped<T> {
        let mut expired = 0;
        let overflowed = std::mem::take(&mut self.overflowed);
        while let Some((at, item)) = self.items.pop_front() {
            let key = Pending { item, at };
            if key.fresh(now) {
                return Popped { key: Some(key), expired, overflowed };
            }
            expired += 1;
        }
        Popped { key: None, expired, overflowed }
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

    fn item<T>(p: Popped<T>) -> Option<T> {
        p.key.map(|k| k.item)
    }

    #[test]
    fn a_stalled_session_keeps_only_the_newest_keys() {
        let t0 = Instant::now();
        let mut q = Queue::new();
        for i in 0..DEPTH {
            q.push(t0, i);
        }
        q.push(t0, 99);
        assert_eq!(q.len(), DEPTH);
        assert_eq!(item(q.pop(t0)), Some(1), "the oldest key went");
    }

    #[test]
    fn drops_are_reported_to_the_media_thread_not_the_pusher() {
        let t0 = Instant::now();
        let mut q = Queue::new();
        for i in 0..DEPTH + 2 {
            q.push(t0, i);
        }
        let p = q.pop(t0);
        assert_eq!((p.expired, p.overflowed), (0, 2), "two keys pushed out of the full queue");
        assert_eq!(q.pop(t0).overflowed, 0, "reported once");
    }

    #[test]
    fn keys_older_than_a_second_are_dropped() {
        let t0 = Instant::now();
        let mut q = Queue::new();
        q.push(t0, "old");
        q.push(t0 + Duration::from_millis(100), "older");
        q.push(t0 + Duration::from_millis(900), "fresh");
        let now = t0 + Duration::from_millis(1500);
        let p = q.pop(now);
        assert_eq!(p.expired, 2);
        assert_eq!(item(p), Some("fresh"));
        assert_eq!(item(q.pop(now)), None);
        q.push(t0, "stale");
        assert_eq!(q.pop(now).expired, 1);
        assert!(q.is_empty());
        q.push(now, "at the limit");
        assert_eq!(item(q.pop(now + MAX_AGE)), Some("at the limit"));
    }

    #[test]
    fn a_key_that_waited_on_the_session_manager_expires_before_the_call() {
        let t0 = Instant::now();
        let mut q = Queue::new();
        q.push(t0, "play");
        let key = q.pop(t0 + Duration::from_millis(900)).key.unwrap();
        assert!(key.fresh(t0 + Duration::from_millis(900)));
        // RequestAsync took its whole limit before the transport call.
        assert!(!key.fresh(t0 + Duration::from_millis(900) + CALL_LIMIT), "sent to whatever plays 2.9 s later");
    }
}
