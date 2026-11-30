//! Tracks the requested and observed visibility of a desktop shortcut's window batch.

use super::{Action, WindowState};
use std::time::{Duration, Instant};

// A queued request can be refused or target an unresponsive app. Stop observing it after
// a bounded interval so it cannot leave the desktop timer running indefinitely.
const DELIVERY_BUDGET: Duration = Duration::from_secs(5);

#[derive(Clone, Copy)]
pub(super) enum Scope {
    Desktop,
    Explicit,
}

pub(super) struct Batch {
    scope: Scope,
    windows: Vec<Window>,
    foreground: Option<isize>,
    wants_restore: bool,
    foreground_requested: bool,
}

struct Window {
    id: isize,
    phase: Phase,
    explicit_undo: bool,
    desktop_undo: bool,
}

// Moving a window between batches preserves its in-flight operation. Membership
// records which shortcut can still undo it after the move.
pub(super) struct Transfer {
    windows: Vec<Window>,
    foreground: Option<isize>,
}

impl Transfer {
    pub(super) fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }
}

enum Phase {
    Minimizing(Instant),
    Minimized,
    Restoring(Instant),
    Restored,
}

impl Window {
    fn can_restore(&self, scope: Scope) -> bool {
        match scope {
            Scope::Desktop => self.desktop_undo,
            Scope::Explicit => self.explicit_undo,
        }
    }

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
    pub(super) fn new(scope: Scope) -> Self {
        Self {
            scope,
            windows: Vec::new(),
            foreground: None,
            wants_restore: false,
            foreground_requested: false,
        }
    }

    pub(super) fn observe(&mut self, now: Instant, state: &impl Fn(isize) -> WindowState) {
        self.windows.retain_mut(|w| w.observe(now, state(w.id)));
        self.retain_foreground();
    }

    pub(super) fn new_windows(
        &self,
        other: &Self,
        shown: &[isize],
        state: &impl Fn(isize) -> WindowState,
    ) -> Vec<isize> {
        shown
            .iter()
            .copied()
            .filter(|&id| {
                !self.contains(id) && !other.contains(id) && state(id) == WindowState::Shown
            })
            .collect()
    }

    pub(super) fn forget_minimize(&mut self, id: isize) {
        self.windows.retain(|w| w.id != id);
    }

    pub(super) fn has_pending(&self) -> bool {
        self.windows.iter().any(|w| match w.phase {
            Phase::Minimizing(_) | Phase::Restoring(_) => true,
            Phase::Minimized => self.wants_restore && w.can_restore(self.scope),
            Phase::Restored => !self.wants_restore,
        })
    }

    pub(super) fn keep_in_flight(&mut self) {
        for window in &mut self.windows {
            if matches!(window.phase, Phase::Minimized) {
                window.desktop_undo = false;
            }
        }
        self.windows.retain(|w| w.desktop_undo || w.explicit_undo);
        self.retain_foreground();
    }

    pub(super) fn toggle(&mut self, now: Instant) -> Action {
        self.wants_restore =
            !self.wants_restore && self.windows.iter().any(|w| w.can_restore(self.scope));
        self.advance(now)
    }

    pub(super) fn take_for_minimize(&mut self, shown: &[isize]) -> Transfer {
        let wants_restore = self.wants_restore;
        let scope = self.scope;
        self.take(|w| match w.phase {
            Phase::Restoring(_) | Phase::Restored => true,
            Phase::Minimizing(_) => wants_restore || shown.contains(&w.id),
            Phase::Minimized => wants_restore && w.can_restore(scope),
        })
    }

    pub(super) fn take_explicit_undo(&mut self) -> Transfer {
        self.take(|w| w.explicit_undo)
    }

    fn take(&mut self, select: impl Fn(&Window) -> bool) -> Transfer {
        let windows: Vec<_> = self
            .windows
            .extract_if(.., |window| select(window))
            .collect();
        let foreground = self
            .foreground
            .filter(|id| windows.iter().any(|w| w.id == *id));
        self.retain_foreground();
        Transfer {
            windows,
            foreground,
        }
    }

    pub(super) fn receive(&mut self, mut transfer: Transfer, foreground: Option<isize>) {
        if transfer.is_empty() {
            return;
        }
        for window in &mut transfer.windows {
            match self.scope {
                Scope::Desktop => window.desktop_undo = true,
                Scope::Explicit => window.explicit_undo = true,
            }
        }
        self.windows.splice(..0, transfer.windows);
        self.foreground = foreground
            .filter(|&id| self.contains(id))
            .or(transfer.foreground)
            .or(self.foreground);
    }

    pub(super) fn minimize(
        &mut self,
        shown: Vec<isize>,
        foreground: Option<isize>,
        now: Instant,
    ) -> Action {
        let for_desktop = matches!(self.scope, Scope::Desktop);
        self.windows.splice(
            ..0,
            shown.into_iter().map(|id| Window {
                id,
                phase: Phase::Restored,
                explicit_undo: !for_desktop,
                desktop_undo: for_desktop,
            }),
        );
        self.foreground = foreground
            .filter(|&id| self.contains(id))
            .or(self.foreground);
        self.wants_restore = false;
        self.foreground_requested = false;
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
            if matches!(window.phase, Phase::Minimized) && window.can_restore(self.scope) {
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
        self.foreground = self.foreground.filter(|&id| {
            self.windows
                .iter()
                .any(|w| w.id == id && w.can_restore(self.scope))
        });
    }
}
