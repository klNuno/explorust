//! The desktop under every other window. Explorer's Progman is the session's shell window, which
//! Windows itself keeps at the bottom. Under explorust that role belongs to the immersive host's
//! hidden window (see `crate::peek`), so Windows treats Progman as any window: one shown by a
//! program without the right to come in front goes just under the window in front, and one sent to
//! the bottom goes under everything. With the desktop in front, both landed behind the wallpaper,
//! seen only as a flashing taskbar button. The desktop goes back down as soon as that happens.

const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_REORDER: u32 = 0x8004;
const OBJID_WINDOW: i32 = 0;

/// Whether an event can have put a window under the desktop: a top-level window shown, or the
/// order of the top-level windows changed (reported for their parent, the desktop window).
fn concerns(event: u32, object: i32, top_level: bool, root: bool) -> bool {
    match event {
        EVENT_OBJECT_SHOW => object == OBJID_WINDOW && top_level,
        EVENT_OBJECT_REORDER => root,
        _ => false,
    }
}

/// The first window of `under` (from the desktop down) that shows on screen. The session's shell
/// window does not count: Windows keeps it under everything, and it shows when it is the black
/// desktop of `ShellAppRuntime.exe`.
fn hidden_by_desktop<T: Copy + PartialEq>(under: impl IntoIterator<Item = T>, visible: impl Fn(T) -> bool, shell: T) -> Option<T> {
    under.into_iter().find(|&w| w != shell && visible(w))
}

#[cfg(target_os = "windows")]
pub use watch::Watch;

#[cfg(target_os = "windows")]
mod watch {
    use super::{EVENT_OBJECT_REORDER, EVENT_OBJECT_SHOW, concerns, hidden_by_desktop};
    use crate::{log, progman};
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GW_HWNDNEXT, GetAncestor, GetClassNameW, GetDesktopWindow, GetShellWindow, GetWindow, HWND_BOTTOM,
        IsWindowVisible, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, WINEVENT_OUTOFCONTEXT,
    };

    /// The first windows found under the desktop are named in the log.
    const LOGGED: u32 = 20;
    static FOUND: AtomicU32 = AtomicU32::new(0);

    /// Watches the order of the windows until dropped; its events arrive on this thread's loop.
    pub struct Watch(Vec<HWINEVENTHOOK>);

    impl Watch {
        pub fn start() -> Self {
            let hooks: Vec<_> = [EVENT_OBJECT_SHOW, EVENT_OBJECT_REORDER]
                .into_iter()
                // SAFETY: an out-of-context hook whose callback lives as long as the process.
                .map(|e| unsafe { SetWinEventHook(e, e, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT) })
                .filter(|h| !h.is_invalid())
                .collect();
            if hooks.len() < 2 {
                log::line("windows under the desktop are not watched: SetWinEventHook refused");
            }
            Self(hooks)
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            for h in self.0.drain(..) {
                // SAFETY: a hook set by this thread, removed once.
                let _ = unsafe { UnhookWinEvent(h) };
            }
        }
    }

    unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
        let matched = match event {
            EVENT_OBJECT_SHOW => {
                object == super::OBJID_WINDOW
                    && !hwnd.is_invalid()
                    // SAFETY: queries on a window that may be gone, which Windows answers with nothing.
                    && concerns(event, object, unsafe { GetAncestor(hwnd, GA_ROOT) } == hwnd, false)
            }
            EVENT_OBJECT_REORDER => {
                // SAFETY: GetDesktopWindow is a plain query; skip GetAncestor on reorder events.
                concerns(event, object, false, hwnd == unsafe { GetDesktopWindow() })
            }
            _ => false,
        };
        if matched && let Some(desktop) = progman::hwnd() {
            keep(desktop);
        }
    }

    /// Puts the desktop back at the bottom when a visible window is under it.
    fn keep(desktop: HWND) {
        // SAFETY: walks the top-level windows below ours; a window gone on the way ends the walk.
        let next = |h: &HWND| unsafe { GetWindow(*h, GW_HWNDNEXT) }.ok();
        // SAFETY: queries on window handles.
        let (shell, visible) = (unsafe { GetShellWindow() }, |h| unsafe { IsWindowVisible(h) }.as_bool());
        let Some(found) = hidden_by_desktop(std::iter::successors(next(&desktop), next), visible, shell) else {
            return;
        };
        // SAFETY: moves this thread's own window in the order, without activating it.
        let moved = unsafe { SetWindowPos(desktop, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        if FOUND.fetch_add(1, Ordering::Relaxed) < LOGGED {
            let mut name = [0u16; 64];
            // SAFETY: reads the class name into a local buffer.
            let n = unsafe { GetClassNameW(found, &mut name) }.max(0) as usize;
            log::line(&format!("a window was under the desktop ({}): desktop put back {moved:?}", String::from_utf16_lossy(&name[..n])));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visible_window_under_the_desktop_is_found_past_the_hidden_ones() {
        // Explorer's bottom-most Progman never has one; ours did when a program opened a window
        // while the desktop was in front.
        assert_eq!(hidden_by_desktop([1, 2, 3], |w| w == 2, 0), Some(2));
        assert_eq!(hidden_by_desktop([1, 2, 3], |_| false, 0), None);
        assert_eq!(hidden_by_desktop([], |_: i32| true, 0), None);
    }

    #[test]
    fn the_shell_window_stays_under_the_desktop() {
        // Windows would put it back at once, and the desktop would be moved again without end.
        assert_eq!(hidden_by_desktop([1, 2], |_| true, 1), Some(2));
        assert_eq!(hidden_by_desktop([1], |_| true, 1), None);
    }

    #[test]
    fn only_top_level_windows_can_go_under_the_desktop() {
        assert!(concerns(EVENT_OBJECT_SHOW, OBJID_WINDOW, true, false));
        assert!(!concerns(EVENT_OBJECT_SHOW, OBJID_WINDOW, false, false));
        assert!(!concerns(EVENT_OBJECT_SHOW, -4, true, false));
        assert!(concerns(EVENT_OBJECT_REORDER, -4, true, true));
        // A list in some window sorted its rows.
        assert!(!concerns(EVENT_OBJECT_REORDER, -4, false, false));
    }
}
