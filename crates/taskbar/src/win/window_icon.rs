//! A window's own icon handle, read in the order Windows' taskbar uses (`icon_order`).

use crate::icon_order::{self, Handle};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GET_CLASS_LONG_INDEX, GetClassLongPtrW, IsHungAppWindow, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_GETICON,
};

/// The first icon handle the window answers; a hung window is skipped immediately without waiting.
pub fn handle(hwnd: HWND) -> Option<isize> {
    // SAFETY: reads the window's hung state without sending messages to its thread.
    let hung = unsafe { IsHungAppWindow(hwnd).as_bool() };
    icon_order::window_icon(|h| match h {
        Handle::Message(_) if hung => 0,
        Handle::Message(kind) => {
            let mut out = 0usize;
            // SAFETY: WM_GETICON carries no pointers; the timeout bounds a stalled window.
            let ok = unsafe { SendMessageTimeoutW(hwnd, WM_GETICON, WPARAM(kind), LPARAM(0), SMTO_ABORTIFHUNG, 50, Some(&mut out)) };
            if ok.0 == 0 { 0 } else { out as isize }
        }
        // SAFETY: reads a class field of the window.
        Handle::Class(index) => unsafe { GetClassLongPtrW(hwnd, GET_CLASS_LONG_INDEX(index)) as isize },
    })
}
