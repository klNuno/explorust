//! The desktop through DWM's live preview (a taskbar thumbnail hovered, Peek at desktop): DWM
//! fades every top-level window to an outline except the previewed one, the session's shell
//! window (`GetShellWindow`) and the windows marked `DWMWA_EXCLUDED_FROM_PEEK`. Under Explorer
//! the shell window is Progman, so the wallpaper stays, with a wallpaper app's window inside the
//! WorkerW child. Under explorust the shell window is the immersive host's hidden window,
//! registered before the desktop exists (one per session, never replaced), so Progman carries
//! the mark itself, else the preview shows DWM's empty grey backdrop.

/// Whether Progman needs `DWMWA_EXCLUDED_FROM_PEEK` to stay through a live preview, given the
/// session's shell window (0 when none).
pub fn mark_progman(progman: isize, shell_window: isize) -> bool {
    progman != shell_window
}

#[cfg(test)]
mod tests {
    use super::mark_progman;

    #[test]
    fn progman_is_marked_when_another_window_is_the_shell_window() {
        // explorust: the immersive host's hidden window is the shell window, not Progman.
        assert!(mark_progman(0x10, 0x20));
        // No shell window at all: DWM keeps nothing of its own accord.
        assert!(mark_progman(0x10, 0));
    }

    #[test]
    fn the_shell_window_needs_no_mark() {
        // Explorer's layout: DWM keeps the shell window through the preview by itself.
        assert!(!mark_progman(0x10, 0x10));
    }
}
