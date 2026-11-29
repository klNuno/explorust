//! Tracks which asynchronous minimize requests still need to be observed or restored.

use super::{Action, WindowState};

#[derive(Default)]
pub(super) struct Batch {
    windows: Vec<Window>,
    foreground: Option<isize>,
    restoring: bool,
    foreground_requested: bool,
}

struct Window {
    id: isize,
    pending: bool,
}

impl Batch {
    pub(super) fn observe(&mut self, state: &impl Fn(isize) -> WindowState) {
        self.windows.retain_mut(|w| match state(w.id) {
            WindowState::Shown => w.pending,
            WindowState::Minimized => {
                w.pending = false;
                true
            }
            WindowState::Gone => false,
        });
        self.foreground = self
            .foreground
            .filter(|id| self.windows.iter().any(|w| w.id == *id));
    }

    pub(super) fn new_windows(&self, shown: &[isize]) -> Vec<isize> {
        shown
            .iter()
            .copied()
            .filter(|id| !self.windows.iter().any(|w| w.id == *id && w.pending))
            .collect()
    }

    pub(super) fn forget_minimize(&mut self, id: isize) {
        self.windows.retain(|w| w.id != id);
    }

    pub(super) fn has_pending(&self) -> bool {
        !self.windows.is_empty() && (self.restoring || self.windows.iter().any(|w| w.pending))
    }

    pub(super) fn keep_only_pending(&mut self) {
        self.windows.retain(|w| w.pending);
        self.foreground = None;
    }

    pub(super) fn toggle_restore(&mut self) -> Action {
        if self.restoring {
            self.restoring = false;
            Action::Nothing
        } else {
            self.request_restore()
        }
    }

    pub(super) fn minimize(&mut self, shown: Vec<isize>, foreground: Option<isize>) -> Action {
        if shown.is_empty() {
            return Action::Nothing;
        }
        self.windows
            .splice(..0, shown.iter().map(|&id| Window { id, pending: true }));
        self.foreground = foreground.filter(|h| shown.contains(h)).or(self.foreground);
        self.restoring = false;
        self.foreground_requested = false;
        Action::Minimize(shown)
    }

    pub(super) fn request_restore(&mut self) -> Action {
        self.restoring = true;
        self.restore_ready()
    }

    pub(super) fn restore_ready(&mut self) -> Action {
        if !self.restoring {
            return Action::Nothing;
        }
        let mut ready = Vec::new();
        self.windows.retain(|w| {
            if !w.pending {
                ready.push(w.id);
            }
            w.pending
        });
        if ready.is_empty() {
            return Action::Nothing;
        }
        ready.reverse();
        // If the original foreground is still pending, restore the ready windows quietly.
        // Once a batch has requested the foreground, a late window cannot take it back.
        let foreground = if self.foreground_requested {
            None
        } else {
            match self.foreground {
                Some(id) => ready.contains(&id).then_some(id),
                None => ready.last().copied(),
            }
        };
        self.foreground_requested |= foreground.is_some();
        self.restoring = !self.windows.is_empty();
        Action::Restore(ready, foreground)
    }
}
