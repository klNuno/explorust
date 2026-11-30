//! Win+D toggles the desktop. Win+M minimizes windows, and Win+Shift+M undoes that operation.
//! The Windows side lists the windows and applies these decisions.

mod batch;

use batch::{Batch, Scope};
use std::time::Instant;

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Minimize these windows (top of the Z-order first).
    Minimize(Vec<isize>),
    /// Restore these windows bottom first, optionally requesting the foreground.
    Restore(Vec<isize>, Option<isize>),
    Nothing,
}

#[derive(Clone, Copy)]
pub enum Shortcut {
    Toggle,
    Minimize,
    Restore,
}

#[derive(PartialEq, Eq)]
pub enum WindowState {
    Shown,
    Minimized,
    Gone,
}

#[cfg(any(windows, test))]
pub(crate) fn window_class_allowed(class: &str) -> bool {
    !matches!(
        class,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

pub struct Toggle {
    hidden: Batch,
    minimized: Batch,
}

impl Default for Toggle {
    fn default() -> Self {
        Self {
            hidden: Batch::new(Scope::Desktop),
            minimized: Batch::new(Scope::Explicit),
        }
    }
}

impl Toggle {
    pub fn shortcut(
        &mut self,
        key: Shortcut,
        shown: &[isize],
        foreground: Option<isize>,
        state: impl Fn(isize) -> WindowState,
    ) -> Action {
        let now = Instant::now();
        self.observe(now, &state);
        match key {
            Shortcut::Toggle => {
                let fresh = self.hidden.new_windows(&self.minimized, shown, &state);
                let transfer = self.minimized.take_for_minimize(shown);
                if fresh.is_empty() && transfer.is_empty() {
                    self.hidden.toggle(now)
                } else {
                    self.hidden.keep_in_flight();
                    self.hidden.receive(transfer, foreground);
                    self.hidden.minimize(fresh, foreground, now)
                }
            }
            Shortcut::Minimize => {
                let fresh = self.minimized.new_windows(&self.hidden, shown, &state);
                let transfer = self.hidden.take_for_minimize(shown);
                if fresh.is_empty() && transfer.is_empty() {
                    return Action::Nothing;
                }
                self.minimized.receive(transfer, foreground);
                self.minimized.minimize(fresh, foreground, now)
            }
            Shortcut::Restore => {
                self.minimized
                    .receive(self.hidden.take_explicit_undo(), None);
                self.minimized.request_restore(now)
            }
        }
    }

    fn refresh_at(&mut self, now: Instant, state: impl Fn(isize) -> WindowState) -> [Action; 2] {
        self.observe(now, &state);
        [self.hidden.advance(now), self.minimized.advance(now)]
    }

    pub fn refresh(&mut self, state: impl Fn(isize) -> WindowState) -> [Action; 2] {
        self.refresh_at(Instant::now(), state)
    }

    pub fn has_pending(&self) -> bool {
        self.hidden.has_pending() || self.minimized.has_pending()
    }

    pub fn minimize_failed(&mut self, key: Shortcut, id: isize) {
        let batch = match key {
            Shortcut::Toggle => &mut self.hidden,
            Shortcut::Minimize => &mut self.minimized,
            Shortcut::Restore => return,
        };
        batch.forget_minimize(id);
    }

    fn observe(&mut self, now: Instant, state: &impl Fn(isize) -> WindowState) {
        self.hidden.observe(now, state);
        self.minimized.observe(now, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use WindowState::{Gone, Minimized, Shown};
    use std::time::Duration;

    #[test]
    fn win_d_supersedes_an_earlier_explicit_restore_for_the_same_window() {
        let mut t = Toggle::default();
        assert_eq!(
            t.shortcut(Shortcut::Minimize, &[42], Some(42), |_| Shown),
            Action::Minimize(vec![42]),
        );
        assert_eq!(
            t.shortcut(Shortcut::Restore, &[], None, |_| Shown),
            Action::Nothing
        );
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[42], Some(42), |_| Shown),
            Action::Nothing,
        );
        assert_eq!(t.refresh(|_| Minimized), [Action::Nothing, Action::Nothing]);
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized),
            Action::Restore(vec![42], Some(42)),
        );
    }

    #[test]
    fn win_d_reminimizes_only_after_an_already_queued_explicit_restore_arrives() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Minimize, &[42], Some(42), |_| Shown);
        assert_eq!(
            t.shortcut(Shortcut::Restore, &[], None, |_| Minimized),
            Action::Restore(vec![42], Some(42)),
        );
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized),
            Action::Nothing,
        );
        assert_eq!(
            t.refresh(|_| Shown),
            [Action::Minimize(vec![42]), Action::Nothing],
        );
    }

    #[test]
    fn explicit_restore_keeps_its_own_windows_after_a_new_desktop_batch() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Minimize, &[42], Some(42), |_| Shown);
        t.shortcut(Shortcut::Toggle, &[42], Some(42), |_| Shown);
        let new_window = |id| if id == 42 { Minimized } else { Shown };
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[43], Some(43), new_window),
            Action::Minimize(vec![43]),
        );
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized),
            Action::Restore(vec![43], Some(43)),
        );
        assert_eq!(
            t.shortcut(Shortcut::Restore, &[], None, |_| Minimized),
            Action::Restore(vec![42], Some(42)),
        );
    }

    #[test]
    fn review_second_toggle_ignores_a_stale_enumerated_window() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Toggle, &[42], Some(42), |_| Shown);
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[42], None, |_| Minimized),
            Action::Restore(vec![42], Some(42)),
        );
    }

    #[test]
    fn review_third_toggle_reminimizes_a_window_when_its_restore_arrives() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Toggle, &[42], Some(42), |_| Shown);
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized),
            Action::Restore(vec![42], Some(42)),
        );
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized),
            Action::Nothing,
        );
        assert_eq!(
            t.refresh(|_| Shown),
            [Action::Minimize(vec![42]), Action::Nothing],
        );
    }

    #[test]
    fn third_toggle_can_see_a_restore_that_finished_after_enumeration() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Toggle, &[42], Some(42), |_| Shown);
        t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized);
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], Some(42), |_| Shown),
            Action::Minimize(vec![42]),
        );
    }

    #[test]
    fn review_timer_stops_when_a_minimize_never_arrives() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Minimize, &[42], Some(42), |_| Shown);
        assert!(t.has_pending());
        assert_eq!(
            t.refresh_at(Instant::now() + Duration::from_secs(10), |_| Shown),
            [Action::Nothing, Action::Nothing],
        );
        assert!(!t.has_pending());
    }

    #[test]
    fn files_and_settings_are_app_windows_even_with_a_shell_class_prefix() {
        assert!(window_class_allowed("explorust.FilesWindow"));
        assert!(window_class_allowed("explorust.Settings"));
        assert!(!window_class_allowed("Shell_TrayWnd"));
        assert!(!window_class_allowed("WorkerW"));
    }

    #[test]
    fn repeated_minimize_preserves_the_batch_for_explicit_restore() {
        let mut t = Toggle::default();
        assert_eq!(
            t.shortcut(Shortcut::Minimize, &[3, 2, 1], Some(1), |_| Shown),
            Action::Minimize(vec![3, 2, 1])
        );
        assert_eq!(
            t.shortcut(Shortcut::Minimize, &[], None, |_| Minimized),
            Action::Nothing
        );
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized),
            Action::Nothing
        );
        assert_eq!(
            t.shortcut(Shortcut::Restore, &[9], Some(9), |h| if h == 2 {
                Gone
            } else {
                Minimized
            }),
            Action::Restore(vec![1, 3], Some(1))
        );
        assert_eq!(
            t.shortcut(Shortcut::Restore, &[], None, |_| Minimized),
            Action::Nothing
        );
    }

    #[test]
    fn restore_pressed_before_minimize_delivery_keeps_the_window_pending() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Minimize, &[7], Some(7), |_| Shown);
        assert_eq!(
            t.shortcut(Shortcut::Restore, &[], None, |_| Shown),
            Action::Nothing
        );
        assert_eq!(
            t.shortcut(Shortcut::Restore, &[], None, |_| Minimized),
            Action::Restore(vec![7], Some(7))
        );
    }

    #[test]
    fn delivery_restores_late_windows_without_taking_focus_from_the_original() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Minimize, &[7, 8], Some(8), |_| Shown);
        let staggered = |id| if id == 8 { Minimized } else { Shown };
        assert_eq!(
            t.shortcut(Shortcut::Restore, &[], None, staggered),
            Action::Restore(vec![8], Some(8))
        );
        assert!(t.has_pending());
        assert_eq!(
            t.refresh(|id| if id == 7 { Minimized } else { Shown }),
            [Action::Nothing, Action::Restore(vec![7], None)]
        );
        assert_eq!(t.refresh(|_| Shown), [Action::Nothing, Action::Nothing]);
        assert!(!t.has_pending());
    }

    #[test]
    fn rapid_toggle_requests_restore_even_while_its_windows_are_still_shown() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Toggle, &[7], Some(7), |_| Shown);
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[7], Some(7), |_| Shown),
            Action::Nothing
        );
        assert_eq!(
            t.refresh(|_| Minimized),
            [Action::Restore(vec![7], Some(7)), Action::Nothing]
        );
    }

    #[test]
    fn a_third_toggle_cancels_the_queued_restore() {
        let mut t = Toggle::default();
        for _ in 0..3 {
            t.shortcut(Shortcut::Toggle, &[7], Some(7), |_| Shown);
        }
        assert_eq!(t.refresh(|_| Minimized), [Action::Nothing, Action::Nothing]);
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized),
            Action::Restore(vec![7], Some(7)),
        );
    }

    #[test]
    fn a_window_restored_by_the_user_drops_out_of_its_batch() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Minimize, &[7], Some(7), |_| Shown);
        t.refresh(|_| Minimized);
        assert_eq!(
            t.shortcut(Shortcut::Restore, &[], None, |_| Shown),
            Action::Nothing
        );
        assert!(!t.has_pending());
    }

    #[test]
    fn press_twice_restores_bottom_first() {
        let mut t = Toggle::default();
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[3, 2, 1], Some(2), |_| Shown),
            Action::Minimize(vec![3, 2, 1])
        );
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized),
            Action::Restore(vec![1, 2, 3], Some(2))
        );
        // No new command is sent while the restoration is still in flight.
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized),
            Action::Nothing
        );
    }

    #[test]
    fn closed_or_restored_windows_are_skipped() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Toggle, &[3, 2, 1], Some(3), |_| Shown);
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |h| if h == 2 {
                Gone
            } else {
                Minimized
            }),
            Action::Restore(vec![1, 3], Some(3))
        );
    }

    #[test]
    fn a_window_shown_in_between_starts_over() {
        let mut t = Toggle::default();
        t.shortcut(Shortcut::Toggle, &[3, 2, 1], None, |_| Shown);
        // The user opened window 9: the next press hides it, not restores the old set.
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[9], Some(9), |id| if id == 9 {
                Shown
            } else {
                Minimized
            }),
            Action::Minimize(vec![9])
        );
        assert_eq!(
            t.shortcut(Shortcut::Toggle, &[], None, |_| Minimized),
            Action::Restore(vec![9], Some(9))
        );
    }
}
