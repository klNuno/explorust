//! Win+D toggles the desktop. Win+M minimizes windows, and Win+Shift+M undoes that operation.
//! The Windows side lists the windows and applies these decisions.

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Minimize these windows (top of the Z-order first).
    Minimize(Vec<isize>),
    /// Restore these windows, bottom first, so the last one ends on top and gets the focus.
    Restore(Vec<isize>),
    Nothing,
}

#[derive(Clone, Copy)]
pub enum Shortcut {
    Toggle,
    Minimize,
    Restore,
}

#[cfg(any(windows, test))]
pub(crate) fn window_class_allowed(class: &str) -> bool {
    !matches!(class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

#[derive(Default)]
pub struct Toggle {
    hidden: Vec<isize>,
    minimized: Vec<isize>,
}

impl Toggle {
    pub fn shortcut(&mut self, key: Shortcut, shown: &[isize], minimized: impl Fn(isize) -> bool) -> Action {
        match key {
            Shortcut::Toggle => self.press(shown, minimized),
            Shortcut::Minimize if shown.is_empty() => Action::Nothing,
            Shortcut::Minimize => {
                self.minimized.retain(|&h| minimized(h) && !shown.contains(&h));
                self.minimized.splice(..0, shown.iter().copied());
                Action::Minimize(shown.to_vec())
            }
            Shortcut::Restore => restore(&mut self.minimized, minimized),
        }
    }

    /// `shown`: the windows a press would hide, top first. `minimized`: whether a window id is
    /// still minimized (or still exists at all).
    pub fn press(&mut self, shown: &[isize], minimized: impl Fn(isize) -> bool) -> Action {
        if shown.is_empty() && !self.hidden.is_empty() {
            return restore(&mut self.hidden, minimized);
        }
        self.hidden = shown.to_vec();
        if shown.is_empty() { Action::Nothing } else { Action::Minimize(shown.to_vec()) }
    }
}

fn restore(windows: &mut Vec<isize>, minimized: impl Fn(isize) -> bool) -> Action {
    let back: Vec<_> = windows.drain(..).rev().filter(|&h| minimized(h)).collect();
    if back.is_empty() { Action::Nothing } else { Action::Restore(back) }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(t.shortcut(Shortcut::Minimize, &[3, 2, 1], |_| true), Action::Minimize(vec![3, 2, 1]));
        assert_eq!(t.shortcut(Shortcut::Minimize, &[], |_| true), Action::Nothing);
        assert_eq!(t.shortcut(Shortcut::Toggle, &[], |_| true), Action::Nothing);
        assert_eq!(t.shortcut(Shortcut::Restore, &[9], |h| h != 2), Action::Restore(vec![1, 3]));
        assert_eq!(t.shortcut(Shortcut::Restore, &[], |_| true), Action::Nothing);
    }

    #[test]
    fn press_twice_restores_bottom_first() {
        let mut t = Toggle::default();
        assert_eq!(t.press(&[3, 2, 1], |_| true), Action::Minimize(vec![3, 2, 1]));
        assert_eq!(t.press(&[], |_| true), Action::Restore(vec![1, 2, 3]));
        // A third press with nothing shown and nothing hidden does nothing.
        assert_eq!(t.press(&[], |_| true), Action::Nothing);
    }

    #[test]
    fn closed_or_restored_windows_are_skipped() {
        let mut t = Toggle::default();
        t.press(&[3, 2, 1], |_| true);
        assert_eq!(t.press(&[], |h| h != 2), Action::Restore(vec![1, 3]));
    }

    #[test]
    fn a_window_shown_in_between_starts_over() {
        let mut t = Toggle::default();
        t.press(&[3, 2, 1], |_| true);
        // The user opened window 9: the next press hides it, not restores the old set.
        assert_eq!(t.press(&[9], |_| true), Action::Minimize(vec![9]));
        assert_eq!(t.press(&[], |_| true), Action::Restore(vec![9]));
    }
}
