//! The steps of the welcome: what a new one starts, the rehearsal of the way out, the end.

use super::*;
use std::time::Duration;

/// After a rehearsal the guard takes the presses of the next ten seconds for real ones.
const REAL: Duration = Duration::from_secs(12);

/// When the guard was asked to listen, as it counts it, and when it was last let go.
#[derive(Clone, Copy)]
pub(super) struct Armed {
    since: Instant,
    last: Instant,
}

impl Window {
    /// Shows `step`; None ends the welcome. True when the window has to close with it.
    pub(super) fn show_step(&mut self, step: Option<Step>) -> bool {
        self.end_rehearsal();
        self.model.focused = None;
        let Some(step) = step else {
            self.welcome_seen();
            if self.first_run {
                return true;
            }
            self.go(Page::Explorust);
            self.redraw();
            return false;
        };
        self.go(Page::Welcome(step));
        self.rehearse();
        self.redraw();
        false
    }

    /// The welcome does not come by itself again.
    pub(super) fn welcome_seen(&mut self) {
        self.end_rehearsal();
        if let Some(folder) = update::folder() {
            let _ = std::fs::create_dir_all(&folder);
            let _ = std::fs::write(folder.join("welcome.txt"), env!("CARGO_PKG_VERSION"));
        }
    }

    /// On the step of the keys, in front, asks the guard to confirm them instead of leaving.
    pub(super) fn rehearse(&mut self) {
        let real = self.heard.is_some_and(|at| at.elapsed() < REAL);
        // One at a time: the one that ends takes back what both ask of the guard.
        if self.practice.is_some() || self.model.page != Page::Welcome(Step::Keys) || !self.active || real {
            return;
        }
        let since = self.armed.filter(|armed| armed.last.elapsed() < practice::UNSEEN).map_or_else(Instant::now, |armed| armed.since);
        let room = practice::ROOM.saturating_sub(since.elapsed());
        self.practice = practice::Practice::open(self.hwnd, room);
        self.armed = self.practice.is_some().then(|| Armed { since, last: Instant::now() });
        self.model.rehearsal = if self.practice.is_some() { Rehearsal::Open } else { Rehearsal::None };
    }

    /// The keys are real from here on.
    pub(super) fn end_rehearsal(&mut self) {
        self.disarm();
        self.model.held = [false; 4];
        if self.model.rehearsal == Rehearsal::Open {
            self.model.rehearsal = Rehearsal::Ready;
        }
    }

    fn disarm(&mut self) -> Option<practice::Practice> {
        let practice = self.practice.take()?;
        if let Some(armed) = &mut self.armed {
            armed.last = Instant::now();
        }
        Some(practice)
    }

    /// The guard heard the keys, or their time is over.
    pub(super) fn rehearsed(&mut self) {
        let Some(practice) = self.disarm() else { return };
        if practice.heard() {
            self.heard = Some(Instant::now());
            self.model.rehearsal = Rehearsal::Heard;
        } else {
            self.model.rehearsal = Rehearsal::Ready;
        }
        self.redraw();
    }

    /// Lights one of the four keys on the step that shows them. False for any other key or page.
    pub(super) fn hold(&mut self, key: VIRTUAL_KEY, down: bool) -> bool {
        let shown = self.model.page == Page::Welcome(Step::Keys);
        let Some(i) = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_F12].iter().position(|&k| k == key).filter(|_| shown) else {
            return false;
        };
        if std::mem::replace(&mut self.model.held[i], down) != down {
            self.redraw();
        }
        true
    }

    /// The window came to the front or left it: only the keys pressed over it are a rehearsal.
    pub(super) fn activated(&mut self, active: bool) {
        self.active = active;
        if self.model.page != Page::Welcome(Step::Keys) {
            return;
        }
        if !active {
            self.end_rehearsal();
        } else if self.practice.is_none() && self.model.rehearsal != Rehearsal::Heard {
            self.rehearse();
        }
        self.redraw();
    }
}
