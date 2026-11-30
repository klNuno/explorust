//! The message-only window that receives the desktop's shortcuts and shutdown.

use crate::toggle::Shortcut;
use crate::{log, progman, showdesktop};
use std::cell::Cell;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, KillTimer, PostQuitMessage, RegisterClassExW,
    SetTimer, UnregisterClassW, WM_TIMER,
    WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSEXW,
};
use windows_core::HSTRING;

const T_MINIMIZE: usize = 1;
const MINIMIZE_CHECK_MS: u32 = 100;

thread_local! {
    static HWND_: Cell<Option<HWND>> = const { Cell::new(None) };
}

pub fn create() -> windows_core::Result<HWND> {
    let class = HSTRING::from(bus::class_of(bus::Owner::Desktop));
    // SAFETY: registers and creates a message-only window owned by this thread.
    unsafe {
        let inst = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc_),
            hInstance: inst.into(),
            lpszClassName: windows_core::PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            &class,
            &class,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(inst.into()),
            None,
        )?;
        bus::listen(h);
        HWND_.with(|c| c.set(Some(h)));
        Ok(h)
    }
}

pub fn destroy() {
    let class = HSTRING::from(bus::class_of(bus::Owner::Desktop));
    // SAFETY: destroys this thread's window and unregisters its class.
    unsafe {
        if let Some(h) = HWND_.with(|c| c.take()) {
            let _ = DestroyWindow(h);
        }
        if let Ok(inst) = GetModuleHandleW(None) {
            let _ = UnregisterClassW(&class, Some(inst.into()));
        }
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == bus::MSG_COMMAND {
        let r = std::panic::catch_unwind(|| command(hwnd, wp, lp));
        if r.is_err() {
            log::line("command: panic");
        }
        return LRESULT(0);
    }
    if msg == WM_TIMER && wp.0 == T_MINIMIZE {
        showdesktop::refresh(progman::hwnd());
        // SAFETY: the timer belongs to this message-only window.
        if !showdesktop::has_pending() {
            let _ = unsafe { KillTimer(Some(hwnd), T_MINIMIZE) };
        }
        return LRESULT(0);
    }
    // SAFETY: default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn command(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    let Some((cmd, arg)) = bus::decode(wp, lp) else { return };
    log::line(&format!("command {cmd:?} {arg}"));
    let shortcut = match cmd {
        bus::Command::ShowDesktop => Shortcut::Toggle,
        bus::Command::DesktopMinimize => Shortcut::Minimize,
        bus::Command::DesktopRestore => Shortcut::Restore,
        bus::Command::Shutdown => {
            // SAFETY: ends this thread's windows and message loop.
            unsafe {
                if let Some(p) = progman::hwnd() {
                    let _ = DestroyWindow(p);
                }
                PostQuitMessage(0);
            }
            return;
        }
        _ => return,
    };
    showdesktop::press(shortcut, progman::hwnd());
    // SAFETY: this message-only window owns the timer, and only needs it until delivery.
    if showdesktop::has_pending() {
        unsafe { SetTimer(Some(hwnd), T_MINIMIZE, MINIMIZE_CHECK_MS, None) };
    } else {
        let _ = unsafe { KillTimer(Some(hwnd), T_MINIMIZE) };
    }
}
