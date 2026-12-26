//! The Run dialog of Win+R, where Explorer shows it: above the taskbar, at the left of the primary
//! display. shell32 puts it next to its owner, so it gets a hidden one that stands on Start's side
//! of the bar, as Explorer's does. The owner also keeps the dialog off the taskbar.

use crate::log;
use std::cell::Cell;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GW_ENABLEDPOPUP, GetWindow, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SetForegroundWindow, SystemParametersInfoW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCSTR, w};

/// shell32's ordinal 61 since Windows 95: owner, icon, directory, title, prompt, flags.
type RunFileDlg = unsafe extern "system" fn(HWND, isize, isize, isize, isize, u32) -> i32;

thread_local! {
    static OPEN: Cell<Option<HWND>> = const { Cell::new(None) };
}

/// Shows the dialog, or brings the open one to the front. Modal: it pumps this thread's messages,
/// so a second Win+R comes back here while the first is up.
pub fn show() {
    if let Some(owner) = OPEN.get() {
        // SAFETY: window calls on this thread's own windows.
        unsafe {
            if let Ok(dialog) = GetWindow(owner, GW_ENABLEDPOPUP) {
                let _ = SetForegroundWindow(dialog);
            }
        }
        return;
    }
    // SAFETY: the export is looked up by ordinal and called with a live owner of this thread.
    unsafe {
        let Ok(shell32) = LoadLibraryW(w!("shell32.dll")) else { return };
        let Some(f) = GetProcAddress(shell32, PCSTR(61 as *const u8)) else {
            log::line("RunFileDlg not found");
            return;
        };
        let f: RunFileDlg = std::mem::transmute(f);
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut work).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let owner = CreateWindowExW(WS_EX_TOOLWINDOW, w!("Static"), None, WS_POPUP, work.left, work.bottom, 1, 1, None, None, None, None);
        let owner = owner.unwrap_or_default();
        OPEN.set(Some(owner));
        f(owner, 0, 0, 0, 0, 0);
        OPEN.set(None);
        let _ = DestroyWindow(owner);
    }
}
