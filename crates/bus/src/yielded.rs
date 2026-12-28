//! The keys explorust leaves to another shell program that runs over it (Smooth). The taskbar, which
//! watches that program, publishes them on its command window; the keyboard hook, maybe in another
//! process, reads them there.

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

#[cfg(windows)]
pub use win::{publish, wants};

#[cfg(windows)]
mod win {
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetPropW, RemovePropW, SetPropW};
    use windows::core::{PCWSTR, w};

    const PROP: PCWSTR = w!("explorust.yielded");

    /// Publishes `keys` on the taskbar's command window, which the caller owns.
    pub fn publish(taskbar: HWND, keys: u32) {
        // SAFETY: a property of the caller's own window that holds a number.
        unsafe {
            if keys == 0 {
                let _ = RemovePropW(taskbar, PROP);
            } else {
                let _ = SetPropW(taskbar, PROP, Some(HANDLE(keys as usize as _)));
            }
        }
    }

    /// Whether another program answers one of `keys`. Not over an elevated window: Windows keeps
    /// the keys typed there from a program without its rights, so explorust answers them. That
    /// program has the taskbar's rights, while the caller may have UI access.
    pub fn wants(keys: u32) -> bool {
        let Some(taskbar) = crate::target(crate::Owner::Taskbar) else { return false };
        // SAFETY: reads a number and the window in front.
        let left = unsafe { GetPropW(taskbar, PROP) }.0 as usize as u32;
        left & keys != 0 && !crate::win::above(unsafe { GetForegroundWindow() }, crate::win::process_of(taskbar))
    }
}
