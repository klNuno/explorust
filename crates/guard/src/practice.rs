//! The rehearsal of the way out: the welcome asks the person to press Ctrl+Alt+Shift+F12 for real,
//! and one press is then only confirmed. This decides which presses; `hotkey` asks it.
//!
//! Any program of the session can set the event, so nothing here trusts it alone. A press is kept
//! from the way out only with our own settings in front and answering, within a minute of the
//! event, never twice within [`AGAIN`], and [`MOST`] times in all while this guard runs.

use std::time::{Duration, Instant};

/// Its existence says that this guard knows the rehearsal. Set by the welcome.
pub const PRACTICE_EVENT: &str = r"Local\explorust-practice";
/// Set by the guard once a press was a rehearsal.
pub const HEARD_EVENT: &str = r"Local\explorust-practice-heard";

const FRESH: Duration = Duration::from_secs(60);
/// A second press this soon after a rehearsal is a person who wants out.
const AGAIN: Duration = Duration::from_secs(10);
const MOST: u32 = 5;

#[derive(Default)]
pub struct Practice {
    /// When the event was seen set.
    since: Option<Instant>,
    heard: Option<Instant>,
    count: u32,
}

impl Practice {
    /// What the event shows `now`. True when it is newly set: what was heard before is over.
    pub fn seen(&mut self, set: bool, now: Instant) -> bool {
        let new = set && self.since.is_none();
        if !set {
            self.since = None;
        } else if new {
            self.since = Some(now);
        }
        new
    }

    /// The event has been set for too long: the guard clears it.
    pub fn stale(&self, now: Instant) -> bool {
        self.since.is_some_and(|since| now.duration_since(since) >= FRESH)
    }

    /// The guard rehearses no more.
    pub fn over(&self) -> bool {
        self.count >= MOST
    }

    /// Whether the press of `now` is a rehearsal. `set`: the event is set at this moment.
    /// `settings_in_front`: the window in front is our settings', and it answers.
    pub fn press(&mut self, set: bool, now: Instant, settings_in_front: impl FnOnce() -> bool) -> bool {
        let fresh = set && self.since.is_some() && !self.stale(now);
        let again = self.heard.is_some_and(|heard| now.duration_since(heard) < AGAIN);
        let rehearsal = fresh && !again && !self.over() && settings_in_front();
        if rehearsal {
            self.heard = Some(now);
            self.count += 1;
            self.since = None;
        }
        rehearsal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn armed(now: Instant) -> Practice {
        let mut practice = Practice::default();
        assert!(practice.seen(true, now));
        practice
    }

    #[test]
    fn a_press_asked_for_by_the_welcome_is_a_rehearsal() {
        let now = Instant::now();
        assert!(armed(now).press(true, now + 59 * SECOND, || true));
    }

    #[test]
    fn every_other_press_is_the_way_out() {
        let now = Instant::now();
        assert!(!Practice::default().press(false, now, || true), "the event was never set");
        assert!(!Practice::default().press(true, now, || true), "set, but nobody knows since when");
        assert!(!armed(now).press(false, now, || true), "the welcome cleared it");
        assert!(!armed(now).press(true, now, || false), "another program is in front, or ours hangs");
        assert!(!armed(now).press(true, now + 60 * SECOND, || true), "set too long ago");
    }

    #[test]
    fn a_second_press_goes_back_to_windows_whatever_sets_the_event() {
        let now = Instant::now();
        let mut practice = armed(now);
        assert!(practice.press(true, now, || true));
        practice.seen(true, now);
        assert!(!practice.press(true, now + 9 * SECOND, || true));
        assert!(practice.press(true, now + 10 * SECOND, || true));
    }

    #[test]
    fn a_program_that_keeps_setting_the_event_runs_out_of_rehearsals() {
        let mut now = Instant::now();
        let mut practice = Practice::default();
        let mut kept = 0;
        for _ in 0..100 {
            practice.seen(true, now);
            kept += u32::from(practice.press(true, now, || true));
            now += 11 * SECOND;
        }
        assert_eq!(kept, MOST);
        assert!(practice.over());
    }

    #[test]
    fn an_event_set_again_after_a_reset_counts_from_then() {
        let now = Instant::now();
        let mut practice = armed(now);
        assert!(!practice.seen(true, now + 50 * SECOND));
        assert!(!practice.seen(false, now + 51 * SECOND));
        assert!(practice.seen(true, now + 52 * SECOND));
        assert!(practice.press(true, now + 70 * SECOND, || true));
    }
}
