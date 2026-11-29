//! Tracks the requested and observed visibility of a desktop shortcut's window batch.

use super::{Action, WindowState};
use std::time::{Duration, Instant};

// A queued request can be refused or target an unresponsive app. Stop observing it after
// a bounded interval so it cannot leave the desktop timer running indefinitely.
const DELIVERY_BUDGET: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Batch {
    windows: Vec<Window>,
    foreground: Option<isize>,
    wants_restore: bool,
    foreground_requested: bool,
}

struct Window {
    id: isize,
    phase: Phase,
}

enum Phase {
    Minimizing(Instant),
    Minimized,
    Restoring(Instant),
    Restored,
}

impl Window {
    fn observe(&mut self, now: Instant, state: WindowState) -> bool {
        match (&self.phase, state) {
            (Phase::Minimizing(_), WindowState::Minimized) => self.phase = Phase::Minimized,
            (Phase::Restoring(_), WindowState::Shown) => self.phase = Phase::Restored,
            (Phase::Minimizing(deadline), WindowState::Shown)
            | (Phase::Restoring(deadline), WindowState::Minimized) => return now < *deadline,
            (Phase::Minimized, WindowState::Minimized) | (Phase::Restored, WindowState::Shown) => {}
            _ => return false,
        }
        true
    }
}

impl Batch {
    pub(super) fn observe(&mut self, now: Instant, state: &impl Fn(isize) -> WindowState) {
        self.windows.retain_mut(|w| w.observe(now, state(w.id)));
        self.retain_foreground();
    }

    pub(super) fn new_windows(
        &self,
        shown: &[isize],
        state: &impl Fn(isize) -> WindowState,
    ) -> Vec<isize> {
        shown
            .iter()
            .copied()
            .filter(|&id| !self.contains(id) && state(id) == WindowState::Shown)
            .collect()
    }

    pub(super) fn forget_minimize(&mut self, id: isize) {
        self.windows.retain(|w| w.id != id);
    }

    pub(super) fn has_pending(&self) -> bool {
        self.windows.iter().any(|w| match w.phase {
            Phase::Minimizing(_) | Phase::Restoring(_) => true,
            Phase::Minimized => self.wants_restore,
            Phase::Restored => !self.wants_restore,
        })
    }

    pub(super) fn keep_in_flight(&mut self) {
        self.windows
            .retain(|w| !matches!(w.phase, Phase::Minimized));
        self.retain_foreground();
    }

    pub(super) fn toggle(&mut self, now: Instant) -> Action {
        self.wants_restore = !self.wants_restore && !self.windows.is_empty();
        self.advance(now)
    }

    pub(super) fn minimize(
        &mut self,
        shown: Vec<isize>,
        foreground: Option<isize>,
        now: Instant,
    ) -> Action {
        self.windows.splice(
            ..0,
            shown.into_iter().map(|id| Window {
                id,
                phase: Phase::Restored,
            }),
        );
        self.foreground = foreground
            .filter(|&id| self.contains(id))
            .or(self.foreground);
        self.wants_restore = false;
        self.advance(now)
    }

    pub(super) fn request_restore(&mut self, now: Instant) -> Action {
        self.wants_restore = true;
        self.advance(now)
    }

    pub(super) fn advance(&mut self, now: Instant) -> Action {
        let deadline = now + DELIVERY_BUDGET;
        if self.wants_restore {
            self.restore_ready(deadline)
        } else {
            self.minimize_ready(deadline)
        }
    }

    fn minimize_ready(&mut self, deadline: Instant) -> Action {
        let mut ready = Vec::new();
        for window in &mut self.windows {
            if matches!(window.phase, Phase::Restored) {
                window.phase = Phase::Minimizing(deadline);
                ready.push(window.id);
            }
        }
        if ready.is_empty() {
            return Action::Nothing;
        }
        self.foreground_requested = false;
        Action::Minimize(ready)
    }

    fn restore_ready(&mut self, deadline: Instant) -> Action {
        // Keep queued restores in the batch until they actually arrive so a later Win+D
        // can re-minimize them, even if EnumWindows hasn't seen them return yet.
        self.windows.retain(|w| !matches!(w.phase, Phase::Restored));
        self.retain_foreground();
        let mut ready = Vec::new();
        for window in self.windows.iter_mut().rev() {
            if matches!(window.phase, Phase::Minimized) {
                window.phase = Phase::Restoring(deadline);
                ready.push(window.id);
            }
        }
        if ready.is_empty() {
            return Action::Nothing;
        }
        let foreground = if self.foreground_requested {
            None
        } else {
            match self.foreground {
                Some(id) => ready.contains(&id).then_some(id),
                None => ready.last().copied(),
            }
        };
        self.foreground_requested |= foreground.is_some();
        Action::Restore(ready, foreground)
    }

    fn contains(&self, id: isize) -> bool {
        self.windows.iter().any(|w| w.id == id)
    }

    fn retain_foreground(&mut self) {
        self.foreground = self.foreground.filter(|&id| self.contains(id));
    }
}
