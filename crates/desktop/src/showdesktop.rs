//! Show, minimize and restore the desktop's windows. Restoration runs bottom first to recover
//! their Z-order.

use crate::log;
use crate::toggle::{Action, Shortcut, Toggle, window_class_allowed};
use std::cell::RefCell;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowRect,
    IsIconic, IsWindow, IsWindowVisible, SW_SHOWMINNOACTIVE, SetForegroundWindow, ShowWindowAsync,
    WS_EX_TOOLWINDOW, WS_MINIMIZEBOX,
};
use windows_core::BOOL;

thread_local! {
    static TOGGLE: RefCell<Toggle> = RefCell::new(Toggle::default());
}

struct VisibleWindows {
    handles: Vec<isize>,
    require_minimize_box: bool,
}

fn class(h: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: the buffer outlives the call.
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn hideable(h: HWND, require_minimize_box: bool) -> bool {
    // SAFETY: read-only queries on a window handle from EnumWindows.
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return false;
        }
        if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
            return false;
        }
        if require_minimize_box && GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_MINIMIZEBOX.0 == 0 {
            return false;
        }
        if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        if cloaked != 0 {
            return false;
        }
        let mut rc = RECT::default();
        if GetWindowRect(h, &mut rc).is_err() || rc.right <= rc.left || rc.bottom <= rc.top {
            return false;
        }
    }
    window_class_allowed(&class(h))
}

unsafe extern "system" fn each(h: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` points to the state passed by `shown` for the length of EnumWindows.
    let out = unsafe { &mut *(data.0 as *mut VisibleWindows) };
    if hideable(h, out.require_minimize_box) {
        out.handles.push(h.0 as isize);
    }
    BOOL(1)
}

/// The windows a press hides, top of the Z-order first (EnumWindows' order).
fn shown(require_minimize_box: bool) -> Vec<isize> {
    let mut out = VisibleWindows { handles: Vec::new(), require_minimize_box };
    // SAFETY: the callback only runs during the call, while `out` lives.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut out as *mut _ as isize)) };
    out.handles
}

fn hwnd(id: isize) -> HWND {
    HWND(id as _)
}

pub fn press(key: Shortcut, progman: Option<HWND>) {
    let list = match key {
        Shortcut::Toggle => shown(false),
        Shortcut::Minimize => shown(true),
        Shortcut::Restore => Vec::new(),
    };
    let action = TOGGLE.with(|t| {
        t.borrow_mut().shortcut(key, &list, |id| unsafe {
            // SAFETY: plain queries on a remembered handle (it may be gone).
            IsWindow(Some(hwnd(id))).as_bool() && IsIconic(hwnd(id)).as_bool()
        })
    });
    match action {
        Action::Minimize(ws) => {
            let mut keys = 0;
            for &id in &ws {
                // An elevated window ignores this process (UIPI): the keys host minimizes it.
                if bus::above_me(hwnd(id)) && bus::post(bus::Command::Minimize, id) {
                    keys += 1;
                    continue;
                }
                // SAFETY: async show requests do not wait on a hung window.
                let _ = unsafe { ShowWindowAsync(hwnd(id), SW_SHOWMINNOACTIVE) };
            }
            let fg = progman.map(|p| unsafe { SetForegroundWindow(p) }.as_bool());
            log::line(&format!("show desktop: minimized {} windows ({keys} through explorust-keys), desktop focused {fg:?}", ws.len()));
        }
        Action::Restore(ws) => {
            // With an elevated window, the helper raises everything bottom first and then gives
            // the foreground to the top window in the same batch, even when that window is ordinary.
            let via_keys = ws.iter().any(|&id| bus::above_me(hwnd(id)));
            if via_keys && bus::keys_pipe::restore_batch(&ws) {
                log::line(&format!("show desktop: queued {} restores and top activation through explorust-keys", ws.len()));
                return;
            }
            if via_keys {
                log::line("show desktop: keys batch unavailable, restoring locally");
            }
            let mut restored = 0;
            let focus = keys::restore_desktop(ws.iter().copied(), false, |id, ok| {
                restored += usize::from(ok);
                if !ok {
                    log::line(&format!("show desktop: skipped restore {id:#x}"));
                }
            });
            log::line(&format!("show desktop: restored {restored}/{} windows locally, foreground request {focus:?}", ws.len()));
        }
        Action::Nothing => log::line("show desktop: nothing to do"),
    }
}
