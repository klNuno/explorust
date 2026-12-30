//! When the content of a window is complete. Windows' items view fills on its own tasks (items,
//! icons, free space) and tells nobody when it is done, so its paints are watched until they stop.

use std::time::{Duration, Instant};

/// Without a paint for this long, a view on screen that has items is done.
pub const ON_SCREEN: Duration = Duration::from_millis(150);
/// Nobody waits for a view that warms up behind the scenes, and at sign-in the disk is busy: an
/// icon can come long after the one before it.
pub const BEHIND: Duration = Duration::from_millis(500);
/// A view without items is an empty folder, or one still being read: it gets this long.
const EMPTY: Duration = Duration::from_millis(1000);
/// A view that never stops painting (a drive that wakes up, a cursor that moves) is left alone.
const LIMIT: Duration = Duration::from_millis(3000);
/// How often to ask whether it is `done`.
pub const TICK: Duration = Duration::from_millis(30);

pub struct Settle {
    quiet: Duration,
    started: Instant,
    painted: Instant,
    paints: u32,
}

impl Settle {
    /// Starts with the paint that showed the window, over at `now`, and ends `quiet` after the last.
    pub fn new(now: Instant, quiet: Duration) -> Self {
        Self { quiet, started: now, painted: now, paints: 0 }
    }

    pub fn paint(&mut self, now: Instant) {
        self.painted = now;
        self.paints += 1;
    }

    pub fn done(&self, now: Instant, items: bool) -> bool {
        let age = now.duration_since(self.started);
        let quiet = now.duration_since(self.painted);
        age >= LIMIT || quiet >= self.quiet && (items || age >= EMPTY)
    }

    /// When the content was complete, once `done`: the last paint.
    pub fn complete(&self) -> Instant {
        self.painted
    }

    pub fn paints(&self) -> u32 {
        self.paints
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_view_with_items_is_complete_at_its_last_paint() {
        let start = Instant::now();
        let mut settle = Settle::new(start, ON_SCREEN);
        settle.paint(after(start, 40));
        assert!(!settle.done(after(start, 160), true), "120 ms after a paint, more can come");
        settle.paint(after(start, 170));
        assert!(!settle.done(after(start, 319), true));
        assert!(settle.done(after(start, 320), true));
        assert_eq!(settle.complete(), after(start, 170));
        assert_eq!(settle.paints(), 2);
    }

    #[test]
    fn a_view_that_never_paints_again_was_complete_when_it_showed() {
        let start = Instant::now();
        let settle = Settle::new(start, ON_SCREEN);
        assert!(settle.done(after(start, 150), true));
        assert_eq!(settle.complete(), start);
    }

    #[test]
    fn a_view_behind_the_scenes_waits_longer_for_the_next_icon() {
        let start = Instant::now();
        let mut settle = Settle::new(start, BEHIND);
        assert!(!settle.done(after(start, 499), true));
        settle.paint(after(start, 499));
        assert!(!settle.done(after(start, 998), true));
        assert!(settle.done(after(start, 999), true));
    }

    #[test]
    fn a_view_without_items_waits_for_its_folder() {
        let start = Instant::now();
        let settle = Settle::new(start, ON_SCREEN);
        assert!(!settle.done(after(start, 999), false));
        assert!(settle.done(after(start, 1000), false), "an empty folder is complete too");
    }

    #[test]
    fn a_view_that_never_stops_painting_ends_at_the_limit() {
        let start = Instant::now();
        let mut settle = Settle::new(start, ON_SCREEN);
        settle.paint(after(start, 2990));
        assert!(!settle.done(after(start, 2999), true));
        assert!(settle.done(after(start, 3000), true));
    }
}
