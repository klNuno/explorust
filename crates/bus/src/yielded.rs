//! What explorust leaves to another shell program that runs over it (Smooth): keys, and the place of
//! the taskbar. The taskbar, which watches that program, publishes it on its command window; the
//! keyboard hook, maybe in another process, and Settings read it there.

/// The Windows key alone.
pub const WIN_TAP: u32 = 1;
/// Ctrl+Esc, Win+1 to 9 with or without Shift, Win+B, Win+S and Win+Q.
pub const WIN_CHORDS: u32 = 2;
/// Win+N.
pub const NOTIFICATIONS: u32 = 4;
/// Win+V.
pub const CLIPBOARD: u32 = 8;
/// Alt+Tab, with or without Ctrl.
pub const ALT_TAB: u32 = 16;
/// No key: the other program's bar has the taskbar's place, on every display.
pub const BAR_ASIDE: u32 = 32;

/// To the window of Settings: what is published changed. `WM_APP` + 0x105.
pub const MSG_CHANGED: u32 = 0x8000 + 0x105;

#[cfg(windows)]
pub use win::{SETTINGS, left, publish, wants};

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetForegroundWindow, GetPropW, PostMessageW, RemovePropW, SetPropW};
    use windows::core::{PCWSTR, w};

    const PROP: PCWSTR = w!("explorust.yielded");

    /// The class of the window of Settings.
    pub const SETTINGS: PCWSTR = w!("explorust.Settings");

    /// Publishes `left` on the taskbar's command window, which the caller owns, and tells an open
    /// Settings.
    pub fn publish(taskbar: HWND, left: u32) {
        // SAFETY: a property of the caller's own window that holds a number, then a message
        // without pointers to a window that may be gone.
        unsafe {
            if left == 0 {
                let _ = RemovePropW(taskbar, PROP);
            } else {
                let _ = SetPropW(taskbar, PROP, Some(HANDLE(left as usize as _)));
            }
            if let Ok(settings) = FindWindowW(SETTINGS, None) {
                let _ = PostMessageW(Some(settings), super::MSG_CHANGED, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// What the taskbar published, 0 without one.
    pub fn left() -> u32 {
        // SAFETY: reads a number.
        crate::target(crate::Owner::Taskbar).map_or(0, |taskbar| unsafe { GetPropW(taskbar, PROP) }.0 as usize as u32)
    }

    /// Whether another program answers one of `keys`. Not over an elevated window: Windows keeps
    /// the keys typed there from a program without its rights, so explorust answers them. That
    /// program has the taskbar's rights, while the caller may have UI access.
    pub fn wants(keys: u32) -> bool {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        // Packs `(pid as u64) | ((level as u64) << 32)` for the live taskbar process; a token's
        // integrity level never changes while the process runs, and `pid` changes if it restarts.
        static TASKBAR_LEVEL: AtomicU64 = AtomicU64::new(0);

        let Some(taskbar) = crate::target(crate::Owner::Taskbar) else { return false };
        // SAFETY: reads a number and the window in front.
        let left = unsafe { GetPropW(taskbar, PROP) }.0 as usize as u32;
        if left & keys == 0 {
            return false;
        }
        let pid = crate::win::process_of(taskbar);
        if pid == 0 {
            return false;
        }
        let cached = TASKBAR_LEVEL.load(Relaxed);
        let level = if cached != 0 && (cached as u32) == pid {
            Some((cached >> 32) as u32)
        } else {
            let level = crate::win::level_of(pid);
            if let Some(l) = level {
                TASKBAR_LEVEL.store(u64::from(pid) | (u64::from(l) << 32), Relaxed);
            }
            level
        };
        // SAFETY: reads the foreground window handle.
        !crate::win::above_level(unsafe { GetForegroundWindow() }, pid, level)
    }
}
